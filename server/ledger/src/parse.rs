//! 삼성카드 카카오톡 알림을 OCR로 읽은 줄에서 결제 내역을 뽑는다.
//!
//! 알림 한 건은 대략 `승인`/`취소` 표시, `12,000원 일시불`, `12/13 20:30`, 가맹점, `누적 150,000원`
//! 줄로 이루어진다. 날짜·시각 줄을 기준으로 앞뒤 줄을 묶는다. OCR이 글자를 조금 틀려도 읽도록
//! 구분 문자(`/`·`.`, `:`·`;`)는 느슨하게 받는다.

use regex::Regex;

/// 알림의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Approval,
    Cancel,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Approval => "approval",
            Kind::Cancel => "cancel",
        }
    }
}

/// 알림 한 건에서 읽은 값. 연도는 알림에 없어 저장할 때 붙인다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub merchant: String,
    pub amount: i64,
    pub kind: Kind,
    pub card: Option<String>,
    pub installment: Option<String>,
    pub cumulative: Option<i64>,
}

/// OCR 줄에서 결제 알림을 읽은 결과.
#[derive(Debug, Default)]
pub struct Parse {
    pub items: Vec<Parsed>,
    /// 날짜·시각 줄은 있었지만 금액을 못 찾아 건너뛴 알림 수.
    pub skipped: usize,
}

struct Patterns {
    when: Regex,
    amount: Regex,
    installment: Regex,
    card: Regex,
}

impl Patterns {
    fn new() -> Option<Self> {
        Some(Self {
            when: Regex::new(r"(\d{1,2})\s*[/.]\s*(\d{1,2})\s*(\d{1,2})\s*[^\d\s]?\s*(\d{2})").ok()?,
            amount: Regex::new(r"([0-9][0-9,.\s]*)\s*원").ok()?,
            installment: Regex::new(r"일시불|\d{1,2}\s*개월").ok()?,
            card: Regex::new(r"삼성\s*\(?\s*(\d{4})\s*\)?|\(\s*(\d{4})\s*\)").ok()?,
        })
    }
}

/// `12,000` · `12.000` · `12 000` 같은 글자에서 숫자만 모아 읽는다.
fn digits(text: &str) -> Option<i64> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() || digits.len() > 12 {
        return None;
    }
    digits.parse().ok()
}

fn is_noise(line: &str) -> bool {
    ["누적", "잔여", "한도", "승인번호", "삼성", "해외", "안내", "알림", "모바일"]
        .iter()
        .any(|word| line.contains(word))
}

