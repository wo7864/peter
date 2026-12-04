use async_trait::async_trait;
use domain::{
    event::AgentEvent,
    provider::ToolSpec,
    todo::{TodoItem, TodoStatus},
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// 할 일 목록 전체를 바꾸고 UI에 알린다. 목록은 이벤트 로그에 남으므로 따로 보관하지 않는다.
pub struct TodoWriteTool;

#[derive(Deserialize)]
struct Input {
    todos: Vec<TodoItem>,
}

#[async_trait]
impl Tool for TodoWriteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "todo_write".into(),
            description: "작업 계획을 주어진 목록으로 바꾼다. 매번 전체 목록을 항목별 현재 상태와 함께 보낸다. 사용자가 계획을 실시간으로 본다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "description": "고친 전체 계획.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": { "type": "string", "description": "할 일(한국어)." },
                                "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] }
                            },
                            "required": ["content", "status"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["todos"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput {
        let Input { todos } = match super::parse_input(input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        if todos.iter().any(|todo| todo.content.trim().is_empty()) {
            return ToolOutput::error("모든 항목에 비어 있지 않은 `content`가 필요합니다.");
        }
        let done = todos
            .iter()
            .filter(|todo| todo.status == TodoStatus::Completed)
            .count();
        let total = todos.len();
        ctx.sink.emit(AgentEvent::TodoUpdated { todos });
        ToolOutput::text(format!(
            "할 일 목록을 고쳤습니다: {total}개 중 {done}개 완료."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::RecordingSink;

    #[tokio::test]
    async fn replaces_the_list_and_emits_it() {
        let sink = RecordingSink::default();
        let ctx = ToolContext {
            sink: &sink,
            session_id: None,
        };
        let output = TodoWriteTool
            .call(
                json!({ "todos": [
                    { "content": "열기", "status": "completed" },
                    { "content": "입력", "status": "in_progress" }
                ] }),
                &ctx,
            )
            .await;

        assert_eq!(
            output,
            ToolOutput::text("할 일 목록을 고쳤습니다: 2개 중 1개 완료.")
        );
        assert_eq!(
            sink.events(),
            vec![AgentEvent::TodoUpdated {
                todos: vec![
                    TodoItem {
                        content: "열기".into(),
                        status: TodoStatus::Completed
                    },
                    TodoItem {
                        content: "입력".into(),
                        status: TodoStatus::InProgress
                    },
                ]
            }]
        );
    }

    #[tokio::test]
    async fn rejects_invalid_items_without_emitting() {
        let sink = RecordingSink::default();
        let ctx = ToolContext {
            sink: &sink,
            session_id: None,
        };
        for input in [
            json!({ "todos": [{ "content": " ", "status": "pending" }] }),
            json!({ "todos": [{ "content": "a", "status": "done" }] }),
        ] {
            assert!(TodoWriteTool.call(input, &ctx).await.is_error);
        }
        assert!(sink.events().is_empty());
    }
}
