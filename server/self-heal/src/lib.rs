//! 셀프힐링·자기개선(Self-Evolution) 루프:
//! Watchdog(오류·중단·성장 정체·병목 감지) + 진단 번들 + Maintainer 오케스트레이터(규칙·동적 도구·전략·Rust 코드)
//! + 정량 검증/자동 롤백 + 서킷브레이커 + 투명성 리포트.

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
        EXIT_UPGRADE_RESTART, IncidentRecord, PLATEAU_COOLDOWN_MS, SelfHealState,
        VerificationState, now_millis, write_evolution_report, write_human_report,
    },
    watchdog::{
        DetectedIncident, IncidentCategory, QuantitativeVerdict, SessionDigest, compute_baseline,
        detect_incident, digest_session, evaluate_quantitative_improvement, parse_journal_runs,
    },
};

pub const WATCHDOG_PERIOD: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct SelfHealConfig {
    pub enabled: bool,
    pub base_dir: PathBuf,
    pub journal_path: PathBuf,
    pub rules_path: PathBuf,
    pub strategy_path: PathBuf,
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
    /// 선택적 분류(`plateau` | `bottleneck` | `error` | `manual`). 지정 시 수동 트리거에도 정량 기준선을 포함한다.
    #[serde(default)]
    pub category: Option<IncidentCategory>,
    /// true면 예약 일시정지 + 진단 번들 수집까지만 수행하고 Maintainer 세션은 돌리지 않는다(안전 테스트용).
    #[serde(default)]
    pub bundle_only: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TriggerResponse {
    pub incident_id: String,
    pub incident_key: String,
    pub category: IncidentCategory,
    pub status: String,
    pub summary: String,
    pub bundle_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentImproveRequest {
    id: String,
    #[serde(default)]
    category: String,
    reason: String,
    #[serde(default)]
    suspected_layer: Option<String>,
    #[serde(default)]
    evidence: Option<String>,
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

    /// `~/.agent/self-heal/reports/<incident_id>.md` 보고서 원문을 안전하게 읽는다.
    pub fn read_report(&self, incident_id: &str) -> Result<String, String> {
        if incident_id.is_empty()
            || !incident_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err("잘못된 인시던트 ID 형식입니다.".into());
        }
        let path = self
            .config
            .base_dir
            .join("reports")
            .join(format!("{incident_id}.md"));
        std::fs::read_to_string(&path)
            .map_err(|error| format!("리포트를 찾지 못했습니다({incident_id}): {error}"))
    }

    /// 백그라운드 Watchdog 루프.
    pub async fn run(self: Arc<Self>, period: Duration) {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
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

    /// Watchdog 1회 점검:
    /// (1) 검증 중인 수정 평가 → (2) 에이전트 자율 요청 큐 확인 → (3) 반복 실패·정체·성장 병목 감지 및 Maintainer 실행.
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

        // 2) 활성 예약 목록 조회
        let schedules = self
            .scheduler
            .list()
            .map_err(|error| format!("예약 목록 조회 실패: {error}"))?;
        let journal_text = std::fs::read_to_string(&self.config.journal_path).unwrap_or_default();

        // 2a) 게임 에이전트가 `irpg_request_self_improve`로 등록한 요청 처리
        if let Some(req) = self.pop_pending_agent_request()
            && let Some(target) = schedules.iter().find(|s| {
                s.schedule.enabled
                    && !s.running
                    && (s.schedule.prompt.contains("irpg_")
                        || s.schedule.name.contains("인플레이션"))
            })
        {
            let digests = self.recent_schedule_digests(&target.schedule.prompt, 6);
            let all_runs = parse_journal_runs(&journal_text);
            let win_start = all_runs.len().saturating_sub(4);
            let baseline = if all_runs.is_empty() && digests.is_empty() {
                None
            } else {
                Some(compute_baseline(
                    &all_runs[win_start..],
                    &all_runs,
                    &digests,
                ))
            };
            let mut reason = format!("에이전트 자율 개선 요청({}): {}", req.category, req.reason);
            if let Some(layer) = &req.suspected_layer {
                reason.push_str(&format!(" [의심 계층: {layer}]"));
            }
            let incident = DetectedIncident {
                incident_key: format!(
                    "schedule:{}:agent_req:{}",
                    target.schedule.id.as_str(),
                    req.id
                ),
                schedule_id: target.schedule.id.as_str().to_owned(),
                category: IncidentCategory::AgentRequested,
                reason,
                failing_tool: None,
                sample_errors: req.evidence.into_iter().collect(),
                session_ids: digests.into_iter().take(4).map(|d| d.session_id).collect(),
                baseline,
            };
            tracing::info!(
                key = %incident.incident_key,
                reason = %incident.reason,
                "processing agent-requested self-evolution"
            );
            let _ = self.handle_incident(incident, false).await?;
            return Ok(());
        }

        // 3) 활성 예약 중 실패·중단·성장 정체·병목 패턴 검사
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

            if incident.category.requires_quantitative_verification() {
                let cooling_down = self
                    .state
                    .lock()
                    .ok()
                    .is_some_and(|g| g.is_plateau_cooling_down(status.schedule.id.as_str()));
                if cooling_down {
                    tracing::info!(
                        key = %incident.incident_key,
                        "plateau/bottleneck detected during cooldown window; skipping"
                    );
                    continue;
                }
            }

            let circuit_open = self
                .state
                .lock()
                .ok()
                .is_some_and(|g| g.is_circuit_open(&incident.incident_key));
            if circuit_open {
                tracing::warn!(
                    key = %incident.incident_key,
                    "circuit breaker is OPEN; skipping self-heal"
                );
                // 오류/중단 서킷 오픈은 예약을 일시정지하지만, 성장 정체 서킷 오픈은 게임 진행 자체를 막지 않는다.
                if !incident.category.requires_quantitative_verification() {
                    let _ = pause_schedule_and_wait(&self.scheduler, &incident.schedule_id).await;
                }
                continue;
            }

            tracing::warn!(
                key = %incident.incident_key,
                category = ?incident.category,
                reason = %incident.reason,
                "watchdog triggered self-evolution"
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
                let category = req.category.unwrap_or(IncidentCategory::Manual);
                let all_runs = parse_journal_runs(&journal_text);
                let win_start = all_runs.len().saturating_sub(4);
                let baseline = if all_runs.is_empty() && digests.is_empty() {
                    None
                } else {
                    Some(compute_baseline(
                        &all_runs[win_start..],
                        &all_runs,
                        &digests,
                    ))
                };
                DetectedIncident {
                    incident_key: format!("schedule:{}:manual", req.schedule_id),
                    schedule_id: req.schedule_id.clone(),
                    category,
                    reason: req
                        .reason
                        .clone()
                        .unwrap_or_else(|| "운영자/API 수동 자기개선 트리거".into()),
                    failing_tool: None,
                    sample_errors: Vec::new(),
                    session_ids: digests.into_iter().take(4).map(|d| d.session_id).collect(),
                    baseline,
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

        let schedule_prompt = self.scheduler.list().ok().and_then(|list| {
            list.into_iter()
                .find(|s| s.schedule.id.as_str() == incident.schedule_id)
                .map(|s| s.schedule.prompt)
        });

        // 1) 대상 예약 자동 일시정지 + 진행 중 턴/기기 잠금 완료 대기
        pause_schedule_and_wait(&self.scheduler, &incident.schedule_id).await?;

        // 2) 진단 번들 수집
        let bctx = BundleContext {
            base_dir: &self.config.base_dir,
            journal_path: &self.config.journal_path,
            rules_path: &self.config.rules_path,
            strategy_path: &self.config.strategy_path,
            codex_home: &self.config.codex_home,
            schedule_prompt: schedule_prompt.as_deref(),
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
                category: incident.category,
                tier: None,
                status: if bundle_only {
                    "bundle_collected".into()
                } else {
                    "healing".into()
                },
                summary: incident.reason.clone(),
                diagnosis: None,
                changes: Vec::new(),
                metrics_before: bundle.baseline.clone(),
                metrics_after: None,
                bundle_dir: Some(bundle_dir_str.clone()),
                report_path: None,
                created_at_ms: now_millis(),
                resolved_at_ms: None,
            });
            let _ = guard.save(&self.state_path());
        }

        if bundle_only {
            // bundle_only 테스트 후에는 예약을 다시 켜 둔다.
            let _ = resume_schedule(&self.scheduler, &incident.schedule_id);
            return Ok(TriggerResponse {
                incident_id,
                incident_key: incident.incident_key,
                category: incident.category,
                status: "bundle_collected".into(),
                summary: "예약을 일시정지하고 진단 번들(도구 통계·저널 지표·전략·동적 도구 소스·라이브 스크린샷)을 수집했습니다.".into(),
                bundle_dir: bundle_dir_str,
            });
        }

        // 3) 우선순위 전략/규칙/동적 도구 → Tier 3 Rust 코드 Maintainer 실행
        // 동일 인시던트 키에서 Tier 1/2 시도가 이미 1회 이상 실패·롤백된 경우,
        // 전략/동적 도구 반복 수정을 건너뛰고 즉시 Tier 3 Rust 코드 패치로 에스컬레이션한다.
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

        let outcome = if prior_attempts >= 1
            && let Some(tier3) = &self.config.tier3
            && tier3.enabled
        {
            tracing::info!(
                incident = %incident_id,
                key = %incident.incident_key,
                prior_attempts,
                "prior self-heal attempt failed; escalating directly to tier 3 rust patch"
            );
            maintainer::run_tier3_rust_patch(tier3, &bundle).await
        } else {
            let tier12 = maintainer::run_tier12_maintainer_session(
                &self.sessions,
                &self.dynamic_tools,
                &self.config.rules_path,
                &self.config.strategy_path,
                &bundle,
            )
            .await;

            match tier12 {
                Ok(Some(outcome)) => Ok(outcome),
                Ok(None) => {
                    if let Some(tier3) = &self.config.tier3 {
                        maintainer::run_tier3_rust_patch(tier3, &bundle).await
                    } else {
                        Err("Tier 3 Rust 수정 설정이 없어 에스컬레이션할 수 없습니다.".into())
                    }
                }
                Err(err12) => Err(err12),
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
                let target_runs = if incident.category.requires_quantitative_verification() {
                    self.config.verify_runs.max(2)
                } else {
                    self.config.verify_runs.max(1)
                };
                let verify = VerificationState {
                    incident_id: incident_id.clone(),
                    incident_key: incident.incident_key.clone(),
                    schedule_id: incident.schedule_id.clone(),
                    category: incident.category,
                    tier: outcome.tier,
                    attempt,
                    target_runs,
                    passed_runs: 0,
                    observed_sessions: Vec::new(),
                    rollback_ref: outcome.rollback_ref,
                    started_at_ms: now_millis(),
                    baseline: bundle.baseline.clone(),
                    post_digests: Vec::new(),
                    diagnosis: outcome.diagnosis.clone(),
                    changes: outcome.changes.clone(),
                };
                if let Ok(mut guard) = self.state.lock() {
                    guard.active_verification = Some(verify);
                    if let Some(rec) = guard.history.iter_mut().find(|r| r.id == incident_id) {
                        rec.tier = Some(outcome.tier);
                        rec.status = "verifying".into();
                        rec.summary = outcome.summary.clone();
                        rec.diagnosis = outcome.diagnosis.clone();
                        rec.changes = outcome.changes.clone();
                    }
                    let _ = guard.save(&self.state_path());
                }
                resume_schedule(&self.scheduler, &incident.schedule_id)?;
                if outcome.requires_upgrade_restart {
                    self.scheduler.set_draining(true);
                    self.drain.request_restart(
                        EXIT_UPGRADE_RESTART,
                        format!("Tier 3 Rust 자기개선 업그레이드({incident_id})"),
                    );
                }
                Ok(TriggerResponse {
                    incident_id,
                    incident_key: incident.incident_key,
                    category: incident.category,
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
                if !open || incident.category.requires_quantitative_verification() {
                    let _ = resume_schedule(&self.scheduler, &incident.schedule_id);
                }
                Ok(TriggerResponse {
                    incident_id,
                    incident_key: incident.incident_key,
                    category: incident.category,
                    status: if open {
                        "circuit_open".into()
                    } else {
                        "failed".into()
                    },
                    summary: format!(
                        "자기개선 실패(시도 {attempts}/{}): {error}{}",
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
            push_bounded(&mut verify.observed_sessions, sid_str, 30);
            if let Ok(mut guard) = self.state.lock() {
                guard.active_verification = Some(verify);
                let _ = guard.save(&self.state_path());
            }
            return Ok(());
        }

        push_bounded(&mut verify.observed_sessions, sid_str.clone(), 30);
        let healthy = watchdog::is_verification_session_healthy_for(
            &digest,
            &verify.incident_key,
            verify.category,
        );
        verify.post_digests.push(digest.clone());

        // 1) 즉각 회귀 검사: 새 오류나 턴 실패가 발생하면 즉시 자동 롤백!
        if !healthy {
            let reason = format!(
                "검증 세션 `{sid_str}` 회귀 실패(오류: {:?})",
                digest.tool_errors
            );
            return self.rollback_verification(&verify, None, &reason).await;
        }

        verify.passed_runs += 1;

        // 2) 성장 정체/병목/자율 요청 개선: 정량 지표 비교
        if verify.category.requires_quantitative_verification()
            && let Some(ref baseline) = verify.baseline
        {
            let journal_text =
                std::fs::read_to_string(&self.config.journal_path).unwrap_or_default();
            let all_runs = parse_journal_runs(&journal_text);
            let new_runs: Vec<_> = all_runs
                .iter()
                .filter(|r| r.run_number > baseline.latest_run_number)
                .cloned()
                .collect();
            let after = compute_baseline(&new_runs, &all_runs, &verify.post_digests);
            let verdict = evaluate_quantitative_improvement(
                verify.category,
                baseline,
                &after,
                verify.target_runs as usize,
            );
            match verdict {
                QuantitativeVerdict::Improved { summary } => {
                    return self.finalize_verification_success(&verify, Some(after), &summary);
                }
                QuantitativeVerdict::Regressed { summary } => {
                    return self
                        .rollback_verification(&verify, Some(after), &summary)
                        .await;
                }
                QuantitativeVerdict::NotEnoughRuns => {
                    // 저널에 판이 기록되지 않는 예외 상황에서도 무한 대기하지 않도록 상한 적용.
                    if verify.passed_runs >= verify.target_runs.saturating_mul(3) {
                        let msg = format!(
                            "검증 세션 {}회 경과 후에도 신규 완료 판이 부족해 보수적으로 롤백합니다.",
                            verify.passed_runs
                        );
                        return self.rollback_verification(&verify, Some(after), &msg).await;
                    }
                    if let Ok(mut guard) = self.state.lock() {
                        guard.active_verification = Some(verify);
                        let _ = guard.save(&self.state_path());
                    }
                    return Ok(());
                }
            }
        }

        // 3) 일반 오류/중단/수동 트리거 검증: target_runs 연속 정상 통과
        tracing::info!(
            incident = %verify.incident_id,
            passed = verify.passed_runs,
            target = verify.target_runs,
            session = %sid_str,
            "self-heal verification run passed"
        );
        if verify.passed_runs >= verify.target_runs {
            let msg = format!(
                "수정 후 {}회 연속 정상 실행으로 검증 통과",
                verify.passed_runs
            );
            return self.finalize_verification_success(&verify, None, &msg);
        }

        if let Ok(mut guard) = self.state.lock() {
            guard.active_verification = Some(verify);
            let _ = guard.save(&self.state_path());
        }
        Ok(())
    }

    fn finalize_verification_success(
        &self,
        verify: &VerificationState,
        after: Option<watchdog::BaselineMetrics>,
        summary: &str,
    ) -> Result<(), String> {
        let report_path = write_evolution_report(
            &self.config.base_dir,
            &verify.incident_id,
            &verify.incident_key,
            verify.category,
            Some(verify.tier),
            "resolved",
            verify.diagnosis.as_deref(),
            &verify.changes,
            verify.baseline.as_ref(),
            after.as_ref(),
            summary,
        )
        .ok()
        .map(|p| p.display().to_string());

        if let Ok(mut guard) = self.state.lock() {
            guard.active_verification = None;
            guard.reset_circuit(Some(&verify.incident_key));
            if verify.category.requires_quantitative_verification() {
                guard.set_plateau_cooldown(&verify.schedule_id, PLATEAU_COOLDOWN_MS);
            }
            guard.update_history(
                &verify.incident_id,
                "resolved",
                Some(summary.to_owned()),
                true,
            );
            if let Some(rec) = guard
                .history
                .iter_mut()
                .find(|r| r.id == verify.incident_id)
            {
                if after.is_some() {
                    rec.metrics_after = after;
                }
                if report_path.is_some() {
                    rec.report_path = report_path;
                }
            }
            let _ = guard.save(&self.state_path());
        }
        Ok(())
    }

    async fn rollback_verification(
        &self,
        verify: &VerificationState,
        after: Option<watchdog::BaselineMetrics>,
        reason: &str,
    ) -> Result<(), String> {
        tracing::warn!(
            incident = %verify.incident_id,
            %reason,
            "self-evolution verification FAILED; rolling back"
        );
        let _ = pause_schedule_and_wait(&self.scheduler, &verify.schedule_id).await;
        let repo_root = self.config.tier3.as_ref().map(|t| t.repo_root.as_path());
        let (rb_msg, needs_rollback_restart) = apply_rollback(
            &verify.rollback_ref,
            &self.config.rules_path,
            &self.config.strategy_path,
            &self.dynamic_tools,
            &self.scheduler,
            repo_root,
        )
        .await
        .unwrap_or_else(|err| (format!("자동 롤백 중 오류: {err}"), false));

        let full_reason = format!("{reason}. {rb_msg}");
        let evo_report = write_evolution_report(
            &self.config.base_dir,
            &verify.incident_id,
            &verify.incident_key,
            verify.category,
            Some(verify.tier),
            "rolled_back",
            verify.diagnosis.as_deref(),
            &verify.changes,
            verify.baseline.as_ref(),
            after.as_ref(),
            &full_reason,
        )
        .ok()
        .map(|p| p.display().to_string());

        let (open, _, _) = self.record_failure_and_maybe_trip(
            &verify.incident_id,
            &verify.incident_key,
            &verify.schedule_id,
            &full_reason,
        );
        if let Ok(mut guard) = self.state.lock() {
            guard.active_verification = None;
            if let Some(rec) = guard
                .history
                .iter_mut()
                .find(|r| r.id == verify.incident_id)
            {
                if after.is_some() {
                    rec.metrics_after = after;
                }
                if rec.report_path.is_none() {
                    rec.report_path = evo_report;
                }
            }
            let _ = guard.save(&self.state_path());
        }
        if !open || verify.category.requires_quantitative_verification() {
            let _ = resume_schedule(&self.scheduler, &verify.schedule_id);
        }
        if needs_rollback_restart {
            self.scheduler.set_draining(true);
            self.drain
                .request_restart(EXIT_ROLLBACK_RESTART, full_reason);
        }
        Ok(())
    }

    fn pop_pending_agent_request(&self) -> Option<AgentImproveRequest> {
        let req_path = self.config.base_dir.join("requests.json");
        let raw = std::fs::read_to_string(&req_path).ok()?;
        let mut list: Vec<AgentImproveRequest> = serde_json::from_str(&raw).ok()?;
        if list.is_empty() {
            return None;
        }
        let first = list.remove(0);
        if let Ok(serialized) = serde_json::to_string_pretty(&list) {
            let _ = std::fs::write(&req_path, serialized);
        }
        Some(first)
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

fn push_bounded(list: &mut Vec<String>, item: String, max_len: usize) {
    list.push(item);
    if list.len() > max_len {
        let drop_n = list.len() - max_len;
        list.drain(0..drop_n);
    }
}

pub fn default_config(
    base_dir: PathBuf,
    journal_path: PathBuf,
    rules_path: PathBuf,
    codex_home: PathBuf,
    tier3: Option<Tier3Config>,
) -> SelfHealConfig {
    let strategy_path = journal_path.with_file_name("inflation-rpg-strategy.md");
    SelfHealConfig {
        enabled: true,
        base_dir,
        journal_path,
        rules_path,
        strategy_path,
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
    fn plateau_cooldown_tracks_and_resets() {
        let mut st = SelfHealState::default();
        assert!(!st.is_plateau_cooling_down("sched-1"));
        st.set_plateau_cooldown("sched-1", 60_000);
        assert!(st.is_plateau_cooling_down("sched-1"));
        st.reset_circuit(None);
        assert!(!st.is_plateau_cooling_down("sched-1"));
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
