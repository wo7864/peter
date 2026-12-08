//! Node.js ESM 동적 도구 문법 검사·단위 테스트 실행기·NDJSON Host-Child RPC 실행기.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use device_android::AndroidCatalog;
use inflation_rpg::atomic::{InputOp, ObserveRequest};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

use crate::manifest::ToolManifest;

const TEST_TIMEOUT: Duration = Duration::from_secs(12);
const SYNTAX_TIMEOUT: Duration = Duration::from_secs(8);

/// `_runtime/runner.mjs`: 동적 도구 모듈을 로드하고 NDJSON stdio RPC로 Rust Host와 통신한다.
const RUNTIME_RUNNER_MJS: &str = r#"
import { pathToFileURL } from "node:url";
import readline from "node:readline";

const toolPath = process.argv[2];
const inputJson = process.argv[3] || "{}";

// 일반 console.log는 stderr로 보내 stdout의 NDJSON RPC 프레임을 오염시키지 않는다.
console.log = (...args) => process.stderr.write(args.map(String).join(" ") + "\n");
console.info = console.log;
console.warn = console.log;

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
let nextId = 1;
const pending = new Map();

rl.on("line", (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  try {
    const msg = JSON.parse(trimmed);
    const entry = pending.get(msg.id);
    if (entry) {
      pending.delete(msg.id);
      if (msg.ok) entry.resolve(msg.result);
      else entry.reject(new Error(msg.error || "host rpc error"));
    }
  } catch (err) {
    process.stderr.write("rpc parse error: " + String(err) + "\n");
  }
});

function rpc(method, params = {}) {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    process.stdout.write(JSON.stringify({ rpc: "host", id, method, params }) + "\n");
  });
}

const host = {
  observe: (opts = {}) => rpc("observe", opts),
  input: (ops, device) => rpc("input", { ops, device }),
  press: (x, y, device) => rpc("input", { ops: [{ op: "press", x, y }], device }),
  hold: (x, y, duration_ms, device) => rpc("input", { ops: [{ op: "hold", x, y, duration_ms }], device }),
  swipe: (from_x, from_y, to_x, to_y, duration_ms, device) =>
    rpc("input", { ops: [{ op: "swipe", from_x, from_y, to_x, to_y, duration_ms }], device }),
  sleep: (ms) => rpc("sleep", { ms }),
  rules: () => rpc("rules", {}),
  log: (message) => rpc("log", { message: String(message) }),
};

try {
  const mod = await import(pathToFileURL(toolPath).href);
  if (typeof mod.run !== "function") {
    throw new Error("tool.mjs must export `async function run(input, host)`");
  }
  const input = JSON.parse(inputJson);
  const out = await mod.run(input, host);
  const text = typeof out === "string"
    ? out
    : (out && typeof out.text === "string")
      ? out.text
      : JSON.stringify(out ?? null, null, 2);
  process.stdout.write(JSON.stringify({ rpc: "result", ok: true, text }) + "\n");
  process.exit(0);
} catch (err) {
  const message = err && err.stack ? String(err.stack) : String(err);
  process.stdout.write(JSON.stringify({ rpc: "result", ok: false, error: message }) + "\n");
  process.exit(1);
}
"#;

/// `_runtime/test_runner.mjs`: 동적 도구의 `test.mjs` 단위 테스트를 격리 실행한다.
const RUNTIME_TEST_RUNNER_MJS: &str = r#"
import { pathToFileURL } from "node:url";

const testPath = process.argv[2];
try {
  const mod = await import(pathToFileURL(testPath).href);
  const entries = [];
  if (mod.tests && typeof mod.tests === "object") {
    for (const [name, fn] of Object.entries(mod.tests)) {
      if (typeof fn === "function") entries.push([name, fn]);
    }
  } else if (typeof mod.runTests === "function") {
    entries.push(["runTests", mod.runTests]);
  }
  if (entries.length === 0) {
    console.error("test.mjs must export `export const tests = { name: async () => ... }` or `export async function runTests()`");
    process.exit(2);
  }
  let passed = 0;
  const failures = [];
  for (const [name, fn] of entries) {
    try {
      await fn();
      passed += 1;
      console.log(`PASS ${name}`);
    } catch (err) {
      const msg = err && err.stack ? String(err.stack) : String(err);
      failures.push({ name, error: msg });
      console.error(`FAIL ${name}: ${msg}`);
    }
  }
  console.log(`SUMMARY passed=${passed} failed=${failures.length}`);
  process.exit(failures.length === 0 ? 0 : 1);
} catch (err) {
  console.error(err && err.stack ? String(err.stack) : String(err));
  process.exit(1);
}
"#;

