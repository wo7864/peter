//! Claude Code CLI(`claude -p --output-format stream-json`). 턴마다 프로세스를 하나 띄우고 `--resume`으로 잇는다.
//!
//! - 우리 도구는 늘 MCP 다리로 주고, 다른 MCP가 섞이지 않게 `--strict-mcp-config`를 쓴다.
//! - 작업 폴더가 없는 세션: 내장 도구를 모두 끄고(`--tools ""`) 사용자 설정도 읽지 않는다(`--setting-sources ""`).
//!   시스템 프롬프트는 Peter 지침으로 바꾼다.
//! - 작업 폴더가 있는 세션: 그 폴더에서 내장 도구를 켜고, 기본 시스템 프롬프트 뒤에 Peter 지침을 붙인다.
//!   승인 UI가 아직 없어 승인 요청은 묻지 않고 거부하고(`--permission-prompts none`),
//!   그 밖의 판단은 권한 모드(기본 `auto`)에 맡긴다. 프로젝트 설정(`.claude/`)은 읽는다.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use std::collections::HashSet;

use base64::Engine as _;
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

#[derive(Debug, Clone)]
pub struct ClaudeConfig {
    /// claude 실행 파일.
    pub program: PathBuf,
    pub model: String,
    /// `low` | `medium` | `high` | `xhigh` | `max`.
    pub effort: String,
    /// 작업 폴더가 없는 세션의 작업 폴더. 시스템 프롬프트·MCP 설정 파일도 여기에 둔다.
    pub work_dir: PathBuf,
    /// 작업 폴더가 있는 세션의 권한 모드(`--permission-mode`). `auto`는 분류기가 위험한 동작을 막는다.
    pub permission_mode: String,
}

impl ClaudeConfig {
    pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
    pub const DEFAULT_EFFORT: &str = "high";
    pub const DEFAULT_PERMISSION_MODE: &str = "auto";
}

pub struct ClaudeCli {
    config: ClaudeConfig,
    prompt_file: PathBuf,
}

impl ClaudeCli {
    /// 작업 폴더를 만들고 시스템 프롬프트를 파일로 써 둔다(명령줄 길이 제한을 피하려고).
    pub fn new(config: ClaudeConfig, instructions: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(config.work_dir.join("mcp"))?;
        let prompt_file = config.work_dir.join("system-prompt.md");
        std::fs::write(&prompt_file, instructions)?;
        Ok(Self {
            config,
            prompt_file,
        })
    }
}

const COMPACT_WINDOW_ENV: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
/// 자동 압축 기준 창(토큰). CLI가 받는 최소값은 10만이다.
const COMPACT_WINDOW: &str = "150000";

