//! Google Antigravity CLI(`agy`, Gemini 모델). 턴마다 프로세스를 하나 띄우고 `--conversation`으로 잇는다.
//!
//! - `agy`는 MCP 서버를 명령줄로 받지 않고 `~/.gemini/config/mcp_config.json`에서만 읽는다.
//!   그래서 대화마다 전용 홈 폴더를 두고 그 안에 도구 다리 주소를 쓴다. 대화 기록도 그 홈에 쌓이므로
//!   대화를 지울 때 홈 폴더째 지운다. agy가 홈으로 보는 변수(Windows는 `USERPROFILE`)만 바꾸고,
//!   agy가 실행하는 명령(git, cargo 등)이 원래 홈의 설정을 찾도록 `HOME`·`RUSTUP_HOME`·`CARGO_HOME`은 원래 값으로 준다.
//! - 시스템 프롬프트 옵션이 없다. 작업 폴더가 없는 세션은 Peter 전용 폴더의 `AGENTS.md`로 지침을 주고
//!   (`agy`가 읽는 것을 확인함), 작업 폴더가 있는 세션은 그 폴더의 `AGENTS.md`를 건드리지 않고 첫 메시지 앞에 붙인다.
//! - 우리 도구(MCP) 호출은 `--settings`의 허용 규칙으로 승인한다. 내장 도구(파일 편집, 명령 실행)는
//!   기본 모드에서 작업 폴더 안이면 승인 없이 돈다. 승인이 필요한 것은 헤드리스 모드에서 자동으로 거부된다.

use domain::sys::lock;
use std::{
    collections::HashSet,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use domain::{
    event::{AgentEvent, EventSink},
    ids::ToolCallId,
    usage::UsageWindow,
};
use serde_json::{Value, json};

use crate::{
    bridge::SERVER_NAME,
    check::CheckSpec,
    cli::{Cli, CliParser, LaunchInput, TurnResult},
    meter::{Quota, TurnUsage},
    run::{Launch, StreamParser},
};

/// `agy usage`를 다시 부르는 최소 간격.
const QUOTA_REFRESH: Duration = Duration::from_secs(60);
/// 우리 도구 호출은 이 이름으로 온다. 이벤트는 도구 다리가 따로 내므로 여기서는 건너뛴다.
const MCP_TOOL: &str = "call_mcp_tool";
/// Peter 지침에 덧붙이는 agy 전용 안내.
const COMMAND_NOTE: &str = "- 내장 명령 실행(`run_command`)은 승인이 필요하면 거부되고 턴이 끊긴다. 명령은 `shell` 도구로 실행한다.";

#[derive(Debug, Clone)]
pub struct GeminiConfig {
    /// agy 실행 파일.
    pub program: PathBuf,
    /// 추론 강도가 붙은 모델 id(예: `gemini-4-hydrogen-medium`). `agy models`로 목록을 본다.
    pub model: String,
    /// 대화별 홈 폴더와 작업 폴더를 둘 곳.
    pub root: PathBuf,
}

impl GeminiConfig {
    pub const DEFAULT_MODEL: &str = "gemini-4-hydrogen-medium";
}

pub struct GeminiCli {
    config: GeminiConfig,
    workspace: PathBuf,
    instructions: String,
    /// agy에 전용 홈을 주기 전의 원래 홈. agy가 실행하는 명령에 넘긴다.
    user_home: Option<PathBuf>,
    quota: Mutex<Option<(Instant, Option<Quota>)>>,
}

/// agy가 홈 폴더로 읽는 변수.
#[cfg(windows)]
const HOME_VAR: &str = "USERPROFILE";
#[cfg(not(windows))]
const HOME_VAR: &str = "HOME";

/// agy가 마지막 업데이트 확인을 15분 안에 했다고 보게 기록을 새로 쓴다. 기록이 없거나 오래되면 agy가 `--bg-updater`를
/// 띄우고, 그 프로세스가 콘솔 없이 실행하는 `agy --version`이 보이는 콘솔 창을 연다. 대화마다 홈이 새로라 매 실행 전에 쓴다.
fn touch_update_stamp(home: &Path) {
    let dir = home.join(".gemini").join("antigravity-cli");
    let _ = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join("last_check.timestamp"), b""));
}