/// `_runtime/` 헬퍼 스크립트가 최신 상태로 존재하도록 보장한다.
pub fn ensure_runtime_scripts(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let dir = root.join("_runtime");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("런타임 폴더 생성 실패({}): {error}", dir.display()))?;
    let runner = dir.join("runner.mjs");
    let test_runner = dir.join("test_runner.mjs");
    write_if_changed(&runner, RUNTIME_RUNNER_MJS)?;
    write_if_changed(&test_runner, RUNTIME_TEST_RUNNER_MJS)?;
    Ok((runner, test_runner))
}

fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    let same = std::fs::read_to_string(path)
        .map(|existing| existing == content)
        .unwrap_or(false);
    if !same {
        std::fs::write(path, content)
            .map_err(|error| format!("런타임 파일 쓰기 실패({}): {error}", path.display()))?;
    }
    Ok(())
}

/// `node --check <file>`로 ESM 문법을 검사한다.
pub async fn syntax_check(file: &Path) -> Result<(), String> {
    let mut cmd = Command::new("node");
    domain::sys::hide_window(cmd.as_std_mut());
    cmd.arg("--check")
        .arg(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(SYNTAX_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "node --check 시간 초과".to_owned())?
        .map_err(|error| {
            format!("node 실행 실패(Node.js가 설치되어 있는지 확인하세요): {error}")
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "JS 문법 오류({}):\n{}",
            file.display(),
            stderr.trim()
        ));
    }
    Ok(())
}

/// `test_runner.mjs`로 `test.mjs` 단위 테스트를 실행한다.
pub async fn run_unit_tests(root: &Path, test_file: &Path) -> Result<String, String> {
    let (_, test_runner) = ensure_runtime_scripts(root)?;
    let mut cmd = Command::new("node");
    domain::sys::hide_window(cmd.as_std_mut());
    cmd.arg(&test_runner)
        .arg(test_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(TEST_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "단위 테스트 시간 초과(12초)".to_owned())?
        .map_err(|error| format!("단위 테스트 실행 실패: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !output.status.success() {
        let detail = [stdout, stderr]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!("단위 테스트 실패:\n{detail}"));
    }
    Ok(stdout)
}

/// 동적 스크립트 도구를 실행하고 Host RPC 요청을 처리한다.
pub async fn execute_script(
    root: &Path,
    tool_file: &Path,
    manifest: &ToolManifest,
    input: Value,
    catalog: Arc<AndroidCatalog>,
) -> Result<String, String> {
    let (runner, _) = ensure_runtime_scripts(root)?;
    // 기기를 쓰는 동적 도구는 실행 동안 `DEVICE_TURN`을 잡아 내장 도구와 충돌하지 않게 한다.
    let _device_guard = if manifest.uses_device {
        Some(inflation_rpg::lock_device_turn().await)
    } else {
        None
    };

    let input_json =
        serde_json::to_string(&input).map_err(|error| format!("입력 JSON 직렬화 실패: {error}"))?;
    let mut cmd = Command::new("node");
    domain::sys::hide_window(cmd.as_std_mut());
    let mut child = cmd
        .arg(&runner)
        .arg(tool_file)
        .arg(&input_json)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("동적 도구 프로세스 시작 실패: {error}"))?;

    let mut child_stdin = child
        .stdin
        .take()
        .ok_or_else(|| "동적 도구 stdin 열기 실패".to_owned())?;
    let child_stdout = child
        .stdout
        .take()
        .ok_or_else(|| "동적 도구 stdout 열기 실패".to_owned())?;
    let child_stderr = child
        .stderr
        .take()
        .ok_or_else(|| "동적 도구 stderr 열기 실패".to_owned())?;

    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(child_stderr);
        let mut collected = String::new();
        let mut line = String::new();
        while let Ok(n) = reader.read_line(&mut line).await {
            if n == 0 {
                break;
            }
            if collected.len() < 4096 {
                collected.push_str(&line);
            }
            line.clear();
        }
        collected
    });

    let timeout = Duration::from_millis(manifest.timeout_ms);
    let uses_device = manifest.uses_device;
    let tool_name = manifest.name.clone();

    let run_loop = async {
        let mut lines = BufReader::new(child_stdout).lines();
        let mut final_result: Option<Result<String, String>> = None;
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let msg: Value = match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(_) => {
                    tracing::debug!(tool = %tool_name, line = %trimmed, "non-json stdout from dynamic tool");
                    continue;
                }
            };
            match msg.get("rpc").and_then(Value::as_str) {
                Some("result") => {
                    let ok = msg.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    if ok {
                        let text = msg
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        final_result = Some(Ok(text));
                    } else {
                        let err = msg
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("동적 도구가 오류를 반환했습니다.")
                            .to_owned();
                        final_result = Some(Err(err));
                    }
                    break;
                }
                Some("host") => {
                    let id = msg.get("id").cloned().unwrap_or(Value::Null);
                    let method = msg
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
                    let response =
                        handle_host_rpc(method, params, uses_device, &catalog, &tool_name).await;
                    let reply = match response {
                        Ok(result) => json!({ "id": id, "ok": true, "result": result }),
                        Err(error) => json!({ "id": id, "ok": false, "error": error }),
                    };
                    let encoded = format!("{reply}\n");
                    if child_stdin.write_all(encoded.as_bytes()).await.is_err() {
                        break;
                    }
                    let _ = child_stdin.flush().await;
                }
                _ => {}
            }
        }
        final_result
    };

    let outcome = match tokio::time::timeout(timeout, run_loop).await {
        Ok(res) => res,
        Err(_) => {
            let _ = child.kill().await;
            return Err(format!(
                "동적 도구 `{}` 실행 시간이 한도({}ms)를 초과해 중단했습니다.",
                manifest.name, manifest.timeout_ms
            ));
        }
    };

    let _ = child.wait().await;
    let stderr_text = stderr_task.await.unwrap_or_default();

    match outcome {
        Some(Ok(text)) => Ok(text),
        Some(Err(err)) => Err(err),
        None => {
            let detail = stderr_text.trim();
            if detail.is_empty() {
                Err(format!(
                    "동적 도구 `{}`가 결과를 반환하지 않고 종료되었습니다.",
                    manifest.name
                ))
            } else {
                Err(format!(
                    "동적 도구 `{}` 비정상 종료:\n{detail}",
                    manifest.name
                ))
            }
        }
    }
}

