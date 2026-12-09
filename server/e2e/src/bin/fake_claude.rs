//! Claude Code CLI 흉내(`claude -p --output-format stream-json`). 표준 입력의 프롬프트에서
//! `FAKE:`로 시작하는 줄을 명령으로 읽어 그대로 하고, 진짜 CLI와 같은 모양의 JSON 줄을 낸다.
//!
//! - `FAKE:write <경로> <내용…>`: 작업 폴더에 파일을 쓴다(내장 Write 도구 호출처럼 보인다).
//! - `FAKE:sleep <밀리초>`: 아무 출력 없이 기다린다.
//! - `FAKE:fail-first <상태 파일>`: 상태 파일이 없으면 만들고 결과 없이 죽는다(다음 시도는 지나간다).
//! - `FAKE:crash`: 결과 없이 죽는다.
//! - `FAKE:limit [모델]`: 사용량 한도에 걸린 것처럼 끝난다. 모델을 주면 그 모델일 때만.
//! - `FAKE:auth [모델]`: 로그인이 풀린 것처럼 끝난다. 모델을 주면 그 모델일 때만.
//! - `FAKE:missing-session`: `--resume`으로 이어 하려 하면 세션이 없다며 끝난다(새로 시작하면 지나간다).
//! - `FAKE:garble`: 모르는 모양의 JSON 줄만 내고 끝난다(출력 형식이 바뀐 CLI).
//!
//! `--version`·`--help`는 진짜 CLI처럼 답한다. `FAKE_CLI_HELP`가 있으면 도움말을 그 글로 바꾼다.
//!
//! 끝나면 `model=<모델> session=<세션> edits=<쓴 파일 수>`로 답한다.

use std::{
    io::{Read, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--version") {
        println!("2.1.999 (Fake Claude)");
        return;
    }
    if args.get(1).is_some_and(|arg| arg == "--help") {
        println!(
            "{}",
            std::env::var("FAKE_CLI_HELP").unwrap_or_else(|_| HELP.to_owned())
        );
        return;
    }
    let after = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };
    let model = after("--model").unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let session = after("--resume").unwrap_or_else(|| format!("fake-{}", now.as_nanos()));

    let mut prompt = String::new();
    let _ = std::io::stdin().read_to_string(&mut prompt);

    if prompt.lines().any(|line| line.trim() == "FAKE:garble") {
        emit(&json!({"kind":"hello","v":2}));
        emit(&json!({"kind":"bye"}));
        return;
    }
    emit(&json!({"type":"system","subtype":"init","session_id":session}));
    let mut edits = 0;
    for line in prompt.lines() {
        let Some(command) = line.trim().strip_prefix("FAKE:") else {
            continue;
        };
        let mut words = command.splitn(3, ' ');
        match (words.next(), words.next(), words.next()) {
            (Some("write"), Some(path), content) => {
                edits += 1;
                let id = format!("toolu_{edits}");
                let input = json!({"file_path": path, "content": content.unwrap_or_default()});
                emit(&stream(
                    json!({"type":"content_block_start","content_block":{"type":"tool_use","id":id,"name":"Write"}}),
                ));
                emit(&json!({"type":"assistant","message":{"content":[
                    {"type":"tool_use","id":id,"name":"Write","input":input}]}}));
                let written = std::fs::write(path, format!("{}\n", content.unwrap_or_default()));
                emit(&json!({"type":"user","message":{"content":[{
                    "type":"tool_result","tool_use_id":id,
                    "content": written.as_ref().map_or_else(ToString::to_string, |()| "ok".into()),
                    "is_error": written.is_err()}]}}));
            }
            (Some("sleep"), Some(ms), _) => {
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
            }
            (Some("fail-first"), Some(state), _) => {
                if std::fs::metadata(state).is_err() {
                    let _ = std::fs::write(state, "failed once");
                    std::process::exit(1);
                }
            }
            (Some("crash"), _, _) => std::process::exit(1),
            (Some("limit"), only, _) if only.is_none_or(|only| only == model) => {
                let resets = now.as_secs() + 3600;
                emit(
                    &json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected",
                    "unifiedWindows":{"five_hour":{"utilization":1.0,"resetsAt":resets}}}}),
                );
                emit(
                    &json!({"type":"result","subtype":"success","is_error":true,"session_id":session,
                    "result":format!("Claude AI usage limit reached|{resets}")}),
                );
                std::process::exit(1);
            }
            (Some("auth"), only, _) if only.is_none_or(|only| only == model) => {
                emit(
                    &json!({"type":"result","subtype":"success","is_error":true,"session_id":session,
                    "result":"Invalid API key · Please run /login"}),
                );
                std::process::exit(1);
            }
            (Some("missing-session"), _, _) if after("--resume").is_some() => {
                emit(
                    &json!({"type":"result","subtype":"error_during_execution","is_error":true,
                    "session_id":session,
                    "result":format!("No conversation found with session ID: {session}")}),
                );
                std::process::exit(1);
            }
            _ => {}
        }
    }

    let text = format!("model={model} session={session} edits={edits}");
    emit(&stream(
        json!({"type":"content_block_start","content_block":{"type":"text"}}),
    ));
    emit(&stream(
        json!({"type":"content_block_delta","delta":{"type":"text_delta","text":text}}),
    ));
    emit(
        &json!({"type":"result","subtype":"success","is_error":false,"session_id":session,
        "result":text,"total_cost_usd":0.0,
        "usage":{"input_tokens":1,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}),
    );
}

const HELP: &str = "Usage: claude [options]
  --output-format <format>  \"text\", \"json\", or \"stream-json\"
  --verbose
  --include-partial-messages
  --model <model>
  --effort <level>
  --strict-mcp-config
  --allowedTools <tools...>
  --tools <tools...>
  --setting-sources <sources>
  --permission-mode <mode>
  --permission-prompts <mode>
  --mcp-config <configs...>
  --resume [value]";

fn stream(event: Value) -> Value {
    json!({"type":"stream_event","event":event})
}

fn emit(line: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}
