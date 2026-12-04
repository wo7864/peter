//! 동적 스크립트 도구(`~/.agent/tools/<namespace>/<tool_name>/`) 생성·검증·핫 리로드·실행 크레이트.

pub mod manifest;
pub mod runner;
pub mod store;

use std::sync::Arc;

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{DynamicToolSource, Tool, ToolContext, ToolKind, ToolOutput, Toolset},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub use manifest::ToolManifest;
pub use store::{DynamicToolRecord, DynamicToolRegistry};

const INSTRUCTIONS: &str = "\
- 규칙 패치(`irpg_rules_patch`)로 해결되지 않는 새로운 다단계 흐름·화면 분석·보조 로직이 필요하면 `dyn_tool_upsert`로 Node.js ESM 동적 스크립트 도구(`~/.agent/tools/<namespace>/<name>/`)를 직접 만들고 수정할 수 있다.
- 동적 도구는 `export async function run(input, host)`를 제공하며, 기기 조작은 반드시 `host.observe(opts)`, `host.input(ops)`, `host.press(x,y)`, `host.hold(x,y,ms)`, `host.swipe(...)`, `host.sleep(ms)`, `host.rules()` API로 수행한다(`uses_device: true`면 `DEVICE_TURN`이 자동 보호된다).
- `dyn_tool_upsert`는 정적 안전 검사, `node --check`, mock host 기반 `test.mjs` 단위 테스트를 모두 통과해야만 백업 후 핫 리로드된다.
- 새 스레드와 다음 예약 실행에서는 생성된 도구가 1급 도구로 자동 노출되며, 현재 열려 있는 스레드에서도 `dyn_tool_run`으로 즉시 실행할 수 있다.";

/// 동적 스크립트 도구 관리 툴셋(`dynamic_tools`).
pub fn toolset(registry: Arc<DynamicToolRegistry>) -> Toolset {
    Toolset::new(
        "dynamic_tools",
        "동적 도구 관리",
        "에이전트가 Node.js ESM 스크립트 도구를 직접 작성·검증·핫 리로드·롤백한다.",
    )
    .instructions(INSTRUCTIONS)
    .with(ListTool {
        registry: Arc::clone(&registry),
    })
    .with(UpsertTool {
        registry: Arc::clone(&registry),
    })
    .with(TestTool {
        registry: Arc::clone(&registry),
    })
    .with(RunTool {
        registry: Arc::clone(&registry),
    })
    .with(RollbackTool {
        registry: Arc::clone(&registry),
    })
    .with(DeleteTool { registry })
}

fn parse_input<T: for<'de> Deserialize<'de>>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("입력이 잘못됐습니다: {error}")))
}

struct ListTool {
    registry: Arc<DynamicToolRegistry>,
}

#[async_trait]
impl Tool for ListTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "dyn_tool_list".into(),
            description:
                "현재 핫 리로드되어 활성화된 동적 스크립트 도구 목록과 백업 이력을 조회한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, _input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let records = self.registry.list_records();
        let payload = json!({
            "root": self.registry.root().display().to_string(),
            "count": records.len(),
            "tools": records,
        });
        ToolOutput::text(serde_json::to_string_pretty(&payload).unwrap_or_default())
    }
}

struct UpsertTool {
    registry: Arc<DynamicToolRegistry>,
}

#[derive(Deserialize)]
struct UpsertInput {
    namespace: String,
    manifest: ToolManifest,
    code: String,
    test_code: String,
    #[serde(default)]
    dry_run: bool,
}

