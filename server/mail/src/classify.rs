//! 규칙 판정, 개인정보 가리기, 지원 기록 맞추기. 모델을 쓰지 않는 순수 함수만 둔다.

use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use jobs::{Application, Status, company_key};
use regex::Regex;
use serde::{Deserialize, Serialize};

/// 모델과 화면에 넘기는 본문 발췌의 최대 글자 수.
pub const EXCERPT_CHARS: usize = 400;

/// 구직 플랫폼·채용 도구의 발신 도메인.
pub const PLATFORMS: &[&str] = &[
    "wanted.co.kr",
    "wantedlab.com",
    "saramin.co.kr",
    "jobkorea.co.kr",
    "rememberapp.co.kr",
    "remember.co.kr",
    "greetinghr.com",
    "doodlin.co.kr",
    "ninehire.com",
    "recruiter.co.kr",
    "jumpit.co.kr",
    "programmers.co.kr",
    "rallit.com",
];
const CARD_ISSUERS: &[&str] = &["samsungcard.com", "samsungcard.co.kr"];
const SUBJECT_WORDS: &[&str] = &[
    "서류", "면접", "전형", "합격", "채용", "지원", "인터뷰", "명세서", "입사", "오퍼", "interview",
    "application",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    JobResult,
    Interview,
    Offer,
    CardBill,
    #[default]
    Other,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Self::JobResult => "job_result",
            Self::Interview => "interview",
            Self::Offer => "offer",
            Self::CardBill => "card_bill",
            Self::Other => "other",
        }
    }

    pub fn parse(text: &str) -> Self {
        [Self::JobResult, Self::Interview, Self::Offer, Self::CardBill]
            .into_iter()
            .find(|kind| kind.id() == text)
            .unwrap_or_default()
    }
}

/// 전형 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Pass,
    Fail,
}

/// 메일에서 읽은 값. 본문은 담지 않는다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fields {
    pub company: Option<String>,
    pub result: Option<Stage>,
    /// `YYYY-MM-DD HH:MM` 또는 `YYYY-MM-DD`.
    pub datetime: Option<String>,
    pub place: Option<String>,
    pub amount: Option<i64>,
    pub due: Option<String>,
}

/// 규칙 판정 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub kind: Kind,
    pub fields: Fields,
    /// 규칙만으로는 확실하지 않아 모델에 물어볼 메일.
    pub ambiguous: bool,
}

/// `이름 <a@b.com>`에서 주소.
pub fn address(from: &str) -> String {
    let inside = from
        .rsplit_once('<')
        .and_then(|(_, rest)| rest.split_once('>'))
        .map_or(from, |(address, _)| address);
    inside.trim().to_ascii_lowercase()
}

/// `이름 <a@b.com>`에서 보이는 이름. 없으면 주소.
pub fn sender_name(from: &str) -> String {
    let name = from
        .split_once('<')
        .map_or("", |(name, _)| name)
        .trim()
        .trim_matches('"')
        .trim();
    if name.is_empty() {
        address(from)
    } else {
        name.to_owned()
    }
}

pub fn domain_of(address: &str) -> String {
    address.rsplit_once('@').map_or("", |(_, domain)| domain).to_owned()
}

fn under(domain: &str, list: &[&str]) -> bool {
    list.iter().any(|known| {
        domain == *known
            || domain
                .strip_suffix(known)
                .is_some_and(|head| head.ends_with('.'))
    })
}

/// 처음 연결했을 때와 기록이 끊겼을 때 쓰는 검색어.
pub fn search_query(days: u32) -> String {
    let senders: Vec<&str> = PLATFORMS.iter().chain(CARD_ISSUERS).copied().collect();
    format!(
        "newer_than:{days}d {{from:({}) subject:({})}}",
        senders.join(" OR "),
        SUBJECT_WORDS.join(" OR ")
    )
}