impl Cli for ClaudeCli {
    fn provider(&self) -> &'static str {
        "claude"
    }

    fn model(&self) -> &str {
        &self.config.model
    }

    fn launch(&self, input: LaunchInput<'_>) -> Result<Launch, String> {
        let mcp_file = self
            .config
            .work_dir
            .join("mcp")
            .join(format!("{}.json", input.key));
        let mcp = json!({ "mcpServers": { SERVER_NAME: { "type": "http", "url": input.url } } });
        std::fs::write(&mcp_file, mcp.to_string())
            .map_err(|error| format!("MCP 설정 파일을 쓰지 못했습니다: {error}"))?;

        let mut args: Vec<OsString> = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--model",
            &self.config.model,
            "--effort",
            input.effort.unwrap_or(&self.config.effort),
            "--strict-mcp-config",
            "--allowedTools",
            &format!("mcp__{SERVER_NAME}"),
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        let (tools, sources, prompt_flag) = if input.work_dir.is_some() {
            ("default", "project,local", "--append-system-prompt-file")
        } else {
            ("", "", "--system-prompt-file")
        };
        args.extend(["--tools", tools, "--setting-sources", sources].map(OsString::from));
        if input.work_dir.is_some() {
            args.extend(
                [
                    "--permission-mode",
                    &self.config.permission_mode,
                    "--permission-prompts",
                    "none",
                ]
                .map(OsString::from),
            );
        }
        args.push("--mcp-config".into());
        args.push(mcp_file.into_os_string());
        args.push(prompt_flag.into());
        args.push(self.prompt_file.clone().into_os_string());
        if let Some(session) = input.session {
            args.push("--resume".into());
            args.push(session.into());
        }
        let stdin = if input.images.is_empty() {
            input.prompt
        } else {
            args.push("--input-format".into());
            args.push("stream-json".into());
            let mut content = Vec::with_capacity(input.images.len() + 1);
            let mut path_lines = Vec::with_capacity(input.images.len());
            for image in input.images {
                let bytes = std::fs::read(&image.path).map_err(|error| {
                    format!(
                        "첨부 이미지({})를 읽지 못했습니다: {error}",
                        image.path.display()
                    )
                })?;
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                content.push(json!({
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": image.media_type,
                        "data": encoded,
                    }
                }));
                path_lines.push(format!("- {}", image.path.display()));
            }
            let base_text = if input.prompt.trim().is_empty() {
                "첨부한 이미지를 확인해 주세요.".to_owned()
            } else {
                input.prompt
            };
            let text_with_paths = format!(
                "{base_text}\n\n[첨부 이미지 경로]\n{}",
                path_lines.join("\n")
            );
            content.push(json!({ "type": "text", "text": text_with_paths }));
            let message = json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": content,
                }
            });
            format!("{message}\n")
        };
        Ok(Launch {
            program: self.config.program.clone(),
            args,
            // 한 턴 안에서 도구를 많이 불러도 맥락이 무한히 쌓이지 않게 CLI가 중간에 압축한다.
            envs: if std::env::var_os(COMPACT_WINDOW_ENV).is_some() {
                Vec::new()
            } else {
                vec![(COMPACT_WINDOW_ENV.into(), COMPACT_WINDOW.into())]
            },
            cwd: input
                .work_dir
                .map_or_else(|| self.config.work_dir.clone(), Path::to_path_buf),
            stdin,
        })
    }

    fn parser(&self, _key: &str) -> Box<dyn CliParser> {
        Box::new(ClaudeParser::default())
    }

    fn check_spec(&self) -> CheckSpec<'_> {
        CheckSpec {
            name: "Claude",
            program: &self.config.program,
            // `--system-prompt-file`·`--append-system-prompt-file`은 도움말에 없는 옵션이라 빼 둔다.
            flags: &[
                "--output-format",
                "--verbose",
                "--include-partial-messages",
                "--model",
                "--effort",
                "--strict-mcp-config",
                "--allowedTools",
                "--tools",
                "--setting-sources",
                "--permission-mode",
                "--permission-prompts",
                "--mcp-config",
                "--resume",
            ],
            output_format: Some("stream-json"),
            tested: "2.1",
        }
    }

    fn discard(&self, key: &str, _session: Option<&str>) {
        let _ = std::fs::remove_file(self.config.work_dir.join("mcp").join(format!("{key}.json")));
    }
}

#[derive(Default)]
pub(crate) struct ClaudeParser {
    result: TurnResult,
    /// 이번 실행에서 시작된 글 블록 수. 블록 사이에 빈 줄을 넣는 데 쓴다.
    text_blocks: u32,
    /// 실행 이벤트를 이미 낸 내장 도구 호출 id.
    running: HashSet<String>,
    /// 마지막 모델 호출이 읽은 맥락 크기(토큰).
    context_tokens: u64,
}

impl StreamParser for ClaudeParser {
    fn line(&mut self, line: &Value, sink: &dyn EventSink) {
        match line["type"].as_str() {
            Some("system") if line["subtype"] == "init" => {
                self.result.session_id = line["session_id"].as_str().map(str::to_owned);
            }
            Some("stream_event") => self.stream_event(&line["event"], sink),
            Some("assistant") => {
                if let Some(tokens) = context_tokens(&line["message"]["usage"]) {
                    self.context_tokens = tokens;
                }
                self.tool_uses(&line["message"], sink);
            }
            Some("user") => self.tool_results(&line["message"], sink),
            Some("rate_limit_event") => {
                if let Some(quota) = quota(&line["rate_limit_info"]) {
                    self.result.quota = Some(quota);
                }
            }
            Some("result") => {
                if let Some(session) = line["session_id"].as_str() {
                    self.result.session_id = Some(session.to_owned());
                }
                self.result.usage = usage(line);
                self.result.usage.context_tokens = self.context_tokens;
                if let Some(names) = denied_tools(line) {
                    sink.emit(AgentEvent::Error {
                        message: format!(
                            "Claude CLI가 승인이 필요한 동작을 하려다 거부됐습니다: {names}"
                        ),
                    });
                }
                let failed = line["is_error"].as_bool() == Some(true)
                    || line["subtype"]
                        .as_str()
                        .is_some_and(|subtype| subtype != "success");
                if failed {
                    self.result.error = Some(error_text(line));
                } else {
                    self.result.completed = true;
                }
            }
            _ => {}
        }
    }
}