impl GeminiCli {
    pub fn new(config: GeminiConfig, instructions: &str) -> std::io::Result<Self> {
        let workspace = config.root.join("workspace");
        std::fs::create_dir_all(&workspace)?;
        let instructions = format!("{}\n\n{COMMAND_NOTE}\n", instructions.trim_end());
        std::fs::write(workspace.join("AGENTS.md"), &instructions)?;
        std::fs::create_dir_all(config.root.join("homes"))?;
        Ok(Self {
            config,
            workspace,
            instructions,
            user_home: std::env::var_os(HOME_VAR)
                .filter(|home| !home.is_empty())
                .map(PathBuf::from),
            quota: Mutex::new(None),
        })
    }

    /// agy 프로세스의 환경 변수. 홈만 대화 전용으로 바꾸고, 명령이 쓰는 홈은 원래 것을 가리키게 한다.
    fn envs(&self, home: PathBuf) -> Vec<(OsString, OsString)> {
        let mut envs = vec![(OsString::from(HOME_VAR), home.into_os_string())];
        let Some(user_home) = &self.user_home else {
            return envs;
        };
        if cfg!(windows) {
            envs.push(("HOME".into(), user_home.clone().into_os_string()));
        }
        // rustup·cargo는 Windows에서도 `USERPROFILE`로 홈을 찾는다.
        for (var, dir) in [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")] {
            if std::env::var_os(var).is_none() {
                envs.push((var.into(), user_home.join(dir).into_os_string()));
            }
        }
        envs
    }

    fn home(&self, key: &str) -> PathBuf {
        self.config.root.join("homes").join(key)
    }
}

