use domain::{
    ids::ToolCallId,
    message::{ContentBlock, Message, Role, ToolResultContent},
    provider::Usage,
};
use serde_json::json;

use super::*;

fn assistant_tool_use(id: &str, name: &str, input: serde_json::Value) -> Message {
    Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: ToolCallId::new(id),
            name: name.into(),
            input,
            input_error: None,
        }],
    }
}

fn screenshot_result(id: &str) -> Message {
    Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: ToolCallId::new(id),
            content: vec![ToolResultContent::Image {
                media_type: "image/png".into(),
                data: id.into(),
            }],
            is_error: false,
        }],
    }
}

/// 이미지 데이터(여기서는 호출 id)를 순서대로. 지워진 이미지는 `None`.
fn images(history: &[Message]) -> Vec<Option<String>> {
    history
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::ToolResult { content, .. } => Some(content),
            _ => None,
        })
        .flatten()
        .map(|part| match part {
            ToolResultContent::Image { data, .. } => Some(data.clone()),
            ToolResultContent::Text { .. } => None,
        })
        .collect()
}

fn screenshots(count: usize) -> Vec<Message> {
    let mut history = vec![Message::user_text("go")];
    for index in 0..count {
        let id = format!("s{index}");
        history.push(assistant_tool_use(&id, "shot", json!({})));
        history.push(screenshot_result(&id));
    }
    history
}

#[test]
fn images_are_pruned_only_after_the_slack_fills() {
    let mut history = screenshots(4);
    assert_eq!(prune_images(&mut history, 2, 2), 0);
    assert!(images(&history).iter().all(Option::is_some));

    let mut history = screenshots(5);
    assert_eq!(prune_images(&mut history, 2, 2), 3);
    assert_eq!(
        images(&history),
        [None, None, None, Some("s3".into()), Some("s4".into())]
    );
}

#[test]
fn split_keeps_recent_responses_starting_at_an_assistant_message() {
    // [U, A, U, A, U, A, U]
    let history = screenshots(3);
    assert_eq!(split_point(&history, 2), Some(3));
    assert_eq!(history[3].role, Role::Assistant);
    // 첫 응답부터 남겨야 하면 요약할 게 없다.
    assert_eq!(split_point(&history, 3), None);
    assert_eq!(split_point(&history, 4), None);
}

#[test]
fn summary_request_appends_the_instruction_to_the_last_user_message() {
    let history = screenshots(1);
    let request = summary_request(&history);
    assert_eq!(request.len(), history.len());
    assert!(matches!(
        request.last().unwrap().content.last(),
        Some(ContentBlock::Text { text }) if text == SUMMARY_REQUEST
    ));
}

#[test]
fn summary_message_carries_the_plan_from_the_replaced_part() {
    let replaced = vec![
        Message::user_text("go"),
        assistant_tool_use(
            "t1",
            "todo_write",
            json!({ "todos": [
                { "content": "open app", "status": "completed" },
                { "content": "buy", "status": "in_progress" },
            ]}),
        ),
    ];
    let message = summary_message("did things", &replaced, &[]);
    let ContentBlock::Text { text } = &message.content[0] else {
        panic!("not text");
    };
    assert!(text.starts_with(SUMMARY_HEADER));
    assert!(text.contains("did things"));
    assert!(text.contains("- [completed] open app\n- [in_progress] buy"));

    // 남길 구간에 최신 목록이 있으면 붙이지 않는다.
    let kept = vec![assistant_tool_use(
        "t2",
        "todo_write",
        json!({ "todos": [] }),
    )];
    let message = summary_message("did things", &replaced, &kept);
    let ContentBlock::Text { text } = &message.content[0] else {
        panic!("not text");
    };
    assert!(!text.contains("Current plan"));
}

#[test]
fn tracker_adds_new_messages_to_the_reported_usage() {
    let history = screenshots(1);
    let mut tracker = ContextTracker::default();
    assert_eq!(
        tracker.estimate(10, &history),
        10 + estimate_tokens(&history)
    );

    tracker.observe(
        2,
        &Usage {
            input_tokens: 100,
            output_tokens: 20,
            cache_read_input_tokens: 1000,
            cache_creation_input_tokens: 0,
        },
    );
    assert_eq!(tracker.estimate(10, &history), 1120 + IMAGE_TOKENS);

    // 사용량을 보고하지 않으면 추정치로 돌아간다.
    tracker.observe(2, &Usage::default());
    assert_eq!(
        tracker.estimate(10, &history),
        10 + estimate_tokens(&history)
    );
}
