//! 동적 스크립트 도구 매니페스트 스키마 및 정적 안전 검증.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_TIMEOUT_MS: u64 = 90_000;
pub const MIN_TIMEOUT_MS: u64 = 1_000;
/// Codex `exec` 30초 특성 및 기기 잠금 점유 한도를 고려해 최대 110초로 제한한다.
pub const MAX_TIMEOUT_MS: u64 = 110_000;

fn default_schema_version() -> u32 {
    MANIFEST_SCHEMA_VERSION
}

fn default_kind() -> String {
    "act".into()
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ToolManifest {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub name: String,
    pub description: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub uses_device: bool,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    pub input_schema: Value,
}

/// 내장 도구 접두사·이름과 충돌을 막는다.
const RESERVED_PREFIXES: &[&str] = &[
    "android_",
    "windows_",
    "browser_",
    "playbook_",
    "gmail_",
    "rankingdak_",
    "dyn_tool_",
    "self_heal_",
];

const RESERVED_EXACT: &[&str] = &[
    "irpg_status",
    "irpg_fight",
    "irpg_move",
    "irpg_goto",
    "irpg_boss",
    "irpg_allocate",
    "irpg_shop",
    "irpg_new_run",
    "irpg_journal",
    "irpg_observe",
    "irpg_input",
    "irpg_rules_get",
    "irpg_rules_patch",
    "irpg_rules_rollback",
    "todo_write",
    "subagent",
    "echo",
    "sleep",
];

/// 스크립트 코드에서 파괴적 작업·호스트 탈출 패턴을 정적으로 차단한다.
const FORBIDDEN_CODE_PATTERNS: &[(&str, &str)] = &[
    (
        "child_process",
        "외부 프로세스 실행(child_process)은 금지됩니다",
    ),
    ("worker_threads", "worker_threads 사용은 금지됩니다"),
    ("process.kill", "process.kill 호출은 금지됩니다"),
    ("adb ", "직접 adb 실행은 금지됩니다(host.* API를 쓰세요)"),
    ("adb.exe", "직접 adb 실행은 금지됩니다(host.* API를 쓰세요)"),
    ("uninstall", "앱 제거(uninstall) 패턴은 금지됩니다"),
    ("pm clear", "앱 데이터 삭제(pm clear)는 금지됩니다"),
    ("agent.db", "세션 DB(agent.db) 직접 접근은 금지됩니다"),
    (
        "inflation-rpg-journal.md",
        "저널 파일 직접 조작은 금지됩니다",
    ),
    ("rm -rf", "파괴적 파일 삭제 패턴(rm -rf)은 금지됩니다"),
    (
        "remove-item",
        "파괴적 파일 삭제 패턴(Remove-Item)은 금지됩니다",
    ),
    ("unlinksync", "파일 삭제 API(unlinkSync)는 금지됩니다"),
    ("rmsync", "파일 삭제 API(rmSync)는 금지됩니다"),
    ("rmdirsync", "폴더 삭제 API(rmdirSync)는 금지됩니다"),
    (
        "node:fs",
        "동적 도구는 파일시스템(node:fs)에 직접 접근할 수 없습니다",
    ),
    (
        "from 'fs'",
        "동적 도구는 파일시스템(fs)에 직접 접근할 수 없습니다",
    ),
    (
        "from \"fs\"",
        "동적 도구는 파일시스템(fs)에 직접 접근할 수 없습니다",
    ),
    (
        "require('fs')",
        "동적 도구는 파일시스템(fs)에 직접 접근할 수 없습니다",
    ),
    (
        "require(\"fs\")",
        "동적 도구는 파일시스템(fs)에 직접 접근할 수 없습니다",
    ),
];

pub fn validate_namespace(namespace: &str) -> Result<(), String> {
    if namespace.len() < 2 || namespace.len() > 32 {
        return Err("namespace는 2~32자여야 합니다.".into());
    }
    let bytes = namespace.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return Err("namespace는 영문 소문자로 시작해야 합니다.".into());
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
    {
        return Err("namespace에는 영문 소문자, 숫자, `_`, `-`만 쓸 수 있습니다.".into());
    }
    Ok(())
}

pub fn validate_tool_name(name: &str) -> Result<(), String> {
    if name.len() < 3 || name.len() > 48 {
        return Err("도구 이름(name)은 3~48자여야 합니다.".into());
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return Err("도구 이름은 영문 소문자로 시작해야 합니다.".into());
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
    {
        return Err("도구 이름에는 영문 소문자, 숫자, `_`만 쓸 수 있습니다.".into());
    }
    if RESERVED_EXACT.contains(&name)
        || RESERVED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    {
        return Err(format!(
            "도구 이름 `{name}`은 내장 도구와 충돌하거나 예약된 이름입니다."
        ));
    }
    Ok(())
}

pub fn validate_manifest(namespace: &str, manifest: &ToolManifest) -> Result<(), String> {
    validate_namespace(namespace)?;
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(format!(
            "지원하지 않는 manifest schema_version {}입니다(지원: {MANIFEST_SCHEMA_VERSION}).",
            manifest.schema_version
        ));
    }
    validate_tool_name(&manifest.name)?;
    if manifest.description.trim().is_empty() || manifest.description.len() > 500 {
        return Err("description은 1~500자여야 합니다.".into());
    }
    if !matches!(manifest.kind.as_str(), "observe" | "act") {
        return Err(format!(
            "kind는 `observe` 또는 `act`여야 합니다(현재: `{}`).",
            manifest.kind
        ));
    }
    if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&manifest.timeout_ms) {
        return Err(format!(
            "timeout_ms({})는 {MIN_TIMEOUT_MS}..={MAX_TIMEOUT_MS} 범위여야 합니다.",
            manifest.timeout_ms
        ));
    }
    let Some(obj) = manifest.input_schema.as_object() else {
        return Err("input_schema는 JSON 객체여야 합니다.".into());
    };
    if obj.get("type").and_then(Value::as_str) != Some("object") {
        return Err("input_schema.type은 \"object\"여야 합니다.".into());
    }
    Ok(())
}

pub fn validate_code_safety(label: &str, code: &str) -> Result<(), String> {
    if code.trim().is_empty() {
        return Err(format!("{label} 코드가 비어 있습니다."));
    }
    if code.len() > 64 * 1024 {
        return Err(format!("{label} 코드가 최대 크기(64KB)를 초과합니다."));
    }
    let lowered = code.to_ascii_lowercase();
    for (needle, reason) in FORBIDDEN_CODE_PATTERNS {
        if lowered.contains(needle) {
            return Err(format!("{label} 안전 검사 거부: {reason}"));
        }
    }
    Ok(())
}