#[async_trait]
impl Cli for GeminiCli {
    fn provider(&self) -> &'static str {
        "gemini"
    }

    fn model(&self) -> &str {
        &self.config.model
    }

    fn launch(&self, input: LaunchInput<'_>) -> Result<Launch, String> {
        let home = self.home(input.key);
        let config_dir = home.join(".gemini").join("config");
        std::fs::create_dir_all(&config_dir)
            .map_err(|error| format!("agy 홈 폴더를 만들지 못했습니다: {error}"))?;
        touch_update_stamp(&home);
        let mcp = json!({ "mcpServers": { SERVER_NAME: { "serverUrl": input.url } } });
        std::fs::write(config_dir.join("mcp_config.json"), mcp.to_string())
            .map_err(|error| format!("agy MCP 설정을 쓰지 못했습니다: {error}"))?;

        let settings = json!({ "permissions": { "allow": [format!("mcp({SERVER_NAME}/*)")] } });
        let mut args: Vec<OsString> = vec![
            "--output-format".into(),
            "stream-json".into(),
            "--input-format".into(),
            "stream-json".into(),
            "--model".into(),
            self.config.model.clone().into(),
            "--settings".into(),
            settings.to_string().into(),
        ];
        if let Some(session) = input.session {
            args.push("--conversation".into());
            args.push(session.into());
        }
        // `-p` 뒤에 값이 없으면 다음 인자를 프롬프트로 먹으므로 빈 값을 붙여 쓴다. 프롬프트는 표준 입력으로 준다.
        args.push("-p=".into());
        let user_prompt = if input.images.is_empty() {
            input.prompt
        } else {
            let base = if input.prompt.trim().is_empty() {
                "첨부한 이미지를 확인해 주세요.".to_owned()
            } else {
                input.prompt
            };
            let list = input
                .images
                .iter()
                .map(|image| {
                    let label = image
                        .name
                        .as_deref()
                        .map(|name| format!(" ({name}, {})", image.media_type))
                        .unwrap_or_else(|| format!(" ({})", image.media_type));
                    format!("- {}{label}", image.path.display())
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "{base}\n\n[첨부 이미지 — `read_file` 도구로 아래 경로의 이미지를 직접 열어 확인하세요]\n{list}"
            )
        };
        // 사용자 폴더의 AGENTS.md는 건드리지 않으므로 Peter 지침은 대화 첫 메시지에 붙인다.
        let prompt = match input.work_dir {
            Some(_) if input.session.is_none() => format!(
                "<peter-instructions>\n{}\n</peter-instructions>\n\n{}",
                self.instructions.trim(),
                user_prompt
            ),
            _ => user_prompt,
        };
        let message = json!({ "event": "user", "message": { "role": "user", "content": prompt } });
        Ok(Launch {
            program: self.config.program.clone(),
            args,
            envs: self.envs(home),
            cwd: input
                .work_dir
                .map_or_else(|| self.workspace.clone(), Path::to_path_buf),
            stdin: format!("{message}\n"),
        })
    }

    fn parser(&self, key: &str) -> Box<dyn CliParser> {
        Box::new(GeminiParser {
            usage_file: Some(self.home(key).join(USAGE_FILE)),
            ..GeminiParser::default()
        })
    }

    async fn read_quota(&self) -> Option<Quota> {
        if let Some((at, quota)) = lock(&self.quota).as_ref()
            && at.elapsed() < QUOTA_REFRESH
        {
            return quota.clone();
        }
        if let Some(home) = &self.user_home {
            touch_update_stamp(home);
        }
        let mut command = tokio::process::Command::new(&self.config.program);
        command.arg("usage").kill_on_drop(true);
        domain::sys::hide_window(command.as_std_mut());
        let output = tokio::time::timeout(Duration::from_secs(20), command.output()).await;
        let quota = match output {
            Ok(Ok(output)) => parse_usage(&String::from_utf8_lossy(&output.stdout)),
            Ok(Err(error)) => {
                tracing::debug!(%error, "agy usage failed");
                None
            }
            Err(_) => None,
        };
        *lock(&self.quota) = Some((Instant::now(), quota.clone()));
        quota
    }

    fn check_spec(&self) -> CheckSpec<'_> {
        CheckSpec {
            name: "Gemini(agy)",
            program: &self.config.program,
            flags: &[
                "--output-format",
                "--input-format",
                "--model",
                "--settings",
                "--conversation",
            ],
            output_format: Some("stream-json"),
            tested: "1.5",
        }
    }

    fn discard(&self, key: &str, _session: Option<&str>) {
        let home = self.home(key);
        if home.is_dir()
            && let Err(error) = std::fs::remove_dir_all(&home)
        {
            tracing::warn!(%error, home = %home.display(), "failed to remove the agy home");
        }
    }
}

/// 이 홈에서 마지막으로 본 agy 누적 사용량을 적어 두는 파일. 턴마다 프로세스가 새로 떠서 파서가 기억하지 못한다.
const USAGE_FILE: &str = "usage_prev.json";

/// agy가 `result.usage`로 주는 값은 `--conversation` 전체의 누적이다(턴마다 늘어난다). 대화 하나의 누적 합계.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Cumulative {
    conversation: String,
    input: u64,
    output: u64,
    cache_read: u64,
}

impl Cumulative {
    fn to_json(&self) -> Value {
        json!({"conversation": self.conversation, "input": self.input, "output": self.output, "cache_read": self.cache_read})
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            conversation: value["conversation"].as_str()?.to_owned(),
            input: value["input"].as_u64()?,
            output: value["output"].as_u64()?,
            cache_read: value["cache_read"].as_u64()?,
        })
    }

    /// 이번 턴 몫 = 이번 누적 − 같은 대화의 이전 누적. 이전 기록이 없거나 다른 대화이거나 누적이 줄었으면(초기화) 그대로 쓴다.
    fn delta_from(&self, prev: Option<&Self>) -> (u64, u64, u64) {
        match prev {
            Some(p)
                if p.conversation == self.conversation
                    && self.input >= p.input
                    && self.output >= p.output
                    && self.cache_read >= p.cache_read =>
            {
                (
                    self.input - p.input,
                    self.output - p.output,
                    self.cache_read - p.cache_read,
                )
            }
            _ => (self.input, self.output, self.cache_read),
        }
    }
}