#[async_trait]
impl Tool for UpsertTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "dyn_tool_upsert".into(),
            description: "Node.js ESM 동적 스크립트 도구를 생성하거나 수정한다. 스키마 검증 → 정적 안전 검사 → `node --check` → `test.mjs` 단위 테스트를 모두 통과해야만 기존 버전을 백업하고 재시작 없이 핫 리로드한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "namespace": { "type": "string", "description": "도구 네임스페이스(예: inflation_rpg)." },
                    "manifest": {
                        "type": "object",
                        "properties": {
                            "schema_version": { "type": "integer", "const": 1 },
                            "name": { "type": "string", "description": "영문 소문자·숫자·밑줄(3~48자)." },
                            "description": { "type": "string" },
                            "kind": { "type": "string", "enum": ["observe", "act"] },
                            "uses_device": { "type": "boolean" },
                            "timeout_ms": { "type": "integer", "minimum": 1000, "maximum": 110000 },
                            "input_schema": { "type": "object" }
                        },
                        "required": ["name", "description", "input_schema"]
                    },
                    "code": { "type": "string", "description": "tool.mjs 본문(`export async function run(input, host)`)." },
                    "test_code": { "type": "string", "description": "test.mjs 본문(`export const tests = { ... }`)." },
                    "dry_run": { "type": "boolean", "description": "true면 활성화하지 않고 검증·테스트 결과만 확인한다." }
                },
                "required": ["namespace", "manifest", "code", "test_code"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input: UpsertInput = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let name = input.manifest.name.clone();
        match self
            .registry
            .upsert(
                &input.namespace,
                input.manifest,
                &input.code,
                &input.test_code,
                input.dry_run,
            )
            .await
        {
            Ok((test_out, backup)) => {
                if input.dry_run {
                    ToolOutput::text(format!(
                        "검증·단위 테스트 통과(dry_run — 저장하지 않음).\n{test_out}"
                    ))
                } else {
                    ToolOutput::text(format!(
                        "동적 도구 `{name}`을 검증·테스트 후 핫 리로드했습니다(백업: {}).\n{test_out}",
                        backup.as_deref().unwrap_or("없음(최초 생성)")
                    ))
                }
            }
            Err(error) => ToolOutput::error(error),
        }
    }
}

struct TestTool {
    registry: Arc<DynamicToolRegistry>,
}

#[derive(Deserialize)]
struct NameInput {
    name: String,
}

#[async_trait]
impl Tool for TestTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "dyn_tool_test".into(),
            description: "등록된 동적 도구의 `test.mjs` 단위 테스트를 다시 실행한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "name": { "type": "string" } },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input: NameInput = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match self.registry.run_tests(&input.name).await {
            Ok(out) => ToolOutput::text(out),
            Err(error) => ToolOutput::error(error),
        }
    }
}

struct RunTool {
    registry: Arc<DynamicToolRegistry>,
}

#[derive(Deserialize)]
struct RunInput {
    name: String,
    #[serde(default)]
    arguments: Value,
}

#[async_trait]
impl Tool for RunTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "dyn_tool_run".into(),
            description: "활성화된 동적 스크립트 도구를 이름으로 즉시 실행한다(현재 열린 스레드에서 방금 만든 도구를 바로 시험할 때 유용).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "실행할 동적 도구 이름." },
                    "arguments": { "type": "object", "description": "도구에 넘길 입력 객체." }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput {
        let input: RunInput = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let Some(tool) = self.registry.get(&input.name) else {
            return ToolOutput::error(format!("동적 도구 `{}`을 찾지 못했습니다.", input.name));
        };
        let args = if input.arguments.is_null() {
            json!({})
        } else {
            input.arguments
        };
        tool.call(args, ctx).await
    }
}

struct RollbackTool {
    registry: Arc<DynamicToolRegistry>,
}

#[derive(Deserialize)]
struct RollbackInput {
    name: String,
    backup: Option<String>,
}

#[async_trait]
impl Tool for RollbackTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "dyn_tool_rollback".into(),
            description: "동적 스크립트 도구를 직전(또는 지정) 백업 버전으로 되돌리고 테스트 후 핫 리로드한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "backup": { "type": "string", "description": "생략하면 가장 최근 백업." }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input: RollbackInput = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match self
            .registry
            .rollback(&input.name, input.backup.as_deref())
            .await
        {
            Ok(restored) => ToolOutput::text(format!(
                "동적 도구 `{}`을 백업 `{restored}`으로 롤백하고 핫 리로드했습니다.",
                input.name
            )),
            Err(error) => ToolOutput::error(error),
        }
    }
}

struct DeleteTool {
    registry: Arc<DynamicToolRegistry>,
}

