//! Codex CLI(`codex exec --json`). 턴마다 프로세스를 하나 띄우고 `exec resume`으로 잇는다.
//!
//! - 우리 도구는 MCP 다리로 주고(`-c mcp_servers.peter.url=...`), 승인 없이 부를 수 있게 승인 모드를 `approve`로 둔다.
//! - 사용자의 `~/.codex`와 섞이지 않게 전용 `CODEX_HOME`을 쓴다. 내장 셸·플러그인·메모리 등은 그 설정에서 끈다.
//! - `exec`는 시스템 프롬프트 옵션이 없어, 새 스레드의 첫 입력 앞에 Peter 지침을 붙인다(이어 가는 턴에는 이미 대화에 있다).
//! - 출력은 글을 조각으로 주지 않고 `agent_message` 항목을 통째로 준다. 그래서 글자 단위 스트리밍은 없다.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use domain::{
    event::{AgentEvent, EventSink},
    ids::ToolCallId,
};
use serde_json::Value;

use crate::{
    bridge::SERVER_NAME,
    check::CheckSpec,
    cli::{Cli, CliParser, LaunchInput, TurnResult},
    meter::TurnUsage,
    run::{Launch, StreamParser},
};

#[derive(Debug, Clone)]
pub struct CodexConfig {
    /// codex 실행 파일.
    pub program: PathBuf,
    /// 에이전트 전용 `CODEX_HOME`. 작업 폴더가 없는 세션의 작업 폴더도 이 안에 둔다.
    pub home: PathBuf,
    pub model: String,
    pub effort: String,
}

impl CodexConfig {
    pub const DEFAULT_MODEL: &str = "gpt-6-luna";
}

/// 서버를 시작할 때마다 덮어쓰는 Codex 설정. 우리 도구만 쓰도록 Codex 내장 기능을 끈다.
const CONFIG: &str = r#"# 에이전트 서버가 관리하는 설정입니다. 서버가 시작할 때마다 덮어씁니다.
approval_policy = "never"
sandbox_mode = "read-only"
web_search = "disabled"

[features]
shell_tool = false
unified_exec = false
apps = false
plugins = false
computer_use = false
browser_use = false
browser_use_external = false
in_app_browser = false
multi_agent = false
memories = false
image_generation = false
view_image = false
sleep_tool = false
hooks = false
goals = false
tool_suggest = false
skill_search = false
"#;

/// 작업 폴더가 없는 세션의 작업 디렉터리. 비어 있어 프로젝트 지침(AGENTS.md)이 읽히지 않는다.
const WORKSPACE_DIR: &str = "workspace";

/// Codex는 모델에게 샌드박스가 읽기 전용이라고 알린다. 모델이 이를 디바이스 조작 제한으로 오해해
/// 파일 저장 같은 작업을 거부하지 않도록, 샌드박스는 Codex 내장 도구에만 걸린다고 덧붙인다.
const SANDBOX_NOTE: &str = "
# Sandbox
The read-only sandbox and approval policy reported by the runtime apply only to its built-in shell and file-edit tools, which are disabled. They do not apply to the device tools. Operating apps through the device tools, including saving files from an app's own dialogs, is allowed and needs no approval.
";

pub struct CodexCli {
    config: CodexConfig,
    instructions: String,
}

/// 입력, 캐시에서 읽은 입력, 출력 토큰의 누적값.
type Totals = (u64, u64, u64);

impl CodexCli {
    /// 전용 `CODEX_HOME`과 설정을 만들어 둔다. 서버를 띄운 뒤 바로 `codex login`을 할 수 있게 하기 위해서다.
    pub fn new(config: CodexConfig, instructions: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(config.home.join(WORKSPACE_DIR))?;
        std::fs::write(config.home.join("config.toml"), CONFIG)?;
        Ok(Self {
            config,
            instructions: format!("{instructions}{SANDBOX_NOTE}"),
        })
    }
}

/// 로그인한 계정의 모델 목록(`models_cache.json`)에 `model`이 있는지.
pub fn account_lists_model(home: &Path, model: &str) -> bool {
    cached_models(home).iter().any(|m| m["slug"] == model)
}

