//! 실패·정체·성장 병목 감지기(Watchdog): 세션 이벤트·저널을 분석해 반복 오류·정체·성장 정체(Plateau)·병목을 판정한다.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use domain::event::{AgentEvent, SessionEvent, TurnEndReason};
use serde::{Deserialize, Serialize};

/// 연속 실패 판정 임계치(기본 3회).
pub const FAILURE_STREAK_THRESHOLD: usize = 3;
/// 성장 정체(Plateau) 판정에 사용할 최근 완료 판 수(기본 4판).
pub const PLATEAU_WINDOW_RUNS: usize = 4;
/// 이동/보스 시간 초과 병목 판정을 위한 최소 호출 수 및 비율(45%).
pub const NAV_BOTTLENECK_MIN_CALLS: u32 = 6;
pub const NAV_BOTTLENECK_TIMEOUT_RATIO: f64 = 0.45;
/// 반복 패배 병목 판정: 최근 4판 중 2패 이상 판이 3판 이상.
pub const REPEATED_DEFEAT_MIN_LOSSES: u32 = 2;
pub const REPEATED_DEFEAT_RUN_COUNT: usize = 3;

/// 자동 코드/규칙 수정으로 풀 수 없는 환경·외부 일시 오류(오탐 방지).
const TRANSIENT_ERROR_PATTERNS: &[&str] = &[
    "기기가 연결되지",
    "no android device",
    "offline",
    "device not found",
    "codex 로그인이 필요",
    "rate limit",
    "ratelimit",
    "app-server 연결이 끊겼",
    "서버가 재시작되어",
    "not supported when using codex",
    "model is not supported",
    "authentication required",
    "quota exceeded",
    "resource_exhausted",
    "agy를 실행하지 못했습니다",
    "model is not recognized",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentCategory {
    #[default]
    Error,
    Stall,
    Plateau,
    Bottleneck,
    AgentRequested,
    Manual,
}

impl IncidentCategory {
    pub fn requires_quantitative_verification(self) -> bool {
        matches!(
            self,
            Self::Plateau | Self::Bottleneck | Self::AgentRequested
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "반복 오류",
            Self::Stall => "진행 중단",
            Self::Plateau => "성장 정체",
            Self::Bottleneck => "시스템·전투 병목",
            Self::AgentRequested => "에이전트 자율 요청",
            Self::Manual => "수동 트리거",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolStat {
    pub calls: u32,
    pub errors: u32,
    pub timeouts: u32,
    pub total_duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionDigest {
    pub session_id: String,
    pub turn_reason: Option<String>,
    pub tool_errors: Vec<(String, String)>,
    pub turn_errors: Vec<String>,
    pub total_tool_calls: u32,
    pub failure_signature: Option<String>,
    pub is_transient: bool,
    #[serde(default)]
    pub tool_stats: BTreeMap<String, ToolStat>,
    #[serde(default)]
    pub nav_calls: u32,
    #[serde(default)]
    pub nav_timeouts: u32,
    #[serde(default)]
    pub nav_bp_spent: u32,
    #[serde(default)]
    pub duration_ms: u64,
}

/// 저널에서 파싱한 단일 완료 판의 정량 지표.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RunMetrics {
    pub run_number: u32,
    pub final_level: Option<u64>,
    pub gold: Option<u64>,
    pub losses: Option<u32>,
    pub defeated_bosses: Vec<u32>,
    pub had_purchase_or_unlock: bool,
    pub raw_line: String,
}

/// 정체·병목 개선 전/후 정량 비교를 위한 요약 지표.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BaselineMetrics {
    pub sample_runs: usize,
    pub latest_run_number: u32,
    pub avg_level: f64,
    pub max_level: u64,
    pub all_time_max_level: u64,
    pub avg_gold: f64,
    pub purchase_runs: usize,
    pub bosses_defeated: Vec<u32>,
    pub avg_losses: f64,
    pub nav_calls: u32,
    pub nav_timeouts: u32,
    pub nav_timeout_rate: f64,
    pub nav_bp_spent: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedIncident {
    pub incident_key: String,
    pub schedule_id: String,
    #[serde(default)]
    pub category: IncidentCategory,
    pub reason: String,
    pub failing_tool: Option<String>,
    pub sample_errors: Vec<String>,
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub baseline: Option<BaselineMetrics>,
}

/// 정량 검증 평가 결과.
#[derive(Debug, Clone, PartialEq)]
pub enum QuantitativeVerdict {
    Improved { summary: String },
    Regressed { summary: String },
    NotEnoughRuns,
}

/// 단일 세션의 이벤트 로그를 요약하고 실패 시그니처 및 도구 통계를 추출한다.
pub fn digest_session(session_id: &str, events: &[SessionEvent]) -> SessionDigest {
    let mut tool_names: HashMap<String, String> = HashMap::new();
    let mut tool_started_at: HashMap<String, u64> = HashMap::new();
    let mut tool_stats: BTreeMap<String, ToolStat> = BTreeMap::new();
    let mut tool_errors: Vec<(String, String)> = Vec::new();
    let mut turn_errors: Vec<String> = Vec::new();
    let mut turn_reason: Option<String> = None;
    let mut total_tool_calls = 0u32;
    let mut nav_calls = 0u32;
    let mut nav_timeouts = 0u32;
    let mut nav_bp_spent = 0u32;
    let mut first_ms: Option<u64> = None;
    let mut last_ms: Option<u64> = None;

    for entry in events {
        if let Some(ms) = entry.at_ms {
            if first_ms.is_none() {
                first_ms = Some(ms);
            }
            last_ms = Some(ms);
        }
        match &entry.event {
            AgentEvent::ToolCallStarted { id, name } => {
                total_tool_calls = total_tool_calls.saturating_add(1);
                tool_names.insert(id.as_str().to_owned(), name.clone());
                if let Some(ms) = entry.at_ms {
                    tool_started_at.insert(id.as_str().to_owned(), ms);
                }
                let stat = tool_stats.entry(name.clone()).or_default();
                stat.calls = stat.calls.saturating_add(1);
                if is_nav_tool(name) {
                    nav_calls = nav_calls.saturating_add(1);
                }
            }
            AgentEvent::ToolCallRunning { id, name, .. } => {
                tool_names.insert(id.as_str().to_owned(), name.clone());
            }
            AgentEvent::ToolCallFinished {
                id,
                summary,
                is_error,
                ..
            } => {
                let name = tool_names
                    .get(id.as_str())
                    .cloned()
                    .unwrap_or_else(|| "unknown_tool".into());
                let stat = tool_stats.entry(name.clone()).or_default();
                if let (Some(start), Some(end)) = (tool_started_at.get(id.as_str()), entry.at_ms) {
                    stat.total_duration_ms = stat
                        .total_duration_ms
                        .saturating_add(end.saturating_sub(*start));
                }
                let timed_out = is_timeout_summary(summary);
                if timed_out {
                    stat.timeouts = stat.timeouts.saturating_add(1);
                }
                if *is_error {
                    stat.errors = stat.errors.saturating_add(1);
                    tool_errors.push((name.clone(), first_line(summary)));
                }
                if is_nav_tool(&name) {
                    if timed_out || *is_error {
                        nav_timeouts = nav_timeouts.saturating_add(1);
                    }
                    nav_bp_spent = nav_bp_spent.saturating_add(extract_bp_spent(summary));
                }
            }
            AgentEvent::Error { message } => {
                turn_errors.push(first_line(message));
            }
            AgentEvent::TurnFinished { reason } => {
                turn_reason = Some(match reason {
                    TurnEndReason::Completed => "completed".into(),
                    TurnEndReason::Cancelled => "cancelled".into(),
                    TurnEndReason::MaxIterations => "max_iterations".into(),
                    TurnEndReason::MaxTokens => "max_tokens".into(),
                    TurnEndReason::Refusal => "refusal".into(),
                    TurnEndReason::Error => "error".into(),
                });
            }
            _ => {}
        }
    }

    let is_transient = tool_errors.iter().any(|(_, msg)| is_transient_text(msg))
        || turn_errors.iter().any(|msg| is_transient_text(msg));

    let failure_signature = if is_transient {
        None
    } else if let Some((tool, msg)) = tool_errors.last() {
        Some(format!("tool:{tool}:{}", normalize_error_bucket(msg)))
    } else if let Some(msg) = turn_errors.last() {
        Some(format!("turn_error:{}", normalize_error_bucket(msg)))
    } else if matches!(turn_reason.as_deref(), Some("error" | "max_iterations")) {
        Some(format!(
            "turn_reason:{}",
            turn_reason.as_deref().unwrap_or("error")
        ))
    } else {
        None
    };

    let duration_ms = match (first_ms, last_ms) {
        (Some(s), Some(e)) => e.saturating_sub(s),
        _ => 0,
    };

    SessionDigest {
        session_id: session_id.to_owned(),
        turn_reason,
        tool_errors,
        turn_errors,
        total_tool_calls,
        failure_signature,
        is_transient,
        tool_stats,
        nav_calls,
        nav_timeouts,
        nav_bp_spent,
        duration_ms,
    }
}

/// 최근 완료된 세션들(최신순)과 저널 원문으로 셀프힐링/자기개선 트리거 여부를 판정한다.
pub fn detect_incident(
    schedule_id: &str,
    recent_digests: &[SessionDigest],
    journal_text: &str,
) -> Option<DetectedIncident> {
    // 1) 세션 이벤트 기반: 최근 N=3회 연속 같은 실패 시그니처
    let non_transient: Vec<&SessionDigest> = recent_digests
        .iter()
        .filter(|d| !d.is_transient)
        .take(FAILURE_STREAK_THRESHOLD)
        .collect();
    if non_transient.len() >= FAILURE_STREAK_THRESHOLD
        && let Some(first_sig) = non_transient[0].failure_signature.as_deref()
        && non_transient
            .iter()
            .all(|d| d.failure_signature.as_deref() == Some(first_sig))
    {
        let failing_tool = non_transient[0]
            .tool_errors
            .last()
            .map(|(tool, _)| tool.clone());
        let sample_errors: Vec<String> = non_transient
            .iter()
            .filter_map(|d| {
                d.tool_errors
                    .last()
                    .map(|(t, m)| format!("{t}: {m}"))
                    .or_else(|| d.turn_errors.last().cloned())
            })
            .collect();
        return Some(DetectedIncident {
            incident_key: format!("schedule:{schedule_id}:{first_sig}"),
            schedule_id: schedule_id.to_owned(),
            category: IncidentCategory::Error,
            reason: format!(
                "최근 {FAILURE_STREAK_THRESHOLD}회 연속 동일 실패 발생 (`{first_sig}`)"
            ),
            failing_tool,
            sample_errors,
            session_ids: non_transient.iter().map(|d| d.session_id.clone()).collect(),
            baseline: None,
        });
    }

    // 2) 저널 정체 기반: 마지막 3개 항목이 연속 중단/실패이고 진전이 없음
    if let Some((cause, entries)) = detect_journal_stall(journal_text) {
        return Some(DetectedIncident {
            incident_key: format!("schedule:{schedule_id}:journal_stall:{cause}"),
            schedule_id: schedule_id.to_owned(),
            category: IncidentCategory::Stall,
            reason: format!(
                "진행 기록(저널)에서 최근 {FAILURE_STREAK_THRESHOLD}회 연속 중단/실패 감지 (`{cause}`)"
            ),
            failing_tool: guess_tool_from_text(&entries.join(" ")),
            sample_errors: entries,
            session_ids: recent_digests
                .iter()
                .take(FAILURE_STREAK_THRESHOLD)
                .map(|d| d.session_id.clone())
                .collect(),
            baseline: None,
        });
    }

    // 3) 시스템 병목 기반: 최근 세션들에서 이동/보스 시간 초과 비율 과다
    if let Some(incident) = detect_nav_bottleneck(schedule_id, recent_digests, journal_text) {
        return Some(incident);
    }

    // 4) 성장 정체(Plateau) 기반: 최근 N판 연속 최고 레벨 미경신 + 신규 보스 미격파 + 구매/해금 없음
    if let Some(incident) = detect_growth_plateau(schedule_id, recent_digests, journal_text) {
        return Some(incident);
    }

    // 5) 반복 패배 병목 기반: 최근 N판 중 다수 판에서 2패 이상 반복
    if let Some(incident) = detect_repeated_defeats(schedule_id, recent_digests, journal_text) {
        return Some(incident);
    }

    None
}

/// 저널 텍스트에서 완료된 판(`판 N 종료` / `판 N 마무리` / `판 1 (...)`)의 정량 지표를 추출한다.
/// 같은 판 번호가 여러 줄(예: `판 4 상점 중단` → `판 4 마무리`)이면 가장 마지막 완료 줄로 병합한다.
pub fn parse_journal_runs(journal_text: &str) -> Vec<RunMetrics> {
    let mut by_run: BTreeMap<u32, RunMetrics> = BTreeMap::new();
    for raw in journal_text.lines().map(str::trim) {
        if raw.is_empty()
            || raw.starts_with('#')
            || raw.starts_with("목표:")
            || raw.starts_with("개발자 메모")
            || raw.starts_with("정정(")
            || raw.starts_with('-')
        {
            continue;
        }
        let Some(rest) = raw.strip_prefix("판 ") else {
            continue;
        };
        let Some(run_number) = parse_leading_u32(rest) else {
            continue;
        };
        // 시작/진행중/중단 줄은 완료된 판이 아니므로 제외한다.
        let header: String = rest.chars().take(28).collect();
        if header.contains("시작") || header.contains("중단") || header.contains("진행:") {
            continue;
        }
        let is_completed = header.contains("종료")
            || header.contains("마무리")
            || raw.contains("최종 Lv")
            || raw.contains("BP 0");
        if !is_completed {
            continue;
        }

        let metrics = RunMetrics {
            run_number,
            final_level: extract_player_level(raw),
            gold: extract_run_gold(raw),
            losses: extract_losses(raw),
            defeated_bosses: extract_defeated_bosses(raw),
            had_purchase_or_unlock: detect_purchase_or_unlock(raw),
            raw_line: raw.to_owned(),
        };
        by_run.insert(run_number, metrics);
    }
    by_run.into_values().collect()
}

/// 최근 판들과 세션 요약에서 정량 기준선(BaselineMetrics)을 계산한다.
pub fn compute_baseline(
    runs: &[RunMetrics],
    all_runs: &[RunMetrics],
    sessions: &[SessionDigest],
) -> BaselineMetrics {
    let levels: Vec<u64> = runs.iter().filter_map(|r| r.final_level).collect();
    let golds: Vec<u64> = runs.iter().filter_map(|r| r.gold).collect();
    let losses: Vec<u32> = runs.iter().filter_map(|r| r.losses).collect();
    let avg_level = if levels.is_empty() {
        0.0
    } else {
        levels.iter().sum::<u64>() as f64 / levels.len() as f64
    };
    let max_level = levels.iter().copied().max().unwrap_or(0);
    let all_time_max_level = all_runs
        .iter()
        .filter_map(|r| r.final_level)
        .max()
        .unwrap_or(max_level);
    let avg_gold = if golds.is_empty() {
        0.0
    } else {
        golds.iter().sum::<u64>() as f64 / golds.len() as f64
    };
    let avg_losses = if losses.is_empty() {
        0.0
    } else {
        losses.iter().sum::<u32>() as f64 / losses.len() as f64
    };
    let purchase_runs = runs.iter().filter(|r| r.had_purchase_or_unlock).count();
    let bosses: BTreeSet<u32> = all_runs
        .iter()
        .flat_map(|r| r.defeated_bosses.iter().copied())
        .collect();
    let latest_run_number = runs.iter().map(|r| r.run_number).max().unwrap_or(0);

    let non_transient: Vec<&SessionDigest> = sessions.iter().filter(|s| !s.is_transient).collect();
    let nav_calls: u32 = non_transient.iter().map(|s| s.nav_calls).sum();
    let nav_timeouts: u32 = non_transient.iter().map(|s| s.nav_timeouts).sum();
    let nav_bp_spent: u32 = non_transient.iter().map(|s| s.nav_bp_spent).sum();
    let nav_timeout_rate = if nav_calls == 0 {
        0.0
    } else {
        f64::from(nav_timeouts) / f64::from(nav_calls)
    };

    BaselineMetrics {
        sample_runs: runs.len(),
        latest_run_number,
        avg_level,
        max_level,
        all_time_max_level,
        avg_gold,
        purchase_runs,
        bosses_defeated: bosses.into_iter().collect(),
        avg_losses,
        nav_calls,
        nav_timeouts,
        nav_timeout_rate,
        nav_bp_spent,
    }
}

/// 성장 정체(Plateau) 감지:
/// 최근 `PLATEAU_WINDOW_RUNS`(4)판 연속으로:
/// 1) 역대 최고 레벨을 경신하지 못했고,
/// 2) 이전에 깨지 못한 신규 보스를 격파하지 못했으며,
/// 3) 장비/보석 구매나 슬롯 해금이 1건도 없었을 때 트리거한다.
pub fn detect_growth_plateau(
    schedule_id: &str,
    recent_digests: &[SessionDigest],
    journal_text: &str,
) -> Option<DetectedIncident> {
    let all_runs = parse_journal_runs(journal_text);
    if all_runs.len() < PLATEAU_WINDOW_RUNS {
        return None;
    }
    let split_idx = all_runs.len() - PLATEAU_WINDOW_RUNS;
    let prior = &all_runs[..split_idx];
    let window = &all_runs[split_idx..];

    let max_level_before = prior
        .iter()
        .filter_map(|r| r.final_level)
        .max()
        .unwrap_or(0);
    let bosses_before: BTreeSet<u32> = prior
        .iter()
        .flat_map(|r| r.defeated_bosses.iter().copied())
        .collect();

    // 오탐 방지 1: 최근 창 안에서 역대 최고 레벨을 경신했으면 정상 성장 중.
    let window_max_level = window
        .iter()
        .filter_map(|r| r.final_level)
        .max()
        .unwrap_or(0);
    if max_level_before > 0 && window_max_level > max_level_before {
        return None;
    }
    // 이전 기록이 없는 극초반(총 4판뿐)인데 마지막 판이 창 내 최고치를 15% 이상 경신 중이면 정상 성장.
    if max_level_before == 0 {
        let earlier_max = window[..window.len() - 1]
            .iter()
            .filter_map(|r| r.final_level)
            .max()
            .unwrap_or(0);
        let last_lv = window.last().and_then(|r| r.final_level).unwrap_or(0);
        if earlier_max == 0 || (last_lv as f64) > (earlier_max as f64) * 1.15 {
            return None;
        }
    }

    // 오탐 방지 2: 최근 창 안에서 새로운 보스를 격파했으면 정상 성장 중.
    let has_new_boss = window
        .iter()
        .flat_map(|r| r.defeated_bosses.iter())
        .any(|b| !bosses_before.contains(b));
    if has_new_boss {
        return None;
    }

    // 오탐 방지 3: 최근 창 안에서 장비/보석 구매 또는 슬롯 해금이 있었으면 정상 성장 중.
    if window.iter().any(|r| r.had_purchase_or_unlock) {
        return None;
    }

    let baseline = compute_baseline(window, &all_runs, recent_digests);
    let highest_boss = baseline
        .bosses_defeated
        .iter()
        .copied()
        .max()
        .map_or_else(|| "none".to_owned(), |b| format!("b{b}"));
    let first_run = window.first().map_or(0, |r| r.run_number);
    let last_run = window.last().map_or(0, |r| r.run_number);

    let reason = format!(
        "성장 정체 감지(판 {first_run}~{last_run}, {PLATEAU_WINDOW_RUNS}판 연속): \
         최고 레벨 미경신(역대 Lv {}, 최근 평균 Lv {:.0}), 신규 보스 미격파(누적 {:?}), \
         평균 {:.0}G / 구매·해금 0건",
        baseline.all_time_max_level,
        baseline.avg_level,
        baseline.bosses_defeated,
        baseline.avg_gold,
    );

    Some(DetectedIncident {
        incident_key: format!(
            "schedule:{schedule_id}:plateau:lv{}_{highest_boss}",
            baseline.all_time_max_level
        ),
        schedule_id: schedule_id.to_owned(),
        category: IncidentCategory::Plateau,
        reason,
        failing_tool: None,
        sample_errors: window.iter().map(|r| r.raw_line.clone()).collect(),
        session_ids: recent_digests
            .iter()
            .filter(|d| !d.is_transient)
            .take(PLATEAU_WINDOW_RUNS)
            .map(|d| d.session_id.clone())
            .collect(),
        baseline: Some(baseline),
    })
}

/// 이동/보스 시간 초과 비율이 과다한 시스템 병목을 감지한다.
pub fn detect_nav_bottleneck(
    schedule_id: &str,
    recent_digests: &[SessionDigest],
    journal_text: &str,
) -> Option<DetectedIncident> {
    let recent: Vec<&SessionDigest> = recent_digests
        .iter()
        .filter(|d| !d.is_transient)
        .take(PLATEAU_WINDOW_RUNS)
        .collect();
    if recent.len() < 2 {
        return None;
    }
    let nav_calls: u32 = recent.iter().map(|d| d.nav_calls).sum();
    let nav_timeouts: u32 = recent.iter().map(|d| d.nav_timeouts).sum();
    if nav_calls < NAV_BOTTLENECK_MIN_CALLS {
        return None;
    }
    let ratio = f64::from(nav_timeouts) / f64::from(nav_calls);
    if ratio < NAV_BOTTLENECK_TIMEOUT_RATIO {
        return None;
    }

    let all_runs = parse_journal_runs(journal_text);
    let window_start = all_runs.len().saturating_sub(PLATEAU_WINDOW_RUNS);
    let baseline = compute_baseline(&all_runs[window_start..], &all_runs, recent_digests);

    Some(DetectedIncident {
        incident_key: format!("schedule:{schedule_id}:bottleneck:nav_timeout"),
        schedule_id: schedule_id.to_owned(),
        category: IncidentCategory::Bottleneck,
        reason: format!(
            "이동/보스 도구 병목 감지: 최근 {}개 세션에서 `irpg_goto`/`irpg_boss` {nav_calls}회 중 {nav_timeouts}회 시간 초과·실패({:.0}%)",
            recent.len(),
            ratio * 100.0
        ),
        failing_tool: Some("irpg_goto".into()),
        sample_errors: recent
            .iter()
            .flat_map(|d| d.tool_errors.iter().map(|(t, m)| format!("{t}: {m}")))
            .take(6)
            .collect(),
        session_ids: recent.iter().map(|d| d.session_id.clone()).collect(),
        baseline: Some(baseline),
    })
}

/// 최근 판들에서 2패 이상 반복 패배하는 전략·경로 병목을 감지한다.
pub fn detect_repeated_defeats(
    schedule_id: &str,
    recent_digests: &[SessionDigest],
    journal_text: &str,
) -> Option<DetectedIncident> {
    let all_runs = parse_journal_runs(journal_text);
    if all_runs.len() < PLATEAU_WINDOW_RUNS {
        return None;
    }
    let window = &all_runs[all_runs.len() - PLATEAU_WINDOW_RUNS..];
    let high_loss_runs: Vec<&RunMetrics> = window
        .iter()
        .filter(|r| r.losses.unwrap_or(0) >= REPEATED_DEFEAT_MIN_LOSSES)
        .collect();
    if high_loss_runs.len() < REPEATED_DEFEAT_RUN_COUNT {
        return None;
    }
    // 오탐 방지: 최근 창에서 구매·해금이나 최고 레벨 경신이 활발하다면(의도된 리스크 플레이) 제외
    if window.iter().any(|r| r.had_purchase_or_unlock) {
        return None;
    }

    let baseline = compute_baseline(window, &all_runs, recent_digests);
    let first_run = window.first().map_or(0, |r| r.run_number);
    let last_run = window.last().map_or(0, |r| r.run_number);
    Some(DetectedIncident {
        incident_key: format!("schedule:{schedule_id}:bottleneck:repeated_defeats"),
        schedule_id: schedule_id.to_owned(),
        category: IncidentCategory::Bottleneck,
        reason: format!(
            "반복 패배 병목 감지(판 {first_run}~{last_run}): 최근 {PLATEAU_WINDOW_RUNS}판 중 {}판이 {REPEATED_DEFEAT_MIN_LOSSES}패 이상(평균 {:.1}패)",
            high_loss_runs.len(),
            baseline.avg_losses
        ),
        failing_tool: None,
        sample_errors: high_loss_runs.iter().map(|r| r.raw_line.clone()).collect(),
        session_ids: recent_digests
            .iter()
            .filter(|d| !d.is_transient)
            .take(PLATEAU_WINDOW_RUNS)
            .map(|d| d.session_id.clone())
            .collect(),
        baseline: Some(baseline),
    })
}

/// 검증 단계에서 단일 완료 세션이 정상 통과했는지(회귀·새 오류 없음) 평가한다.
pub fn is_verification_session_healthy(
    digest: &SessionDigest,
    original_incident_key: &str,
) -> bool {
    is_verification_session_healthy_for(digest, original_incident_key, IncidentCategory::Error)
}

/// 인시던트 분류에 맞춰 단일 완료 세션의 회귀 여부를 평가한다.
/// 정체/병목 개선 검증에서는 정상 완료된 장시간 게임 세션의 일시적 도구 재시도(3회 이하)로
/// 즉각 롤백하지 않고 정량 지표 비교로 판정한다.
pub fn is_verification_session_healthy_for(
    digest: &SessionDigest,
    original_incident_key: &str,
    category: IncidentCategory,
) -> bool {
    if digest.is_transient {
        // 일시적 기기 미연결은 검증 실패(롤백)로 보지 않는다 — 호출자가 무시하도록 별도 처리 가능.
        return true;
    }
    if digest.turn_reason.as_deref() != Some("completed") {
        return false;
    }
    if !digest.turn_errors.is_empty() {
        return false;
    }
    if let Some(sig) = &digest.failure_signature
        && original_incident_key.ends_with(sig)
    {
        return false;
    }
    let max_recoverable_errors = if category.requires_quantitative_verification() {
        3
    } else {
        1
    };
    digest.tool_errors.len() <= max_recoverable_errors
}

/// 정체/병목 개선 후의 정량 지표를 개선 전 `baseline`과 비교해 확정/롤백을 판정한다.
pub fn evaluate_quantitative_improvement(
    category: IncidentCategory,
    baseline: &BaselineMetrics,
    after: &BaselineMetrics,
    target_runs: usize,
) -> QuantitativeVerdict {
    if after.sample_runs < target_runs && category != IncidentCategory::Bottleneck {
        return QuantitativeVerdict::NotEnoughRuns;
    }

    let bosses_before: BTreeSet<u32> = baseline.bosses_defeated.iter().copied().collect();
    let new_bosses: Vec<u32> = after
        .bosses_defeated
        .iter()
        .copied()
        .filter(|b| !bosses_before.contains(b))
        .collect();

    let mut wins: Vec<String> = Vec::new();
    if after.max_level > baseline.all_time_max_level && baseline.all_time_max_level > 0 {
        wins.push(format!(
            "역대 최고 레벨 경신(Lv {} → Lv {})",
            baseline.all_time_max_level, after.max_level
        ));
    } else if baseline.avg_level > 0.0 && after.avg_level >= baseline.avg_level * 1.15 {
        wins.push(format!(
            "평균 레벨 +15% 이상 상승({:.0} → {:.0})",
            baseline.avg_level, after.avg_level
        ));
    }
    if baseline.avg_gold > 0.0 && after.avg_gold >= baseline.avg_gold * 1.20 {
        wins.push(format!(
            "평균 골드 +20% 이상 상승({:.0}G → {:.0}G)",
            baseline.avg_gold, after.avg_gold
        ));
    }
    if after.purchase_runs > 0 {
        wins.push(format!(
            "장비 구매/슬롯 해금 {}회 발생",
            after.purchase_runs
        ));
    }
    if !new_bosses.is_empty() {
        wins.push(format!("신규 보스 격파({new_bosses:?})"));
    }
    if category == IncidentCategory::Bottleneck
        && baseline.nav_timeout_rate > 0.0
        && after.nav_timeout_rate <= baseline.nav_timeout_rate * 0.70
        && (baseline.avg_level == 0.0 || after.avg_level >= baseline.avg_level * 0.85)
    {
        wins.push(format!(
            "이동 시간 초과율 감소({:.0}% → {:.0}%)",
            baseline.nav_timeout_rate * 100.0,
            after.nav_timeout_rate * 100.0
        ));
    }
    if category == IncidentCategory::Bottleneck
        && baseline.avg_losses >= 1.5
        && after.sample_runs >= target_runs
        && after.avg_losses <= baseline.avg_losses * 0.55
    {
        wins.push(format!(
            "평균 패배 감소({:.1}패 → {:.1}패)",
            baseline.avg_losses, after.avg_losses
        ));
    }

    if !wins.is_empty() {
        return QuantitativeVerdict::Improved {
            summary: format!("정량 검증 통과: {}", wins.join(", ")),
        };
    }

    if after.sample_runs < target_runs {
        return QuantitativeVerdict::NotEnoughRuns;
    }

    QuantitativeVerdict::Regressed {
        summary: format!(
            "정량 개선 미확인({}판 비교): 평균 Lv {:.0}→{:.0}, 평균 골드 {:.0}G→{:.0}G, 구매 {}건, 이동 초과율 {:.0}%→{:.0}%",
            after.sample_runs,
            baseline.avg_level,
            after.avg_level,
            baseline.avg_gold,
            after.avg_gold,
            after.purchase_runs,
            baseline.nav_timeout_rate * 100.0,
            after.nav_timeout_rate * 100.0
        ),
    }
}

fn detect_journal_stall(journal_text: &str) -> Option<(String, Vec<String>)> {
    let entries: Vec<String> = journal_text
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with('#')
                && !line.starts_with("목표:")
                && !line.starts_with("개발자 메모")
                && !line.starts_with("정정(")
        })
        .map(str::to_owned)
        .collect();
    if entries.len() < FAILURE_STREAK_THRESHOLD {
        return None;
    }
    let tail = &entries[entries.len() - FAILURE_STREAK_THRESHOLD..];
    let is_stall_entry = |line: &str| {
        !is_transient_text(line)
            && (line.contains("중단")
                || line.contains("실패")
                || line.contains("시간 초과")
                || line.contains("미진입"))
            && !line.contains("시작:")
    };
    if !tail.iter().all(|line| is_stall_entry(line)) {
        return None;
    }
    let combined = tail.join(" ");
    let cause = if combined.contains("irpg_new_run") || combined.contains("캐릭터 선택") {
        "new_run_character_select"
    } else if combined.contains("irpg_shop") || combined.contains("상점") {
        "shop_stall"
    } else if combined.contains("irpg_goto") || combined.contains("이동") {
        "goto_stall"
    } else if combined.contains("irpg_boss") {
        "boss_stall"
    } else if combined.contains("알 수 없") {
        "unknown_screen"
    } else {
        "generic_stall"
    };
    Some((cause.to_owned(), tail.to_vec()))
}

fn is_nav_tool(name: &str) -> bool {
    matches!(name, "irpg_goto" | "irpg_boss" | "irpg_move")
}

fn is_timeout_summary(summary: &str) -> bool {
    let lower = summary.to_ascii_lowercase();
    summary.contains("시간 한도")
        || summary.contains("시간 초과")
        || summary.contains("도달하지 못")
        || lower.contains("timeout")
}

/// 도구 요약 문자열에서 `BP 25 -> 19` 또는 `BP 25→19` 형태의 BP 소모량을 추정한다.
fn extract_bp_spent(summary: &str) -> u32 {
    let mut best = 0u32;
    for marker in ["BP ", "BP:"] {
        let mut cursor = summary;
        while let Some(idx) = cursor.find(marker) {
            let after = &cursor[idx + marker.len()..];
            if let Some(before_bp) = parse_leading_u32(after) {
                let rest = after.trim_start_matches(|c: char| c.is_ascii_digit() || c == ',');
                let trimmed = rest.trim_start();
                let arrow_rest = trimmed
                    .strip_prefix("->")
                    .or_else(|| trimmed.strip_prefix('→'));
                if let Some(after_arrow) = arrow_rest
                    && let Some(after_bp) = parse_leading_u32(after_arrow.trim_start())
                {
                    best = best.max(before_bp.saturating_sub(after_bp));
                }
            }
            cursor = after;
        }
    }
    best
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    let digits: String = s
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == ',')
        .filter(char::is_ascii_digit)
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn parse_leading_u64(s: &str) -> Option<u64> {
    let digits: String = s
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == ',')
        .filter(char::is_ascii_digit)
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u64>().ok()
    }
}

