//! 진단 번들 수집기: 최근 DB 세션 이벤트·도구 통계, 저널 정량 지표, 전략 메모, 예약 프롬프트,
//! Codex rollout 발췌, 라이브 스크린샷+OCR, 규칙·동적 도구 목록 및 소스.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use agent::SessionManager;
use base64::Engine;
use device_android::AndroidCatalog;
use domain::ids::SessionId;
use dynamic_tools::DynamicToolRegistry;
use inflation_rpg::atomic::ObserveRequest;
use serde::Serialize;
use serde_json::{Value, json};

use crate::watchdog::{
    BaselineMetrics, DetectedIncident, RunMetrics, SessionDigest, compute_baseline, digest_session,
    parse_journal_runs,
};

const JOURNAL_TAIL_CHARS: usize = 5_000;
const ROLLOUT_TAIL_LINES: usize = 60;
const ROLLOUT_MAX_CHARS: usize = 12_000;
const DYNAMIC_TOOL_SOURCE_MAX_CHARS: usize = 6_000;
const RECENT_RUNS_LIMIT: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct ToolAggregate {
    pub tool: String,
    pub calls: u32,
    pub errors: u32,
    pub timeouts: u32,
    pub total_duration_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticBundle {
    pub incident_id: String,
    pub incident: DetectedIncident,
    pub bundle_dir: PathBuf,
    pub screenshot_path: Option<PathBuf>,
    pub live_observe: Option<Value>,
    pub live_observe_error: Option<String>,
    pub recent_sessions: Vec<SessionDigest>,
    pub tool_summary: Vec<ToolAggregate>,
    pub journal_tail: String,
    pub journal_runs: Vec<RunMetrics>,
    pub baseline: Option<BaselineMetrics>,
    pub schedule_prompt: Option<String>,
    pub strategy_notes: Option<String>,
    pub rollout_file: Option<String>,
    pub rollout_tail: String,
    pub current_rules: Value,
    pub dynamic_tools: Value,
    pub dynamic_tool_sources: BTreeMap<String, String>,
}

pub struct BundleContext<'a> {
    pub base_dir: &'a Path,
    pub journal_path: &'a Path,
    pub rules_path: &'a Path,
    pub strategy_path: &'a Path,
    pub codex_home: &'a Path,
    pub schedule_prompt: Option<&'a str>,
    pub sessions: &'a Arc<SessionManager>,
    pub android: &'a Arc<AndroidCatalog>,
    pub dynamic_tools: &'a Arc<DynamicToolRegistry>,
}

