//! Codex 스레드 하나로 동작하는 대화. Codex의 알림을 우리 이벤트로 바꾸고, 도구 호출은 우리가 실행한다.

use std::{sync::Arc, time::Duration};

use agent::{Conversation, StateSaver, TurnContext};
use async_trait::async_trait;
use domain::{
    event::{AgentEvent, EventSink, TurnEndReason},
    ids::ToolCallId,
    provider::{StopReason, ToolSpec},
    tool::{ToolContext, ToolOutput},
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    backend::Shared,
    protocol::{self, ThreadOptions},
    rpc::{Incoming, RpcClient},
};

/// 진행 중에 들어온 사용자 메시지를 확인하는 주기.
const STEER_POLL: Duration = Duration::from_millis(300);
/// 중단 요청 후 Codex가 턴을 끝내기를 기다리는 최대 시간.
const INTERRUPT_GRACE: Duration = Duration::from_secs(10);
const CANCELLED_RESULT: &str = "The user cancelled this tool call.";

pub struct CodexConversation {
    shared: Arc<Shared>,
    thread: Option<Thread>,
    /// 이 대화의 Codex 스레드. 저장해 두었다가 서버를 재시작하면 `thread/resume`으로 다시 연다.
    thread_id: Option<String>,
}

struct Thread {
    id: String,
    client: Arc<RpcClient>,
    events: mpsc::UnboundedReceiver<Incoming>,
}

impl Drop for Thread {
    fn drop(&mut self) {
        self.client.unsubscribe(&self.id);
    }
}

impl CodexConversation {
    pub(crate) fn new(shared: Arc<Shared>, thread_id: Option<String>) -> Self {
        Self {
            shared,
            thread: None,
            thread_id,
        }
    }

    /// 스레드가 없거나 app-server가 다시 떴으면 스레드를 연다. 저장된 스레드가 있으면 그것을 다시 연다.
    async fn thread(
        &mut self,
        sink: &dyn EventSink,
        saver: &dyn StateSaver,
    ) -> Result<&mut Thread, String> {
        let client = self.shared.client().await?;
        let reusable = self
            .thread
            .as_ref()
            .is_some_and(|thread| Arc::ptr_eq(&thread.client, &client));
        if !reusable {
            self.thread = None;
            let thread = match self.thread_id.clone() {
                Some(id) => match self.resume_thread(Arc::clone(&client), &id).await {
                    Ok(thread) => thread,
                    Err(error) => {
                        tracing::warn!(%error, thread = %id, "thread/resume failed; starting a new thread");
                        sink.emit(AgentEvent::Error {
                            message: format!(
                                "이전 Codex 스레드를 다시 열지 못해 새 스레드로 시작합니다(지난 대화 맥락 없음): {error}"
                            ),
                        });
                        self.start_thread(client).await?
                    }
                },
                None => self.start_thread(client).await?,
            };
            self.thread_id = Some(thread.id.clone());
            // 턴 도중에 서버가 꺼져도 이 스레드를 이어 가도록 바로 저장한다.
            saver.save(&self.state());
            self.thread = Some(thread);
        }
        self.thread
            .as_mut()
            .ok_or_else(|| "thread missing".to_owned())
    }

