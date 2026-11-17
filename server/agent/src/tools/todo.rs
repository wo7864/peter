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
            description: "Replaces your task plan with the given list. Send the whole list every time, with each item's current status. The user sees the plan live.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "todos": {
                        "type": "array",
                        "description": "The complete, updated plan.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": { "type": "string", "description": "What to do, in the user's language." },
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
            return ToolOutput::error("Every item needs non-empty `content`.");
        }
        let done = todos
            .iter()
            .filter(|todo| todo.status == TodoStatus::Completed)
            .count();
        let total = todos.len();
        ctx.sink.emit(AgentEvent::TodoUpdated { todos });
        ToolOutput::text(format!("Todo list updated: {done}/{total} completed."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::RecordingSink;

    #[tokio::test]
    async fn replaces_the_list_and_emits_it() {
        let sink = RecordingSink::default();
        let ctx = ToolContext { sink: &sink };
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
            ToolOutput::text("Todo list updated: 1/2 completed.")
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
        let ctx = ToolContext { sink: &sink };
        for input in [
            json!({ "todos": [{ "content": " ", "status": "pending" }] }),
            json!({ "todos": [{ "content": "a", "status": "done" }] }),
        ] {
            assert!(TodoWriteTool.call(input, &ctx).await.is_error);
        }
        assert!(sink.events().is_empty());
    }
}
