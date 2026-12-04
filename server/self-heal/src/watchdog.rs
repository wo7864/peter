//! 실패·정체 감지기(Watchdog): 세션 이벤트·저널을 분석해 반복 오류·정체를 판정한다.

use domain::event::{AgentEvent, SessionEvent, TurnEndReason};
use serde::{Deserialize, Serialize};

/// 연속 실패 판정 임계치(기본 3회).
pub const FAILURE_STREAK_THRESHOLD: usize = 3;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionDigest {
    pub session_id: String,
    pub turn_reason: Option<String>,
    pub tool_errors: Vec<(String, String)>,
    pub turn_errors: Vec<String>,
    pub total_tool_calls: u32,
    pub failure_signature: Option<String>,
    pub is_transient: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedIncident {
    pub incident_key: String,
    pub schedule_id: String,
    pub reason: String,
    pub failing_tool: Option<String>,
    pub sample_errors: Vec<String>,
    pub session_ids: Vec<String>,
}

/// 단일 세션의 이벤트 로그를 요약하고 실패 시그니처를 추출한다.
pub fn digest_session(session_id: &str, events: &[SessionEvent]) -> SessionDigest {
    let mut tool_names: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut tool_errors: Vec<(String, String)> = Vec::new();
    let mut turn_errors: Vec<String> = Vec::new();
    let mut turn_reason: Option<String> = None;
    let mut total_tool_calls = 0u32;

    for entry in events {
        match &entry.event {
            AgentEvent::ToolCallStarted { id, name } => {
                total_tool_calls = total_tool_calls.saturating_add(1);
                tool_names.insert(id.as_str().to_owned(), name.clone());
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
                if *is_error {
                    let name = tool_names
                        .get(id.as_str())
                        .cloned()
                        .unwrap_or_else(|| "unknown_tool".into());
                    tool_errors.push((name, first_line(summary)));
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

    SessionDigest {
        session_id: session_id.to_owned(),
        turn_reason,
        tool_errors,
        turn_errors,
        total_tool_calls,
        failure_signature,
        is_transient,
    }
}

/// 최근 완료된 세션들(최신순)과 저널 원문으로 셀프힐링 트리거 여부를 판정한다.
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
            reason: format!(
                "최근 {FAILURE_STREAK_THRESHOLD}회 연속 동일 실패 발생 (`{first_sig}`)"
            ),
            failing_tool,
            sample_errors,
            session_ids: non_transient.iter().map(|d| d.session_id.clone()).collect(),
        });
    }

    // 2) 저널 정체 기반: 마지막 3개 항목이 연속 중단/실패이고 진전이 없음
    if let Some((cause, entries)) = detect_journal_stall(journal_text) {
        return Some(DetectedIncident {
            incident_key: format!("schedule:{schedule_id}:journal_stall:{cause}"),
            schedule_id: schedule_id.to_owned(),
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
        });
    }

    None
}

/// 검증 단계에서 단일 완료 세션이 정상 통과했는지 평가한다.
pub fn is_verification_session_healthy(
    digest: &SessionDigest,
    original_incident_key: &str,
) -> bool {
    if digest.is_transient {
        // 일시적 기기 미연결은 검증 실패(롤백)로 보지 않는다 — 호출자가 무시하도록 별도 처리 가능.
        return true;
    }
    if digest.turn_reason.as_deref() != Some("completed") {
        return false;
    }
    if let Some(sig) = &digest.failure_signature
        && original_incident_key.ends_with(sig)
    {
        return false;
    }
    // 새로운 도구 오류가 2회 이상 터지면 회귀로 판단.
    digest.tool_errors.len() <= 1 && digest.turn_errors.is_empty()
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
        // 숫자 제거 후 앞 24자로 정규화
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
                at_ms: Some(1),
                event: AgentEvent::ToolCallStarted {
                    id: ToolCallId::new("c1"),
                    name: tool.into(),
                },
            },
            SessionEvent {
                seq: 2,
                at_ms: Some(2),
                event: AgentEvent::ToolCallFinished {
                    id: ToolCallId::new("c1"),
                    summary: err.into(),
                    is_error: true,
                    size: None,
                },
            },
            SessionEvent {
                seq: 3,
                at_ms: Some(3),
                event: AgentEvent::TurnFinished {
                    reason: TurnEndReason::Completed,
                },
            },
        ];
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
        assert_eq!(
            inc.incident_key,
            "schedule:sched-1:journal_stall:new_run_character_select"
        );
    }
}
