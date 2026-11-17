//! 플레이북: 반복 작업의 절차를 적은 마크다운 파일과 `playbook` 툴셋.
//!
//! 파일 형식(맨 앞 머리말은 선택):
//! ```text
//! ---
//! description: 언제 이 플레이북을 쓰는지
//! ---
//! 본문(절차)
//! ```

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset},
};
use serde::Deserialize;
use serde_json::{Value, json};

const EXTENSION: &str = "md";

/// 목록에 보여줄 플레이북 정보. 본문은 도구를 호출할 때 파일에서 새로 읽는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybookInfo {
    pub name: String,
    pub description: String,
}

/// `dir`의 `*.md`를 이름순으로 읽는다. 폴더가 없으면 빈 목록이다.
pub fn load(dir: &Path) -> io::Result<Vec<PlaybookInfo>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut playbooks = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let Some(name) = playbook_name(&path) else {
            continue;
        };
        let text = std::fs::read_to_string(&path)?;
        let (description, _) = split_front_matter(&text);
        playbooks.push(PlaybookInfo {
            name,
            description: description.unwrap_or_default(),
        });
    }
    playbooks.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(playbooks)
}

fn playbook_name(path: &Path) -> Option<String> {
    if path.extension()? != EXTENSION {
        return None;
    }
    Some(path.file_stem()?.to_str()?.to_owned())
}

/// 머리말의 `description`과 본문을 나눈다. 머리말이 없으면 전체가 본문이다.
fn split_front_matter(text: &str) -> (Option<String>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text);
    };
    let Some(end) = rest.find("\n---") else {
        return (None, text);
    };
    let header = &rest[..end];
    let body = rest[end + 4..].trim_start_matches(['\r', '\n']);
    let description = header.lines().find_map(|line| {
        let value = line.trim().strip_prefix("description:")?.trim();
        Some(value.to_owned()).filter(|value| !value.is_empty())
    });
    (description, body)
}

/// `playbook` 툴셋. 목록은 시스템 프롬프트 지침으로 넣는다.
pub fn toolset(dir: PathBuf, playbooks: &[PlaybookInfo]) -> Toolset {
    Toolset::new(
        "playbook",
        "Playbooks",
        "Step-by-step procedures for recurring tasks, written by the user.",
    )
    .instructions(instructions(playbooks))
    .with(ReadPlaybook { dir: Arc::new(dir) })
}

fn instructions(playbooks: &[PlaybookInfo]) -> String {
    let mut text = String::from(
        "Playbooks are procedures the user wrote for recurring tasks. When a request matches a playbook below, call `playbook_read` before acting and follow it. A playbook's rules about approvals and when to stop take precedence over your general defaults for that task.\n",
    );
    if playbooks.is_empty() {
        text.push_str("No playbooks are available.");
    }
    for playbook in playbooks {
        text.push_str(&format!(
            "- `{}`: {}\n",
            playbook.name, playbook.description
        ));
    }
    text
}

struct ReadPlaybook {
    dir: Arc<PathBuf>,
}

#[derive(Deserialize)]
struct Input {
    name: String,
}

#[async_trait]
impl Tool for ReadPlaybook {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "playbook_read".into(),
            description: "Read a playbook's full procedure by name.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "name": { "type": "string", "description": "Playbook name from the list." } },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input: Input = match serde_json::from_value(input) {
            Ok(input) => input,
            Err(error) => return ToolOutput::error(format!("Invalid input: {error}")),
        };
        // 이름에 경로 문자가 있으면 폴더 밖 파일을 읽을 수 있으므로 막는다.
        let valid = !input.name.is_empty()
            && input
                .name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_');
        if !valid {
            return ToolOutput::error(format!("`{}` is not a playbook name.", input.name));
        }
        let path = self.dir.join(format!("{}.{EXTENSION}", input.name));
        match tokio::fs::read_to_string(&path).await {
            Ok(text) => ToolOutput::text(split_front_matter(&text).1.to_owned()),
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "failed to read playbook");
                ToolOutput::error(format!("Playbook `{}` was not found.", input.name))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use domain::event::{AgentEvent, EventSink};

    use super::*;

    struct NoSink;

    impl EventSink for NoSink {
        fn emit(&self, _event: AgentEvent) {}
    }

    #[test]
    fn splits_front_matter_from_body() {
        let (description, body) =
            split_front_matter("---\ndescription: buy food\nowner: me\n---\n\n# Steps\n1. go");
        assert_eq!(description.as_deref(), Some("buy food"));
        assert_eq!(body, "# Steps\n1. go");

        let (description, body) = split_front_matter("# Only body");
        assert_eq!(description, None);
        assert_eq!(body, "# Only body");
    }

    #[tokio::test]
    async fn loads_lists_and_reads_playbooks() {
        let dir = std::env::temp_dir().join(format!("playbooks-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("b-task.md"),
            "---\ndescription: second\n---\nB body",
        )
        .unwrap();
        std::fs::write(dir.join("a-task.md"), "A body").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();

        let playbooks = load(&dir).unwrap();
        assert_eq!(
            playbooks,
            vec![
                PlaybookInfo {
                    name: "a-task".into(),
                    description: String::new()
                },
                PlaybookInfo {
                    name: "b-task".into(),
                    description: "second".into()
                },
            ]
        );

        let toolset = toolset(dir.clone(), &playbooks);
        assert!(toolset.instructions.unwrap().contains("- `b-task`: second"));
        let tool = &toolset.tools[0];
        let ctx = ToolContext { sink: &NoSink };
        let read = tool.call(json!({ "name": "b-task" }), &ctx).await;
        assert_eq!(read, ToolOutput::text("B body"));
        assert!(
            tool.call(json!({ "name": "../secret" }), &ctx)
                .await
                .is_error
        );
        assert!(tool.call(json!({ "name": "missing" }), &ctx).await.is_error);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_folder_means_no_playbooks() {
        assert!(
            load(Path::new("definitely-missing-playbooks-dir"))
                .unwrap()
                .is_empty()
        );
    }
}
