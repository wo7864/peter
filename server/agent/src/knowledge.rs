//! 프로젝트 지식: 늘 넣는 메모리 항목과, 필요할 때 찾는 기록(RAG)의 글 다루기.
//!
//! - 메모리는 마크다운 그대로 저장한다. `## 제목` 아래 들여쓰지 않은 목록 항목(딸린 줄 포함) 하나가 항목 하나다.
//!   `- [고정] …`이면 고정 항목이다. 고정 안 된 항목은 예산을 넘으면 마지막으로 쓰인 지 오래된 것부터 검색 기록으로
//!   내린다. 규칙·제약처럼 보이는 항목은 다른 항목이 없을 때만 내린다.
//! - 검색 기록은 기록마다 `# 종류: 제목` 머리를 붙여 이어 붙인 글을 검색한다. 머리가 맨 위 제목이라
//!   청크는 기록 경계를 넘지 않고, 청크 앞에 붙는 제목 경로가 출처가 된다.

use std::collections::HashSet;

use domain::memory::ProjectDoc;

use crate::memory::{chunk, hash, tokenize};

/// 늘 넣는 메모리의 기본 예산(추정 토큰). 프로젝트마다 바꿀 수 있다.
pub const MEMORY_BUDGET_TOKENS: u64 = 1_500;
/// 프로젝트가 정할 수 있는 예산 범위.
pub const MEMORY_BUDGET_RANGE: (u64, u64) = (500, 8_000);
/// 예산의 이 비율을 넘으면 코디네이터에게 정리하라고 알린다.
const BUDGET_WARN_PERCENT: u64 = 80;
/// 지난 대화 조각 하나의 글자 수와, 대화 하나에 남기는 조각 수.
const CHAT_SEGMENT_CHARS: usize = 6_000;
const CHAT_SEGMENTS: usize = 40;
/// 새로 시작할 때 자동으로 붙이는 검색 결과 수와 글자 상한.
pub const INJECT_TOP_K: usize = 3;
pub const INJECT_MAX_CHARS: usize = 1_500;
/// 기록 하나에서 검색에 넣는 최대 글자 수.
pub const DOC_MAX_CHARS: usize = 12_000;

const PIN: &str = "[고정] ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryItem {
    pub id: String,
    pub section: String,
    pub text: String,
    pub pinned: bool,
}

impl MemoryItem {
    pub fn tokens(&self) -> u64 {
        estimate_tokens(&self.text)
    }
}

/// 글자 수로 낸 토큰 추정. 영문·숫자는 4글자, 한글 등은 1글자를 1토큰으로 본다.
pub fn estimate_tokens(text: &str) -> u64 {
    let (ascii, other) = text.chars().fold((0u64, 0u64), |(a, o), c| {
        if c.is_ascii() { (a + 1, o) } else { (a, o + 1) }
    });
    ascii.div_ceil(4) + other
}

fn item_id(section: &str, text: &str) -> String {
    format!("{:016x}", hash(&format!("{section}\n{text}")))
}

pub fn parse_memory(memory: &str) -> Vec<MemoryItem> {
    let mut items = Vec::new();
    let mut section = String::new();
    let mut current: Option<String> = None;
    let flush = |items: &mut Vec<MemoryItem>, section: &str, current: &mut Option<String>| {
        let Some(text) = current.take() else { return };
        let text = text.trim_end().to_owned();
        if text.trim().is_empty() {
            return;
        }
        let (pinned, text) = match text.strip_prefix(PIN) {
            Some(rest) => (true, rest.to_owned()),
            None => (false, text),
        };
        items.push(MemoryItem {
            id: item_id(section, &text),
            section: section.to_owned(),
            text,
            pinned,
        });
    };
    for line in memory.lines() {
        let line = line.trim_end();
        let level = line.chars().take_while(|c| *c == '#').count();
        if level > 0 && line[level..].starts_with(' ') {
            flush(&mut items, &section, &mut current);
            section = line[level..].trim().to_owned();
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut items, &section, &mut current);
            continue;
        }
        if let Some(rest) = list_item(line) {
            flush(&mut items, &section, &mut current);
            current = Some(rest.to_owned());
            continue;
        }
        match &mut current {
            Some(text) => {
                text.push('\n');
                text.push_str(line);
            }
            None => current = Some(line.trim_start().to_owned()),
        }
    }
    flush(&mut items, &section, &mut current);
    items
}

