//! 셀프힐링 3단계: Watchdog + Maintainer 오케스트레이터 + 자동 검증/롤백 + 서킷브레이커.

pub mod bundle;
pub mod guard;
pub mod maintainer;
pub mod state;
pub mod watchdog;

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use agent::{Scheduler, SessionManager};
use device_android::AndroidCatalog;
use domain::event::AgentEvent;
use dynamic_tools::DynamicToolRegistry;
use serde::{Deserialize, Serialize};

use crate::{
    bundle::BundleContext,
    maintainer::{Tier3Config, apply_rollback, pause_schedule_and_wait, resume_schedule},
    state::{
        DEFAULT_MAX_ATTEMPTS, DEFAULT_VERIFY_RUNS, DrainController, EXIT_ROLLBACK_RESTART,
        EXIT_UPGRADE_RESTART, IncidentRecord, SelfHealState, VerificationState, now_millis,
        write_human_report,
    },
    watchdog::{DetectedIncident, SessionDigest, detect_incident, digest_session},
};

pub const WATCHDOG_PERIOD: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct SelfHealConfig {
    pub enabled: bool,
    pub base_dir: PathBuf,
    pub journal_path: PathBuf,
    pub rules_path: PathBuf,
    pub codex_home: PathBuf,
    pub max_attempts: u32,
    pub verify_runs: u32,
    pub tier3: Option<Tier3Config>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SelfHealStatus {
    pub enabled: bool,
    pub busy: bool,
    pub draining: bool,
    pub state: SelfHealState,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TriggerRequest {
    pub schedule_id: String,
    pub reason: Option<String>,
    /// true면 예약 일시정지 + 진단 번들 수집까지만 수행하고 Maintainer 세션은 돌리지 않는다(안전 테스트용).
    #[serde(default)]
    pub bundle_only: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TriggerResponse {
    pub incident_id: String,
    pub incident_key: String,
    pub status: String,
    pub summary: String,
    pub bundle_dir: String,
}

pub struct SelfHealService {
    config: SelfHealConfig,
    sessions: Arc<SessionManager>,
    scheduler: Arc<Scheduler>,
    android: Arc<AndroidCatalog>,
    dynamic_tools: Arc<DynamicToolRegistry>,
    drain: Arc<DrainController>,
    state: Mutex<SelfHealState>,
    busy: AtomicBool,
}

impl SelfHealService {
    pub fn new(
        config: SelfHealConfig,
        sessions: Arc<SessionManager>,
        scheduler: Arc<Scheduler>,
        android: Arc<AndroidCatalog>,
        dynamic_tools: Arc<DynamicToolRegistry>,
        drain: Arc<DrainController>,
    ) -> Self {
        let state_path = config.base_dir.join("state.json");
        let loaded = SelfHealState::load(&state_path);
        Self {
            config,
            sessions,
            scheduler,
            android,
            dynamic_tools,
            drain,
            state: Mutex::new(loaded),
            busy: AtomicBool::new(false),
        }
    }

    pub fn drain(&self) -> &Arc<DrainController> {
        &self.drain
    }

    pub fn status(&self) -> SelfHealStatus {
        let state = self.state.lock().map(|g| g.clone()).unwrap_or_default();
        SelfHealStatus {
            enabled: self.config.enabled,
            busy: self.busy.load(Ordering::SeqCst),
            draining: self.drain.requested_exit_code().is_some(),
            state,
        }
    }

    pub fn reset_circuit(&self, incident_key: Option<&str>) -> Result<(), String> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| "self-heal 상태 잠금 실패".to_owned())?;
        guard.reset_circuit(incident_key);
        guard.save(&self.state_path())
    }

    /// 백그라운드 Watchdog 루프.
    pub async fn run(self: Arc<Self>, period: Duration) {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // 서버 기동 직후 첫 틱은 건너뛰고 한 주기 뒤에 감시를 시작한다.
        interval.tick().await;
        loop {
            interval.tick().await;
            if !self.config.enabled || self.drain.requested_exit_code().is_some() {
                continue;
            }
            if let Err(error) = self.tick().await {
                tracing::warn!(%error, "self-heal watchdog tick failed");
            }
        }
    }

    /// Watchdog 1회 점검: (1) 검증 중인 수정 평가 → (2) 반복 실패·정체 감지 및 Maintainer 실행.
    pub async fn tick(&self) -> Result<(), String> {
        if self.busy.load(Ordering::SeqCst) {
            return Ok(());
        }
        // 1) 진행 중인 검증 상태 확인
        let active_verify = self
            .state
            .lock()
            .ok()
            .and_then(|g| g.active_verification.clone());
        if let Some(verify) = active_verify {
            self.check_verification(verify).await?;
            return Ok(());
        }

        // 2) 활성 예약 중 실패/정체 패턴 검사
        let schedules = self
            .scheduler
            .list()
            .map_err(|error| format!("예약 목록 조회 실패: {error}"))?;
        let journal_text = std::fs::read_to_string(&self.config.journal_path).unwrap_or_default();

        for status in schedules {
            if !status.schedule.enabled || status.running {
                continue;
            }
            let Some(last_sid) = &status.schedule.last_session_id else {
                continue;
            };
            let sid_str = last_sid.as_str().to_owned();
            let already_checked = self
                .state
                .lock()
                .ok()
                .and_then(|g| {
                    g.last_checked_sessions
                        .get(status.schedule.id.as_str())
                        .cloned()
                })
                .is_some_and(|prev| prev == sid_str);
            if already_checked {
                continue;
            }

            let digests = self.recent_schedule_digests(&status.schedule.prompt, 6);
            // 이 세션까지 확인 완료로 기록
            if let Ok(mut guard) = self.state.lock() {
                guard
                    .last_checked_sessions
                    .insert(status.schedule.id.as_str().to_owned(), sid_str);
                let _ = guard.save(&self.state_path());
            }

            let is_irpg = status.schedule.prompt.contains("irpg_")
                || status.schedule.name.contains("인플레이션");
            let jtext = if is_irpg { journal_text.as_str() } else { "" };
            let Some(incident) = detect_incident(status.schedule.id.as_str(), &digests, jtext)
            else {
                continue;
            };

            let circuit_open = self
                .state
                .lock()
                .ok()
                .is_some_and(|g| g.is_circuit_open(&incident.incident_key));
            if circuit_open {
                tracing::warn!(
                    key = %incident.incident_key,
                    "circuit breaker is OPEN; pausing schedule and skipping self-heal"
                );
                let _ = pause_schedule_and_wait(&self.scheduler, &incident.schedule_id).await;
                continue;
            }

            tracing::warn!(
                key = %incident.incident_key,
                reason = %incident.reason,
                "watchdog triggered self-healing"
            );
            let _ = self.handle_incident(incident, false).await?;
            break;
        }
        Ok(())
    }

    /// API를 통한 수동 트리거(E2E 검증 및 운영자 호출용).
    pub async fn trigger_manual(&self, req: TriggerRequest) -> Result<TriggerResponse, String> {
        let schedules = self
            .scheduler
            .list()
            .map_err(|error| format!("예약 목록 조회 실패: {error}"))?;
        let target = schedules
            .into_iter()
            .find(|s| s.schedule.id.as_str() == req.schedule_id)
            .ok_or_else(|| format!("예약 `{}`을 찾지 못했습니다.", req.schedule_id))?;

        let digests = self.recent_schedule_digests(&target.schedule.prompt, 6);
        let journal_text = std::fs::read_to_string(&self.config.journal_path).unwrap_or_default();
        let incident =
            detect_incident(&req.schedule_id, &digests, &journal_text).unwrap_or_else(|| {
                DetectedIncident {
                    incident_key: format!("schedule:{}:manual", req.schedule_id),
                    schedule_id: req.schedule_id.clone(),
                    reason: req
                        .reason
                        .clone()
                        .unwrap_or_else(|| "운영자/API 수동 셀프힐링 트리거".into()),
                    failing_tool: None,
                    sample_errors: Vec::new(),
                    session_ids: digests.into_iter().take(3).map(|d| d.session_id).collect(),
                }
            });
        self.handle_incident(incident, req.bundle_only).await
    }

    async fn handle_incident(
        &self,
        incident: DetectedIncident,
        bundle_only: bool,
    ) -> Result<TriggerResponse, String> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("이미 다른 셀프힐링 작업이 진행 중입니다.".into());
        }
        let result = self.run_incident_inner(incident, bundle_only).await;
        self.busy.store(false, Ordering::SeqCst);
        result
    }

    async fn run_incident_inner(
        &self,
        incident: DetectedIncident,
        bundle_only: bool,
    ) -> Result<TriggerResponse, String> {
        let incident_id = format!(
            "inc-{}-{}",
            now_millis(),
            &uuid::Uuid::new_v4().to_string()[..6]
        );

        // 1) 대상 예약 자동 일시정지 + 진행 중 턴/기기 잠금 완료 대기
        pause_schedule_and_wait(&self.scheduler, &incident.schedule_id).await?;

        // 2) 진단 번들 수집
        let bctx = BundleContext {
            base_dir: &self.config.base_dir,
            journal_path: &self.config.journal_path,
            rules_path: &self.config.rules_path,
            codex_home: &self.config.codex_home,
            sessions: &self.sessions,
            android: &self.android,
            dynamic_tools: &self.dynamic_tools,
        };
        let bundle = bundle::collect(&bctx, &incident_id, &incident).await?;
        let bundle_dir_str = bundle.bundle_dir.display().to_string();

        if let Ok(mut guard) = self.state.lock() {
            guard.push_history(IncidentRecord {
                id: incident_id.clone(),
                key: incident.incident_key.clone(),
                schedule_id: incident.schedule_id.clone(),
                tier: None,
                status: if bundle_only {
                    "bundle_collected".into()
                } else {
                    "healing".into()
                },
                summary: incident.reason.clone(),
                bundle_dir: Some(bundle_dir_str.clone()),
                report_path: None,
                created_at_ms: now_millis(),
                resolved_at_ms: None,
            });
            let _ = guard.save(&self.state_path());
        }

        if bundle_only {
            return Ok(TriggerResponse {
                incident_id,
                incident_key: incident.incident_key,
                status: "bundle_collected".into(),
                summary: "예약을 일시정지하고 진단 번들(DB 이벤트·저널·rollout·라이브 스크린샷)을 수집했습니다.".into(),
                bundle_dir: bundle_dir_str,
            });
        }

        // 3) 우선순위 1→2→3 Maintainer 실행
        let tier12 = maintainer::run_tier12_maintainer_session(
            &self.sessions,
            &self.dynamic_tools,
            &self.config.rules_path,
            &bundle,
        )
        .await;

        let outcome = match tier12 {
            Ok(Some(outcome)) => Ok(outcome),
            Ok(None) => {
                // Tier 1/2가 명시적으로 Tier 3 에스컬레이션 요청
                if let Some(tier3) = &self.config.tier3 {
                    maintainer::run_tier3_rust_patch(tier3, &bundle).await
                } else {
                    Err("Tier 3 Rust 수정 설정이 없어 에스컬레이션할 수 없습니다.".into())
                }
            }
            Err(err12) => {
                // 이전 시도가 있었거나 Tier 1/2 실패 시 Tier 3 시도 여부 판단
                let prior_attempts = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.circuit_breakers
                            .get(&incident.incident_key)
                            .map(|c| c.attempts)
                    })
                    .unwrap_or(0);
                if prior_attempts >= 1
                    && let Some(tier3) = &self.config.tier3
                    && tier3.enabled
                {
                    maintainer::run_tier3_rust_patch(tier3, &bundle).await
                } else {
                    Err(err12)
                }
            }
        };

        match outcome {
            Ok(outcome) => {
                let attempt = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.circuit_breakers
                            .get(&incident.incident_key)
                            .map(|c| c.attempts + 1)
                    })
                    .unwrap_or(1);
                let verify = VerificationState {
                    incident_id: incident_id.clone(),
                    incident_key: incident.incident_key.clone(),
                    schedule_id: incident.schedule_id.clone(),
                    tier: outcome.tier,
                    attempt,
                    target_runs: self.config.verify_runs.max(1),
                    passed_runs: 0,
                    observed_sessions: Vec::new(),
                    rollback_ref: outcome.rollback_ref,
                    started_at_ms: now_millis(),
                };
                if let Ok(mut guard) = self.state.lock() {
                    guard.active_verification = Some(verify);
                    if let Some(rec) = guard.history.iter_mut().find(|r| r.id == incident_id) {
                        rec.tier = Some(outcome.tier);
                        rec.status = "verifying".into();
                        rec.summary = outcome.summary.clone();
                    }
                    let _ = guard.save(&self.state_path());
                }
                // 수정 반영 후 예약 재개
                resume_schedule(&self.scheduler, &incident.schedule_id)?;
                if outcome.requires_upgrade_restart {
                    self.scheduler.set_draining(true);
                    self.drain.request_restart(
                        EXIT_UPGRADE_RESTART,
                        format!("Tier 3 Rust 셀프힐링 업그레이드({incident_id})"),
                    );
                }
                Ok(TriggerResponse {
                    incident_id,
                    incident_key: incident.incident_key,
                    status: "verifying".into(),
                    summary: outcome.summary,
                    bundle_dir: bundle_dir_str,
                })
            }
            Err(error) => {
                let (open, attempts, report_str) = self.record_failure_and_maybe_trip(
                    &incident_id,
                    &incident.incident_key,
                    &incident.schedule_id,
                    &error,
                );
                // 서킷이 열리지 않았으면 예약은 일시정지 상태로 두거나 재개? 안전상 수정 실패 시 서킷 오픈 전이면
                // 다음 주기에 다시 시도하지 않도록 1회 실패도 기록하고 서킷 오픈 시 예약 정지 유지.
                if !open {
                    let _ = resume_schedule(&self.scheduler, &incident.schedule_id);
                }
                Ok(TriggerResponse {
                    incident_id,
                    incident_key: incident.incident_key,
                    status: if open {
                        "circuit_open".into()
                    } else {
                        "failed".into()
                    },
                    summary: format!(
                        "셀프힐링 실패(시도 {attempts}/{}): {error}{}",
                        self.config.max_attempts,
                        report_str
                            .as_deref()
                            .map_or_else(String::new, |p| format!(" | 보고서: {p}"))
                    ),
                    bundle_dir: bundle_dir_str,
                })
            }
        }
    }

    async fn check_verification(&self, mut verify: VerificationState) -> Result<(), String> {
        let schedules = self
            .scheduler
            .list()
            .map_err(|error| format!("예약 조회 실패: {error}"))?;
        let Some(status) = schedules
            .into_iter()
            .find(|s| s.schedule.id.as_str() == verify.schedule_id)
        else {
            return Ok(());
        };
        if status.running {
            return Ok(());
        }
        let Some(last_sid) = status.schedule.last_session_id else {
            return Ok(());
        };
        let sid_str = last_sid.as_str().to_owned();
        if verify.observed_sessions.contains(&sid_str) {
            return Ok(());
        }
        // 수정 시작 이전 세션은 무시
        if let Ok(list) = self.sessions.list()
            && let Some(meta) = list.into_iter().find(|s| s.meta.id.as_str() == sid_str)
            && meta.meta.created_at < verify.started_at_ms
        {
            return Ok(());
        }
        let Ok(events) = self.sessions.saved_events(&last_sid) else {
            return Ok(());
        };
        let digest = digest_session(&sid_str, &events);
        if digest.is_transient {
            // 기기 미연결 등 일시 오류는 검증 카운트에서 제외한다.
            verify.observed_sessions.push(sid_str);
            if let Ok(mut guard) = self.state.lock() {
                guard.active_verification = Some(verify);
                let _ = guard.save(&self.state_path());
            }
            return Ok(());
        }

        verify.observed_sessions.push(sid_str.clone());
        let healthy = watchdog::is_verification_session_healthy(&digest, &verify.incident_key);

        if healthy {
            verify.passed_runs += 1;
            tracing::info!(
                incident = %verify.incident_id,
                passed = verify.passed_runs,
                target = verify.target_runs,
                session = %sid_str,
                "self-heal verification run passed"
            );
            if verify.passed_runs >= verify.target_runs {
                if let Ok(mut guard) = self.state.lock() {
                    guard.active_verification = None;
                    guard.reset_circuit(Some(&verify.incident_key));
                    guard.update_history(
                        &verify.incident_id,
                        "resolved",
                        Some(format!(
                            "수정 후 {}회 연속 정상 실행으로 셀프힐링 검증 통과",
                            verify.passed_runs
                        )),
                        true,
                    );
                    let _ = guard.save(&self.state_path());
                }
            } else if let Ok(mut guard) = self.state.lock() {
                guard.active_verification = Some(verify);
                let _ = guard.save(&self.state_path());
            }
            return Ok(());
        }

        // 검증 실패 → 자동 롤백!
        tracing::warn!(
            incident = %verify.incident_id,
            session = %sid_str,
            "self-heal verification FAILED; rolling back"
        );
        let _ = pause_schedule_and_wait(&self.scheduler, &verify.schedule_id).await;
        let repo_root = self.config.tier3.as_ref().map(|t| t.repo_root.as_path());
        let (rb_msg, needs_rollback_restart) = apply_rollback(
            &verify.rollback_ref,
            &self.config.rules_path,
            &self.dynamic_tools,
            repo_root,
        )
        .await
        .unwrap_or_else(|err| (format!("자동 롤백 중 오류: {err}"), false));

        let reason = format!(
            "검증 세션 `{sid_str}` 실패(오류: {:?}). {rb_msg}",
            digest.tool_errors
        );
        let (open, _, _) = self.record_failure_and_maybe_trip(
            &verify.incident_id,
            &verify.incident_key,
            &verify.schedule_id,
            &reason,
        );
        if let Ok(mut guard) = self.state.lock() {
            guard.active_verification = None;
            let _ = guard.save(&self.state_path());
        }
        if !open {
            let _ = resume_schedule(&self.scheduler, &verify.schedule_id);
        }
        if needs_rollback_restart {
            self.scheduler.set_draining(true);
            self.drain.request_restart(EXIT_ROLLBACK_RESTART, reason);
        }
        Ok(())
    }

    fn record_failure_and_maybe_trip(
        &self,
        incident_id: &str,
        incident_key: &str,
        schedule_id: &str,
        reason: &str,
    ) -> (bool, u32, Option<String>) {
        let max_attempts = self.config.max_attempts.max(1);
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(_) => return (true, max_attempts, None),
        };
        let will_trip = guard
            .circuit_breakers
            .get(incident_key)
            .map_or(1, |e| e.attempts + 1)
            >= max_attempts;
        let report_path = if will_trip {
            write_human_report(
                &self.config.base_dir,
                incident_id,
                incident_key,
                schedule_id,
                reason,
                max_attempts,
            )
            .ok()
            .map(|p| p.display().to_string())
        } else {
            None
        };
        let entry = guard.record_attempt(
            incident_key,
            max_attempts,
            Some(reason.to_owned()),
            report_path.clone(),
        );
        let open = entry.open;
        let attempts = entry.attempts;
        guard.update_history(
            incident_id,
            if open { "circuit_open" } else { "rolled_back" },
            Some(reason.to_owned()),
            open,
        );
        if let Some(rp) = &report_path
            && let Some(rec) = guard.history.iter_mut().find(|r| r.id == incident_id)
        {
            rec.report_path = Some(rp.clone());
        }
        let _ = guard.save(&self.state_path());
        (open, attempts, report_path)
    }

    fn recent_schedule_digests(&self, schedule_prompt: &str, limit: usize) -> Vec<SessionDigest> {
        let Ok(list) = self.sessions.list() else {
            return Vec::new();
        };
        let target_prompt = schedule_prompt.trim();
        let mut out = Vec::new();
        for summary in list.into_iter().take(40) {
            if summary.running {
                continue;
            }
            let Ok(events) = self.sessions.saved_events(&summary.meta.id) else {
                continue;
            };
            let matches_prompt = events.iter().find_map(|e| match &e.event {
                AgentEvent::UserMessage { text, .. } => Some(text.trim() == target_prompt),
                _ => None,
            });
            if matches_prompt != Some(true) {
                continue;
            }
            out.push(digest_session(summary.meta.id.as_str(), &events));
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    fn state_path(&self) -> PathBuf {
        self.config.base_dir.join("state.json")
    }
}

pub fn default_config(
    base_dir: PathBuf,
    journal_path: PathBuf,
    rules_path: PathBuf,
    codex_home: PathBuf,
    tier3: Option<Tier3Config>,
) -> SelfHealConfig {
    SelfHealConfig {
        enabled: true,
        base_dir,
        journal_path,
        rules_path,
        codex_home,
        max_attempts: DEFAULT_MAX_ATTEMPTS,
        verify_runs: DEFAULT_VERIFY_RUNS,
        tier3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::SelfHealState;

    #[test]
    fn circuit_breaker_opens_after_max_attempts_and_resets() {
        let mut st = SelfHealState::default();
        let key = "schedule:s1:tool:irpg_new_run:new_run_failed";
        assert!(!st.is_circuit_open(key));
        assert!(!st.record_attempt(key, 3, Some("e1".into()), None).open);
        assert!(!st.record_attempt(key, 3, Some("e2".into()), None).open);
        assert!(st.record_attempt(key, 3, Some("e3".into()), None).open);
        assert!(st.is_circuit_open(key));

        st.reset_circuit(Some(key));
        assert!(!st.is_circuit_open(key));
    }

    #[test]
    fn drain_controller_accepts_first_request_only() {
        let drain = DrainController::new();
        assert!(drain.requested_exit_code().is_none());
        assert!(drain.request_restart(EXIT_UPGRADE_RESTART, "upgrade".into()));
        assert!(!drain.request_restart(EXIT_ROLLBACK_RESTART, "second".into()));
        assert_eq!(drain.requested_exit_code(), Some(EXIT_UPGRADE_RESTART));
        assert_eq!(drain.reason().as_deref(), Some("upgrade"));
    }
}