/// 저널 한 줄에서 플레이어 최종 레벨(`Lv 1082`, `레벨 약 546`)을 추출한다.
/// 지역 레벨(`LV 710`, `적정 LV 300`)은 대문자 `LV`이므로 제외한다.
fn extract_player_level(line: &str) -> Option<u64> {
    for token in ["Lv ", "최종 레벨 약 ", "최종 레벨 ", "레벨 약 "] {
        if let Some(idx) = line.find(token) {
            let after = &line[idx + token.len()..];
            if let Some(lv) = parse_leading_u64(after.trim_start()) {
                return Some(lv);
            }
        }
    }
    None
}

/// 저널 한 줄에서 해당 판의 획득 골드를 추출한다(`총 32430G`, `33200G` 등).
/// 괄호 안에 적힌 목표 가격(`(4만G)`, `(30000G)`)보다 판 결과 앞부분의 골드를 우선한다.
fn extract_run_gold(line: &str) -> Option<u64> {
    // 1) `총 32430G` 패턴이 가장 정확하다.
    if let Some(idx) = line.find("총 ") {
        let after = &line[idx + "총 ".len()..];
        if let Some(gold) = parse_gold_token(after) {
            return Some(gold);
        }
    }
    // 2) 첫 문장(마침표 전)에서 `12345G` 패턴을 찾는다.
    let first_sentence = line.split('.').next().unwrap_or(line);
    for token in first_sentence.split(|c: char| c.is_whitespace() || c == ',' || c == '·') {
        let clean = token.trim_matches(|c: char| c == '(' || c == ')' || c == '[' || c == ']');
        if let Some(gold) = parse_gold_token(clean) {
            return Some(gold);
        }
    }
    None
}