/// 들여쓰지 않은 목록 항목이면 표시를 뗀 글.
fn list_item(line: &str) -> Option<&str> {
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return Some(rest);
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    (digits > 0)
        .then(|| line[digits..].strip_prefix(". "))
        .flatten()
}

/// 항목을 다시 마크다운으로. 묶음 제목은 처음 나온 순서대로.
pub fn render_memory(items: &[MemoryItem]) -> String {
    let mut sections: Vec<&str> = Vec::new();
    for item in items {
        if !sections.contains(&item.section.as_str()) {
            sections.push(&item.section);
        }
    }
    let mut out = String::new();
    for section in sections {
        if !section.is_empty() {
            out.push_str(&format!("## {section}\n"));
        }
        for item in items.iter().filter(|item| item.section == section) {
            out.push_str("- ");
            if item.pinned {
                out.push_str(PIN);
            }
            out.push_str(&item.text);
            out.push('\n');
        }
    }
    out.trim_end().to_owned()
}

/// 규칙·제약·목표처럼 늘 알아야 하는 항목으로 보이는지.
pub fn is_rule(item: &MemoryItem) -> bool {
    let section = item.section.to_lowercase();
    let text = item.text.to_lowercase();
    [
        "규칙",
        "제약",
        "지침",
        "원칙",
        "금지",
        "목표",
        "rule",
        "constraint",
        "goal",
    ]
    .iter()
    .any(|word| section.contains(word))
        || [
            "항상",
            "절대",
            "금지",
            "반드시",
            "하지 않",
            "하지 마",
            "never ",
            "always ",
            "must ",
        ]
        .iter()
        .any(|word| text.contains(word))
}

/// 예산을 넘으면 고정 안 된 항목을 뺀다. 보통 항목 먼저, 그 안에서는 `used`(마지막으로 쓰인 때)가
/// 오래된 것부터, 같으면 앞의 것부터. (남길 항목, 뺀 항목)
pub fn fit_budget(
    items: Vec<MemoryItem>,
    budget: u64,
    used: impl Fn(&str) -> i64,
) -> (Vec<MemoryItem>, Vec<MemoryItem>) {
    let mut total: u64 = items.iter().map(MemoryItem::tokens).sum();
    let mut order: Vec<usize> = (0..items.len()).filter(|&i| !items[i].pinned).collect();
    order.sort_by_key(|&i| (is_rule(&items[i]), used(&items[i].id), i));
    let mut drop = HashSet::new();
    for index in order {
        if total <= budget {
            break;
        }
        total -= items[index].tokens();
        drop.insert(index);
    }
    let mut kept = Vec::new();
    let mut demoted = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        if drop.contains(&index) {
            demoted.push(item);
        } else {
            kept.push(item);
        }
    }
    (kept, demoted)
}

/// 예산의 80%를 넘었으면 정리하라는 안내.
pub fn budget_warning(items: &[MemoryItem], budget: u64) -> Option<String> {
    let total: u64 = items.iter().map(MemoryItem::tokens).sum();
    let percent = total * 100 / budget.max(1);
    (percent >= BUDGET_WARN_PERCENT).then(|| {
        format!(
            "메모리가 예산의 {percent}%다. 넘치기 전에 겹치거나 낡은 항목을 합치거나 지워 `replace`로 다시 써라."
        )
    })
}

/// 같은 사실을 고쳐 쓴 것으로 볼 만큼 말이 겹치는지.
pub fn similar(a: &str, b: &str) -> bool {
    let words = |text: &str| tokenize(text).into_iter().collect::<HashSet<_>>();
    let (a, b) = (words(a), words(b));
    let shared = a.intersection(&b).count();
    let all = a.len() + b.len() - shared;
    all > 0 && shared * 4 >= all * 3
}

