//! 에이전트 루프의 한 턴: 모델 호출 → 도구 실행 → 결과를 붙여 다시 호출을 반복한다.

use std::sync::Arc;

use domain::{
    event::{AgentEvent, EventSink, TurnEndReason},
    ids::{SessionId, ToolCallId},
    message::{ContentBlock, Message, Role, ToolUse},
    provider::{ChatRequest, Provider, ProviderError, StopReason, StreamEvent, Usage},
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use futures_util::{StreamExt, future::join_all};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::{
    compaction::{
        CompactionConfig, ContextTracker, estimate_overhead, prune_images, split_point,
        summary_message, summary_request, summary_text, without_images,
    },
    registry::ToolRegistry,
};

const CANCELLED_RESULT: &str = "The user cancelled this tool call.";
const REPEAT_LIMIT: u32 = 3;

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub system_prompt: String,
    /// 한 턴에서 모델을 호출할 수 있는 최대 횟수.
    pub max_iterations: u32,
    /// 컨텍스트 관리(자동 압축) 설정.
    pub compaction: CompactionConfig,
}

/// 턴 진행 중에 도착한 사용자 메시지를 꺼내는 쪽.
pub trait Inbox {
    fn drain(&mut self) -> Vec<String>;
}

pub struct Turn<'a> {
    pub provider: &'a dyn Provider,
    pub tools: &'a ToolRegistry,
    pub config: &'a AgentConfig,
    pub sink: &'a dyn EventSink,
    pub cancel: &'a CancellationToken,
    /// 도구에 넘길 현재 세션.
    pub session_id: Option<&'a SessionId>,
}

enum Interrupt {
    Cancelled,
    /// 요청이 컨텍스트 윈도우를 넘음. 압축한 뒤 다시 보낼 수 있다.
    ContextOverflow(String),
    Failed(String),
}