/// 머리글만 보고 읽어 볼 메일인지. 아니면 아무것도 남기지 않는다.
pub fn is_candidate(from: &str, subject: &str, companies: &[String]) -> bool {
    let domain = domain_of(&address(from));
    if under(&domain, PLATFORMS) || under(&domain, CARD_ISSUERS) {
        return true;
    }
    let subject = subject.to_lowercase();
    if SUBJECT_WORDS.iter().any(|word| subject.contains(word)) {
        return true;
    }
    let head = squash(&format!("{} {subject}", sender_name(from)));
    companies
        .iter()
        .map(|company| company_key(company))
        .any(|key| key.chars().count() >= 2 && head.contains(&key))
}

/// 글에서 회사 이름을 찾을 때 쓰는 모양. `company_key`와 달리 `[회사]` 괄호 안도 남긴다.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

/// 제목과 본문 텍스트로 종류를 가린다. `received`는 연도 없는 날짜를 읽는 기준이다.
pub fn classify(domain: &str, subject: &str, body: &str, received: NaiveDate) -> Verdict {
    let text = format!("{subject}\n{body}").to_lowercase();
    let subject = subject.to_lowercase();
    let mut fields = Fields::default();
    let verdict = |kind, fields, ambiguous| Verdict { kind, fields, ambiguous };

    if has(&subject, &["명세서", "청구서"]) && (under(domain, CARD_ISSUERS) || has(&text, &["카드"])) {
        fields.amount = amount(&text);
        fields.due = date_after(&text, &["결제일", "결제 예정일", "납부일"], received);
        return verdict(Kind::CardBill, fields, false);
    }
    if has(&subject, &["지원이 완료", "지원 완료", "지원서가 접수", "접수되었", "채용공고", "추천 공고", "(광고)"]) {
        return verdict(Kind::Other, fields, false);
    }
    let fail = has(
        &text,
        &[
            "불합격", "아쉽게도", "안타깝게도", "아쉬운 소식", "모시지 못", "함께하기 어렵", "함께하지 못",
            "제한된 인원", "탈락",
        ],
    );
    let pass = has(
        &text,
        &[
            "서류 합격", "서류합격", "서류전형 합격", "서류 전형 합격", "전형에 합격", "합격을 축하", "합격하셨",
            "합격하였", "통과하셨", "통과되셨", "다음 전형",
        ],
    );
    let final_pass = has(&text, &["최종 합격", "최종합격", "처우 협의", "처우 안내", "오퍼 레터", "offer letter"]);
    let interview = has(&text, &["면접", "인터뷰", "interview"])
        && has(&text, &["일정", "일시", "안내", "초대", "schedule"]);
    if final_pass && !fail {
        fields.result = Some(Stage::Pass);
        return verdict(Kind::Offer, fields, false);
    }
    if fail {
        fields.result = Some(Stage::Fail);
        // 안부 문장에 "아쉽게도"만 있는 면접 일정 변경 같은 메일은 모델에 묻는다.
        // "지원해 주셔서 감사합니다"로 시작하는 접수 확인 메일에도 "아쉽게도" 같은 상투어가 끼므로 결과로 단정하지 않고 모델에 묻는다.
        let thanks = has(&subject, &["지원해 주셔서", "지원해주셔서", "지원에 감사", "지원 감사"]);
        return verdict(Kind::JobResult, fields, pass || thanks || (interview && date_time(&text, received).is_some()));
    }
    if interview {
        fields.datetime = date_time(&text, received);
        if fields.datetime.is_some() {
            fields.place = place(body);
            return verdict(Kind::Interview, fields, false);
        }
    }
    if pass {
        fields.result = Some(Stage::Pass);
        return verdict(Kind::JobResult, fields, false);
    }
    // 채용 말은 있는데 결과를 못 읽었다.
    let unclear = interview || has(&subject, &["전형 결과", "서류 결과", "합격 여부", "채용 결과", "결과 안내", "면접"]);
    verdict(Kind::Other, fields, unclear)
}

static DATE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?:(20\d\d)\s*[년.\-/]\s*)?(\d{1,2})\s*(?:월\s*|[/.\-])(\d{1,2})\s*일?(?:\s*\([월화수목금토일]\))?(?:\s*(오전|오후)?\s*(\d{1,2})\s*(?::\s*(\d{2})|시(?:\s*(\d{1,2})\s*분|\s*(반))?))?",
    )
    .ok()
});

