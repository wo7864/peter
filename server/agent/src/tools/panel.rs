use async_trait::async_trait;
use domain::{
    event::AgentEvent,
    panel::{WorkspaceTab, WorkspaceTabKind},
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// Peter 작업 공간의 우측 패널에 브라우저 또는 에뮬레이터 탭을 연다.
pub struct PanelOpenTool;

/// Peter 작업 공간의 우측 패널 탭을 닫는다.
pub struct PanelCloseTool;

#[derive(Deserialize)]
struct OpenInput {
    kind: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    id: Option<String>,
}

#[derive(Deserialize)]
struct CloseInput {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    all: bool,
}

#[async_trait]
impl Tool for PanelOpenTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "panel_open".into(),
            description: "Peter 작업 공간 우측 패널에 탭을 열거나 갱신한다. 브라우저(URL)나 에뮬레이터 화면을 사용자에게 보여줄 때 쓴다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["browser", "emulator"],
                        "description": "열 탭 종류: `browser`(웹 페이지) 또는 `emulator`(디바이스 에뮬레이터 화면)."
                    },
                    "url": {
                        "type": "string",
                        "description": "`kind`가 `browser`일 때 열 주소(`http://` 또는 `https://`)."
                    },
                    "device": {
                        "type": "string",
                        "description": "`kind`가 `emulator`일 때 특정 디바이스 id(생략하면 기본 디바이스)."
                    },
                    "title": {
                        "type": "string",
                        "description": "탭에 표시할 제목(생략하면 자동으로 정한다)."
                    },
                    "id": {
                        "type": "string",
                        "description": "탭 식별자. 같은 id로 다시 부르면 새 탭을 만들지 않고 기존 탭을 갱신한다."
                    }
                },
                "required": ["kind"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput {
        let input: OpenInput = match super::parse_input(input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        let tab = match build_tab(input) {
            Ok(tab) => tab,
            Err(message) => return ToolOutput::error(message),
        };
        let label = match &tab.kind {
            WorkspaceTabKind::Browser { url } => {
                format!("브라우저 탭 `{}`({url})을 열었습니다.", tab.title)
            }
            WorkspaceTabKind::Emulator {
                device: Some(device),
            } => {
                format!(
                    "에뮬레이터 탭 `{}`(디바이스 {device})을 열었습니다.",
                    tab.title
                )
            }
            WorkspaceTabKind::Emulator { device: None } => {
                format!("에뮬레이터 탭 `{}`을 열었습니다.", tab.title)
            }
            WorkspaceTabKind::Diff { .. } => format!("변경 사항 탭 `{}`을 열었습니다.", tab.title),
            WorkspaceTabKind::Artifact { .. } => {
                format!("아티팩트 탭 `{}`을 열었습니다.", tab.title)
            }
        };
        ctx.sink.emit(AgentEvent::TabOpened { tab });
        ToolOutput::text(label)
    }
}

#[async_trait]
impl Tool for PanelCloseTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "panel_close".into(),
            description: "Peter 작업 공간 우측 패널의 탭을 닫는다. `id`로 특정 탭만 닫거나 `all: true`로 모두 닫는다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": {
                        "type": "string",
                        "description": "닫을 탭의 id."
                    },
                    "all": {
                        "type": "boolean",
                        "description": "참이면 열려 있는 우측 패널 탭을 모두 닫는다."
                    }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput {
        let input: CloseInput = match super::parse_input(input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        let id = clean_opt(input.id);
        if input.all || id.is_none() {
            if !input.all {
                return ToolOutput::error("닫을 탭의 `id`를 주거나 `all: true`를 지정하세요.");
            }
            ctx.sink.emit(AgentEvent::TabClosed { id: None });
            return ToolOutput::text("우측 패널의 모든 탭을 닫았습니다.");
        }
        let target = id.clone().unwrap_or_default();
        ctx.sink.emit(AgentEvent::TabClosed { id });
        ToolOutput::text(format!("우측 패널 탭 `{target}`을 닫았습니다."))
    }
}

fn build_tab(input: OpenInput) -> Result<WorkspaceTab, String> {
    let custom_id = clean_opt(input.id);
    let custom_title = clean_opt(input.title);
    match input.kind.as_str() {
        "emulator" => {
            let device = clean_opt(input.device);
            let id = custom_id.unwrap_or_else(|| match &device {
                Some(device) => format!("emulator:{device}"),
                None => "emulator".into(),
            });
            let title = custom_title.unwrap_or_else(|| match &device {
                Some(device) => format!("에뮬레이터 · {device}"),
                None => "에뮬레이터".into(),
            });
            Ok(WorkspaceTab {
                id,
                title,
                kind: WorkspaceTabKind::Emulator { device },
            })
        }
        "browser" => {
            let raw = clean_opt(input.url)
                .ok_or_else(|| "`browser` 탭에는 `url`이 필요합니다.".to_owned())?;
            let url = normalize_url(&raw)?;
            let host = url_label(&url);
            let id = custom_id.unwrap_or_else(|| format!("browser:{host}"));
            let title = custom_title.unwrap_or(host);
            Ok(WorkspaceTab {
                id,
                title,
                kind: WorkspaceTabKind::Browser { url },
            })
        }
        other => Err(format!(
            "지원하지 않는 탭 종류 `{other}`입니다(`browser` 또는 `emulator`)."
        )),
    }
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn normalize_url(raw: &str) -> Result<String, String> {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        Ok(raw.to_owned())
    } else {
        Err("브라우저 `url`은 `http://` 또는 `https://`로 시작해야 합니다.".into())
    }
}

fn url_label(url: &str) -> String {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let host = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(without_scheme);
    if host.is_empty() {
        "브라우저".into()
    } else {
        host.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::RecordingSink;

    #[tokio::test]
    async fn opens_browser_and_emulator_tabs() {
        let sink = RecordingSink::default();
        let ctx = ToolContext {
            sink: &sink,
            session_id: None,
        };

        let out = PanelOpenTool
            .call(
                json!({ "kind": "browser", "url": "https://example.com/docs" }),
                &ctx,
            )
            .await;
        assert!(!out.is_error);

        let out = PanelOpenTool
            .call(json!({ "kind": "emulator" }), &ctx)
            .await;
        assert!(!out.is_error);

        assert_eq!(
            sink.events(),
            vec![
                AgentEvent::TabOpened {
                    tab: WorkspaceTab {
                        id: "browser:example.com".into(),
                        title: "example.com".into(),
                        kind: WorkspaceTabKind::Browser {
                            url: "https://example.com/docs".into(),
                        },
                    },
                },
                AgentEvent::TabOpened {
                    tab: WorkspaceTab {
                        id: "emulator".into(),
                        title: "에뮬레이터".into(),
                        kind: WorkspaceTabKind::Emulator { device: None },
                    },
                },
            ]
        );
    }

    #[tokio::test]
    async fn rejects_invalid_browser_url() {
        let sink = RecordingSink::default();
        let ctx = ToolContext {
            sink: &sink,
            session_id: None,
        };
        let out = PanelOpenTool
            .call(
                json!({ "kind": "browser", "url": "javascript:alert(1)" }),
                &ctx,
            )
            .await;
        assert!(out.is_error);
        assert!(sink.events().is_empty());
    }

    #[tokio::test]
    async fn closes_single_or_all_tabs() {
        let sink = RecordingSink::default();
        let ctx = ToolContext {
            sink: &sink,
            session_id: None,
        };

        let err = PanelCloseTool.call(json!({}), &ctx).await;
        assert!(err.is_error);

        let one = PanelCloseTool.call(json!({ "id": "emulator" }), &ctx).await;
        assert!(!one.is_error);

        let all = PanelCloseTool.call(json!({ "all": true }), &ctx).await;
        assert!(!all.is_error);

        assert_eq!(
            sink.events(),
            vec![
                AgentEvent::TabClosed {
                    id: Some("emulator".into()),
                },
                AgentEvent::TabClosed { id: None },
            ]
        );
    }
}