impl Turn<'_> {
    /// `history`의 마지막은 사용자 메시지여야 한다. 끝나면 이력은 항상 API에 다시 보낼 수 있는
    /// 상태(모든 `tool_use`에 짝이 되는 `tool_result`가 있음)로 남는다.
    pub async fn run(
        &self,
        history: &mut Vec<Message>,
        inbox: &mut (dyn Inbox + Send),
    ) -> TurnEndReason {
        self.sink.emit(AgentEvent::TurnStarted);
        let reason = self.run_iterations(history, inbox).await;
        self.sink.emit(AgentEvent::TurnFinished {
            reason: reason.clone(),
        });
        reason
    }

    async fn run_iterations(
        &self,
        history: &mut Vec<Message>,
        inbox: &mut (dyn Inbox + Send),
    ) -> TurnEndReason {
        let mut repeats = RepeatDetector::default();
        let mut context = ContextTracker::default();
        let mut overflow_retried = false;

        for _ in 0..self.config.max_iterations {
            match self.manage_context(history, &mut context, false).await {
                Ok(_) => {}
                Err(Interrupt::Cancelled) => return TurnEndReason::Cancelled,
                // 압축하지 못해도 요청은 들어갈 수 있으니 그대로 진행한다.
                Err(Interrupt::ContextOverflow(error) | Interrupt::Failed(error)) => {
                    tracing::warn!(%error, "context compaction failed");
                }
            }

            let (message, stop, usage) = match self.request(history).await {
                Ok(response) => response,
                Err(Interrupt::Cancelled) => return TurnEndReason::Cancelled,
                Err(Interrupt::ContextOverflow(error)) if !overflow_retried => {
                    overflow_retried = true;
                    match self.manage_context(history, &mut context, true).await {
                        Ok(true) => continue,
                        Err(Interrupt::Cancelled) => return TurnEndReason::Cancelled,
                        Ok(false) | Err(_) => {
                            self.sink.emit(AgentEvent::Error { message: error });
                            return TurnEndReason::Error;
                        }
                    }
                }
                Err(Interrupt::ContextOverflow(error) | Interrupt::Failed(error)) => {
                    self.sink.emit(AgentEvent::Error { message: error });
                    return TurnEndReason::Error;
                }
            };
            // 이 사용량은 응답 메시지까지 포함한 이력을 덮는다.
            context.observe(history.len() + 1, &usage);

            match stop {
                StopReason::ToolUse => {
                    let (mut content, cancelled) = self.run_tools(&message).await;
                    if let Some(note) = repeats.observe(&message) {
                        content.push(ContentBlock::Text { text: note });
                    }
                    content.extend(inbox.drain().into_iter().map(text_block));
                    history.push(message);
                    history.push(Message {
                        role: Role::User,
                        content,
                    });
                    if cancelled {
                        return TurnEndReason::Cancelled;
                    }
                }
                StopReason::MaxTokens => {
                    let closing = self.close_unanswered(&message, "The response was cut off at the output limit, so this tool call was not executed.");
                    history.push(message);
                    history.extend(closing);
                    self.sink.emit(AgentEvent::Error {
                        message: "응답이 최대 출력 길이에 도달해 잘렸습니다.".into(),
                    });
                    return TurnEndReason::MaxTokens;
                }
                StopReason::Refusal => {
                    let closing = self.close_unanswered(
                        &message,
                        "The response was declined, so this tool call was not executed.",
                    );
                    history.push(message);
                    history.extend(closing);
                    self.sink.emit(AgentEvent::Error {
                        message: "모델이 요청을 거절했습니다.".into(),
                    });
                    return TurnEndReason::Refusal;
                }
                StopReason::EndTurn | StopReason::Other(_) => {
                    history.push(message);
                    let queued = inbox.drain();
                    if queued.is_empty() {
                        return TurnEndReason::Completed;
                    }
                    history.push(Message {
                        role: Role::User,
                        content: queued.into_iter().map(text_block).collect(),
                    });
                }
            }
        }

        self.sink.emit(AgentEvent::Error {
            message: format!(
                "최대 반복 횟수({})에 도달해 멈췄습니다.",
                self.config.max_iterations
            ),
        });
        TurnEndReason::MaxIterations
    }

    /// 요청 전에 이력을 정리한다. 이미지가 쌓였으면 오래된 것을 지우고, 추정 토큰이 임계치를
    /// 넘거나 `force`면 오래된 구간을 요약 하나로 바꾼다. 요약했으면 `true`.
    async fn manage_context(
        &self,
        history: &mut Vec<Message>,
        context: &mut ContextTracker,
        force: bool,
    ) -> Result<bool, Interrupt> {
        let settings = &self.config.compaction;
        if prune_images(history, settings.keep_images, settings.image_slack) > 0 {
            context.reset();
        }
        let overhead = estimate_overhead(&self.config.system_prompt, &self.tools.specs());
        if !force && context.estimate(overhead, history) <= settings.threshold() {
            return Ok(false);
        }
        let Some(split) = split_point(history, settings.keep_recent) else {
            return Ok(false);
        };

        // 시스템 프롬프트·도구·이력 앞부분을 그대로 보내 프롬프트 캐시를 살린다.
        let request = self.chat_request(summary_request(&history[..split]));
        let (response, _, _) = self.stream_response(request, false).await?;
        let summary = summary_text(&response)
            .ok_or_else(|| Interrupt::Failed("압축 요약이 비어 있습니다.".into()))?;

        let replaced: Vec<Message> = history.drain(..split).collect();
        let message = summary_message(&summary, &replaced, history);
        history.insert(0, message);
        context.reset();
        self.sink.emit(AgentEvent::Compacted {
            summary,
            replaced: replaced.iter().map(without_images).collect(),
        });
        Ok(true)
    }

    fn chat_request(&self, messages: Vec<Message>) -> ChatRequest {
        ChatRequest {
            system: self.config.system_prompt.clone(),
            messages,
            tools: self.tools.specs(),
        }
    }

    async fn request(
        &self,
        history: &[Message],
    ) -> Result<(Message, StopReason, Usage), Interrupt> {
        self.stream_response(self.chat_request(history.to_vec()), true)
            .await
    }

    /// 응답 하나를 끝까지 받는다. `forward`면 텍스트·사고 과정·도구 호출 시작을 UI로 보낸다.
    async fn stream_response(
        &self,
        request: ChatRequest,
        forward: bool,
    ) -> Result<(Message, StopReason, Usage), Interrupt> {
        let mut stream = self.provider.stream(request);

        loop {
            let next = tokio::select! {
                biased;
                () = self.cancel.cancelled() => return Err(Interrupt::Cancelled),
                next = stream.next() => next,
            };
            match next {
                None => {
                    return Err(Interrupt::Failed(
                        "응답 스트림이 완료 전에 끊겼습니다.".into(),
                    ));
                }
                Some(Err(error)) if is_context_overflow(&error) => {
                    return Err(Interrupt::ContextOverflow(error.to_string()));
                }
                Some(Err(error)) => return Err(Interrupt::Failed(error.to_string())),
                Some(Ok(StreamEvent::TextDelta(text))) => {
                    if forward {
                        self.sink.emit(AgentEvent::TextDelta { text });
                    }
                }
                Some(Ok(StreamEvent::ThinkingDelta(text))) => {
                    if forward {
                        self.sink.emit(AgentEvent::ThinkingDelta { text });
                    }
                }
                Some(Ok(StreamEvent::ToolCallStarted { id, name })) => {
                    if forward {
                        self.sink.emit(AgentEvent::ToolCallStarted { id, name });
                    }
                }
                Some(Ok(StreamEvent::Completed {
                    message,
                    stop,
                    usage,
                })) => {
                    self.sink.emit(AgentEvent::ResponseFinished {
                        stop: stop.clone(),
                        usage,
                    });
                    return Ok((message, stop, usage));
                }
            }
        }
    }

    /// 도구를 모델이 낸 순서대로 실행한다. 연속된 관찰 도구는 묶어서 병렬로 실행한다.
    /// 반환값은 `tool_result` 블록들과 중단 여부다.
    async fn run_tools(&self, message: &Message) -> (Vec<ContentBlock>, bool) {
        let calls: Vec<PreparedCall<'_>> =
            message.tool_uses().map(|call| self.prepare(call)).collect();
        let mut results = Vec::with_capacity(calls.len());
        let mut cancelled = false;

        for group in group_by_kind(&calls) {
            if cancelled || self.cancel.is_cancelled() {
                cancelled = true;
                results.extend(
                    group
                        .iter()
                        .map(|call| self.finish(call.id, ToolOutput::error(CANCELLED_RESULT))),
                );
                continue;
            }

            let outputs = tokio::select! {
                biased;
                () = self.cancel.cancelled() => None,
                outputs = join_all(group.iter().map(|call| self.execute(call))) => Some(outputs),
            };
            match outputs {
                Some(outputs) => results.extend(
                    group
                        .iter()
                        .zip(outputs)
                        .map(|(call, output)| self.finish(call.id, output)),
                ),
                None => {
                    cancelled = true;
                    results.extend(
                        group
                            .iter()
                            .map(|call| self.finish(call.id, ToolOutput::error(CANCELLED_RESULT))),
                    );
                }
            }
        }
        (results, cancelled)
    }

    fn prepare<'m>(&self, call: ToolUse<'m>) -> PreparedCall<'m> {
        let target = match (call.input_error, self.tools.get(call.name)) {
            (Some(error), _) => Err(format!(
                "INVALID_JSON: the tool input could not be parsed ({error}). Call the tool again with valid JSON."
            )),
            (None, None) => Err(format!("Unknown tool: {}", call.name)),
            (None, Some(tool)) => Ok(Arc::clone(tool)),
        };
        PreparedCall {
            id: call.id,
            name: call.name,
            input: call.input,
            target,
        }
    }

    async fn execute(&self, call: &PreparedCall<'_>) -> ToolOutput {
        match &call.target {
            Err(error) => ToolOutput::error(error.clone()),
            Ok(tool) => {
                self.sink.emit(AgentEvent::ToolCallRunning {
                    id: call.id.clone(),
                    name: call.name.to_owned(),
                    input: call.input.clone(),
                });
                let ctx = ToolContext {
                    sink: self.sink,
                    session_id: self.session_id,
                };
                tool.call(call.input.clone(), &ctx).await
            }
        }
    }

    fn finish(&self, id: &ToolCallId, output: ToolOutput) -> ContentBlock {
        self.sink.emit(AgentEvent::ToolCallFinished {
            id: id.clone(),
            summary: output.summary(),
            is_error: output.is_error,
            size: Some(output.size()),
        });
        ContentBlock::ToolResult {
            tool_use_id: id.clone(),
            content: output.content,
            is_error: output.is_error,
        }
    }

    /// 실행하지 않은 `tool_use`마다 오류 결과를 만들어, 이력을 다시 보낼 수 있는 상태로 닫는다.
    fn close_unanswered(&self, message: &Message, reason: &str) -> Option<Message> {
        let content: Vec<ContentBlock> = message
            .tool_uses()
            .map(|call| self.finish(call.id, ToolOutput::error(reason)))
            .collect();
        (!content.is_empty()).then_some(Message {
            role: Role::User,
            content,
        })
    }
}