fn parse_gold_token(token: &str) -> Option<u64> {
    let stripped = token.strip_suffix('G')?;
    if stripped.is_empty() {
        return None;
    }
    if let Some(man) = stripped.strip_suffix('만') {
        let val = man.replace(',', "").parse::<f64>().ok()?;
        return Some((val * 10_000.0) as u64);
    }
    parse_leading_u64(stripped)
}

fn extract_losses(line: &str) -> Option<u32> {
    // `1패`, `0패`, `사망 2`, `2패`
    let first_sentence = line.split('.').next().unwrap_or(line);
    if let Some(idx) = first_sentence.find("사망 ") {
        let after = &first_sentence[idx + "사망 ".len()..];
        if let Some(n) = parse_leading_u32(after) {
            return Some(n);
        }
    }
    let chars: Vec<char> = first_sentence.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '패' && i > 0 {
            let mut j = i;
            while j > 0 && chars[j - 1].is_ascii_digit() {
                j -= 1;
            }
            if j < i {
                let num_str: String = chars[j..i].iter().collect();
                if let Ok(n) = num_str.parse::<u32>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// `보스 N 격파`만 추출한다 (`보스 격파 0`, `보스 0마리`, `보스 처치 없음`, `다음 판은 ... 보스 1` 제외).
fn extract_defeated_bosses(line: &str) -> Vec<u32> {
    // 목표/계획 문장(`다음 판은 ...`) 이후는 실제 격파 기록이 아니므로 제외한다.
    let factual = line.split("다음 판").next().unwrap_or(line);
    let mut bosses = BTreeSet::new();
    let mut cursor = factual;
    while let Some(idx) = cursor.find("보스 ") {
        let after = &cursor[idx + "보스 ".len()..];
        if let Some(num) = parse_leading_u32(after) {
            let rest = after.trim_start_matches(|c: char| c.is_ascii_digit());
            if rest.trim_start().starts_with("격파") {
                bosses.insert(num);
            }
        }
        cursor = after;
    }
    bosses.into_iter().collect()
}

/// 해당 판에서 실제 장비/보석 구매 또는 슬롯 해금이 있었는지 판별한다.
fn detect_purchase_or_unlock(line: &str) -> bool {
    let factual = line.split("다음 판").next().unwrap_or(line);
    // 명시적 비구매 문구가 있으면(그리고 별도 구매/해금 완료가 없으면) false
    let has_unlock = factual.contains("해금")
        && !factual.contains("해금 목표")
        && !factual.contains("해금 불가")
        && !factual.contains("미해금");
    if has_unlock {
        return true;
    }
    // `구매`가 포함되어 있되 `구매 없음`, `구매 없이`, `구매 불가`, `구매 실패`만 있는 경우 제외
    for sentence in factual.split('.') {
        if !sentence.contains("구매") {
            continue;
        }
        let negative = sentence.contains("구매 없음")
            || sentence.contains("구매 없이")
            || sentence.contains("구매 불가")
            || sentence.contains("구매 실패")
            || sentence.contains("구매 목표");
        if !negative {
            return true;
        }
    }
    false
}

fn guess_tool_from_text(text: &str) -> Option<String> {
    for tool in [
        "irpg_new_run",
        "irpg_shop",
        "irpg_goto",
        "irpg_boss",
        "irpg_fight",
        "irpg_allocate",
        "irpg_status",
    ] {
        if text.contains(tool) {
            return Some(tool.to_owned());
        }
    }
    None
}

pub fn is_transient_text(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    TRANSIENT_ERROR_PATTERNS
        .iter()
        .any(|pat| lowered.contains(pat))
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .take(180)
        .collect()
}

fn normalize_error_bucket(msg: &str) -> String {
    if msg.contains("새 판을 시작하지 못했습니다") || msg.contains("캐릭터 선택") {
        "new_run_failed".into()
    } else if msg.contains("장비 화면을 열지 못했습니다") || msg.contains("목록") {
        "shop_failed".into()
    } else if msg.contains("스테이터스") {
        "stats_failed".into()
    } else if msg.contains("지도 화면이 아니라") {
        "not_on_map".into()
    } else if msg.contains("알 수 없") {
        "unknown_screen".into()
    } else if msg.contains("시간 한도") || msg.contains("시간 초과") {
        "timeout".into()
    } else {
        let key: String = msg
            .chars()
            .filter(|c| c.is_ascii_alphabetic() || ('가'..='힣').contains(c))
            .take(24)
            .collect();
        if key.is_empty() { "error".into() } else { key }
    }
}

#[cfg(test)]
mod tests {
    use domain::ids::ToolCallId;

    use super::*;

    fn tool_err_session(id: &str, tool: &str, err: &str) -> SessionDigest {
        let events = vec![
            SessionEvent {
                seq: 1,
                at_ms: Some(1_000),
                event: AgentEvent::ToolCallStarted {
                    id: ToolCallId::new("c1"),
                    name: tool.into(),
                },
            },
            SessionEvent {
                seq: 2,
                at_ms: Some(5_000),
                event: AgentEvent::ToolCallFinished {
                    id: ToolCallId::new("c1"),
                    summary: err.into(),
                    is_error: true,
                    size: None,
                },
            },
            SessionEvent {
                seq: 3,
                at_ms: Some(5_500),
                event: AgentEvent::TurnFinished {
                    reason: TurnEndReason::Completed,
                },
            },
        ];
        digest_session(id, &events)
    }

    fn nav_session(id: &str, calls: &[(&str, &str, bool)]) -> SessionDigest {
        let mut events = Vec::new();
        let mut seq = 1u64;
        let mut t = 1_000u64;
        for (idx, (tool, summary, is_err)) in calls.iter().enumerate() {
            let cid = ToolCallId::new(format!("c{idx}"));
            events.push(SessionEvent {
                seq,
                at_ms: Some(t),
                event: AgentEvent::ToolCallStarted {
                    id: cid.clone(),
                    name: (*tool).into(),
                },
            });
            seq += 1;
            t += 15_000;
            events.push(SessionEvent {
                seq,
                at_ms: Some(t),
                event: AgentEvent::ToolCallFinished {
                    id: cid,
                    summary: (*summary).into(),
                    is_error: *is_err,
                    size: None,
                },
            });
            seq += 1;
        }
        events.push(SessionEvent {
            seq,
            at_ms: Some(t + 500),
            event: AgentEvent::TurnFinished {
                reason: TurnEndReason::Completed,
            },
        });
        digest_session(id, &events)
    }

    #[test]
    fn detects_three_consecutive_same_tool_failures() {
        let digests = vec![
            tool_err_session(
                "s3",
                "irpg_new_run",
                "이 화면에서 새 판을 시작하지 못했습니다.",
            ),
            tool_err_session(
                "s2",
                "irpg_new_run",
                "이 화면에서 새 판을 시작하지 못했습니다.",
            ),
            tool_err_session(
                "s1",
                "irpg_new_run",
                "이 화면에서 새 판을 시작하지 못했습니다.",
            ),
        ];
        let inc = detect_incident("sched-1", &digests, "").unwrap();
        assert_eq!(inc.category, IncidentCategory::Error);
        assert_eq!(
            inc.incident_key,
            "schedule:sched-1:tool:irpg_new_run:new_run_failed"
        );
        assert_eq!(inc.failing_tool.as_deref(), Some("irpg_new_run"));
    }

    #[test]
    fn ignores_transient_device_offline_errors() {
        let digests = vec![
            tool_err_session("s3", "irpg_status", "안드로이드 기기가 연결되지 않았습니다"),
            tool_err_session("s2", "irpg_status", "no android device connected"),
            tool_err_session("s1", "irpg_status", "device offline"),
        ];
        assert!(detect_incident("sched-1", &digests, "").is_none());
    }

    #[test]
    fn detects_journal_stall_from_real_run30_entries() {
        let journal = "\
# Inflation RPG 진행 기록
판 30 종료: Lv 831, BP 0, 1패, 32전, 보스 0 격파, 총 22450G. 다음 판 시작.
판 30 종료 후 새 판 시작 중단: irpg_new_run이 캐릭터 선택 화면에서 시간 초과. 새 판 지도 미진입.
판 30 종료 후 새 판 시작 중단 지속: 캐릭터 선택 화면에서 irpg_new_run이 시간 초과해 지도 진입 실패.
판 30 종료 후 진행 중단: 캐릭터 선택 화면에서 irpg_new_run 재시도 실패. 새 판 지도 미진입.";
        let inc = detect_incident("sched-1", &[], journal).unwrap();
        assert_eq!(inc.category, IncidentCategory::Stall);
        assert_eq!(
            inc.incident_key,
            "schedule:sched-1:journal_stall:new_run_character_select"
        );
    }

    #[test]
    fn detects_growth_plateau_on_real_runs_35_to_38() {
        let journal = "\
# Inflation RPG 진행 기록
판 28 종료: Lv 1207, BP 0, 0패, 31전, 보스 처치 0, 18250G. 역대 최고 Lv 1207 달성. 구매 없음.
판 34 종료: Lv 798, BP 0, 0패, 34전, 보스 0 격파, 총 31800G. 액세서리 3번 슬롯(30000G) 해금 후 EXP Gem 장착.
판 35 종료: Lv 1082, BP 0, 0패, 31전, 보스 격파 0, 총 32430G. 구매 없음. 다음 판은 보스 1 공략 목표.
판 36 종료: Lv 784, BP 0, 1패, 32전, 보스 0 격파, 총 33200G. 골드 부족으로 구매 없음. 다음 판은 8만G 목표.
판 37 종료: Lv 728, BP 0, 1패, 32전, 보스 0 격파, 총 20900G. 저가품 품절로 구매 없음.
판 38 종료: Lv 815, BP 0, 1패, 32전, 보스 0 격파, 총 26500G. 저가품 품절로 구매 없음.";
        let runs = parse_journal_runs(journal);
        assert_eq!(runs.len(), 6);
        assert!(runs[1].had_purchase_or_unlock); // 판 34 슬롯 해금
        assert!(!runs[2].had_purchase_or_unlock); // 판 35 구매 없음
        assert_eq!(runs[2].defeated_bosses, Vec::<u32>::new()); // 보스 격파 0
        assert_eq!(runs[3].defeated_bosses, vec![0]); // 보스 0 격파

        let inc = detect_incident("sched-1", &[], journal).unwrap();
        assert_eq!(inc.category, IncidentCategory::Plateau);
        assert!(inc.incident_key.contains(":plateau:lv1207_b0"));
        let base = inc.baseline.unwrap();
        assert_eq!(base.sample_runs, 4);
        assert_eq!(base.latest_run_number, 38);
        assert_eq!(base.all_time_max_level, 1207);
        assert_eq!(base.purchase_runs, 0);
    }

    #[test]
    fn no_false_positive_plateau_during_normal_growth() {
        // 판 34에서 슬롯 해금이 최근 4판(34~37)에 포함되어 있으면 정체가 아님!
        let journal_with_purchase = "\
판 28 종료: Lv 1207, BP 0, 0패, 31전, 보스 처치 0, 18250G. 구매 없음.
판 34 종료: Lv 798, BP 0, 0패, 34전, 보스 0 격파, 총 31800G. 액세서리 3번 슬롯(30000G) 해금 후 EXP Gem 장착.
판 35 종료: Lv 1082, BP 0, 0패, 31전, 보스 격파 0, 총 32430G. 구매 없음.
판 36 종료: Lv 784, BP 0, 1패, 32전, 보스 0 격파, 총 33200G. 구매 없음.
판 37 종료: Lv 728, BP 0, 1패, 32전, 보스 0 격파, 총 20900G. 구매 없음.";
        assert!(detect_incident("sched-1", &[], journal_with_purchase).is_none());

        // 최근 4판 중 최고 레벨 경신이 있으면 정체가 아님!
        let journal_new_record = "\
판 28 종료: Lv 1207, BP 0, 0패, 31전, 보스 0 격파, 18250G. 구매 없음.
판 35 종료: Lv 1082, BP 0, 0패, 31전, 보스 0 격파, 총 32430G. 구매 없음.
판 36 종료: Lv 784, BP 0, 1패, 32전, 보스 0 격파, 총 33200G. 구매 없음.
판 37 종료: Lv 728, BP 0, 1패, 32전, 보스 0 격파, 총 20900G. 구매 없음.
판 38 종료: Lv 1450, BP 0, 0패, 33전, 보스 0 격파, 총 35000G. 구매 없음.";
        assert!(detect_incident("sched-1", &[], journal_new_record).is_none());

        // 최근 4판 중 신규 보스(보스 1) 격파가 있으면 정체가 아님!
        let journal_new_boss = "\
판 28 종료: Lv 1207, BP 0, 0패, 31전, 보스 0 격파, 18250G. 구매 없음.
판 35 종료: Lv 1082, BP 0, 0패, 31전, 보스 0 격파, 총 32430G. 구매 없음.
판 36 종료: Lv 784, BP 0, 1패, 32전, 보스 0 격파, 총 33200G. 구매 없음.
판 37 종료: Lv 728, BP 0, 1패, 32전, 보스 0 격파, 총 20900G. 구매 없음.
판 38 종료: Lv 1100, BP 0, 0패, 35전, 보스 1 격파, 총 38000G. 구매 없음.";
        assert!(detect_incident("sched-1", &[], journal_new_boss).is_none());
    }

    #[test]
    fn detects_nav_timeout_bottleneck_and_bp_waste() {
        let s1 = nav_session(
            "s1",
            &[
                ("irpg_goto", "이동 시간 한도 초과 (BP 26 -> 20)", false),
                ("irpg_boss", "보스 0 도달하지 못함 (BP 20 -> 15)", false),
                ("irpg_goto", "도착 LV 172 (BP 31 -> 30)", false),
            ],
        );
        let s2 = nav_session(
            "s2",
            &[
                ("irpg_goto", "이동 시간 초과 (BP 24 -> 18)", false),
                ("irpg_goto", "도착 LV 470 (BP 28 -> 26)", false),
                ("irpg_boss", "시간 한도 초과", false),
            ],
        );
        assert_eq!(s1.nav_bp_spent, 12);
        let inc = detect_incident("sched-1", &[s1, s2], "").unwrap();
        assert_eq!(inc.category, IncidentCategory::Bottleneck);
        assert_eq!(inc.incident_key, "schedule:sched-1:bottleneck:nav_timeout");
    }

    #[test]
    fn evaluates_quantitative_improvement_and_regression() {
        let base = BaselineMetrics {
            sample_runs: 4,
            latest_run_number: 38,
            avg_level: 850.0,
            max_level: 1082,
            all_time_max_level: 1207,
            avg_gold: 28_000.0,
            purchase_runs: 0,
            bosses_defeated: vec![0],
            avg_losses: 0.75,
            nav_calls: 10,
            nav_timeouts: 2,
            nav_timeout_rate: 0.2,
            nav_bp_spent: 18,
        };
        let improved = BaselineMetrics {
            sample_runs: 2,
            latest_run_number: 40,
            avg_level: 950.0,
            max_level: 1120,
            all_time_max_level: 1207,
            avg_gold: 46_000.0,
            purchase_runs: 1,
            bosses_defeated: vec![0],
            avg_losses: 0.5,
            nav_calls: 6,
            nav_timeouts: 0,
            nav_timeout_rate: 0.0,
            nav_bp_spent: 4,
        };
        assert!(matches!(
            evaluate_quantitative_improvement(IncidentCategory::Plateau, &base, &improved, 2),
            QuantitativeVerdict::Improved { .. }
        ));

        let flat = BaselineMetrics {
            sample_runs: 2,
            latest_run_number: 40,
            avg_level: 800.0,
            max_level: 850,
            all_time_max_level: 1207,
            avg_gold: 25_000.0,
            purchase_runs: 0,
            bosses_defeated: vec![0],
            avg_losses: 1.0,
            nav_calls: 6,
            nav_timeouts: 2,
            nav_timeout_rate: 0.33,
            nav_bp_spent: 16,
        };
        assert!(matches!(
            evaluate_quantitative_improvement(IncidentCategory::Plateau, &base, &flat, 2),
            QuantitativeVerdict::Regressed { .. }
        ));
    }
}
