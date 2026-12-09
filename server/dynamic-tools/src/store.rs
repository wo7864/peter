//! `~/.agent/tools/<namespace>/<tool_name>/` 디스크 저장소·검증 파이프라인·백업·핫 리로드.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use device_android::AndroidCatalog;
use domain::{
    game::{GameGate, game_only},
    provider::ToolSpec,
    tool::{DynamicToolSource, Tool, ToolContext, ToolInfo, ToolKind, ToolOutput, ToolsetInfo},
};
use serde::Serialize;
use serde_json::Value;

use crate::{
    manifest::{
        ToolManifest, validate_code_safety, validate_manifest, validate_namespace,
        validate_tool_name,
    },
    runner,
};

const MAX_BACKUPS: usize = 20;

#[derive(Debug, Clone, Serialize)]
pub struct DynamicToolRecord {
    pub namespace: String,
    pub manifest: ToolManifest,
    pub dir: PathBuf,
    pub backups: Vec<String>,
}

struct ScriptTool {
    root: PathBuf,
    tool_file: PathBuf,
    manifest: ToolManifest,
    catalog: Arc<AndroidCatalog>,
}

#[async_trait]
impl Tool for ScriptTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.manifest.name.clone(),
            description: self.manifest.description.clone(),
            input_schema: self.manifest.input_schema.clone(),
        }
    }

    fn kind(&self) -> ToolKind {
        if self.manifest.kind == "observe" {
            ToolKind::Observe
        } else {
            ToolKind::Act
        }
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        match runner::execute_script(
            &self.root,
            &self.tool_file,
            &self.manifest,
            input,
            Arc::clone(&self.catalog),
        )
        .await
        {
            Ok(text) => ToolOutput::text(text),
            Err(error) => ToolOutput::error(error),
        }
    }
}

#[derive(Default)]
struct Cache {
    signature: Vec<(PathBuf, Option<SystemTime>, u64)>,
    records: BTreeMap<String, DynamicToolRecord>,
}

/// 디스크의 동적 스크립트 도구를 mtime 기반으로 핫 리로드해 노출하는 레지스트리.
pub struct DynamicToolRegistry {
    root: PathBuf,
    catalog: Arc<AndroidCatalog>,
    cache: RwLock<Cache>,
    game_gate: OnceLock<GameGate>,
}

impl DynamicToolRegistry {
    pub fn new(root: PathBuf, catalog: Arc<AndroidCatalog>) -> Self {
        Self {
            root,
            catalog,
            cache: RwLock::new(Cache::default()),
            game_gate: OnceLock::new(),
        }
    }