/// 메모리의 버전. 통째로 바꿀 때 그 사이 바뀌지 않았는지 본다.
pub fn memory_version(memory: &str) -> String {
    format!("{:08x}", hash(memory) & 0xffff_ffff)
}

/// 기록에서 검색에 넣을 부분. 아티팩트는 제목·요약이 있는 앞부분을 주로 남기고, 나머지는 결론이 있는 뒤쪽.
pub fn clip(kind: &str, text: &str) -> String {
    let count = text.chars().count();
    if count <= DOC_MAX_CHARS {
        return text.to_owned();
    }
    if kind == "artifact" {
        let head: String = text.chars().take(DOC_MAX_CHARS * 3 / 4).collect();
        let end = tail(text, DOC_MAX_CHARS / 4);
        return format!("{head}\n\n…(중간 생략)\n\n{end}");
    }
    tail(text, DOC_MAX_CHARS)
}

/// 대화록을 앞에서부터 줄 경계에서 자른 조각(번호, 글). 최근 조각만 남긴다.
pub fn chat_segments(text: &str) -> Vec<(usize, String)> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut size = 0;
    for line in text.lines() {
        let mut rest = line;
        loop {
            let cut = rest
                .char_indices()
                .nth(CHAT_SEGMENT_CHARS)
                .map_or(rest.len(), |(at, _)| at);
            let (part, left) = rest.split_at(cut);
            let chars = part.chars().count() + 1;
            if size + chars > CHAT_SEGMENT_CHARS && !current.is_empty() {
                segments.push(std::mem::take(&mut current));
                size = 0;
            }
            current.push_str(part);
            current.push('\n');
            size += chars;
            if left.is_empty() {
                break;
            }
            rest = left;
        }
    }
    if !current.trim().is_empty() {
        segments.push(current);
    }
    let skip = segments.len().saturating_sub(CHAT_SEGMENTS);
    segments.into_iter().enumerate().skip(skip).collect()
}

/// 저장한 글이 감싼 태그를 닫거나 새 태그로 읽히지 않게 한다.
pub fn quote(text: &str) -> String {
    text.replace('<', "‹")
}

pub fn date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map_or_else(String::new, |at| {
        at.with_timezone(&chrono::Local)
            .format("%Y-%m-%d")
            .to_string()
    })
}

/// 새 기록일수록 조금 앞세운다. 오늘 것은 1.1배, 30일마다 가산이 절반.
pub fn recency_boost(age_ms: i64) -> f32 {
    let days = age_ms.max(0) as f32 / 86_400_000.0;
    1.0 + 0.1 * 0.5f32.powf(days / 30.0)
}

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "memory" => "메모리",
        "thread" => "스레드",
        "chat" => "지난 대화",
        "artifact" => "아티팩트",
        _ => "기록",
    }
}

/// 검색할 글과, 기록마다 몇 개의 청크가 나오는지.
pub fn corpus(docs: &[ProjectDoc]) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut counts = Vec::with_capacity(docs.len());
    for doc in docs {
        let block = doc_block(doc);
        counts.push(chunk(&block).len());
        text.push_str(&block);
        text.push_str("\n\n");
    }
    (text, counts)
}

/// 기록 하나를 검색용 글로. 본문의 맨 위 제목(`# `)은 한 단계 내리고, 닫히지 않은 코드 블록은 닫는다.
fn doc_block(doc: &ProjectDoc) -> String {
    let title = doc.title.replace('\n', " ");
    let mut body = String::new();
    for line in doc.text.lines() {
        if line.starts_with("# ") {
            body.push('#');
        }
        body.push_str(line);
        body.push('\n');
    }
    if body
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count()
        % 2
        == 1
    {
        body.push_str("```\n");
    }
    format!(
        "# {}: {title}\n\n{}",
        kind_label(&doc.kind),
        body.trim_end()
    )
}

/// 청크 위치가 몇 번째 기록의 것인지.
pub fn doc_at(counts: &[usize], position: usize) -> Option<usize> {
    let mut start = 0;
    for (index, count) in counts.iter().enumerate() {
        if position < start + count {
            return Some(index);
        }
        start += count;
    }
    None
}