/// 본문에서 처음 나오는 `날짜 시각`을 먼저 찾고, 없으면 처음 나오는 날짜.
fn date_time(text: &str, received: NaiveDate) -> Option<String> {
    let found: Vec<(NaiveDate, Option<NaiveTime>)> = DATE
        .as_ref()?
        .captures_iter(text)
        .filter_map(|caps| parse_date(&caps, received))
        .collect();
    if let Some((date, Some(time))) = found.iter().find(|(_, time)| time.is_some()) {
        return Some(NaiveDateTime::new(*date, *time).format("%Y-%m-%d %H:%M").to_string());
    }
    found
        .iter()
        .find(|(date, _)| *date > received)
        .map(|(date, _)| date.format("%Y-%m-%d").to_string())
}

fn parse_date(caps: &regex::Captures<'_>, received: NaiveDate) -> Option<(NaiveDate, Option<NaiveTime>)> {
    let number = |index: usize| caps.get(index).and_then(|m| m.as_str().parse::<u32>().ok());
    let (month, day) = (number(2)?, number(3)?);
    let date = match caps.get(1).and_then(|m| m.as_str().parse::<i32>().ok()) {
        Some(year) => NaiveDate::from_ymd_opt(year, month, day)?,
        None => {
            let date = NaiveDate::from_ymd_opt(received.year(), month, day)?;
            // 연말 메일의 1월 일정은 다음 해다.
            if received.signed_duration_since(date).num_days() > 180 {
                date.with_year(received.year() + 1)?
            } else {
                date
            }
        }
    };
    let time = number(5).and_then(|mut hour| {
        let afternoon = caps.get(4).map(|m| m.as_str()) == Some("오후");
        if afternoon && hour < 12 {
            hour += 12;
        }
        let minute = number(6)
            .or_else(|| number(7))
            .unwrap_or(if caps.get(8).is_some() { 30 } else { 0 });
        NaiveTime::from_hms_opt(hour, minute, 0)
    });
    Some((date, time))
}

fn date_after(text: &str, labels: &[&str], received: NaiveDate) -> Option<String> {
    let start = labels.iter().find_map(|label| text.find(label))?;
    let near: String = text[start..].chars().take(60).collect();
    let caps = DATE.as_ref()?.captures(&near)?;
    parse_date(&caps, received).map(|(date, _)| date.format("%Y-%m-%d").to_string())
}

static WON: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(\d{1,3}(?:,\d{3})+|\d{4,})\s*원").ok());

/// 청구·결제 금액이라고 적힌 곳 가까이의 금액.
fn amount(text: &str) -> Option<i64> {
    let regex = WON.as_ref()?;
    ["결제하실 금액", "결제 예정 금액", "결제예정금액", "청구 금액", "청구금액", "이용대금", "결제금액", "결제 금액"]
        .iter()
        .filter_map(|label| text.find(label))
        .find_map(|start| {
            let near: String = text[start..].chars().take(80).collect();
            regex.captures(&near)?.get(1)?.as_str().replace(',', "").parse().ok()
        })
}

fn place(body: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let line = line.trim().trim_start_matches(['-', '•', '·', '▶', '■', '*']).trim();
        let rest = ["장소", "면접 장소", "진행 방식", "면접 방식"]
            .iter()
            .find_map(|label| line.strip_prefix(label))?;
        let value = rest.trim_start_matches([' ', ':', '：', ']']).trim();
        (!value.is_empty()).then(|| redact(&value.chars().take(60).collect::<String>()))
    })
}

/// 판정의 근거가 되는 말 둘레를 잘라 개인정보를 가린다.
pub fn excerpt(body: &str) -> String {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    let at = ["합격", "면접", "인터뷰", "아쉽", "결제", "청구", "전형"]
        .iter()
        .find_map(|word| flat.find(word))
        .map_or(0, |index| flat[..index].chars().count());
    let start = at
        .saturating_sub(EXCERPT_CHARS / 3)
        .min(chars.len().saturating_sub(EXCERPT_CHARS));
    redact(&chars.iter().skip(start).take(EXCERPT_CHARS).collect::<String>())
}