    /// `inflation_rpg` 네임스페이스 도구를 게임존 세션에서만 실행하게 한다.
    pub fn set_game_gate(&self, gate: GameGate) {
        let _ = self.game_gate.set(gate);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn invalidate(&self) {
        if let Ok(mut guard) = self.cache.write() {
            guard.signature.clear();
        }
    }

    /// 현재 활성 동적 도구 목록(필요 시 디스크에서 핫 리로드).
    pub fn list_records(&self) -> Vec<DynamicToolRecord> {
        self.refresh_if_needed();
        self.cache
            .read()
            .map(|guard| guard.records.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn find_record(&self, name: &str) -> Option<DynamicToolRecord> {
        self.refresh_if_needed();
        self.cache
            .read()
            .ok()
            .and_then(|guard| guard.records.get(name).cloned())
    }

    /// 검증 파이프라인(매니페스트 → 안전 검사 → `node --check` → `test.mjs` 통과)을 모두 통과해야만
    /// 기존 버전을 백업하고 도구를 활성화한다.
    pub async fn upsert(
        &self,
        namespace: &str,
        manifest: ToolManifest,
        code: &str,
        test_code: &str,
        dry_run: bool,
    ) -> Result<(String, Option<String>), String> {
        validate_manifest(namespace, &manifest)?;
        validate_code_safety("tool.mjs", code)?;
        validate_code_safety("test.mjs", test_code)?;

        // 다른 네임스페이스에 같은 도구 이름이 이미 있으면 충돌 거부.
        if let Some(existing) = self.find_record(&manifest.name)
            && existing.namespace != namespace
        {
            return Err(format!(
                "도구 `{}`가 이미 다른 네임스페이스 `{}`에 등록되어 있습니다.",
                manifest.name, existing.namespace
            ));
        }

        // 격리 스테이징 폴더에서 문법 + 단위 테스트 검증.
        let stamp = now_nanos();
        let staging = self.root.join("_staging").join(format!(
            "{}-{}-{stamp}",
            manifest.name,
            std::process::id()
        ));
        std::fs::create_dir_all(&staging)
            .map_err(|error| format!("스테이징 폴더 생성 실패: {error}"))?;

        let result = async {
            let manifest_json = serde_json::to_string_pretty(&manifest)
                .map_err(|error| format!("매니페스트 직렬화 실패: {error}"))?;
            let staged_manifest = staging.join("manifest.json");
            let staged_tool = staging.join("tool.mjs");
            let staged_test = staging.join("test.mjs");
            std::fs::write(&staged_manifest, &manifest_json)
                .map_err(|error| format!("스테이징 manifest 쓰기 실패: {error}"))?;
            std::fs::write(&staged_tool, code)
                .map_err(|error| format!("스테이징 tool.mjs 쓰기 실패: {error}"))?;
            std::fs::write(&staged_test, test_code)
                .map_err(|error| format!("스테이징 test.mjs 쓰기 실패: {error}"))?;

            runner::syntax_check(&staged_tool).await?;
            runner::syntax_check(&staged_test).await?;
            let test_output = runner::run_unit_tests(&self.root, &staged_test).await?;

            if dry_run {
                return Ok((test_output, None));
            }

            let target_dir = self.root.join(namespace).join(&manifest.name);
            let backup = backup_tool_dir(&target_dir)?;
            std::fs::create_dir_all(&target_dir)
                .map_err(|error| format!("도구 폴더 생성 실패: {error}"))?;
            std::fs::write(target_dir.join("manifest.json"), &manifest_json)
                .map_err(|error| format!("manifest.json 저장 실패: {error}"))?;
            std::fs::write(target_dir.join("tool.mjs"), code)
                .map_err(|error| format!("tool.mjs 저장 실패: {error}"))?;
            std::fs::write(target_dir.join("test.mjs"), test_code)
                .map_err(|error| format!("test.mjs 저장 실패: {error}"))?;

            self.invalidate();
            self.refresh_if_needed();
            tracing::info!(
                namespace,
                tool = %manifest.name,
                backup = ?backup,
                "activated dynamic script tool"
            );
            Ok((test_output, backup))
        }
        .await;

        let _ = std::fs::remove_dir_all(&staging);
        result
    }

    pub async fn run_tests(&self, name: &str) -> Result<String, String> {
        let record = self
            .find_record(name)
            .ok_or_else(|| format!("동적 도구 `{name}`을 찾지 못했습니다."))?;
        let test_file = record.dir.join("test.mjs");
        if !test_file.is_file() {
            return Err(format!("도구 `{name}`에 test.mjs가 없습니다."));
        }
        runner::run_unit_tests(&self.root, &test_file).await
    }

    pub async fn rollback(&self, name: &str, backup_id: Option<&str>) -> Result<String, String> {
        validate_tool_name(name)?;
        let record = self
            .find_record(name)
            .ok_or_else(|| format!("동적 도구 `{name}`을 찾지 못했습니다."))?;
        let chosen = match backup_id {
            Some(id) => {
                if id.contains(['/', '\\']) || id.contains("..") {
                    return Err("잘못된 백업 ID입니다.".into());
                }
                if !record.backups.iter().any(|b| b == id) {
                    return Err(format!("백업 `{id}`을 찾지 못했습니다."));
                }
                id.to_owned()
            }
            None => record
                .backups
                .first()
                .cloned()
                .ok_or_else(|| format!("도구 `{name}`에 되돌릴 백업이 없습니다."))?,
        };
        let src = record.dir.join(".backups").join(&chosen);
        let manifest_raw = std::fs::read_to_string(src.join("manifest.json"))
            .map_err(|error| format!("백업 manifest 읽기 실패: {error}"))?;
        let manifest: ToolManifest = serde_json::from_str(&manifest_raw)
            .map_err(|error| format!("백업 manifest 파싱 실패: {error}"))?;
        let code = std::fs::read_to_string(src.join("tool.mjs"))
            .map_err(|error| format!("백업 tool.mjs 읽기 실패: {error}"))?;
        let test_code = std::fs::read_to_string(src.join("test.mjs"))
            .map_err(|error| format!("백업 test.mjs 읽기 실패: {error}"))?;

        let _ = self
            .upsert(&record.namespace, manifest, &code, &test_code, false)
            .await?;
        Ok(chosen)
    }

    pub fn delete(&self, name: &str) -> Result<Option<String>, String> {
        validate_tool_name(name)?;
        let record = self
            .find_record(name)
            .ok_or_else(|| format!("동적 도구 `{name}`을 찾지 못했습니다."))?;
        let backup = backup_tool_dir(&record.dir)?;
        for file in ["manifest.json", "tool.mjs", "test.mjs"] {
            let path = record.dir.join(file);
            if path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
        self.invalidate();
        self.refresh_if_needed();
        Ok(backup)
    }

    fn refresh_if_needed(&self) {
        let sig = compute_signature(&self.root);
        if let Ok(guard) = self.cache.read()
            && guard.signature == sig
        {
            return;
        }
        let records = scan_tools(&self.root);
        if let Ok(mut guard) = self.cache.write() {
            guard.signature = sig;
            guard.records = records;
        }
    }

    fn make_tool(&self, record: &DynamicToolRecord) -> Arc<dyn Tool> {
        let tool: Arc<dyn Tool> = Arc::new(ScriptTool {
            root: self.root.clone(),
            tool_file: record.dir.join("tool.mjs"),
            manifest: record.manifest.clone(),
            catalog: Arc::clone(&self.catalog),
        });
        match self.game_gate.get() {
            Some(gate) if record.namespace == "inflation_rpg" => game_only(tool, Arc::clone(gate)),
            _ => tool,
        }
    }
}

impl DynamicToolSource for DynamicToolRegistry {
    fn toolset_info(&self) -> ToolsetInfo {
        let records = self.list_records();
        ToolsetInfo {
            id: "dynamic_scripts".into(),
            title: "동적 스크립트 도구".into(),
            description: "에이전트가 ~/.agent/tools/에 직접 생성·검증해 핫 리로드한 스크립트 도구."
                .into(),
            instructions: None,
            tools: records
                .into_iter()
                .map(|r| ToolInfo {
                    name: r.manifest.name,
                    description: r.manifest.description,
                    input_schema: r.manifest.input_schema,
                    observe: r.manifest.kind == "observe",
                })
                .collect(),
            game: None,
        }
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        self.list_records()
            .iter()
            .map(|r| self.make_tool(r))
            .collect()
    }

    fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.find_record(name).map(|r| self.make_tool(&r))
    }
}

fn compute_signature(root: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let Ok(namespaces) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut sig = Vec::new();
    for ns in namespaces.filter_map(Result::ok) {
        let ns_name = ns.file_name().to_string_lossy().into_owned();
        if ns_name.starts_with('_') || ns_name.starts_with('.') {
            continue;
        }
        let Ok(tools) = std::fs::read_dir(ns.path()) else {
            continue;
        };
        for tool in tools.filter_map(Result::ok) {
            let dir = tool.path();
            if !dir.is_dir() {
                continue;
            }
            for fname in ["manifest.json", "tool.mjs"] {
                let path = dir.join(fname);
                if let Ok(meta) = std::fs::metadata(&path) {
                    sig.push((path, meta.modified().ok(), meta.len()));
                }
            }
        }
    }
    sig.sort_by(|a, b| a.0.cmp(&b.0));
    sig
}

fn scan_tools(root: &Path) -> BTreeMap<String, DynamicToolRecord> {
    let mut out = BTreeMap::new();
    let Ok(namespaces) = std::fs::read_dir(root) else {
        return out;
    };
    for ns in namespaces.filter_map(Result::ok) {
        let ns_name = ns.file_name().to_string_lossy().into_owned();
        if ns_name.starts_with('_')
            || ns_name.starts_with('.')
            || validate_namespace(&ns_name).is_err()
        {
            continue;
        }
        let Ok(tools) = std::fs::read_dir(ns.path()) else {
            continue;
        };
        for tool in tools.filter_map(Result::ok) {
            let dir = tool.path();
            let manifest_path = dir.join("manifest.json");
            let tool_path = dir.join("tool.mjs");
            if !manifest_path.is_file() || !tool_path.is_file() {
                continue;
            }
            let raw = match std::fs::read_to_string(&manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    tracing::warn!(%error, path = %manifest_path.display(), "skipping unreadable dynamic tool manifest");
                    continue;
                }
            };
            let manifest: ToolManifest = match serde_json::from_str(&raw) {
                Ok(m) => m,
                Err(error) => {
                    tracing::warn!(%error, path = %manifest_path.display(), "skipping invalid dynamic tool manifest");
                    continue;
                }
            };
            if let Err(error) = validate_manifest(&ns_name, &manifest) {
                tracing::warn!(%error, path = %manifest_path.display(), "skipping rejected dynamic tool");
                continue;
            }
            let backups = list_tool_backups(&dir);
            out.insert(
                manifest.name.clone(),
                DynamicToolRecord {
                    namespace: ns_name.clone(),
                    manifest,
                    dir,
                    backups,
                },
            );
        }
    }
    out
}

fn list_tool_backups(tool_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(tool_dir.join(".backups")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names.reverse();
    names
}

fn backup_tool_dir(tool_dir: &Path) -> Result<Option<String>, String> {
    let manifest_path = tool_dir.join("manifest.json");
    let tool_path = tool_dir.join("tool.mjs");
    if !manifest_path.is_file() || !tool_path.is_file() {
        return Ok(None);
    }
    let backups_root = tool_dir.join(".backups");
    let stamp = format!("{}", now_millis());
    let dst = backups_root.join(&stamp);
    std::fs::create_dir_all(&dst).map_err(|error| format!("도구 백업 폴더 생성 실패: {error}"))?;
    for file in ["manifest.json", "tool.mjs", "test.mjs"] {
        let src = tool_dir.join(file);
        if src.is_file() {
            std::fs::copy(&src, dst.join(file))
                .map_err(|error| format!("도구 백업 복사 실패({file}): {error}"))?;
        }
    }
    let mut all = list_tool_backups(tool_dir);
    all.reverse();
    if all.len() > MAX_BACKUPS {
        for old in &all[..all.len() - MAX_BACKUPS] {
            let _ = std::fs::remove_dir_all(backups_root.join(old));
        }
    }
    Ok(Some(stamp))
}

fn now_millis() -> u128 {
    u128::from(domain::sys::now_millis())
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}
