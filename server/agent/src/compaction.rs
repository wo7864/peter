//! 컨텍스트 관리(기획서 4.5): 오래된 스크린샷을 몰아서 정리하고,
//! 추정 토큰이 임계치를 넘으면 오래된 구간을 요약 메시지 하나로 바꾼다.

use domain::{
    message::{ContentBlock, Message, Role, ToolResultContent},
    provider::{ToolSpec, Usage},
};

/// 이미지를 대신하는 글. 모델은 필요하면 새로 스크린샷을 찍는다.
pub(crate) const OMITTED_IMAGE: &str = "[이전 스크린샷 생략]";

/// 요약을 부탁할 때 이력 끝에 붙이는 지시.
pub(crate) const SUMMARY_REQUEST: &str = "Your context window is almost full, so the conversation so far will be replaced by a summary. \
Write that summary now so you can continue the work without the earlier messages. Include the user's requests and instructions, \
what has been done, the current state of each device and app, important facts you found (names, values, IDs), and what remains to do. \
Do not call any tools. Reply with the summary only, in the user's language.";

/// 요약 메시지 머리말.
const SUMMARY_HEADER: &str = "[The earlier conversation was summarized to save context.]";

/// 이미지 한 장의 추정 토큰.
const IMAGE_TOKENS: usize = 1600;
/// 텍스트 추정: UTF-8 바이트 3개를 토큰 하나로 본다(한글은 1자, 영어는 넉넉하게 잡힌다).
const BYTES_PER_TOKEN: usize = 3;

#[derive(Debug, Clone)]
pub struct CompactionConfig {
    /// 모델의 컨텍스트 윈도우(토큰).
    pub context_window: u32,
    /// 추정 토큰이 윈도우의 이 비율(%)을 넘으면 요약한다.
    pub threshold_percent: u32,
    /// 요약하지 않고 그대로 둘 최근 모델 응답 수(K턴). 1 이상.
    pub keep_recent: usize,
    /// 정리 후 남길 최근 이미지 수(N).
    pub keep_images: usize,
    /// 이미지가 N+K개를 넘을 때만 정리한다. 매 요청마다 앞부분이 바뀌면 프롬프트 캐시가 깨진다.
    pub image_slack: usize,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            context_window: 200_000,
            threshold_percent: 80,
            keep_recent: 4,
            keep_images: 3,
            image_slack: 5,
        }
    }
}

impl CompactionConfig {
    pub(crate) fn threshold(&self) -> usize {
        self.context_window as usize * self.threshold_percent as usize / 100
    }
}

/// 이미지가 `keep + slack`개를 넘으면 최근 `keep`개만 남기고 자리표시 글로 바꾼다. 바꾼 수를 돌려준다.
pub(crate) fn prune_images(history: &mut [Message], keep: usize, slack: usize) -> usize {
    let total: usize = history.iter().map(image_count).sum();
    if total <= keep + slack {
        return 0;
    }
    let mut remaining = total - keep;
    let replaced = remaining;
    for part in history.iter_mut().flat_map(tool_result_parts) {
        if remaining == 0 {
            break;
        }
        if matches!(part, ToolResultContent::Image { .. }) {
            *part = omitted_image();
            remaining -= 1;
        }
    }
    replaced
}

fn image_count(message: &Message) -> usize {
    message
        .content
        .iter()
        .map(|block| match block {
            ContentBlock::ToolResult { content, .. } => content
                .iter()
                .filter(|part| matches!(part, ToolResultContent::Image { .. }))
                .count(),
            _ => 0,
        })
        .sum()
}

fn tool_result_parts(message: &mut Message) -> impl Iterator<Item = &mut ToolResultContent> {
    message.content.iter_mut().flat_map(|block| match block {
        ContentBlock::ToolResult { content, .. } => content.iter_mut(),
        _ => [].iter_mut(),
    })
}

fn omitted_image() -> ToolResultContent {
    ToolResultContent::Text {
        text: OMITTED_IMAGE.into(),
    }
}

/// 이미지를 자리표시 글로 바꾼 사본. 저장하는 이력이 스크린샷으로 커지지 않게 한다.
pub(crate) fn without_images(message: &Message) -> Message {
    let mut copy = message.clone();
    for part in tool_result_parts(&mut copy) {
        if matches!(part, ToolResultContent::Image { .. }) {
            *part = omitted_image();
        }
    }
    copy
}

/// 요청의 추정 토큰 수.
pub(crate) fn estimate_tokens(messages: &[Message]) -> usize {
    messages
        .iter()
        .flat_map(|message| &message.content)
        .map(block_tokens)
        .sum()
}

/// 시스템 프롬프트와 도구 정의의 추정 토큰 수.
pub(crate) fn estimate_overhead(system: &str, tools: &[ToolSpec]) -> usize {
    let tool_bytes: usize = tools
        .iter()
        .map(|tool| tool.name.len() + tool.description.len() + tool.input_schema.to_string().len())
        .sum();
    (system.len() + tool_bytes) / BYTES_PER_TOKEN
}