/// 인시던트 진단 번들을 수집해 `~/.agent/self-heal/incidents/<incident_id>/`에 저장한다.
pub async fn collect(
    ctx: &BundleContext<'_>,
    incident_id: &str,
    incident: &DetectedIncident,
) -> Result<DiagnosticBundle, String> {
    let dir = ctx.base_dir.join("incidents").join(incident_id);
    std::fs::create_dir_all(&dir).map_err(|error| format!("진단 번들 폴더 생성 실패: {error}"))?;

    // 1) 최근 세션 이벤트 요약 및 도구 통계 집계
    let mut recent_sessions = Vec::new();
    for sid in &incident.session_ids {
        if let Ok(events) = ctx.sessions.saved_events(&SessionId::new(sid.clone())) {
            recent_sessions.push(digest_session(sid, &events));
        }
    }
    let tool_summary = aggregate_tool_stats(&recent_sessions);

    // 2) 저널 끝부분 + 최근 완료 판 정량 지표
    let journal_raw = std::fs::read_to_string(ctx.journal_path).unwrap_or_default();
    let journal_tail = tail_chars(&journal_raw, JOURNAL_TAIL_CHARS);
    let all_runs = parse_journal_runs(&journal_raw);
    let run_start = all_runs.len().saturating_sub(RECENT_RUNS_LIMIT);
    let journal_runs = all_runs[run_start..].to_vec();
    let baseline = incident.baseline.clone().or_else(|| {
        if all_runs.is_empty() && recent_sessions.is_empty() {
            None
        } else {
            let win_start = all_runs.len().saturating_sub(4);
            Some(compute_baseline(
                &all_runs[win_start..],
                &all_runs,
                &recent_sessions,
            ))
        }
    });

    // 3) 전략 메모리 노트 (`~/.agent/inflation-rpg-strategy.md`)
    let strategy_notes = std::fs::read_to_string(ctx.strategy_path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    // 4) 최근 Codex rollout-*.jsonl 발췌
    let (rollout_file, rollout_tail) = read_latest_rollout(ctx.codex_home);

    // 5) 현재 규칙과 동적 도구 목록 + 소스 코드
    let current_rules = inflation_rpg::rules::load_from_path(ctx.rules_path)
        .ok()
        .and_then(|r| serde_json::to_value(r).ok())
        .unwrap_or_else(|| json!({}));
    let records = ctx.dynamic_tools.list_records();
    let dynamic_tools = serde_json::to_value(&records).unwrap_or_else(|_| json!([]));
    let mut dynamic_tool_sources = BTreeMap::new();
    for rec in &records {
        let code_path = rec.dir.join("tool.mjs");
        if let Ok(src) = std::fs::read_to_string(&code_path) {
            let clipped: String = src.chars().take(DYNAMIC_TOOL_SOURCE_MAX_CHARS).collect();
            dynamic_tool_sources.insert(rec.manifest.name.clone(), clipped);
        }
    }

    // 6) 라이브 기기 관찰 + 스크린샷 (`DEVICE_TURN` 잠금 준수)
    let (live_observe, live_observe_error, screenshot_path) = {
        let _turn = inflation_rpg::lock_device_turn().await;
        match inflation_rpg::atomic::observe(
            ctx.android,
            ObserveRequest {
                device: None,
                seg_boxes: Vec::new(),
                pixel_queries: Vec::new(),
                include_lines: true,
                include_screenshot: true,
                raw: true,
            },
        )
        .await
        {
            Ok((payload, b64)) => {
                let png_path = b64.and_then(|data| {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .ok()?;
                    let path = dir.join("live_screen.png");
                    std::fs::write(&path, bytes).ok()?;
                    Some(path)
                });
                (Some(payload), None, png_path)
            }
            Err(error) => (None, Some(error), None),
        }
    };

    let bundle = DiagnosticBundle {
        incident_id: incident_id.to_owned(),
        incident: incident.clone(),
        bundle_dir: dir.clone(),
        screenshot_path,
        live_observe,
        live_observe_error,
        recent_sessions,
        tool_summary,
        journal_tail,
        journal_runs,
        baseline,
        schedule_prompt: ctx.schedule_prompt.map(str::to_owned),
        strategy_notes,
        rollout_file,
        rollout_tail,
        current_rules,
        dynamic_tools,
        dynamic_tool_sources,
    };
    let json_path = dir.join("bundle.json");
    let serialized = serde_json::to_string_pretty(&bundle)
        .map_err(|error| format!("진단 번들 직렬화 실패: {error}"))?;
    std::fs::write(&json_path, serialized)
        .map_err(|error| format!("진단 번들 저장 실패: {error}"))?;
    Ok(bundle)
}

fn aggregate_tool_stats(sessions: &[SessionDigest]) -> Vec<ToolAggregate> {
    let mut map: BTreeMap<String, ToolAggregate> = BTreeMap::new();
    for s in sessions {
        for (tool, st) in &s.tool_stats {
            let entry = map.entry(tool.clone()).or_insert_with(|| ToolAggregate {
                tool: tool.clone(),
                calls: 0,
                errors: 0,
                timeouts: 0,
                total_duration_ms: 0,
            });
            entry.calls = entry.calls.saturating_add(st.calls);
            entry.errors = entry.errors.saturating_add(st.errors);
            entry.timeouts = entry.timeouts.saturating_add(st.timeouts);
            entry.total_duration_ms = entry.total_duration_ms.saturating_add(st.total_duration_ms);
        }
    }
    let mut out: Vec<ToolAggregate> = map.into_values().collect();
    out.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.tool.cmp(&b.tool)));
    out
}

fn tail_chars(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.len().saturating_sub(max_chars);
    chars[start..].iter().collect()
}

/// `~/.agent/codex-home/sessions/YYYY/MM/DD/rollout-*.jsonl` 중 가장 최근 파일의 마지막 N줄.
fn read_latest_rollout(codex_home: &Path) -> (Option<String>, String) {
    let sessions_root = codex_home.join("sessions");
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    walk_rollouts(&sessions_root, &mut newest);
    let Some((_, path)) = newest else {
        return (None, String::new());
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return (Some(path.display().to_string()), String::new());
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(ROLLOUT_TAIL_LINES);
    let joined = lines[start..].join("\n");
    let chars: Vec<char> = joined.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(ROLLOUT_MAX_CHARS)..]
        .iter()
        .collect();
    (Some(path.display().to_string()), tail)
}

fn walk_rollouts(dir: &Path, newest: &mut Option<(std::time::SystemTime, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            walk_rollouts(&path, newest);
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("rollout-") || !name.ends_with(".jsonl") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if newest.as_ref().is_none_or(|(best, _)| modified > *best) {
            *newest = Some((modified, path));
        }
    }
}