impl ClaudeParser {
    fn stream_event(&mut self, event: &Value, sink: &dyn EventSink) {
        match event["type"].as_str() {
            Some("content_block_start") if event["content_block"]["type"] == "text" => {
                if self.text_blocks > 0 {
                    sink.emit(AgentEvent::TextDelta {
                        text: "\n\n".into(),
                    });
                }
                self.text_blocks += 1;
            }
            Some("content_block_start") if event["content_block"]["type"] == "tool_use" => {
                let block = &event["content_block"];
                if let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str())
                    && !is_bridge_tool(name)
                {
                    sink.emit(AgentEvent::ToolCallStarted {
                        id: ToolCallId::new(id),
                        name: name.to_owned(),
                    });
                }
            }
            Some("content_block_delta") => {
                let delta = &event["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => sink.emit(AgentEvent::TextDelta {
                        text: text(&delta["text"]),
                    }),
                    Some("thinking_delta") => sink.emit(AgentEvent::ThinkingDelta {
                        text: text(&delta["thinking"]),
                    }),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// 완성된 assistant 메시지의 내장 도구 호출을 실행 이벤트로 바꾼다.
    /// 우리 MCP 도구 호출은 도구 다리가 따로 이벤트를 낸다.
    fn tool_uses(&mut self, message: &Value, sink: &dyn EventSink) {
        for block in message["content"].as_array().into_iter().flatten() {
            if block["type"] != "tool_use" {
                continue;
            }
            let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else {
                continue;
            };
            if is_bridge_tool(name) || !self.running.insert(id.to_owned()) {
                continue;
            }
            sink.emit(AgentEvent::ToolCallRunning {
                id: ToolCallId::new(id),
                name: name.to_owned(),
                input: block["input"].clone(),
            });
        }
    }

    /// user 메시지의 `tool_result` 블록을 끝남 이벤트로 바꾼다. 우리 MCP 도구의 결과는 건너뛴다.
    fn tool_results(&mut self, message: &Value, sink: &dyn EventSink) {
        for block in message["content"].as_array().into_iter().flatten() {
            if block["type"] != "tool_result" {
                continue;
            }
            let Some(id) = block["tool_use_id"].as_str() else {
                continue;
            };
            if !self.running.remove(id) {
                continue;
            }
            sink.emit(AgentEvent::ToolCallFinished {
                id: ToolCallId::new(id),
                summary: clip(&result_text(&block["content"]), SUMMARY_MAX_CHARS),
                is_error: block["is_error"].as_bool() == Some(true),
                size: None,
            });
        }
    }
}

fn is_bridge_tool(name: &str) -> bool {
    name.starts_with(&format!("mcp__{SERVER_NAME}__"))
}

/// 도구 결과 요약의 최대 글자 수. 파일 읽기처럼 긴 결과가 이벤트 로그를 채우지 않게 자른다.
const SUMMARY_MAX_CHARS: usize = 2000;

fn result_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| match part["type"].as_str() {
            Some("text") => part["text"].as_str().unwrap_or_default(),
            Some("image") => "[image]",
            _ => "",
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn clip(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}\n… ({}자 생략)", count - max)
}

impl CliParser for ClaudeParser {
    fn finish(&mut self) -> TurnResult {
        std::mem::take(&mut self.result)
    }

