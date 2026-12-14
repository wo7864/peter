//! 가계부 대화의 턴 준비. 보고 있는 달의 요약을 모델 입력에 미리 붙이고, 긴 대화는 백엔드 CLI 대화만 새로 연다.
//! 화면에 보이는 기록(세션 이벤트)은 그대로 이어진다.

use domain::event::{AgentEvent, SessionEvent};

use crate::{
    conversation::{Preface, Refresh, TurnOptions},
    knowledge::estimate_tokens,
    projects::{tail_chars, transcript},
};

/// 오래 쉬었으면 CLI 대화를 새로 연다. 캐시(약 1시간)가 아직 따뜻하지만, 가계부는 한 번 묻고 한참 뒤에 다시 묻는 일이 많다.
const IDLE_MS: u64 = 30 * 60 * 1000;
/// CLI 대화에서 이 턴 수에 이르면 새로 연다. 쌓인 기록을 매 모델 단계마다 다시 읽는 비용이 턴마다 불어난다.
const MAX_TURNS: u64 = 8;
/// 새 대화 머리말에 넣는 최근 대화의 최대 글자 수(한글은 글자 하나가 대략 토큰 하나).
const RECAP_CHARS: usize = 1500;

/// 가계부 맥락 공급자. 앱이 가계부 저장소로 구현한다.
pub trait LedgerContext: Send + Sync {
    /// 그 달 요약 글(합계·분류별·지난달 비교·사용자 정보). 없으면 붙이지 않는다.
    fn month_note(&self, month: &str) -> Option<String>;
}

/// 메시지 맨 앞 `[화면: YYYY-MM …]` 줄의 달.
pub(crate) fn screen_month(text: &str) -> Option<&str> {
    let month = text.strip_prefix("[화면: ")?.get(..7)?;
    let bytes = month.as_bytes();
    let shaped = bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..].iter().all(u8::is_ascii_digit);
    shaped.then_some(month)
}

/// 모델에 보낼 글(화면 달 요약을 덧붙인다)과 실행 설정(CLI 대화를 새로 열 조건과 머리말).
pub(crate) fn prepare(
    context: Option<&dyn LedgerContext>,
    text: &str,
    events: &[SessionEvent],
) -> (String, TurnOptions) {
    let note = context
        .zip(screen_month(text))
        .and_then(|(context, month)| context.month_note(month));
    let model_text = match note {
        Some(note) => format!(
            "{text}\n\n<month-summary>\n미리 읽어 둔 {} 요약이다(이 메시지 시점). 이 달 질문은 이것으로 답하고, 다른 달이거나 요약 카드가 필요할 때만 summary를 부른다.\n{}</month-summary>",
            screen_month(text).unwrap_or_default(),
            note.replace("</", "‹/")
        ),
        None => text.to_owned(),
    };
    let recap = recap(events);
    let options = TurnOptions {
        refresh: Some(Refresh {
            idle_ms: IDLE_MS,
            max_context_tokens: 0,
            max_turns: MAX_TURNS,
            preface: Preface::lazy(move || recap.clone()),
        }),
        ..TurnOptions::default()
    };
    (model_text, options)
}

/// 새 CLI 대화 머리말: 최근 대화(화면 줄·카드 블록·도구 결과는 뺀다).
fn recap(events: &[SessionEvent]) -> String {
    let mut text = transcript(events);
    text = strip_cards(&text);
    let recent = tail_chars(&text, RECAP_CHARS);
    format!(
        "<recent-conversation>\n이전 대화가 길어졌거나 오래 쉬어 새 대화로 이어 간다. 아래는 최근 대화다(카드·도구 결과는 생략, 약 {}토큰). 사용자의 목표·수입·결정은 사용자 정보(profile)에 있다. 지난 대화에서 나왔는데 profile에 없는 것이 분명하면 이번 답 전에 `ledger_write`로 profile에 저장한다.\n\n{}</recent-conversation>",
        estimate_tokens(&recent),
        recent.replace("</", "‹/")
    )
}

/// `[화면: …]` 줄과 ```a2ui 블록을 지운다.
fn strip_cards(text: &str) -> String {
    let mut out = String::new();
    let mut card = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if card {
            card = !trimmed.starts_with("```");
            continue;
        }
        if trimmed.starts_with("```a2ui") {
            card = true;
            continue;
        }
        if trimmed.starts_with("[화면: ") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// 마지막 사용자 메시지가 있는지(테스트용 도우미).
#[cfg(test)]
fn has_user(events: &[SessionEvent]) -> bool {
    events
        .iter()
        .any(|entry| matches!(entry.event, AgentEvent::UserMessage { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Note;

    impl LedgerContext for Note {
        fn month_note(&self, month: &str) -> Option<String> {
            Some(format!("{month} 지출 100원\n"))
        }
    }

    fn event(seq: u64, event: AgentEvent) -> SessionEvent {
        SessionEvent {
            seq,
            at_ms: None,
            event,
        }
    }

    #[test]
    fn reads_the_month_from_the_screen_line() {
        assert_eq!(screen_month("[화면: 2026-12, 고른 내역 #ab]\n안녕"), Some("2026-12"));
        assert_eq!(screen_month("[화면: 이번 달]\n안녕"), None);
        assert_eq!(screen_month("그냥 말"), None);
    }

    #[test]
    fn adds_the_month_summary_for_the_model_only() {
        let (text, options) = prepare(Some(&Note), "[화면: 2026-12]\n얼마 썼어?", &[]);
        assert!(text.starts_with("[화면: 2026-12]\n얼마 썼어?"));
        assert!(text.contains("2026-12 지출 100원"));
        let refresh = options.refresh.unwrap();
        assert_eq!((refresh.idle_ms, refresh.max_turns), (IDLE_MS, MAX_TURNS));
        // 화면 줄이 없으면 그대로 보낸다.
        assert_eq!(prepare(Some(&Note), "얼마 썼어?", &[]).0, "얼마 썼어?");
        assert_eq!(prepare(None, "[화면: 2026-12]\n얼마?", &[]).0, "[화면: 2026-12]\n얼마?");
    }

    #[test]
    fn the_recap_keeps_the_conversation_without_cards() {
        let events = vec![
            event(
                1,
                AgentEvent::UserMessage {
                    text: "[화면: 2026-12]\n월 저축 목표는 50만원이야".into(),
                    queued: false,
                    from: None,
                    attachments: Vec::new(),
                },
            ),
            event(
                2,
                AgentEvent::TextDelta {
                    text: "기억할게요.\n```a2ui\n{\"id\":\"root\"}\n```\n".into(),
                },
            ),
            event(
                3,
                AgentEvent::TurnFinished {
                    reason: domain::event::TurnEndReason::Completed,
                },
            ),
        ];
        assert!(has_user(&events));
        let recap = recap(&events);
        assert!(recap.contains("월 저축 목표는 50만원이야"));
        assert!(recap.contains("기억할게요."));
        assert!(!recap.contains("a2ui") && !recap.contains("[화면:"));
    }
}