static PERSONAL: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"https?://\S+", "[링크]"),
        (r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}", "[이메일]"),
        (r"\b\d{6}\s*-\s*[1-4*]\d{6}\b", "[주민번호]"),
        (r"\b\d{4}[-\s][\d*]{4}[-\s][\d*]{4}[-\s][\d*]{4}\b", "[카드번호]"),
        (r"(?:\+82[-\s]?1\d|\b01\d)[-\s.]?\d{3,4}[-\s.]?\d{4}\b", "[전화]"),
        (r"\b0\d{1,2}-\d{3,4}-\d{4}\b", "[전화]"),
        (r"\b\d{2,6}-\d{2,6}-\d{2,8}(?:-\d{1,3})?\b", "[계좌]"),
        (r"[가-힣]+(?:시|도)\s+[가-힣]+(?:시|군|구)\s+[가-힣0-9]+(?:로|길|동)(?:\s*\d+(?:-\d+)?)?", "[주소]"),
        (r"[가-힣]{2,4}(\s?님)", "○○$1"),
    ]
    .into_iter()
    .filter_map(|(pattern, replacement)| Some((Regex::new(pattern).ok()?, replacement)))
    .collect()
});

/// 키·토큰(`agent::redact`)에 더해 전화·주소·계좌·이름 같은 개인정보를 가린다.
pub fn redact(text: &str) -> String {
    let mut out = agent::redact::redact(text).into_owned();
    for (regex, replacement) in PERSONAL.iter() {
        // 날짜(2026-12-22)는 계좌 모양과 겹치므로 남긴다.
        out = regex
            .replace_all(&out, |caps: &regex::Captures<'_>| {
                let whole = caps.get(0).map_or("", |m| m.as_str());
                if *replacement == "[계좌]" && NaiveDate::parse_from_str(whole, "%Y-%m-%d").is_ok() {
                    return whole.to_owned();
                }
                let mut expanded = String::new();
                caps.expand(replacement, &mut expanded);
                expanded
            })
            .into_owned();
    }
    out
}

/// 메일이 가리키는 지원 기록. 하나로 좁혀지면 그것과 근거를, 아니면 `None`.
pub fn matching<'a>(
    applications: &'a [Application],
    from: &str,
    subject: &str,
    body: &str,
    received: NaiveDate,
) -> Option<(&'a Application, Vec<String>)> {
    let sender = address(from);
    let domain = domain_of(&sender);
    let head = squash(&format!("{} {subject}", sender_name(from)));
    let text = squash(body);
    let label = domain.split('.').next().unwrap_or_default();
    let platform = under(&domain, PLATFORMS);

    let mut found: Vec<(u32, &Application, Vec<String>)> = applications
        .iter()
        .filter(|item| item.status != Status::Candidate || item.draft)
        .filter_map(|item| {
            let key = company_key(&item.company);
            if key.chars().count() < 2 {
                return None;
            }
            let names = names_of(&item.company, &key);
            let mut score = 0;
            let mut reasons = Vec::new();
            if !platform && key.len() >= 4 && label == key {
                score += 4;
                reasons.push(format!("보낸 도메인 {domain}이 회사 이름과 같아요"));
            }
            if names.iter().any(|name| head.contains(name)) {
                score += 4;
                reasons.push(format!("제목이나 보낸 사람에 \"{}\"가 있어요", item.company));
            } else if names.iter().any(|name| text.contains(name)) {
                score += 2;
                reasons.push(format!("본문에 \"{}\"가 있어요", item.company));
            }
            if score == 0 {
                return None;
            }
            let words: Vec<String> = item
                .title
                .as_deref()
                .unwrap_or_default()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| word.chars().count() >= 3)
                .map(str::to_lowercase)
                .collect();
            let lower = format!("{subject} {body}").to_lowercase();
            if words.iter().any(|word| lower.contains(word)) {
                score += 1;
                reasons.push("공고 제목의 직무가 메일에도 있어요".to_owned());
            }
            if let Some(applied) = item
                .applied_at
                .as_deref()
                .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
            {
                if received < applied {
                    return None;
                }
                reasons.push(format!("지원한 날({}) 뒤에 온 메일이에요", applied.format("%-m/%-d")));
            }
            Some((score, item, reasons))
        })
        .collect();
    found.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
    let best = found.first()?.0;
    if found.iter().filter(|(score, _, _)| *score == best).count() != 1 {
        return None;
    }
    found.into_iter().next().map(|(_, item, reasons)| (item, reasons))
}