/// 제공자가 컨텍스트 윈도우 초과로 거절했는지.
fn is_context_overflow(error: &ProviderError) -> bool {
    const PATTERNS: [&str; 5] = [
        "prompt is too long",
        "context length",
        "context_length_exceeded",
        "context window",
        "too many tokens",
    ];
    match error {
        ProviderError::Http {
            status: 400 | 413,
            message,
        } => {
            let message = message.to_lowercase();
            PATTERNS.iter().any(|pattern| message.contains(pattern))
        }
        _ => false,
    }
}

fn text_block(text: String) -> ContentBlock {
    ContentBlock::Text { text }
}

struct PreparedCall<'m> {
    id: &'m ToolCallId,
    name: &'m str,
    input: &'m Value,
    /// 실행할 도구, 또는 실행 전에 확정된 오류.
    target: Result<Arc<dyn Tool>, String>,
}

impl PreparedCall<'_> {
    fn kind(&self) -> ToolKind {
        match &self.target {
            Ok(tool) => tool.kind(),
            // 실행되지 않는 호출은 관찰 묶음에 넣어도 안전하다.
            Err(_) => ToolKind::Observe,
        }
    }
}

/// 연속된 관찰 도구는 한 묶음으로, 조작 도구는 하나씩 묶는다.
fn group_by_kind<'c, 'm>(calls: &'c [PreparedCall<'m>]) -> Vec<&'c [PreparedCall<'m>]> {
    let mut groups = Vec::new();
    let mut start = 0;
    for (index, call) in calls.iter().enumerate() {
        if call.kind() == ToolKind::Act {
            if start < index {
                groups.push(&calls[start..index]);
            }
            groups.push(&calls[index..=index]);
            start = index + 1;
        }
    }
    if start < calls.len() {
        groups.push(&calls[start..]);
    }
    groups
}

/// 같은 도구를 같은 인자로 연속 호출하는지 감시한다.
#[derive(Default)]
struct RepeatDetector {
    last: Option<(String, Value)>,
    count: u32,
}

impl RepeatDetector {
    fn observe(&mut self, message: &Message) -> Option<String> {
        let mut note = None;
        for call in message.tool_uses() {
            let key = (call.name.to_owned(), call.input.clone());
            if self.last.as_ref() == Some(&key) {
                self.count += 1;
            } else {
                self.last = Some(key);
                self.count = 1;
            }
            if self.count >= REPEAT_LIMIT {
                note = Some(format!(
                    "Note: you have called `{}` with identical arguments {} times in a row. Change your approach or ask the user.",
                    call.name, self.count
                ));
            }
        }
        note
    }
}

#[cfg(test)]
mod tests;
