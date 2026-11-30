//! 진단 번들 수집기: 최근 DB 세션 이벤트, 저널, Codex rollout 발췌, 라이브 스크린샷+OCR, 규칙·동적 도구 목록.

use std::{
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

use crate::watchdog::{DetectedIncident, SessionDigest, digest_session};

const JOURNAL_TAIL_CHARS: usize = 4_000;
const ROLLOUT_TAIL_LINES: usize = 60;
const ROLLOUT_MAX_CHARS: usize = 12_000;

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticBundle {
    pub incident_id: String,
    pub incident: DetectedIncident,
    pub bundle_dir: PathBuf,
    pub screenshot_path: Option<PathBuf>,
    pub live_observe: Option<Value>,
    pub live_observe_error: Option<String>,
    pub recent_sessions: Vec<SessionDigest>,
    pub journal_tail: String,
    pub rollout_file: Option<String>,
    pub rollout_tail: String,
    pub current_rules: Value,
    pub dynamic_tools: Value,
}

pub struct BundleContext<'a> {
    pub base_dir: &'a Path,
    pub journal_path: &'a Path,
    pub rules_path: &'a Path,
    pub codex_home: &'a Path,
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

    // 1) 최근 세션 이벤트 요약
    let mut recent_sessions = Vec::new();
    for sid in &incident.session_ids {
        if let Ok(events) = ctx.sessions.saved_events(&SessionId::new(sid.clone())) {
            recent_sessions.push(digest_session(sid, &events));
        }
    }

    // 2) 저널 끝부분
    let journal_tail = read_tail_chars(ctx.journal_path, JOURNAL_TAIL_CHARS);

    // 3) 최근 Codex rollout-*.jsonl 발췌
    let (rollout_file, rollout_tail) = read_latest_rollout(ctx.codex_home);

    // 4) 현재 규칙과 동적 도구 목록
    let current_rules = inflation_rpg::rules::load_from_path(ctx.rules_path)
        .ok()
        .and_then(|r| serde_json::to_value(r).ok())
        .unwrap_or_else(|| json!({}));
    let dynamic_tools =
        serde_json::to_value(ctx.dynamic_tools.list_records()).unwrap_or_else(|_| json!([]));

    // 5) 라이브 기기 관찰 + 스크린샷 (`DEVICE_TURN` 잠금 준수)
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
        journal_tail,
        rollout_file,
        rollout_tail,
        current_rules,
        dynamic_tools,
    };
    let json_path = dir.join("bundle.json");
    let serialized = serde_json::to_string_pretty(&bundle)
        .map_err(|error| format!("진단 번들 직렬화 실패: {error}"))?;
    std::fs::write(&json_path, serialized)
        .map_err(|error| format!("진단 번들 저장 실패: {error}"))?;
    Ok(bundle)
}

fn read_tail_chars(path: &Path, max_chars: usize) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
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