    fn options<'a>(&'a self, workspace: &'a str, tools: &'a [ToolSpec]) -> ThreadOptions<'a> {
        ThreadOptions {
            model: &self.shared.config.model,
            cwd: workspace,
            instructions: &self.shared.instructions,
            tools,
        }
    }

    async fn start_thread(&self, client: Arc<RpcClient>) -> Result<Thread, String> {
        let workspace = self.shared.workspace().to_string_lossy().into_owned();
        let tools = self.shared.tools.specs();
        let params = protocol::thread_start_params(&self.options(&workspace, &tools));
        let response = client
            .request("thread/start", params)
            .await
            .map_err(|error| error.to_string())?;
        let id = response["thread"]["id"]
            .as_str()
            .ok_or("thread/start 응답에 thread.id가 없습니다.")?
            .to_owned();
        let events = client.subscribe(&id);
        Ok(Thread { id, client, events })
    }

    async fn resume_thread(&self, client: Arc<RpcClient>, id: &str) -> Result<Thread, String> {
        let workspace = self.shared.workspace().to_string_lossy().into_owned();
        let params = protocol::thread_resume_params(id, &self.options(&workspace, &[]));
        let response = client
            .request("thread/resume", params)
            .await
            .map_err(|error| error.to_string())?;
        let id = response["thread"]["id"].as_str().unwrap_or(id).to_owned();
        let events = client.subscribe(&id);
        Ok(Thread { id, client, events })
    }

    async fn drive(
        &mut self,
        texts: Vec<String>,
        context: &mut TurnContext<'_>,
    ) -> Result<TurnEndReason, String> {
        let shared = Arc::clone(&self.shared);
        let thread = self.thread(context.sink, context.state).await?;
        let mut input = texts;
        loop {
            let response = thread
                .client
                .request(
                    "turn/start",
                    json!({
                        "threadId": thread.id,
                        "input": protocol::user_input(&input),
                        "effort": shared.config.effort,
                        "summary": "auto",
                    }),
                )
                .await
                .map_err(|error| error.to_string())?;
            let turn_id = response["turn"]["id"]
                .as_str()
                .ok_or("turn/start 응답에 turn.id가 없습니다.")?
                .to_owned();

            let (reason, leftover) = {
                let mut follower = TurnFollower {
                    shared: &shared,
                    thread,
                    turn_id,
                    context,
                    leftover: Vec::new(),
                    text_items: 0,
                    failure: None,
                };
                let reason = follower.follow().await?;
                (reason, follower.leftover)
            };

            if reason != TurnEndReason::Completed {
                return Ok(reason);
            }
            // 턴이 끝난 뒤 도착한 메시지는 이어서 새 턴으로 보낸다.
            input = leftover;
            input.extend(context.inbox.drain());
            if input.is_empty() {
                return Ok(TurnEndReason::Completed);
            }
        }
    }
}

#[async_trait]
impl Conversation for CodexConversation {
    async fn run_turn(
        &mut self,
        texts: Vec<String>,
        mut context: TurnContext<'_>,
    ) -> TurnEndReason {
        context.sink.emit(AgentEvent::TurnStarted);
        let reason = match self.drive(texts, &mut context).await {
            Ok(reason) => reason,
            Err(message) => {
                context.sink.emit(AgentEvent::Error { message });
                TurnEndReason::Error
            }
        };
        context.sink.emit(AgentEvent::TurnFinished {
            reason: reason.clone(),
        });
        reason
    }

    fn state(&self) -> Value {
        json!({ "thread_id": self.thread_id })
    }
}

/// Codex 턴 하나를 끝까지 따라간다.
struct TurnFollower<'a, 'c> {
    shared: &'a Shared,
    thread: &'a mut Thread,
    turn_id: String,
    context: &'a mut TurnContext<'c>,
    /// steer하지 못한 사용자 메시지. 턴이 끝난 뒤 다음 턴으로 보낸다.
    leftover: Vec<String>,
    /// 이번 턴에 시작된 에이전트 메시지 수. 메시지 사이에 빈 줄을 넣는 데 쓴다.
    text_items: u32,
    failure: Option<String>,
}

impl TurnFollower<'_, '_> {
    async fn follow(&mut self) -> Result<TurnEndReason, String> {
        let mut steer_tick = tokio::time::interval(STEER_POLL);
        let mut interrupted_at: Option<tokio::time::Instant> = None;

        loop {
            let grace_deadline = interrupted_at.map(|at| at + INTERRUPT_GRACE);
            tokio::select! {
                () = self.context.cancel.cancelled(), if interrupted_at.is_none() => {
                    interrupted_at = Some(tokio::time::Instant::now());
                    let params = json!({ "threadId": self.thread.id, "turnId": self.turn_id });
                    if let Err(error) = self.thread.client.request("turn/interrupt", params).await {
                        tracing::warn!(%error, "turn/interrupt failed");
                    }
                }
                () = sleep_until(grace_deadline) => return Ok(TurnEndReason::Cancelled),
                _ = steer_tick.tick() => self.steer().await,
                incoming = self.thread.events.recv() => {
                    let Some(incoming) = incoming else {
                        return Err("Codex app-server 연결이 끊겼습니다.".into());
                    };
                    if let Some(reason) = self.handle(incoming).await {
                        return Ok(reason);
                    }
                }
            }
        }
    }

