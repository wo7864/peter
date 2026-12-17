//! Gmail API 메시지 응답에서 머리글과 본문 텍스트를 꺼낸다.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;

/// 메일 한 통만 읽을 때 모델에 넘길 본문 최대 글자 수.
pub const MAX_BODY_CHARS: usize = 8_000;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    #[serde(default)]
    pub label_ids: Vec<String>,
    #[serde(default)]
    pub snippet: String,
    /// 받은 시각(Unix 밀리초 글자).
    #[serde(default)]
    pub internal_date: String,
    #[serde(default)]
    pub payload: Part,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub headers: Vec<Header>,
    #[serde(default)]
    pub body: Body,
    #[serde(default)]
    pub parts: Vec<Part>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Body {
    /// base64url로 인코딩된 내용. 첨부는 없고 `attachmentId`만 온다.
    pub data: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: String,
}

impl Message {
    /// 이름이 같은 첫 머리글(대소문자 무시).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.payload
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .map(|header| header.value.as_str())
    }

    /// `text/plain` 부분을 우선 쓰고, 없으면 `text/html`에서 태그를 걷어낸다. 둘 다 없으면 미리보기.
    pub fn body_text(&self, max_chars: usize) -> String {
        let text = find_part(&self.payload, "text/plain")
            .or_else(|| find_part(&self.payload, "text/html").map(|html| strip_html(&html)))
            .unwrap_or_else(|| self.snippet.clone());
        truncate(text.trim(), max_chars)
    }
}

fn find_part(part: &Part, mime_type: &str) -> Option<String> {
    if part.mime_type.eq_ignore_ascii_case(mime_type)
        && let Some(text) = part.body.data.as_deref().and_then(decode)
    {
        return Some(text);
    }
    part.parts
        .iter()
        .find_map(|child| find_part(child, mime_type))
}

fn decode(data: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD.decode(data.trim_end_matches('=')).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// 메일 HTML을 읽을 수 있는 텍스트로 대충 바꾼다. 스타일·스크립트는 버리고 블록 태그는 줄바꿈으로 둔다.
pub fn strip_html(html: &str) -> String {
    let mut text = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let Some(end) = rest.find('>') else {
            rest = "";
            break;
        };
        let tag = rest[1..end].trim_start_matches('/').to_ascii_lowercase();
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or_default();
        rest = &rest[end + 1..];
        if matches!(name, "style" | "script" | "head") && !rest.is_empty() {
            let close = format!("</{name}");
            rest = match rest.to_ascii_lowercase().find(&close) {
                Some(index) => rest[index..]
                    .find('>')
                    .map_or("", |gt| &rest[index + gt + 1..]),
                None => "",
            };
        } else if matches!(
            name,
            "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "table"
        ) {
            text.push('\n');
        }
    }
    text.push_str(rest);
    let text = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines.join("\n")
}

pub fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((index, _)) => format!("{}\n…(truncated)", &text[..index]),
        None => text.to_owned(),
    }
}
