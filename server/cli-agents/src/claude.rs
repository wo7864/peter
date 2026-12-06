//! Claude Code CLI(`claude -p --output-format stream-json`). 턴마다 프로세스를 하나 띄우고 `--resume`으로 잇는다.
//!
//! - 내장 도구는 모두 끄고(`--tools ""`), 우리 도구만 MCP 다리로 준다.
//! - 사용자 설정·플러그인·MCP가 섞이지 않게 `--setting-sources ""`와 `--strict-mcp-config`를 쓴다.

use std::{ffi::OsString, path::PathBuf};

use domain::{
    event::{AgentEvent, EventSink},
    usage::UsageWindow,
};
use serde_json::{Value, json};

use crate::{
    bridge::SERVER_NAME,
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
    /// 작업 폴더. 시스템 프롬프트·MCP 설정 파일도 여기에 둔다.
    pub work_dir: PathBuf,
}

impl ClaudeConfig {
    pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
    pub const DEFAULT_EFFORT: &str = "high";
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
            &self.config.effort,
            "--tools",
            "",
            "--setting-sources",
            "",
            "--strict-mcp-config",
            "--allowedTools",
            &format!("mcp__{SERVER_NAME}"),
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        args.push("--mcp-config".into());
        args.push(mcp_file.into_os_string());
        args.push("--system-prompt-file".into());
        args.push(self.prompt_file.clone().into_os_string());
        if let Some(session) = input.session {
            args.push("--resume".into());
            args.push(session.into());
        }
        Ok(Launch {
            program: self.config.program.clone(),
            args,
            envs: Vec::new(),
            cwd: self.config.work_dir.clone(),
            stdin: input.prompt,
        })
    }

    fn parser(&self) -> Box<dyn CliParser> {
        Box::new(ClaudeParser::default())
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
}

impl StreamParser for ClaudeParser {
    fn line(&mut self, line: &Value, sink: &dyn EventSink) {
        match line["type"].as_str() {
            Some("system") if line["subtype"] == "init" => {
                self.result.session_id = line["session_id"].as_str().map(str::to_owned);
            }
            Some("stream_event") => self.stream_event(&line["event"], sink),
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
}

impl CliParser for ClaudeParser {
    fn finish(&mut self) -> TurnResult {
        std::mem::take(&mut self.result)
    }
}

fn usage(result: &Value) -> TurnUsage {
    let usage = &result["usage"];
    let n = |value: &Value| value.as_u64().unwrap_or(0);
    TurnUsage {
        input_tokens: n(&usage["input_tokens"]) + n(&usage["cache_creation_input_tokens"]),
        output_tokens: n(&usage["output_tokens"]),
        cache_read_tokens: n(&usage["cache_read_input_tokens"]),
        cost_usd: result["total_cost_usd"].as_f64(),
    }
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
                cost_usd: Some(0.25)
            }
        );
        let quota = result.quota.unwrap_or_default();
        assert_eq!(quota.primary.map(|w| w.used_percent), Some(50.0));
        assert_eq!(quota.secondary.and_then(|w| w.window_minutes), Some(10080));
        assert_eq!(quota.limit_reached, None);
    }

    #[test]
    fn reports_a_failed_result() {
        let (_, result) = feed(&[
            json!({"type":"result","subtype":"error_during_execution","is_error":true,"errors":["boom"]}),
        ]);
        assert!(!result.completed);
        assert_eq!(result.error.as_deref(), Some("boom"));
    }
}
