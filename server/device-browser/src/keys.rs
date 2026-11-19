//! 키 이름을 `Input.dispatchKeyEvent` 인자로 바꾼다.

use domain::device::DeviceError;

/// 이름 붙은 키: (이름, DOM `key`, DOM `code`, Windows 가상 키 코드, 입력되는 글자).
const NAMED: &[(&str, &str, &str, u32, Option<&str>)] = &[
    ("enter", "Enter", "Enter", 13, Some("\r")),
    ("tab", "Tab", "Tab", 9, None),
    ("escape", "Escape", "Escape", 27, None),
    ("backspace", "Backspace", "Backspace", 8, None),
    ("delete", "Delete", "Delete", 46, None),
    ("space", " ", "Space", 32, Some(" ")),
    ("up", "ArrowUp", "ArrowUp", 38, None),
    ("down", "ArrowDown", "ArrowDown", 40, None),
    ("left", "ArrowLeft", "ArrowLeft", 37, None),
    ("right", "ArrowRight", "ArrowRight", 39, None),
    ("page_up", "PageUp", "PageUp", 33, None),
    ("page_down", "PageDown", "PageDown", 34, None),
    ("home", "Home", "Home", 36, None),
    ("end", "End", "End", 35, None),
    ("f5", "F5", "F5", 116, None),
];

/// 도구 스키마에 보여줄 키 이름.
pub fn names() -> Vec<&'static str> {
    NAMED.iter().map(|(name, ..)| *name).collect()
}

/// 수정 키 이름과 CDP 비트.
pub const MODIFIERS: &[(&str, u32)] = &[("alt", 1), ("ctrl", 2), ("meta", 4), ("shift", 8)];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub key: String,
    pub code: String,
    pub key_code: u32,
    /// 눌렀을 때 입력되는 글자. 없거나 Ctrl·Alt·Meta와 함께 누르면 `None`.
    pub text: Option<String>,
    pub modifiers: u32,
}

/// `enter`, `a`, `ctrl+a`, `ctrl+shift+tab`처럼 `+`로 이은 키 조합을 해석한다.
pub fn parse(combo: &str) -> Result<Key, DeviceError> {
    let lower = combo.trim().to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let name = parts
        .pop()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid(combo))?;
    let mut modifiers = 0;
    for part in parts {
        let bit = MODIFIERS
            .iter()
            .find(|(modifier, _)| *modifier == part || (part == "control" && *modifier == "ctrl"))
            .map(|(_, bit)| *bit)
            .ok_or_else(|| invalid(combo))?;
        modifiers |= bit;
    }
    let mut key = named(name)
        .or_else(|| character(name))
        .ok_or_else(|| invalid(combo))?;
    key.modifiers = modifiers;
    // Ctrl·Alt·Meta 조합은 단축키라 글자를 입력하지 않는다.
    if modifiers & !8 != 0 {
        key.text = None;
    } else if modifiers & 8 != 0
        && let Some(text) = &key.text
    {
        key.text = Some(text.to_uppercase());
    }
    Ok(key)
}

fn named(name: &str) -> Option<Key> {
    NAMED
        .iter()
        .find(|(candidate, ..)| *candidate == name)
        .map(|(_, key, code, key_code, text)| Key {
            key: (*key).to_owned(),
            code: (*code).to_owned(),
            key_code: *key_code,
            text: text.map(str::to_owned),
            modifiers: 0,
        })
}

/// 영문자·숫자 한 글자.
fn character(name: &str) -> Option<Key> {
    let mut chars = name.chars();
    let ch = chars.next()?;
    if chars.next().is_some() || !ch.is_ascii_alphanumeric() {
        return None;
    }
    let upper = ch.to_ascii_uppercase();
    let code = if ch.is_ascii_digit() {
        format!("Digit{ch}")
    } else {
        format!("Key{upper}")
    };
    Some(Key {
        key: ch.to_string(),
        code,
        key_code: u32::from(upper),
        text: Some(ch.to_string()),
        modifiers: 0,
    })
}

fn invalid(combo: &str) -> DeviceError {
    DeviceError::InvalidInput(format!(
        "unknown key `{combo}`. Use one of {}, a letter or digit, optionally with ctrl+, alt+, shift+ or meta+",
        names().join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_named_keys_and_combos() {
        let enter = parse("Enter").unwrap();
        assert_eq!((enter.key.as_str(), enter.key_code), ("Enter", 13));
        assert_eq!(enter.text.as_deref(), Some("\r"));

        let select_all = parse("ctrl+a").unwrap();
        assert_eq!(select_all.code, "KeyA");
        assert_eq!(select_all.key_code, 65);
        assert_eq!(select_all.modifiers, 2);
        assert_eq!(select_all.text, None);

        let shifted = parse("shift+b").unwrap();
        assert_eq!(shifted.text.as_deref(), Some("B"));
        assert_eq!(shifted.modifiers, 8);

        let back_tab = parse("Control+Shift+Tab").unwrap();
        assert_eq!(back_tab.modifiers, 10);
        assert_eq!(parse("7").unwrap().code, "Digit7");
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(parse("hyper+a").is_err());
        assert!(parse("ctrl+").is_err());
        assert!(parse("volume_up").is_err());
        assert!(parse("가").is_err());
    }
}