fn cached_models(home: &Path) -> Vec<Value> {
    std::fs::read_to_string(home.join("models_cache.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|parsed| parsed["models"].as_array().cloned())
        .unwrap_or_default()
}

/// 요금제에 없는 모델을 골랐을 때 Codex가 내는 영어 오류에 할 일을 덧붙인다.
fn explain_error(message: &str) -> String {
    if message.contains("is not supported when using Codex with a ChatGPT account") {
        format!(
            "지금 ChatGPT 요금제에서는 이 Codex 모델을 쓸 수 없습니다. 유료 플랜을 구독하거나 설정에서 다른 모델을 고르세요. ({message})"
        )
    } else {
        message.to_owned()
    }
}

/// `AGENT_MODEL`을 지정하지 않았을 때 쓸 Codex 기본 모델.
/// `CODEX_HOME/models_cache.json`에 기본 모델이 없으면 계정에서 지원하는 첫 공개(`visibility: "list"`) 모델로 바꾼다.
pub fn resolve_default_model(home: &Path, default_model: &str) -> String {
    let models = cached_models(home);
    let slug = |model: &Value| model["slug"].as_str().map(str::to_owned);
    if models
        .iter()
        .any(|m| slug(m).as_deref() == Some(default_model))
    {
        return default_model.to_owned();
    }
    let fallback = models
        .iter()
        .find(|m| m["visibility"] == "list" && slug(m).is_some())
        .or_else(|| models.iter().find(|m| slug(m).is_some()))
        .and_then(slug);
    match fallback {
        Some(slug) => {
            tracing::warn!(default = default_model, fallback = %slug, "default Codex model is not in models_cache.json; using the account-supported model");
            slug
        }
        None => default_model.to_owned(),
    }
}

/// `-c key=value`의 값으로 쓸 TOML 문자열.
fn toml_string(value: &str) -> String {
    Value::String(value.to_owned()).to_string()
}

impl Cli for CodexCli {
    fn provider(&self) -> &'static str {
        "codex"
    }

    fn model(&self) -> &str {
        &self.config.model
    }

    fn launch(&self, input: LaunchInput<'_>) -> Result<Launch, String> {
        let config = &self.config;
        let cwd = input
            .work_dir
            .map_or_else(|| config.home.join(WORKSPACE_DIR), Path::to_path_buf);
        let mut args: Vec<OsString> = ["exec", "--json", "--skip-git-repo-check", "-C"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.push(cwd.clone().into_os_string());
        // 작업 폴더가 있으면 그 안에서 내장 도구(셸, 파일 편집)로 일한다. 없으면 우리 도구만 쓴다.
        let coding = input.work_dir.is_some();
        let mut overrides = vec![
            (
                "model_reasoning_effort".to_owned(),
                toml_string(input.effort.unwrap_or(&config.effort)),
            ),
            (
                format!("mcp_servers.{SERVER_NAME}.url"),
                toml_string(input.url),
            ),
            (
                format!("mcp_servers.{SERVER_NAME}.default_tools_approval_mode"),
                toml_string("approve"),
            ),
        ];
        if coding {
            overrides.push(("features.shell_tool".to_owned(), "true".to_owned()));
        }
        for (key, value) in overrides {
            args.push("-c".into());
            args.push(format!("{key}={value}").into());
        }
        args.extend(
            [
                "-m",
                &config.model,
                "-s",
                if coding {
                    "workspace-write"
                } else {
                    "read-only"
                },
            ]
            .map(OsString::from),
        );
        for image in input.images {
            args.push("-i".into());
            args.push(image.path.clone().into_os_string());
        }
        let user_prompt = if input.images.is_empty() {
            input.prompt
        } else {
            let base = if input.prompt.trim().is_empty() {
                "첨부한 이미지를 확인해 주세요.".to_owned()
            } else {
                input.prompt
            };
            let paths = input
                .images
                .iter()
                .map(|image| format!("- {}", image.path.display()))
                .collect::<Vec<_>>()
                .join("\n");
            format!("{base}\n\n[첨부 이미지 경로]\n{paths}")
        };
        // `resume`은 `-s`·`-C`를 받지 않으므로 이 옵션들은 모두 앞에 둔다.
        let prompt = match input.session {
            Some(session) => {
                args.extend(["resume", session].map(OsString::from));
                user_prompt
            }
            None => format!("{}\n\n---\n\n{}", self.instructions, user_prompt),
        };
        // 프롬프트는 표준 입력으로 준다(명령줄 길이 제한을 피하려고).
        args.push("-".into());
        Ok(Launch {
            program: config.program.clone(),
            args,
            envs: vec![("CODEX_HOME".into(), config.home.clone().into_os_string())],
            cwd,
            stdin: prompt,
        })
    }

    fn parser(&self, key: &str) -> Box<dyn CliParser> {
        Box::new(CodexParser {
            totals_file: Some(self.config.home.join("usage").join(key)),
            ..CodexParser::default()
        })
    }

    fn discard(&self, key: &str, _session: Option<&str>) {
        let _ = std::fs::remove_file(self.config.home.join("usage").join(key));
    }

    fn check_spec(&self) -> CheckSpec<'_> {
        CheckSpec {
            name: "Codex",
            program: &self.config.program,
            flags: &["exec"],
            // `exec`의 옵션은 최상위 도움말에 없고, 출력 형식 이름도 없다.
            output_format: None,
            tested: "0.167",
        }
    }
}

#[derive(Default)]
pub(crate) struct CodexParser {
    result: TurnResult,
    /// 이번 실행에서 낸 글 항목 수. 항목 사이에 빈 줄을 넣는 데 쓴다.
    messages: u32,
    /// 이 대화의 누적 사용량을 적어 두는 파일. `exec resume`이 주는 사용량은 스레드 누적값이라
    /// 턴 몫을 구하려면 지난 값이 필요하고, 서버를 다시 띄워도 이어져야 한다.
    totals_file: Option<PathBuf>,
}

impl StreamParser for CodexParser {
    fn line(&mut self, line: &Value, sink: &dyn EventSink) {
        match line["type"].as_str() {
            Some("thread.started") => {
                self.result.session_id = line["thread_id"].as_str().map(str::to_owned);
            }
            Some("item.started") => self.item_started(&line["item"], sink),
            Some("item.completed") => self.item_completed(&line["item"], sink),
            Some("turn.completed") => {
                self.result.usage = self.turn_usage(&line["usage"]);
                self.result.completed = true;
            }
            Some("turn.failed") => {
                self.result.error = Some(explain_error(
                    line["error"]["message"]
                        .as_str()
                        .unwrap_or("Codex 턴이 실패했습니다."),
                ));
                self.result.completed = false;
            }
            // `turn.failed` 앞에 같은 내용이 따로 온다.
            _ => {}
        }
    }
}

impl CodexParser {
    /// 이 턴이 쓴 양. 출력의 사용량은 스레드 누적값이라 지난 값을 뺀다.
    fn turn_usage(&self, raw: &Value) -> TurnUsage {
        let n = |value: &Value| value.as_u64().unwrap_or(0);
        let now = (
            n(&raw["input_tokens"]),
            n(&raw["cached_input_tokens"]),
            n(&raw["output_tokens"]),
        );
        let before = self.totals_file.as_deref().map_or_else(Totals::default, |file| {
            let before = read_totals(file);
            if let Some(parent) = file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(error) = std::fs::write(file, format!("{} {} {}", now.0, now.1, now.2)) {
                tracing::warn!(%error, file = %file.display(), "failed to save the codex usage total");
            }
            before
        });
        // 줄어들었으면 새 스레드로 본다.
        let base = if now.0 >= before.0 && now.2 >= before.2 {
            before
        } else {
            Totals::default()
        };
        let input = now.0 - base.0;
        let cached = now.1.saturating_sub(base.1);
        TurnUsage {
            // 입력 토큰에는 캐시에서 읽은 몫이 들어 있다.
            input_tokens: input.saturating_sub(cached),
            output_tokens: now.2 - base.2,
            cache_read_tokens: cached,
            cache_write_tokens: 0,
            cost_usd: None,
            context_tokens: 0,
        }
    }

    fn item_started(&mut self, item: &Value, sink: &dyn EventSink) {
        let Some((id, name)) = tool_item(item) else {
            return;
        };
        sink.emit(AgentEvent::ToolCallStarted {
            id: ToolCallId::new(id),
            name: name.clone(),
        });
        sink.emit(AgentEvent::ToolCallRunning {
            id: ToolCallId::new(id),
            name,
            input: item["arguments"].clone(),
        });
    }

    fn item_completed(&mut self, item: &Value, sink: &dyn EventSink) {
        match item["type"].as_str() {
            Some("agent_message") => {
                if let Some(text) = item["text"].as_str() {
                    if self.messages > 0 {
                        sink.emit(AgentEvent::TextDelta {
                            text: "\n\n".into(),
                        });
                    }
                    self.messages += 1;
                    sink.emit(AgentEvent::TextDelta { text: text.into() });
                }
            }
            Some("reasoning") => {
                if let Some(text) = item["text"].as_str() {
                    sink.emit(AgentEvent::ThinkingDelta { text: text.into() });
                }
            }
            // 오류 항목은 지원 중단 안내 같은 경고도 담고 있어 턴 실패로 보지 않는다.
            Some("error") => {}
            _ => {
                let Some((id, _)) = tool_item(item) else {
                    return;
                };
                let failed = item["status"] == "failed" || !item["error"].is_null();
                let summary = item["error"]["message"]
                    .as_str()
                    .or_else(|| item["aggregated_output"].as_str())
                    .or_else(|| item["result"]["content"][0]["text"].as_str())
                    .unwrap_or_default();
                sink.emit(AgentEvent::ToolCallFinished {
                    id: ToolCallId::new(id),
                    summary: summary.chars().take(2000).collect(),
                    is_error: failed,
                    size: None,
                });
            }
        }
    }
}

fn read_totals(file: &Path) -> Totals {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut numbers = text
        .split_whitespace()
        .filter_map(|n| n.parse::<u64>().ok());
    (
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
    )
}

/// Codex 내장 도구 항목의 id와 이름. 우리 MCP 도구는 도구 다리가 따로 이벤트를 내므로 `None`이다.
fn tool_item(item: &Value) -> Option<(&str, String)> {
    let id = item["id"].as_str()?;
    match item["type"].as_str()? {
        "mcp_tool_call" if item["server"] == SERVER_NAME => None,
        "mcp_tool_call" => Some((
            id,
            format!(
                "{}.{}",
                item["server"].as_str().unwrap_or("mcp"),
                item["tool"].as_str().unwrap_or("tool")
            ),
        )),
        "command_execution" => Some((id, "shell".to_owned())),
        "file_change" => Some((id, "file_change".to_owned())),
        "agent_message" | "reasoning" | "error" => None,
        other => Some((id, other.to_owned())),
    }
}

impl CliParser for CodexParser {
    fn finish(&mut self) -> TurnResult {
        std::mem::take(&mut self.result)
    }

    fn session_id(&self) -> Option<&str> {
        self.result.session_id.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Collect(Mutex<Vec<AgentEvent>>);

    impl EventSink for Collect {
        fn emit(&self, event: AgentEvent) {
            if let Ok(mut events) = self.0.lock() {
                events.push(event);
            }
        }
    }

    fn feed(lines: &[Value]) -> (Vec<AgentEvent>, TurnResult) {
        let sink = Collect::default();
        let mut parser = CodexParser::default();
        for line in lines {
            parser.line(line, &sink);
        }
        (sink.0.into_inner().unwrap_or_default(), parser.finish())
    }

    #[test]
    fn falls_back_to_the_first_listed_model_when_the_default_is_missing() {
        let dir = std::env::temp_dir().join(format!("codex-home-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("models_cache.json"),
            r#"{"models":[{"slug":"hidden-1","visibility":"hide"},{"slug":"gpt-6-luna","visibility":"list"}]}"#,
        )
        .unwrap();
        assert_eq!(resolve_default_model(&dir, "gpt-6.1-terra"), "gpt-6-luna");
        assert_eq!(resolve_default_model(&dir, "gpt-6-luna"), "gpt-6-luna");
        assert_eq!(resolve_default_model(&dir.join("none"), "x"), "x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_a_plain_turn_and_ignores_warning_items() {
        let (events, result) = feed(&[
            json!({"type":"thread.started","thread_id":"t1"}),
            json!({"type":"item.completed","item":{"id":"i0","type":"error","message":"deprecated"}}),
            json!({"type":"turn.started"}),
            json!({"type":"item.completed","item":{"id":"i2","type":"agent_message","text":"hi"}}),
            json!({"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":40,"output_tokens":5}}),
        ]);
        assert_eq!(events, [AgentEvent::TextDelta { text: "hi".into() }]);
        assert_eq!(result.session_id.as_deref(), Some("t1"));
        assert!(result.completed);
        assert_eq!(result.error, None);
        assert_eq!(result.usage.input_tokens, 60);
        assert_eq!(result.usage.cache_read_tokens, 40);
    }

    #[test]
    fn resumed_usage_is_the_difference_from_the_last_total() {
        let file = std::env::temp_dir().join(format!("codex-usage-test-{}", std::process::id()));
        let turn = |input: u64, cached: u64, output: u64| {
            // 턴마다 새 파서: 서버를 다시 띄워도 파일로 이어진다.
            let mut parser = CodexParser {
                totals_file: Some(file.clone()),
                ..CodexParser::default()
            };
            parser.line(
                &json!({"type":"turn.completed","usage":{"input_tokens":input,"cached_input_tokens":cached,"output_tokens":output}}),
                &Collect::default(),
            );
            parser.finish().usage
        };
        assert_eq!(turn(100, 40, 5).output_tokens, 5);
        let second = turn(300, 140, 12);
        assert_eq!(
            (
                second.input_tokens,
                second.cache_read_tokens,
                second.output_tokens
            ),
            (100, 100, 7)
        );
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn our_bridge_tools_are_left_to_the_bridge() {
        let (events, _) = feed(&[
            json!({"type":"item.started","item":{"id":"c","type":"mcp_tool_call","server":"peter","tool":"x","arguments":{}}}),
            json!({"type":"item.completed","item":{"id":"c","type":"mcp_tool_call","server":"peter","tool":"x","status":"completed"}}),
        ]);
        assert!(events.is_empty());
    }

    #[test]
    fn other_tools_get_start_and_finish_events() {
        let (events, _) = feed(&[
            json!({"type":"item.started","item":{"id":"c","type":"mcp_tool_call","server":"other","tool":"x","arguments":{"a":1}}}),
            json!({"type":"item.completed","item":{"id":"c","type":"mcp_tool_call","server":"other","tool":"x","error":{"message":"no"},"status":"failed"}}),
        ]);
        assert!(
            matches!(&events[1], AgentEvent::ToolCallRunning { name, .. } if name == "other.x")
        );
        assert!(
            matches!(&events[2], AgentEvent::ToolCallFinished { is_error: true, summary, .. } if summary == "no")
        );
    }

    #[test]
    fn a_failed_turn_reports_its_error() {
        let (_, result) = feed(&[
            json!({"type":"turn.started"}),
            json!({"type":"error","message":"bad model"}),
            json!({"type":"turn.failed","error":{"message":"bad model"}}),
        ]);
        assert!(!result.completed);
        assert_eq!(result.error.as_deref(), Some("bad model"));
    }

    #[test]
    fn resume_keeps_options_before_the_subcommand() {
        let dir = std::env::temp_dir().join(format!("codex-cli-test-{}", std::process::id()));
        let cli = CodexCli::new(
            CodexConfig {
                program: "codex".into(),
                home: dir.clone(),
                model: "m".into(),
                effort: "low".into(),
            },
            "SYS",
        )
        .unwrap();
        let launch = |session| {
            cli.launch(LaunchInput {
                key: "k",
                url: "http://127.0.0.1:1/mcp/k",
                session,
                work_dir: None,
                prompt: "hello".into(),
                images: &[],
                effort: None,
            })
            .unwrap()
        };
        let strings = |launch: &Launch| -> Vec<String> {
            launch
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };
        let fresh = launch(None);
        assert!(fresh.stdin.starts_with("SYS") && fresh.stdin.ends_with("hello"));
        assert!(!strings(&fresh).contains(&"resume".to_owned()));
        let resumed = launch(Some("t1"));
        assert_eq!(resumed.stdin, "hello");
        let args = strings(&resumed);
        let resume = args.iter().position(|arg| arg == "resume").unwrap();
        assert!(args.iter().position(|arg| arg == "-s").unwrap() < resume);
        assert!(args.iter().position(|arg| arg == "-C").unwrap() < resume);
        assert_eq!(&args[resume..], ["resume", "t1", "-"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn launch_with_images_passes_image_flag_before_resume() {
        let dir = std::env::temp_dir().join(format!("codex-img-test-{}", crate::cli::new_key()));
        let cli = CodexCli::new(
            CodexConfig {
                program: "codex".into(),
                home: dir.clone(),
                model: "m".into(),
                effort: "low".into(),
            },
            "SYS",
        )
        .unwrap();
        let img = dir.join("pic.png");
        let images = [agent::AttachedImage {
            path: img.clone(),
            media_type: "image/png".into(),
            name: None,
        }];
        let launch = cli
            .launch(LaunchInput {
                key: "k",
                url: "http://127.0.0.1:1/mcp/k",
                session: Some("t1"),
                work_dir: None,
                prompt: String::new(),
                images: &images,
                effort: None,
            })
            .unwrap();
        let args: Vec<String> = launch
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let flag = args.iter().position(|a| a == "-i").unwrap();
        let resume = args.iter().position(|a| a == "resume").unwrap();
        assert!(flag < resume);
        assert_eq!(args[flag + 1], img.to_string_lossy());
        assert!(launch.stdin.contains("첨부한 이미지를 확인해 주세요."));
        let _ = std::fs::remove_dir_all(dir);
    }
}
