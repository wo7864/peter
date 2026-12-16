//! 지원 화면의 빈 입력란 채우기.
//!
//! 글 입력란의 값만 바꾼다. 버튼·체크박스·라디오는 건드리지 않으므로 동의나 제출이 일어날 수 없다.

use serde::{Deserialize, Serialize};
use serde_json::json;

/// 이력서에서 찾은 연락처. 모델에는 보이지 않고 화면에만 넣는다.
#[derive(Debug, Default, Serialize)]
pub(crate) struct Profile {
    pub name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub link: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Filled {
    /// 채운 칸의 이름.
    #[serde(default)]
    pub filled: Vec<String>,
    /// 사람이 채워야 하는 칸의 이름.
    #[serde(default)]
    pub left: Vec<String>,
    /// 사람이 직접 봐야 하는 체크박스 수.
    #[serde(default)]
    pub checks: u32,
}

const SCRIPT: &str = r#"(() => {
  const values = __VALUES__;
  const kinds = [
    ['email', /이메일|e-?mail/i], ['phone', /휴대|전화|연락처|phone|mobile|^tel/i],
    ['link', /포트폴리오|홈페이지|웹사이트|url|link|github/i], ['name', /이름|성명|^(user)?name$/i],
  ];
  const out = { filled: [], left: [], checks: 0 };
  const label = (el) => [el.labels?.[0]?.innerText, el.getAttribute('aria-label'), el.placeholder, el.name, el.id]
    .filter(Boolean).map((t) => t.trim().split('\n')[0].slice(0, 40));
  for (const el of document.querySelectorAll('input, textarea')) {
    const type = el.tagName === 'TEXTAREA' ? 'textarea' : el.type;
    if (el.offsetParent === null || el.disabled || el.readOnly) continue;
    if (type === 'checkbox') { out.checks += 1; continue; }
    if (!['text', 'email', 'tel', 'url', 'textarea'].includes(type) || el.value.trim()) continue;
    const names = label(el);
    if (el.closest('header, nav, [role=search]') || /search|검색/i.test(names.join(' '))) continue;
    const kind = type === 'textarea' ? null : kinds.find(([, re]) => names.some((name) => re.test(name)))?.[0];
    const value = kind && values[kind];
    if (!value) { out.left.push(names[0] || '이름 없는 칸'); continue; }
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
    out.filled.push(names[0] || kind);
  }
  out.left = out.left.slice(0, 12);
  return out;
})()"#;

pub(crate) fn script(profile: &Profile) -> String {
    SCRIPT.replace("__VALUES__", &json!(profile).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 채우기 스크립트에는 누르거나 보내는 동작이 없어야 한다.
    #[test]
    fn the_script_never_clicks_checks_or_submits() {
        let script = script(&Profile {
            name: Some("a\"b".into()),
            ..Profile::default()
        });
        for word in [".click(", "submit", ".checked", "fetch(", "KeyboardEvent"] {
            assert!(!script.contains(word), "{word}");
        }
        assert!(script.contains(r#""name":"a\"b""#));
    }
}