fn block_tokens(block: &ContentBlock) -> usize {
    let bytes = match block {
        ContentBlock::Text { text } => text.len(),
        ContentBlock::Thinking { thinking, .. } => thinking.len(),
        ContentBlock::ToolUse { name, input, .. } => name.len() + input.to_string().len(),
        ContentBlock::ToolResult { content, .. } => {
            return content
                .iter()
                .map(|part| match part {
                    ToolResultContent::Text { text } => text.len() / BYTES_PER_TOKEN,
                    ToolResultContent::Image { .. } => IMAGE_TOKENS,
                })
                .sum();
        }
        ContentBlock::Opaque { raw, .. } => raw.to_string().len(),
    };
    bytes / BYTES_PER_TOKEN
}

/// 마지막 모델 응답이 보고한 사용량을 기준으로 현재 이력의 토큰을 추정한다.
#[derive(Debug, Default)]
pub(crate) struct ContextTracker {
    /// (보고된 사용량이 덮는 이력 길이, 그 토큰 수).
    baseline: Option<(usize, usize)>,
}

impl ContextTracker {
    /// 응답을 받은 직후 부른다. `covered`는 응답 메시지까지 포함한 이력 길이다.
    pub(crate) fn observe(&mut self, covered: usize, usage: &Usage) {
        let tokens = [
            usage.input_tokens,
            usage.cache_read_input_tokens,
            usage.cache_creation_input_tokens,
            usage.output_tokens,
        ]
        .iter()
        .map(|&count| count as usize)
        .sum();
        // 사용량을 보고하지 않는 제공자는 추정치로만 판단한다.
        self.baseline = (tokens > 0).then_some((covered, tokens));
    }

    /// 이력 앞부분이 바뀌면 기준을 버린다.
    pub(crate) fn reset(&mut self) {
        self.baseline = None;
    }

    pub(crate) fn estimate(&self, overhead: usize, history: &[Message]) -> usize {
        match self.baseline {
            Some((covered, tokens)) if covered <= history.len() => {
                tokens + estimate_tokens(&history[covered..])
            }
            _ => overhead + estimate_tokens(history),
        }
    }
}

/// 요약할 구간의 끝(남길 구간의 시작). 남길 구간은 assistant 메시지로 시작해야
/// `tool_use`와 `tool_result`의 짝이 갈라지지 않는다. 요약할 게 없으면 `None`.
pub(crate) fn split_point(history: &[Message], keep_recent: usize) -> Option<usize> {
    let assistants: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == Role::Assistant)
        .map(|(index, _)| index)
        .collect();
    let keep = keep_recent.max(1);
    if assistants.len() < keep {
        return None;
    }
    let split = assistants[assistants.len() - keep];
    // 첫 사용자 메시지 하나만 남은 구간은 요약해도 줄지 않는다.
    (split >= 2).then_some(split)
}

/// 요약을 받을 요청 메시지: 요약할 구간 끝에 요약 지시를 붙인다.
pub(crate) fn summary_request(replaced: &[Message]) -> Vec<Message> {
    let mut messages = replaced.to_vec();
    let instruction = ContentBlock::Text {
        text: SUMMARY_REQUEST.into(),
    };
    match messages.last_mut() {
        Some(last) if last.role == Role::User => last.content.push(instruction),
        _ => messages.push(Message {
            role: Role::User,
            content: vec![instruction],
        }),
    }
    messages
}

/// 요약 구간을 대신할 사용자 메시지. 요약된 구간에 할 일 목록이 있고 남길 구간에는 없으면
/// 마지막 목록을 그대로 붙인다.
pub(crate) fn summary_message(summary: &str, replaced: &[Message], kept: &[Message]) -> Message {
    let mut text = format!("{SUMMARY_HEADER}\n\n{}", summary.trim());
    if latest_plan(kept).is_none()
        && let Some(plan) = latest_plan(replaced)
    {
        text.push_str("\n\nCurrent plan (from your last `todo_write`):\n");
        text.push_str(&plan);
    }
    Message {
        role: Role::User,
        content: vec![ContentBlock::Text { text }],
    }
}

fn latest_plan(messages: &[Message]) -> Option<String> {
    let input = messages
        .iter()
        .rev()
        .flat_map(|message| message.tool_uses().collect::<Vec<_>>().into_iter().rev())
        .find(|call| call.name == "todo_write")?
        .input;
    let items = input["todos"].as_array()?;
    Some(
        items
            .iter()
            .map(|item| {
                format!(
                    "- [{}] {}",
                    item["status"].as_str().unwrap_or("pending"),
                    item["content"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// 모델 응답에서 요약 텍스트만 꺼낸다.
pub(crate) fn summary_text(message: &Message) -> Option<String> {
    let text: String = message
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(test)]
mod tests;