#[async_trait]
impl Tool for DeleteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "dyn_tool_delete".into(),
            description: "동적 스크립트 도구를 백업한 뒤 비활성화(삭제)한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "name": { "type": "string" } },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input: NameInput = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match self.registry.delete(&input.name) {
            Ok(backup) => ToolOutput::text(format!(
                "동적 도구 `{}`을 제거했습니다(백업: {}).",
                input.name,
                backup.as_deref().unwrap_or("없음")
            )),
            Err(error) => ToolOutput::error(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use device_android::{AndroidCatalog, AndroidSdk};
    use domain::event::{AgentEvent, EventSink};

    use super::*;

    struct NoSink;
    impl EventSink for NoSink {
        fn emit(&self, _event: AgentEvent) {}
    }

    fn temp_tools_dir(label: &str) -> std::path::PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("peter-dyn-tools-{label}-{stamp}"))
    }

    fn test_manifest(name: &str) -> ToolManifest {
        ToolManifest {
            schema_version: 1,
            name: name.into(),
            description: "테스트용 동적 도구".into(),
            kind: "observe".into(),
            uses_device: false,
            timeout_ms: 10_000,
            input_schema: json!({
                "type": "object",
                "properties": { "x": { "type": "integer" } },
                "additionalProperties": false
            }),
        }
    }

    #[tokio::test]
    async fn upsert_validates_tests_hot_reloads_and_rolls_back() {
        let dir = temp_tools_dir("lifecycle");
        let catalog = Arc::new(AndroidCatalog::new(AndroidSdk::locate()));
        let registry = Arc::new(DynamicToolRegistry::new(dir.clone(), catalog));

        // 1) 파괴적 코드 거부
        let bad = registry
            .upsert(
                "inflation_rpg",
                test_manifest("irpg_bad_tool"),
                "import { exec } from 'node:child_process'; export async function run() {}",
                "export const tests = { ok: async () => {} };",
                false,
            )
            .await;
        assert!(bad.is_err());

        // 2) 테스트 실패 시 활성화 거부
        let failing_test = registry
            .upsert(
                "inflation_rpg",
                test_manifest("irpg_fail_test"),
                "export async function run(input) { return { text: String(input.x * 2) }; }",
                "import assert from 'node:assert/strict'; import { run } from './tool.mjs'; export const tests = { wrong: async () => { assert.equal((await run({ x: 3 })).text, '999'); } };",
                false,
            )
            .await;
        assert!(failing_test.is_err());
        assert!(registry.get("irpg_fail_test").is_none());

        // 3) 정상 v1 등록 → 핫 리로드 실행
        let v1 = registry
            .upsert(
                "inflation_rpg",
                test_manifest("irpg_calc_helper"),
                "export async function run(input, host) { const r = await host.rules(); return { text: `v1:${input.x * 2}:s${r.schema_version}` }; }",
                "import assert from 'node:assert/strict'; import { run } from './tool.mjs'; export const tests = { doubles: async () => { const res = await run({ x: 5 }, { rules: async () => ({ schema_version: 1 }) }); assert.equal(res.text, 'v1:10:s1'); } };",
                false,
            )
            .await;
        assert!(v1.is_ok(), "v1 upsert failed: {v1:?}");

        let tool = registry.get("irpg_calc_helper").expect("tool hot-reloaded");
        let out1 = tool
            .call(
                json!({ "x": 7 }),
                &ToolContext {
                    sink: &NoSink,
                    session_id: None,
                },
            )
            .await;
        assert!(!out1.is_error, "v1 run failed: {out1:?}");
        assert_eq!(out1.summary(), "v1:14:s1");

        // 4) v2 업데이트 + 백업 + 롤백
        let v2 = registry
            .upsert(
                "inflation_rpg",
                test_manifest("irpg_calc_helper"),
                "export async function run(input) { return { text: `v2:${input.x * 3}` }; }",
                "import assert from 'node:assert/strict'; import { run } from './tool.mjs'; export const tests = { triples: async () => { const res = await run({ x: 5 }); assert.equal(res.text, 'v2:15'); } };",
                false,
            )
            .await;
        assert!(v2.is_ok(), "v2 upsert failed: {v2:?}");
        let out2 = registry
            .get("irpg_calc_helper")
            .unwrap()
            .call(
                json!({ "x": 7 }),
                &ToolContext {
                    sink: &NoSink,
                    session_id: None,
                },
            )
            .await;
        assert_eq!(out2.summary(), "v2:21");

        let rolled = registry.rollback("irpg_calc_helper", None).await;
        assert!(rolled.is_ok(), "rollback failed: {rolled:?}");
        let out3 = registry
            .get("irpg_calc_helper")
            .unwrap()
            .call(
                json!({ "x": 7 }),
                &ToolContext {
                    sink: &NoSink,
                    session_id: None,
                },
            )
            .await;
        assert_eq!(out3.summary(), "v1:14:s1");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