    /// 진행 중인 턴에 새 사용자 메시지를 끼워 넣는다.
    async fn steer(&mut self) {
        let queued = self.context.inbox.drain();
        if queued.is_empty() || self.context.cancel.is_cancelled() {
            self.leftover.extend(queued);
            return;
        }
        let params = json!({
            "threadId": self.thread.id,
            "input": protocol::user_input(&queued),
            "expectedTurnId": self.turn_id,
        });
        if let Err(error) = self.thread.client.request("turn/steer", params).await {
            tracing::debug!(%error, "turn/steer failed; sending with the next turn");
            self.leftover.extend(queued);
        }
    }

    async fn handle(&mut self, incoming: Incoming) -> Option<TurnEndReason> {
        match incoming {
            Incoming::Notification { method, params } => self.on_notification(&method, &params),
            Incoming::Request { id, method, params } => {
                self.on_request(id, &method, params).await;
                None
            }
        }
    }

    fn on_notification(&mut self, method: &str, params: &Value) -> Option<TurnEndReason> {
        let sink = self.context.sink;
        let for_this_turn = params["turnId"].as_str() == Some(&self.turn_id)
            || params["turn"]["id"].as_str() == Some(&self.turn_id);
        if !for_this_turn {
            return None;
        }

        match method {
            "item/agentMessage/delta" => sink.emit(AgentEvent::TextDelta {
                text: text(&params["delta"]),
            }),
            "item/reasoning/summaryTextDelta" => sink.emit(AgentEvent::ThinkingDelta {
                text: text(&params["delta"]),
            }),
            "item/started" => {
                let item = &params["item"];
                match item["type"].as_str() {
                    Some("agentMessage") => {
                        if self.text_items > 0 {
                            sink.emit(AgentEvent::TextDelta {
                                text: "\n\n".into(),
                            });
                        }
                        self.text_items += 1;
                    }
                    Some("dynamicToolCall") => sink.emit(AgentEvent::ToolCallStarted {
                        id: ToolCallId::new(text(&item["id"])),
                        name: text(&item["tool"]),
                    }),
                    _ => {}
                }
            }
            "thread/tokenUsage/updated" => sink.emit(AgentEvent::ResponseFinished {
                stop: StopReason::Other("codex".into()),
                usage: protocol::last_usage(params),
            }),
            "error" => {
                if params["willRetry"].as_bool() != Some(true) {
                    self.failure = params["error"]["message"].as_str().map(str::to_owned);
                }
            }
            "turn/completed" => {
                let turn = &params["turn"];
                let reason = protocol::turn_end_reason(turn["status"].as_str().unwrap_or_default());
                if reason == TurnEndReason::Error {
                    let message = turn["error"]["message"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| self.failure.take())
                        .unwrap_or_else(|| "Codex 턴이 실패했습니다.".into());
                    sink.emit(AgentEvent::Error { message });
                }
                return Some(reason);
            }
            _ => {}
        }
        None
    }

    async fn on_request(&mut self, id: Value, method: &str, params: Value) {
        let client = Arc::clone(&self.thread.client);
        if method == "item/tool/call" {
            let output = self.call_tool(&params).await;
            client.respond(id, protocol::tool_call_response(&output));
            return;
        }
        match protocol::decline_response(method) {
            Some(response) => {
                self.context.sink.emit(AgentEvent::Error {
                    message: format!("Codex 내장 기능 요청을 거절했습니다: {method}"),
                });
                client.respond(id, response);
            }
            None => client.respond_error(id, -32601, "not supported by this agent"),
        }
    }

    async fn call_tool(&mut self, params: &Value) -> ToolOutput {
        let sink = self.context.sink;
        let id = ToolCallId::new(text(&params["callId"]));
        let name = text(&params["tool"]);
        let input = params["arguments"].clone();

        let output = match self.shared.tools.get(&name) {
            None => ToolOutput::error(format!("Unknown tool: {name}")),
            Some(tool) => {
                sink.emit(AgentEvent::ToolCallRunning {
                    id: id.clone(),
                    name: name.clone(),
                    input: input.clone(),
                });
                let ctx = ToolContext {
                    sink,
                    session_id: Some(self.context.session_id),
                };
                tokio::select! {
                    biased;
                    () = self.context.cancel.cancelled() => ToolOutput::error(CANCELLED_RESULT),
                    output = tool.call(input, &ctx) => output,
                }
            }
        };
        sink.emit(AgentEvent::ToolCallFinished {
            id,
            summary: output.summary(),
            is_error: output.is_error,
            size: Some(output.size()),
        });
        output
    }
}

async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests;