#[derive(Default)]
pub(crate) struct GeminiParser {
    /// 이전 누적을 적어 두는 파일. 없으면 누적을 그대로 쓴다.
    usage_file: Option<PathBuf>,
    result: TurnResult,
    conversation: String,
    /// 마지막으로 글을 낸 단계. 단계가 바뀌면 빈 줄을 넣는다.
    text_step: Option<u64>,
    /// 실행 이벤트를 낸 내장 도구 단계.
    running: HashSet<u64>,
}

impl StreamParser for GeminiParser {
    fn line(&mut self, line: &Value, sink: &dyn EventSink) {
        match line["event"].as_str() {
            Some("init") => {
                if let Some(id) = line["conversation_id"].as_str() {
                    self.conversation = id.to_owned();
                    self.result.session_id = Some(id.to_owned());
                }
            }
            Some("step_update") => self.step(&line["step_update"], sink),
            Some("result") => self.finish_line(&line["result"], sink),
            _ => {}
        }
    }
}

impl GeminiParser {
    fn step(&mut self, step: &Value, sink: &dyn EventSink) {
        let index = step["step_index"].as_u64().unwrap_or(0);
        match step["step_type"].as_str() {
            Some("agent_response") => {
                if let Some(text) = step["thinking_delta"].as_str().filter(|t| !t.is_empty()) {
                    sink.emit(AgentEvent::ThinkingDelta { text: text.into() });
                }
                let Some(text) = step["text_delta"].as_str().filter(|t| !t.is_empty()) else {
                    return;
                };
                if self.text_step.is_some_and(|last| last != index) {
                    sink.emit(AgentEvent::TextDelta {
                        text: "\n\n".into(),
                    });
                }
                self.text_step = Some(index);
                sink.emit(AgentEvent::TextDelta { text: text.into() });
            }
            Some("tool") => {
                let name = step["tool_name"].as_str().unwrap_or_default();
                let info = &step["tool_info"];
                // 우리 도구 호출은 도구 다리가 이벤트를 낸다. agy가 우리 도구 스키마 파일을 읽는 것도 숨긴다.
                if name == MCP_TOOL || reads_tool_schema(&info["parameters"]) {
                    return;
                }
                let id = ToolCallId::new(format!("agy-{}-{index}", self.conversation));
                if self.running.insert(index) {
                    sink.emit(AgentEvent::ToolCallRunning {
                        id: id.clone(),
                        name: name.to_owned(),
                        input: info["parameters"].clone(),
                    });
                }
                match step["state"].as_str() {
                    Some("DONE") => sink.emit(AgentEvent::ToolCallFinished {
                        id,
                        summary: info["output"].as_str().unwrap_or_default().to_owned(),
                        is_error: false,
                        size: None,
                    }),
                    Some("ERROR") => sink.emit(AgentEvent::ToolCallFinished {
                        id,
                        summary: info["error"]["message"]
                            .as_str()
                            .unwrap_or("error")
                            .to_owned(),
                        is_error: true,
                        size: None,
                    }),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// 사용량은 한 턴 안의 모든 모델 단계의 합이다. `input_tokens`는 캐시에서 읽은 몫을 포함하지 않는다
    /// (실측: 캐시 읽기가 입력보다 몇 배 크고 턴마다 늘어난다). 그래서 맥락 크기(`context_tokens`)는 알 수 없다.
    fn finish_line(&mut self, result: &Value, sink: &dyn EventSink) {
        if let Some(id) = result["conversation_id"].as_str() {
            self.result.session_id = Some(id.to_owned());
        }
        let usage = &result["usage"];
        let n = |value: &Value| value.as_u64().unwrap_or(0);
        // agy의 usage는 대화 전체 누적이다. 이전 누적을 빼서 이번 턴 몫만 기록한다.
        let now = Cumulative {
            conversation: self.result.session_id.clone().unwrap_or_default(),
            input: n(&usage["input_tokens"]),
            output: n(&usage["output_tokens"]),
            cache_read: n(&usage["cache_read_tokens"]),
        };
        let prev = self
            .usage_file
            .as_ref()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| Cumulative::from_json(&value));
        let (input, output, cache_read) = now.delta_from(prev.as_ref());
        if let Some(file) = &self.usage_file {
            let _ = std::fs::write(file, now.to_json().to_string());
        }
        self.result.usage = TurnUsage {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_write_tokens: 0,
            cost_usd: None,
            context_tokens: 0,
        };
        if let Some(denied) = result["denied_actions"]
            .as_array()
            .filter(|d| !d.is_empty())
        {
            let names: Vec<&str> = denied
                .iter()
                .filter_map(|action| {
                    action["display_name"]
                        .as_str()
                        .or(action["action"].as_str())
                })
                .collect();
            let names = names.join(", ");
            if result["status"] == "SUCCESS" {
                // agy는 거부되면 거기서 턴을 끝낸다. 공통 루프가 이어서 시킨다.
                self.result.denied = Some(names);
            } else {
                sink.emit(AgentEvent::Error {
                    message: format!(
                        "Gemini CLI가 승인이 필요한 내장 기능을 쓰려다 거부됐습니다: {names}"
                    ),
                });
            }
        }
        if result["status"] == "SUCCESS" {
            self.result.completed = true;
        } else {
            self.result.error = Some(
                result["error"]
                    .as_str()
                    .filter(|error| !error.is_empty())
                    .map_or_else(
                        || {
                            format!(
                                "Gemini CLI 턴이 실패했습니다({}).",
                                result["status"].as_str().unwrap_or("unknown")
                            )
                        },
                        str::to_owned,
                    ),
            );
        }
    }
}

impl CliParser for GeminiParser {
    fn finish(&mut self) -> TurnResult {
        std::mem::take(&mut self.result)
    }

    fn session_id(&self) -> Option<&str> {
        self.result.session_id.as_deref()
    }
}

/// agy는 MCP 도구 스키마를 `<홈>/.gemini/antigravity-cli/mcp/<서버>/<도구>.json`으로 풀어 두고 읽는다.
fn reads_tool_schema(parameters: &Value) -> bool {
    parameters["Path"].as_str().is_some_and(|path| {
        let path = path.replace('\\', "/");
        path.contains(&format!("/antigravity-cli/mcp/{SERVER_NAME}/"))
    })
}

/// `agy usage` 출력에서 Gemini 모델 한도를 읽는다. 한 줄은 `묶음\t창\t남은%\t초기화 시각`이다.
fn parse_usage(output: &str) -> Option<Quota> {
    let mut quota = Quota::default();
    for line in output.lines() {
        let fields: Vec<&str> = line.split('\t').map(str::trim).collect();
        let [group, label, remaining, resets] = fields.as_slice() else {
            continue;
        };
        if !group.starts_with("Gemini") {
            continue;
        }
        let Some(remaining) = remaining
            .strip_suffix('%')
            .and_then(|n| n.parse::<f64>().ok())
        else {
            continue;
        };
        let resets_at = chrono::DateTime::parse_from_rfc3339(resets)
            .ok()
            .and_then(|at| u64::try_from(at.timestamp()).ok())
            .filter(|at| *at > 0);
        let window = |minutes| UsageWindow {
            used_percent: (100.0 - remaining).clamp(0.0, 100.0),
            window_minutes: Some(minutes),
            resets_at,
        };
        if label.starts_with("Five Hour") {
            quota.primary = Some(window(300));
        } else if label.starts_with("Weekly") {
            quota.secondary = Some(window(10080));
        }
    }
    let reached = [&quota.primary, &quota.secondary]
        .into_iter()
        .flatten()
        .any(|window| window.used_percent >= 100.0);
    if reached {
        quota.limit_reached = Some("rate_limit_reached".into());
    }
    (quota.primary.is_some() || quota.secondary.is_some()).then_some(quota)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Collect(std::sync::Mutex<Vec<AgentEvent>>);

    impl EventSink for Collect {
        fn emit(&self, event: AgentEvent) {
            if let Ok(mut events) = self.0.lock() {
                events.push(event);
            }
        }
    }

    #[test]
    fn agy_usage_is_turned_from_cumulative_into_per_turn() {
        let cum = |conversation: &str, input, output, cache_read| Cumulative {
            conversation: conversation.into(),
            input,
            output,
            cache_read,
        };
        let first = cum("c1", 100, 10, 50);
        assert_eq!(first.delta_from(None), (100, 10, 50));
        let second = cum("c1", 250, 30, 120);
        assert_eq!(second.delta_from(Some(&first)), (150, 20, 70));
        // 다른 대화이거나 누적이 줄었으면 그대로 쓴다.
        assert_eq!(cum("c2", 40, 5, 0).delta_from(Some(&second)), (40, 5, 0));
        assert_eq!(cum("c1", 90, 5, 0).delta_from(Some(&second)), (90, 5, 0));
    }

    #[test]
    fn the_previous_cumulative_survives_a_new_parser() {
        let dir = std::env::temp_dir().join(format!("agy-usage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(USAGE_FILE);
        let run = |input: u64| {
            let mut parser = GeminiParser {
                usage_file: Some(file.clone()),
                ..GeminiParser::default()
            };
            parser.line(&json!({"event":"init","conversation_id":"c1"}), &Collect::default());
            parser.line(
                &json!({"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","usage":{"input_tokens":input,"output_tokens":0,"cache_read_tokens":0}}}),
                &Collect::default(),
            );
            parser.finish().usage.input_tokens
        };
        assert_eq!(run(100), 100);
        assert_eq!(run(250), 150);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_agy_stream() {
        let sink = Collect::default();
        let mut parser = GeminiParser::default();
        let lines = [
            json!({"event":"init","conversation_id":"c1","init":{}}),
            json!({"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"a"}}),
            json!({"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"read_file","tool_info":{"parameters":{"Path":"x"}}}}),
            json!({"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"read_file","tool_info":{"parameters":{"Path":"x"},"output":"1 lines"}}}),
            json!({"event":"step_update","step_update":{"step_index":3,"state":"DONE","step_type":"tool","tool_name":"call_mcp_tool","tool_info":{}}}),
            json!({"event":"step_update","step_update":{"step_index":3,"state":"DONE","step_type":"tool","tool_name":"read_file","tool_info":{"parameters":{"Path":"C:\\h\\.gemini\\antigravity-cli\\mcp\\peter\\x.json"}}}}),
            json!({"event":"step_update","step_update":{"step_index":4,"state":"ACTIVE","step_type":"agent_response","text_delta":"b"}}),
            json!({"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","usage":{"input_tokens":10,"output_tokens":2,"cache_read_tokens":5}}}),
        ];
        for line in &lines {
            parser.line(line, &sink);
        }
        let events = sink.0.into_inner().unwrap_or_default();
        let id = ToolCallId::new("agy-c1-2");
        assert_eq!(
            events,
            vec![
                AgentEvent::TextDelta { text: "a".into() },
                AgentEvent::ToolCallRunning {
                    id: id.clone(),
                    name: "read_file".into(),
                    input: json!({"Path":"x"})
                },
                AgentEvent::ToolCallFinished {
                    id,
                    summary: "1 lines".into(),
                    is_error: false,
                    size: None
                },
                AgentEvent::TextDelta {
                    text: "\n\n".into()
                },
                AgentEvent::TextDelta { text: "b".into() },
            ]
        );
        let result = parser.finish();
        assert!(result.completed);
        assert_eq!(result.session_id.as_deref(), Some("c1"));
        assert_eq!(result.usage.input_tokens, 10);
        assert_eq!(result.usage.cache_read_tokens, 5);
    }

    #[test]
    fn a_denied_built_in_is_handed_to_the_turn_loop_not_shown_as_an_error() {
        let sink = Collect::default();
        let mut parser = GeminiParser::default();
        parser.line(
            &json!({"event":"result","result":{"status":"SUCCESS","denied_actions":[{"action":"command","display_name":"Bash"}]}}),
            &sink,
        );
        assert_eq!(sink.0.into_inner().unwrap_or_default(), vec![]);
        let result = parser.finish();
        assert!(result.completed);
        assert_eq!(result.denied.as_deref(), Some("Bash"));
    }

    #[test]
    fn a_work_folder_gets_the_instructions_in_the_first_message() {
        let root = std::env::temp_dir().join(format!("peter-agy-test-{}", uuid::Uuid::new_v4()));
        let cli = GeminiCli::new(
            GeminiConfig {
                program: "agy".into(),
                model: "m".into(),
                root: root.clone(),
            },
            "peter rules",
        )
        .unwrap();
        let repo = std::env::temp_dir();
        let run = |session: Option<&str>, work_dir: Option<&Path>| {
            cli.launch(LaunchInput {
                key: "k",
                url: "http://127.0.0.1:1/mcp/k",
                session,
                work_dir,
                prompt: "hi".into(),
                images: &[],
                effort: None,
            })
            .unwrap()
        };
        let first = run(None, Some(&repo));
        assert_eq!(first.cwd, repo);
        assert!(first.stdin.contains("peter rules"));
        assert!(!run(Some("c1"), Some(&repo)).stdin.contains("peter rules"));
        let plain = run(None, None);
        assert_eq!(plain.cwd, root.join("workspace"));
        assert!(!plain.stdin.contains("peter rules"));
        // agy 홈만 대화 전용이다.
        let home = plain.envs.iter().find(|(key, _)| key == HOME_VAR);
        assert_eq!(
            home.map(|(_, value)| PathBuf::from(value)),
            Some(root.join("homes").join("k"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reads_gemini_quota_from_agy_usage() {
        let output = "Gemini Models\tWeekly Limit Remaining\t98%\t2026-12-13T10:13:37Z\n\
                      Gemini Models\tFive Hour Limit Remaining\t92%\t2026-12-06T15:13:37Z\n\
                      Claude and GPT models\tWeekly Limit Remaining\t50%\t2026-12-06T20:15:21Z\n\
                      Claude and GPT models\tFive Hour Limit Remaining\t100%\t1970-01-01T00:00:00Z\n";
        let quota = parse_usage(output).unwrap_or_default();
        let primary = quota.primary.unwrap_or(UsageWindow {
            used_percent: -1.0,
            window_minutes: None,
            resets_at: None,
        });
        assert!((primary.used_percent - 8.0).abs() < 1e-9);
        assert_eq!(primary.window_minutes, Some(300));
        assert_eq!(primary.resets_at, Some(1_796_570_017));
        assert!((quota.secondary.map_or(-1.0, |w| w.used_percent) - 2.0).abs() < 1e-9);
        assert_eq!(quota.limit_reached, None);
    }

    #[test]
    fn launch_with_images_includes_attachment_paths() {
        let root = std::env::temp_dir().join(format!("agy-img-test-{}", crate::cli::new_key()));
        let cli = GeminiCli::new(
            GeminiConfig {
                program: "agy".into(),
                model: "m".into(),
                root: root.clone(),
            },
            "peter rules",
        )
        .unwrap();
        let img = root.join("shot.webp");
        let images = [agent::AttachedImage {
            path: img.clone(),
            media_type: "image/webp".into(),
            name: Some("shot.webp".into()),
        }];
        let launch = cli
            .launch(LaunchInput {
                key: "k",
                url: "http://127.0.0.1:1/mcp/k",
                session: None,
                work_dir: None,
                prompt: "확인해줘".into(),
                images: &images,
                effort: None,
            })
            .unwrap();
        let parsed: Value = serde_json::from_str(launch.stdin.trim()).unwrap();
        let content = parsed["message"]["content"].as_str().unwrap();
        assert!(content.contains("확인해줘"));
        assert!(content.contains("read_file"));
        assert!(content.contains(&img.display().to_string()));
        let _ = std::fs::remove_dir_all(root);
    }
}