    fn session_id(&self) -> Option<&str> {
        self.result.session_id.as_deref()
    }
}

/// 모델 호출 한 번이 읽은 맥락(새 입력 + 캐시 쓰기 + 캐시 읽기). 사용량이 없으면 `None`.
fn context_tokens(usage: &Value) -> Option<u64> {
    let n = |key: &str| usage[key].as_u64();
    let total = n("input_tokens")?
        + n("cache_creation_input_tokens").unwrap_or(0)
        + n("cache_read_input_tokens").unwrap_or(0);
    Some(total)
}

fn usage(result: &Value) -> TurnUsage {
    let usage = &result["usage"];
    let n = |value: &Value| value.as_u64().unwrap_or(0);
    TurnUsage {
        input_tokens: n(&usage["input_tokens"]) + n(&usage["cache_creation_input_tokens"]),
        output_tokens: n(&usage["output_tokens"]),
        cache_read_tokens: n(&usage["cache_read_input_tokens"]),
        cache_write_tokens: n(&usage["cache_creation_input_tokens"]),
        cost_usd: result["total_cost_usd"].as_f64(),
        context_tokens: 0,
    }
}

/// 결과 줄의 `permission_denials`에 있는 도구 이름(중복 없이). 없으면 `None`.
fn denied_tools(result: &Value) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    for denial in result["permission_denials"].as_array()? {
        let name = denial["tool_name"].as_str().unwrap_or("unknown");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

fn error_text(result: &Value) -> String {
    if let Some(text) = result["result"].as_str().filter(|text| !text.is_empty()) {
        return text.to_owned();
    }
    if let Some(errors) = result["errors"].as_array() {
        let joined: Vec<String> = errors
            .iter()
            .map(|error| {
                error
                    .as_str()
                    .map_or_else(|| error.to_string(), str::to_owned)
            })
            .collect();
        if !joined.is_empty() {
            return joined.join("\n");
        }
    }
    format!(
        "Claude CLI 턴이 실패했습니다({}).",
        result["subtype"].as_str().unwrap_or("unknown")
    )
}

/// `rate_limit_event`의 5시간·7일 창. 사용률은 0~1이다.
fn quota(info: &Value) -> Option<Quota> {
    let windows = &info["unifiedWindows"];
    let window = |name: &str, minutes: u32| {
        let window = &windows[name];
        Some(UsageWindow {
            used_percent: window["utilization"].as_f64()? * 100.0,
            window_minutes: Some(minutes),
            resets_at: window["resetsAt"].as_u64(),
        })
    };
    let primary = window("five_hour", 300);
    let secondary = window("seven_day", 10080);
    if primary.is_none() && secondary.is_none() {
        return None;
    }
    let status = info["status"].as_str().unwrap_or("allowed");
    Some(Quota {
        plan: None,
        primary,
        secondary,
        limit_reached: (status != "allowed" && status != "allowed_warning")
            .then(|| status.to_owned()),
    })
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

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
        let mut parser = ClaudeParser::default();
        for line in lines {
            parser.line(line, &sink);
        }
        let events = sink.0.into_inner().unwrap_or_default();
        (events, parser.finish())
    }

    #[test]
    fn streams_text_and_reads_the_result() {
        let (events, result) = feed(&[
            json!({"type":"system","subtype":"init","session_id":"s1"}),
            json!({"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text"}}}),
            json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hi"}}}),
            json!({"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text"}}}),
            json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hm"}}}),
            json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed","unifiedWindows":{"five_hour":{"utilization":0.5,"resetsAt":100},"seven_day":{"utilization":0.08,"resetsAt":200}}}}),
            json!({"type":"result","subtype":"success","is_error":false,"session_id":"s1","total_cost_usd":0.25,
                   "usage":{"input_tokens":3,"cache_creation_input_tokens":10,"cache_read_input_tokens":100,"output_tokens":7}}),
        ]);
        assert_eq!(
            events,
            vec![
                AgentEvent::TextDelta { text: "hi".into() },
                AgentEvent::TextDelta {
                    text: "\n\n".into()
                },
                AgentEvent::ThinkingDelta { text: "hm".into() },
            ]
        );
        assert!(result.completed);
        assert_eq!(result.session_id.as_deref(), Some("s1"));
        assert_eq!(
            result.usage,
            TurnUsage {
                input_tokens: 13,
                output_tokens: 7,
                cache_read_tokens: 100,
                cache_write_tokens: 10,
                cost_usd: Some(0.25),
                context_tokens: 0,
            }
        );
        let quota = result.quota.unwrap_or_default();
        assert_eq!(quota.primary.map(|w| w.used_percent), Some(50.0));
        assert_eq!(quota.secondary.and_then(|w| w.window_minutes), Some(10080));
        assert_eq!(quota.limit_reached, None);
    }

    fn launch(work_dir: Option<&Path>) -> Launch {
        let dir = std::env::temp_dir().join(format!("peter-claude-test-{}", uuid::Uuid::new_v4()));
        let cli = ClaudeCli::new(
            ClaudeConfig {
                program: "claude".into(),
                model: "m".into(),
                effort: "high".into(),
                work_dir: dir.clone(),
                permission_mode: "auto".into(),
            },
            "peter",
        )
        .unwrap();
        let launch = cli
            .launch(LaunchInput {
                key: "k",
                url: "http://127.0.0.1:1/mcp/k",
                session: None,
                work_dir,
                prompt: "hi".into(),
                images: &[],
                effort: None,
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(dir);
        launch
    }

    fn after<'a>(launch: &'a Launch, flag: &str) -> Option<&'a str> {
        let at = launch.args.iter().position(|arg| arg == flag)?;
        launch.args.get(at + 1)?.to_str()
    }

    #[test]
    fn tools_are_on_only_in_a_work_folder() {
        let plain = launch(None);
        assert_eq!(after(&plain, "--tools"), Some(""));
        assert_eq!(after(&plain, "--setting-sources"), Some(""));
        assert!(after(&plain, "--system-prompt-file").is_some());
        assert_eq!(after(&plain, "--permission-mode"), None);

        let repo = std::env::temp_dir();
        let coding = launch(Some(&repo));
        assert_eq!(coding.cwd, repo);
        assert_eq!(after(&coding, "--tools"), Some("default"));
        assert_eq!(after(&coding, "--setting-sources"), Some("project,local"));
        assert!(after(&coding, "--append-system-prompt-file").is_some());
        assert!(after(&coding, "--system-prompt-file").is_none());
        assert_eq!(after(&coding, "--permission-mode"), Some("auto"));
        assert_eq!(after(&coding, "--permission-prompts"), Some("none"));
    }

    #[test]
    fn turns_builtin_tool_calls_into_events() {
        let (events, _) = feed(&[
            json!({"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"t1","name":"Edit"}}}),
            json!({"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"t2","name":"mcp__peter__todo_write"}}}),
            json!({"type":"assistant","message":{"content":[
                {"type":"text","text":"고칠게요"},
                {"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"a.rs"}},
                {"type":"tool_use","id":"t2","name":"mcp__peter__todo_write","input":{}}]}}),
            json!({"type":"assistant","message":{"content":[
                {"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"a.rs"}}]}}),
            json!({"type":"user","message":{"content":[
                {"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"ok"}],"is_error":true},
                {"type":"tool_result","tool_use_id":"t2","content":"bridge"}]}}),
        ]);
        assert_eq!(
            events,
            vec![
                AgentEvent::ToolCallStarted {
                    id: ToolCallId::new("t1"),
                    name: "Edit".into()
                },
                AgentEvent::ToolCallRunning {
                    id: ToolCallId::new("t1"),
                    name: "Edit".into(),
                    input: json!({"file_path":"a.rs"})
                },
                AgentEvent::ToolCallFinished {
                    id: ToolCallId::new("t1"),
                    summary: "ok".into(),
                    is_error: true,
                    size: None
                },
            ]
        );
        assert_eq!(clip("abcd", 2), "ab\n… (2자 생략)");
    }

    #[test]
    fn reports_permission_denials() {
        let (events, result) = feed(&[
            json!({"type":"result","subtype":"success","is_error":false,
            "permission_denials":[{"tool_name":"Bash","tool_use_id":"t1","tool_input":{}},{"tool_name":"Bash"},{"tool_name":"Write"}]}),
        ]);
        assert_eq!(
            events,
            vec![AgentEvent::Error {
                message: "Claude CLI가 승인이 필요한 동작을 하려다 거부됐습니다: Bash, Write"
                    .into()
            }]
        );
        assert!(result.completed);
    }

    #[test]
    fn reports_a_failed_result() {
        let (_, result) = feed(&[
            json!({"type":"result","subtype":"error_during_execution","is_error":true,"errors":["boom"]}),
        ]);
        assert!(!result.completed);
        assert_eq!(result.error.as_deref(), Some("boom"));
    }

    #[test]
    fn launch_with_images_uses_stream_json_base64_blocks() {
        let dir = std::env::temp_dir().join(format!("claude-img-test-{}", crate::cli::new_key()));
        std::fs::create_dir_all(&dir).unwrap();
        let img_path = dir.join("sample.png");
        std::fs::write(&img_path, b"\x89PNG\r\n\x1a\n").unwrap();
        let cli = ClaudeCli::new(
            ClaudeConfig {
                program: "claude".into(),
                model: "m".into(),
                effort: "high".into(),
                work_dir: dir.clone(),
                permission_mode: "auto".into(),
            },
            "peter",
        )
        .unwrap();
        let images = [agent::AttachedImage {
            path: img_path.clone(),
            media_type: "image/png".into(),
            name: Some("sample.png".into()),
        }];
        let launch = cli
            .launch(LaunchInput {
                key: "k",
                url: "http://127.0.0.1:1/mcp/k",
                session: None,
                work_dir: None,
                prompt: "이 이미지 설명해줘".into(),
                images: &images,
                effort: None,
            })
            .unwrap();
        assert_eq!(after(&launch, "--input-format"), Some("stream-json"));
        let parsed: Value = serde_json::from_str(launch.stdin.trim()).unwrap();
        assert_eq!(parsed["type"], "user");
        let content = parsed["message"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["source"]["media_type"], "image/png");
        assert_eq!(content[0]["source"]["data"], "iVBORw0KGgo=");
        assert_eq!(content[1]["type"], "text");
        assert!(
            content[1]["text"]
                .as_str()
                .unwrap()
                .contains("이 이미지 설명해줘")
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