/// OCR 줄(위에서 아래)에서 결제 알림을 읽는다.
pub fn parse_lines(lines: &[String]) -> Parse {
    let mut out = Parse::default();
    let Some(pattern) = Patterns::new() else {
        return out;
    };
    let lines: Vec<&str> = lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
    let anchors: Vec<usize> = (0..lines.len()).filter(|&i| pattern.when.is_match(lines[i])).collect();
    let mut previous_end = 0;
    for &at in &anchors {
        let Some(when) = pattern.when.captures(lines[at]) else {
            continue;
        };
        let number = |index: usize| when.get(index).and_then(|m| m.as_str().parse::<u32>().ok());
        let (Some(month), Some(day), Some(hour), Some(minute)) = (number(1), number(2), number(3), number(4)) else {
            continue;
        };
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
            continue;
        }
        // 알림 머리는 이 줄 앞쪽(이전 알림 뒤부터), 가맹점·누적은 뒤쪽이다.
        let head_from = at.saturating_sub(5).max(previous_end);
        let head = &lines[head_from..=at];
        let tail_end = (at + 4).min(lines.len());
        let tail = &lines[(at + 1).min(tail_end)..tail_end];

        let amount_line = head.iter().rev().find_map(|line| {
            let captures = pattern.amount.captures(line)?;
            if line.contains("누적") {
                return None;
            }
            Some((*line, digits(captures.get(1)?.as_str())?))
        });
        let Some((amount_line, amount)) = amount_line else {
            out.skipped += 1;
            continue;
        };
        let kind = if head.iter().any(|line| line.contains("취소")) {
            Kind::Cancel
        } else {
            Kind::Approval
        };
        let installment = pattern.installment.find(amount_line).map(|m| m.as_str().replace(' ', ""));
        let card = head
            .iter()
            .find_map(|line| pattern.card.captures(line))
            .and_then(|captures| captures.get(1).or_else(|| captures.get(2)))
            .map(|m| m.as_str().to_string());
        let cumulative = tail.iter().find_map(|line| {
            if !line.contains("누적") {
                return None;
            }
            digits(pattern.amount.captures(line)?.get(1)?.as_str())
        });
        // 가맹점은 날짜·시각과 같은 줄 뒤쪽에 오거나(`12/14 00:07 가맹점`), 다음 줄에 온다.
        let same_line = when.get(0).map(|m| lines[at][m.end()..].trim().to_string()).unwrap_or_default();
        let merchant = if same_line.is_empty() {
            tail.iter()
                .find(|line| !is_noise(line) && !pattern.amount.is_match(line))
                .map(|line| (*line).to_string())
                .unwrap_or_default()
        } else {
            same_line
        };
        out.items.push(Parsed {
            month,
            day,
            hour,
            minute,
            merchant,
            amount,
            kind,
            card,
            installment,
            cumulative,
        });
        previous_end = at + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn reads_two_alerts() {
        let parsed = parse_lines(&lines(
            "삼성카드 승인\n홍*동님 삼성카드(1234) 승인\n12,000원 일시불\n12/13 20:30\n스타벅스 강남점\n누적 150,000원\n\
             삼성카드 취소\n홍*동님 삼성카드(1234) 취소\n5,500원 일시불\n12/14 09:05\n GS25\n누적 144,500원",
        ));
        assert_eq!(parsed.items.len(), 2);
        let first = &parsed.items[0];
        assert_eq!((first.month, first.day, first.hour, first.minute), (12, 13, 20, 30));
        assert_eq!(first.amount, 12_000);
        assert_eq!(first.kind, Kind::Approval);
        assert_eq!(first.merchant, "스타벅스 강남점");
        assert_eq!(first.cumulative, Some(150_000));
        assert_eq!(first.card.as_deref(), Some("1234"));
        assert_eq!(first.installment.as_deref(), Some("일시불"));
        let second = &parsed.items[1];
        assert_eq!(second.kind, Kind::Cancel);
        assert_eq!(second.amount, 5_500);
        assert_eq!(second.merchant, "GS25");
    }

    #[test]
    fn reads_real_layout_with_merchant_on_time_line() {
        let parsed = parse_lines(&lines(
            "삼성카드\n홍*동 님\n삼성1234승인 홍*동\n12,000원 일시불\n12/14 00:07 테스트상점\n누적150,000원\n모바일에서 확인이 주세요.\n\
             삼성카드\n홍*동 님\n삼성1234승인\n30,000원 일시불\n12/14 0234 샘플마트\n누적180,000원\n모바일에서 확인이 주세요.\n오전 1207\n오전 234",
        ));
        assert_eq!(parsed.items.len(), 2);
        assert_eq!(parsed.items[0].merchant, "테스트상점");
        assert_eq!(parsed.items[0].card.as_deref(), Some("1234"));
        assert_eq!(parsed.items[0].cumulative, Some(150_000));
        assert_eq!((parsed.items[1].hour, parsed.items[1].minute), (2, 34));
        assert_eq!(parsed.items[1].amount, 30_000);
    }

    #[test]
    fn tolerates_ocr_separators() {
        let parsed = parse_lines(&lines("12.000원 3개월\n12.13 20;30\n쿠팡"));
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].amount, 12_000);
        assert_eq!(parsed.items[0].minute, 30);
        assert_eq!(parsed.items[0].installment.as_deref(), Some("3개월"));
    }

    #[test]
    fn reads_date_and_time_stuck_together() {
        let parsed = parse_lines(&lines("12,000원 일시불\n12/1300:07(주)테스트상점"));
        assert_eq!(parsed.items.len(), 1);
        let item = &parsed.items[0];
        assert_eq!((item.day, item.hour, item.minute), (13, 0, 7));
        assert_eq!(item.merchant, "(주)테스트상점");
    }

    #[test]
    fn skips_alert_without_amount() {
        let parsed = parse_lines(&lines("안녕하세요\n12/13 20:30"));
        assert!(parsed.items.is_empty());
        assert_eq!(parsed.skipped, 1);
    }
}
