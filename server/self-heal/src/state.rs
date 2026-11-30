//! 셀프힐링 영구 상태(`~/.agent/self-heal/state.json`), 서킷브레이커, 검증 상태, 드레인 종료 컨트롤러.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicI32, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

/// 슈퍼바이저가 해석하는 종료 코드.
pub const EXIT_UPGRADE_RESTART: i32 = 42;
pub const EXIT_ROLLBACK_RESTART: i32 = 43;
pub const EXIT_SIMPLE_RESTART: i32 = 44;

/// 서킷브레이커 기본 정책: 동일 인시던트 최대 3회(6시간 창).
pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;
pub const CIRCUIT_WINDOW_MS: u64 = 6 * 60 * 60 * 1000;
/// 수정 후 자동 검증에 필요한 정상 실행 횟수.
pub const DEFAULT_VERIFY_RUNS: u32 = 2;
const MAX_HISTORY: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealTier {
    Rules,
    DynamicScript,
    RustCode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RollbackRef {
    RulesBackup {
        backup: Option<String>,
        was_new_file: bool,
    },
    DynamicTool {
        name: String,
        backup: Option<String>,
        was_created: bool,
    },
    GitCommit {
        commit_sha: String,
        branch: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationState {
    pub incident_id: String,
    pub incident_key: String,
    pub schedule_id: String,
    pub tier: HealTier,
    pub attempt: u32,
    pub target_runs: u32,
    pub passed_runs: u32,
    pub observed_sessions: Vec<String>,
    pub rollback_ref: RollbackRef,
    pub started_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CircuitEntry {
    pub attempts: u32,
    pub max_attempts: u32,
    pub window_started_ms: u64,
    pub open: bool,
    pub last_report_path: Option<String>,
    pub last_error: Option<String>,
}

impl CircuitEntry {
    pub fn new(now_ms: u64, max_attempts: u32) -> Self {
        Self {
            attempts: 0,
            max_attempts,
            window_started_ms: now_ms,
            open: false,
            last_report_path: None,
            last_error: None,
        }
    }

    /// 쿨다운 창이 지났으면 카운터를 초기화한다(열린 서킷은 명시적 reset 전까지 유지).
    pub fn refresh_window(&mut self, now_ms: u64) {
        if !self.open && now_ms.saturating_sub(self.window_started_ms) > CIRCUIT_WINDOW_MS {
            self.attempts = 0;
            self.window_started_ms = now_ms;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncidentRecord {
    pub id: String,
    pub key: String,
    pub schedule_id: String,
    pub tier: Option<HealTier>,
    pub status: String,
    pub summary: String,
    pub bundle_dir: Option<String>,
    pub report_path: Option<String>,
    pub created_at_ms: u64,
    pub resolved_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SelfHealState {
    pub active_verification: Option<VerificationState>,
    #[serde(default)]
    pub circuit_breakers: BTreeMap<String, CircuitEntry>,
    #[serde(default)]
    pub history: Vec<IncidentRecord>,
    #[serde(default)]
    pub last_checked_sessions: BTreeMap<String, String>,
}

impl SelfHealState {
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|error| {
                tracing::warn!(%error, path = %path.display(), "corrupt self-heal state.json; starting fresh");
                Self::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "failed to read self-heal state.json");
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("self-heal 폴더 생성 실패: {error}"))?;
        }
        let body = serde_json::to_string_pretty(self)
            .map_err(|error| format!("self-heal 상태 직렬화 실패: {error}"))?;
        let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
        std::fs::write(&tmp, &body)
            .map_err(|error| format!("self-heal 임시 상태 쓰기 실패: {error}"))?;
        if std::fs::rename(&tmp, path).is_err() {
            let copy_res = std::fs::copy(&tmp, path);
            let _ = std::fs::remove_file(&tmp);
            copy_res.map_err(|error| format!("self-heal 상태 저장 실패: {error}"))?;
        }
        Ok(())
    }

    pub fn push_history(&mut self, record: IncidentRecord) {
        self.history.insert(0, record);
        if self.history.len() > MAX_HISTORY {
            self.history.truncate(MAX_HISTORY);
        }
    }

    pub fn update_history(
        &mut self,
        id: &str,
        status: &str,
        summary: Option<String>,
        resolved: bool,
    ) {
        if let Some(rec) = self.history.iter_mut().find(|r| r.id == id) {
            rec.status = status.to_owned();
            if let Some(s) = summary {
                rec.summary = s;
            }
            if resolved {
                rec.resolved_at_ms = Some(now_millis());
            }
        }
    }

    /// 현재 서킷이 열려 있는지 확인.
    pub fn is_circuit_open(&self, key: &str) -> bool {
        self.circuit_breakers.get(key).is_some_and(|e| e.open)
    }

    /// 시도 횟수를 1 증가시키고 최대 횟수 도달 시 서킷을 연다.
    pub fn record_attempt(
        &mut self,
        key: &str,
        max_attempts: u32,
        error: Option<String>,
        report_path: Option<String>,
    ) -> &CircuitEntry {
        let now = now_millis();
        let entry = self
            .circuit_breakers
            .entry(key.to_owned())
            .or_insert_with(|| CircuitEntry::new(now, max_attempts));
        entry.refresh_window(now);
        entry.max_attempts = max_attempts;
        entry.attempts = entry.attempts.saturating_add(1);
        if error.is_some() {
            entry.last_error = error;
        }
        if report_path.is_some() {
            entry.last_report_path = report_path;
        }
        if entry.attempts >= entry.max_attempts {
            entry.open = true;
        }
        entry
    }

    pub fn reset_circuit(&mut self, key: Option<&str>) {
        match key {
            Some(k) => {
                self.circuit_breakers.remove(k);
            }
            None => {
                self.circuit_breakers.clear();
            }
        }
    }
}

/// 서버 안전 종료(드레인) 및 슈퍼바이저 재기동 신호 컨트롤러.
pub struct DrainController {
    exit_code: AtomicI32,
    reason: Mutex<Option<String>>,
    notify: Notify,
}

impl Default for DrainController {
    fn default() -> Self {
        Self::new()
    }
}

impl DrainController {
    pub fn new() -> Self {
        Self {
            exit_code: AtomicI32::new(-1),
            reason: Mutex::new(None),
            notify: Notify::new(),
        }
    }

    /// 드레인 종료를 요청한다. 반환값은 요청이 수락되었는지(이미 드레인 중이면 false).
    pub fn request_restart(&self, exit_code: i32, reason: String) -> bool {
        if self
            .exit_code
            .compare_exchange(-1, exit_code, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return false;
        }
        if let Ok(mut guard) = self.reason.lock() {
            *guard = Some(reason);
        }
        self.notify.notify_waiters();
        true
    }

    pub fn requested_exit_code(&self) -> Option<i32> {
        let code = self.exit_code.load(Ordering::SeqCst);
        (code >= 0).then_some(code)
    }

    pub fn reason(&self) -> Option<String> {
        self.reason.lock().ok().and_then(|g| g.clone())
    }

    pub async fn wait_requested(&self) {
        if self.requested_exit_code().is_some() {
            return;
        }
        self.notify.notified().await;
    }
}

/// 서킷브레이커 오픈 시 사람용 요약 마크다운 보고서를 저장한다.
pub fn write_human_report(
    base_dir: &Path,
    incident_id: &str,
    incident_key: &str,
    schedule_id: &str,
    summary: &str,
    attempts: u32,
) -> Result<PathBuf, String> {
    let dir = base_dir.join("reports");
    std::fs::create_dir_all(&dir).map_err(|error| format!("reports 폴더 생성 실패: {error}"))?;
    let path = dir.join(format!("{incident_id}.md"));
    let body = format!(
        "# 셀프힐링 서킷브레이커 보고서 ({incident_id})\n\n\
         - **인시던트 키**: `{incident_key}`\n\
         - **대상 예약 ID**: `{schedule_id}`\n\
         - **연속 시도 횟수**: {attempts}회 (한도 도달 → 예약 일시정지 유지)\n\
         - **진단 번들**: `{}`\n\n\
         ## 요약\n\n{summary}\n\n\
         ## 복구 방법\n\
         문제를 수동으로 해결한 뒤 `POST /api/self-heal/reset`으로 서킷브레이커를 해제하고 예약을 다시 켜세요.\n",
        base_dir.join("incidents").join(incident_id).display()
    );
    std::fs::write(&path, body).map_err(|error| format!("보고서 저장 실패: {error}"))?;
    Ok(path)
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
