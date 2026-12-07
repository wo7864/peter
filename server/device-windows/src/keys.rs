//! 키 이름을 가상 키 코드로 바꾼다. Win32를 부르지 않는 순수 함수만 둔다.

/// 가상 키 코드와 확장 키 여부(방향키, Home/End 등은 확장 키로 보내야 숫자 키패드와 구분된다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub vk: u16,
    pub extended: bool,
}

const fn key(vk: u16) -> Key {
    Key {
        vk,
        extended: false,
    }
}

const fn extended(vk: u16) -> Key {
    Key { vk, extended: true }
}

/// 이름이 있는 키. 글자·숫자·F1~F24는 `parse_key`가 따로 처리한다.
pub const NAMED_KEYS: [(&str, Key); 22] = [
    ("enter", key(0x0D)),
    ("tab", key(0x09)),
    ("escape", key(0x1B)),
    ("backspace", key(0x08)),
    ("delete", extended(0x2E)),
    ("insert", extended(0x2D)),
    ("space", key(0x20)),
    ("up", extended(0x26)),
    ("down", extended(0x28)),
    ("left", extended(0x25)),
    ("right", extended(0x27)),
    ("home", extended(0x24)),
    ("end", extended(0x23)),
    ("page_up", extended(0x21)),
    ("page_down", extended(0x22)),
    ("win", extended(0x5B)),
    ("menu", extended(0x5D)),
    ("print_screen", extended(0x2C)),
    ("caps_lock", key(0x14)),
    ("ctrl", key(0x11)),
    ("alt", key(0x12)),
    ("shift", key(0x10)),
];

pub const MODIFIERS: [&str; 4] = ["ctrl", "alt", "shift", "win"];

pub const CONTROL: Key = key(0x11);
pub const ALT: Key = key(0x12);
pub const SHIFT: Key = key(0x10);
pub const WIN: Key = extended(0x5B);

/// `WM_KEYDOWN`/`WM_KEYUP` 등의 lParam: 반복 1회, 스캔 코드, 확장 키, Alt 눌림, 이전 상태와 뗌 비트.
pub fn key_lparam(scan: u32, extended: bool, up: bool, alt: bool) -> isize {
    let mut lparam: u32 = 1 | ((scan & 0xFF) << 16);
    if extended {
        lparam |= 1 << 24;
    }
    if alt {
        lparam |= 1 << 29;
    }
    if up {
        lparam |= (1 << 30) | (1 << 31);
    }
    // 비트 그대로 부호 있는 값으로 넘긴다(뗌 비트가 서면 음수가 된다).
    lparam as i32 as isize
}

/// `enter`, `a`, `7`, `f5` 같은 키 이름. 대소문자와 `-`/`_`를 구분하지 않는다.
pub fn parse_key(name: &str) -> Result<Key, String> {
    let name = normalize(name);
    if let Some((_, key)) = NAMED_KEYS.iter().find(|(known, _)| *known == name) {
        return Ok(*key);
    }
    let aliases = [
        ("return", "enter"),
        ("esc", "escape"),
        ("del", "delete"),
        ("pgup", "page_up"),
        ("pgdn", "page_down"),
        ("control", "ctrl"),
    ];
    if let Some((_, target)) = aliases.iter().find(|(alias, _)| *alias == name) {
        return parse_key(target);
    }
    let mut chars = name.chars();
    if let (Some(single), None) = (chars.next(), chars.next())
        && (single.is_ascii_lowercase() || single.is_ascii_digit())
    {
        return Ok(key(u16::from(single.to_ascii_uppercase() as u8)));
    }
    if let Some(number) = name
        .strip_prefix('f')
        .and_then(|rest| rest.parse::<u16>().ok())
        && (1..=24).contains(&number)
    {
        return Ok(key(0x70 + number - 1));
    }
    Err(format!(
        "Unknown key `{name}`. Use a letter, a digit, f1-f24 or one of: {}.",
        NAMED_KEYS.map(|(name, _)| name).join(", ")
    ))
}

/// 수정자 키(`ctrl`, `alt`, `shift`, `win`).
pub fn parse_modifier(name: &str) -> Result<Key, String> {
    let name = normalize(name);
    let name = if name == "control" {
        "ctrl".into()
    } else {
        name
    };
    if !MODIFIERS.contains(&name.as_str()) {
        return Err(format!(
            "Unknown modifier `{name}`. Use: {}.",
            MODIFIERS.join(", ")
        ));
    }
    parse_key(&name)
}

fn normalize(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('-', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_named_letter_digit_and_function_keys() {
        assert_eq!(parse_key("Enter"), Ok(key(0x0D)));
        assert_eq!(parse_key("page-down"), Ok(extended(0x22)));
        assert_eq!(parse_key("esc"), Ok(key(0x1B)));
        assert_eq!(parse_key("s"), Ok(key(u16::from(b'S'))));
        assert_eq!(parse_key("7"), Ok(key(u16::from(b'7'))));
        assert_eq!(parse_key("F5"), Ok(key(0x74)));
        assert_eq!(parse_key("f24"), Ok(key(0x87)));
        assert!(parse_key("f25").is_err());
        assert!(parse_key("ㄱ").is_err());
    }

    #[test]
    fn builds_key_message_lparams() {
        assert_eq!(key_lparam(0x1E, false, false, false), 0x001E_0001);
        assert_eq!(key_lparam(0x1C, true, false, false), 0x011C_0001);
        assert_eq!(
            key_lparam(0x1E, false, true, false),
            0xC01E_0001_u32 as i32 as isize
        );
        assert_eq!(key_lparam(0x21, false, false, true), 0x2021_0001);
        assert_eq!(parse_modifier("ctrl"), Ok(CONTROL));
        assert_eq!(parse_modifier("win"), Ok(WIN));
    }

    #[test]
    fn accepts_only_modifier_keys_as_modifiers() {
        assert_eq!(parse_modifier("Control"), Ok(key(0x11)));
        assert_eq!(parse_modifier("win"), Ok(extended(0x5B)));
        assert!(parse_modifier("enter").is_err());
    }
}