async fn handle_host_rpc(
    method: &str,
    params: Value,
    uses_device: bool,
    catalog: &Arc<AndroidCatalog>,
    tool_name: &str,
) -> Result<Value, String> {
    match method {
        "observe" => {
            if !uses_device {
                return Err(
                    "uses_device: true가 아닌 도구는 host.observe()를 호출할 수 없습니다.".into(),
                );
            }
            let req: ObserveRequest = serde_json::from_value(params)
                .map_err(|error| format!("observe 인자 오류: {error}"))?;
            let (payload, _screenshot) = inflation_rpg::atomic::observe(catalog, req).await?;
            Ok(payload)
        }
        "input" => {
            if !uses_device {
                return Err(
                    "uses_device: true가 아닌 도구는 host.input()을 호출할 수 없습니다.".into(),
                );
            }
            let device = params
                .get("device")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let ops_val = params.get("ops").cloned().unwrap_or_else(|| json!([]));
            let ops: Vec<InputOp> = serde_json::from_value(ops_val)
                .map_err(|error| format!("input ops 인자 오류: {error}"))?;
            let msg = inflation_rpg::atomic::input_ops(catalog, device.as_deref(), &ops).await?;
            Ok(json!({ "message": msg }))
        }
        "sleep" => {
            let ms = params
                .get("ms")
                .and_then(Value::as_u64)
                .unwrap_or(500)
                .min(10_000);
            tokio::time::sleep(Duration::from_millis(ms)).await;
            Ok(json!({ "slept_ms": ms }))
        }
        "rules" => {
            let current = inflation_rpg::rules::current();
            serde_json::to_value(&*current).map_err(|error| format!("rules 직렬화 실패: {error}"))
        }
        "log" => {
            let message = params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            tracing::info!(tool = %tool_name, message, "dynamic tool log");
            Ok(json!({ "logged": true }))
        }
        other => Err(format!("지원하지 않는 host RPC 메서드 `{other}`")),
    }
}