/// HTML이면 태그를 걷어 글만 남긴다.
pub fn plain_text(content: &str) -> String {
    let lower = content.trim_start().to_lowercase();
    if !(lower.starts_with("<!doctype") || lower.starts_with("<html") || lower.starts_with('<')) {
        return content.to_owned();
    }
    let mut out = String::new();
    let mut in_tag = false;
    let mut skip = false;
    let mut tag = String::new();
    for c in content.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let name = tag
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_lowercase();
                if name == "script" || name == "style" {
                    skip = !tag.starts_with('/');
                }
                if matches!(
                    name.as_str(),
                    "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "tr" | "section"
                ) {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(c),
            _ if skip => {}
            _ => out.push(c),
        }
    }
    let mut lines: Vec<&str> = out
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines.dedup();
    lines.join("\n")
}

/// 뒤쪽 `max`글자만 남긴다.
pub fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    text.chars().skip(count - max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMORY: &str = "## 결정\n- 엔진은 Unity\n  - URP 사용\n- [고정] 한국어로 답한다\n## 선호\n- 단순한 시스템\n";

    #[test]
    fn parses_items_with_sections_and_pins() {
        let items = parse_memory(MEMORY);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].section, "결정");
        assert_eq!(items[0].text, "엔진은 Unity\n  - URP 사용");
        assert!(items[1].pinned);
        assert_eq!(items[1].text, "한국어로 답한다");
        assert_eq!(items[2].section, "선호");
        assert_eq!(render_memory(&items), MEMORY.trim_end());
    }

    #[test]
    fn budget_demotes_oldest_unpinned_first() {
        let items = parse_memory("- [고정] 가나다라마바사\n- 아자차카타파하\n- 하나둘셋넷");
        let (kept, demoted) = fit_budget(items, 12, |_| 0);
        assert_eq!(demoted.len(), 1);
        assert_eq!(demoted[0].text, "아자차카타파하");
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn budget_keeps_rules_and_recently_used_items() {
        let items = parse_memory("- 푸시는 절대 하지 않는다\n- 방금 쓴 사실\n- 오래된 사실");
        let used = items[1].id.clone();
        let total: u64 = items.iter().map(MemoryItem::tokens).sum();
        let (kept, demoted) = fit_budget(items, total - 1, |id| i64::from(id == used));
        assert_eq!(demoted.len(), 1);
        assert_eq!(demoted[0].text, "오래된 사실");
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn chat_segments_keep_their_boundaries_as_the_talk_grows() {
        let line = "가".repeat(2_500);
        let first = chat_segments(&[line.as_str(); 3].join("\n"));
        let longer = chat_segments(&[line.as_str(); 6].join("\n"));
        assert_eq!(first.len(), 2);
        assert_eq!(longer[0], first[0]);
        assert_eq!(longer.len(), 3);
    }

    #[test]
    fn artifacts_keep_their_head() {
        let text = format!("제목{}끝", "가".repeat(DOC_MAX_CHARS * 2));
        assert!(clip("artifact", &text).starts_with("제목"));
        assert!(clip("artifact", &text).ends_with("끝"));
        assert!(!clip("thread", &text).starts_with("제목"));
    }

    #[test]
    fn corpus_chunks_stay_inside_their_doc() {
        let doc = |kind: &str, title: &str, text: &str| ProjectDoc {
            kind: kind.into(),
            key: title.into(),
            title: title.into(),
            text: text.into(),
            updated_ms: 0,
        };
        let docs = vec![
            doc("thread", "설계", "# 결과\n첫 문단\n\n둘째 문단\n```\n코드"),
            doc("memory", "결정", "- 엔진은 Unity"),
        ];
        let (text, counts) = corpus(&docs);
        let chunks = chunk(&text);
        assert_eq!(counts.iter().sum::<usize>(), chunks.len());
        let last = chunks.len() - 1;
        assert_eq!(doc_at(&counts, last), Some(1));
        assert!(chunks[last].starts_with("[메모리: 결정]"));
    }

    #[test]
    fn strips_html() {
        let text =
            plain_text("<html><style>p{}</style><body><h1>제목</h1><p>본문</p></body></html>");
        assert_eq!(text, "제목\n본문");
    }
}