/// 회사 이름으로 쓸 수 있는 글자들. `라이너(Liner)`는 괄호 안 이름으로도 찾는다.
fn names_of(company: &str, key: &str) -> Vec<String> {
    let mut names = vec![key.to_owned()];
    let mut inside = String::new();
    let mut depth = 0u32;
    for ch in company.chars() {
        match ch {
            '(' | '（' => depth += 1,
            ')' | '）' => {
                depth = depth.saturating_sub(1);
                let alias = squash(&inside);
                if alias.chars().count() >= 3 && alias != "주" && !names.contains(&alias) {
                    names.push(alias);
                }
                inside.clear();
            }
            _ if depth > 0 => inside.push(ch),
            _ => {}
        }
    }
    names
}

/// 채용 플랫폼이 보내는 메일의 보낸 사람 이름. 회사가 아니다.
const PLATFORM_NAMES: &[&str] = &[
    "리멤버", "remember", "사람인", "saramin", "원티드", "wanted", "잡코리아", "jobkorea", "점핏", "jumpit",
    "프로그래머스", "programmers", "랠릿", "rallit", "나인하이어", "ninehire", "두들린", "doodlin", "그리팅", "greeting",
    "고객센터", "채용팀", "인사팀", "noreply", "no-reply",
];

fn platform_name(name: &str) -> bool {
    let text = squash(name);
    text.is_empty() || PLATFORM_NAMES.iter().any(|known| text.contains(known))
}

/// 회사 이름에서 법인 표시와 `채용`·`Careers` 같은 꼬리를 뗀다.
fn tidy_company(name: &str) -> Option<String> {
    let mut text = name.replace('㈜', "");
    for word in ["(주)", "（주）", "주식회사", "(유)", "유한회사"] {
        text = text.replace(word, "");
    }
    let mut text = text.trim().trim_matches(|c: char| c == '-' || c == '·').trim().to_owned();
    for tail in [" 인재영입", " 채용팀", " 채용", " Careers", " careers", " Recruiting", " 공식"] {
        if let Some(head) = text.strip_suffix(tail) {
            text = head.trim().to_owned();
        }
    }
    (text.chars().count() >= 2 && text.chars().count() <= 30 && !platform_name(&text)).then_some(text)
}

static FROM_SUBJECT: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // `(주)회사에서 전형 결과 안내드립니다`
        r"^(?:re:\s*)?(?:\[[^\]]*\]\s*)?(.{2,30}?)에서\s*(?:전형|서류|결과|채용|면접|합격|불합격|안내)",
        // `[사람인] 에이전트핏- (주)회사에 입사지원을 제안합니다`
        r"[-–]\s*(.{2,30}?)에\s*입사\s*지원",
        // `[회사] 서류 전형 결과`
        r"^(?:re:\s*)?\[([^\]]{2,30})\]",
    ]
    .iter()
    .filter_map(|pattern| Regex::new(&format!("(?i){pattern}")).ok())
    .collect()
});

/// 메일 제목과 보낸 사람에서 회사 이름을 읽는다. 리멤버·사람인처럼 채용 플랫폼이 보낸 메일도 제목에 회사가 있다.
pub fn company_from(domain: &str, sender: &str, subject: &str) -> Option<String> {
    for regex in FROM_SUBJECT.iter() {
        if let Some(name) = regex
            .captures(subject.trim())
            .and_then(|caps| caps.get(1))
            .and_then(|name| tidy_company(name.as_str()))
        {
            return Some(name);
        }
    }
    // 채용 도구(그리팅·나인하이어 등)는 회사 이름으로 보낸다. 회사 도메인이나 개인 메일의 보낸 사람은 사람 이름일 수 있어 쓰지 않는다.
    if under(domain, PLATFORMS) {
        return tidy_company(sender);
    }
    None
}
