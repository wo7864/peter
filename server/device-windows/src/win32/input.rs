//! `SendInput`으로 마우스·키보드 입력을 보낸다.

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS,
        MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
        MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
        MOUSEINPUT, SendInput, VIRTUAL_KEY,
    },
    WindowsAndMessaging::SetCursorPos,
};

use crate::keys::Key;

/// 휠 한 칸.
const WHEEL_DELTA: i32 = 120;
/// 한 번에 보내는 글자 수. 너무 많이 몰아 보내면 받는 앱이 글자를 놓친다.
const TEXT_CHUNK: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    fn flags(self) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
        match self {
            Self::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            Self::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            Self::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        }
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                // 휠 양은 부호 있는 값을 u32 비트 그대로 넣는다.
                mouseData: data as u32,
                dwFlags: flags,
                ..MOUSEINPUT::default()
            },
        },
    }
}

fn keyboard(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                ..KEYBDINPUT::default()
            },
        },
    }
}

fn key_event(key: Key, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if key.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    keyboard(key.vk, 0, flags)
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    let sent = super::automated_input(|| {
        // SAFETY: 슬라이스와 INPUT 크기를 그대로 넘긴다.
        unsafe { SendInput(inputs, size_of::<INPUT>() as i32) }
    });
    if sent as usize != inputs.len() {
        return Err(format!(
            "SendInput delivered {sent} of {} events: {}. Input may be blocked by another desktop (UAC, lock screen).",
            inputs.len(),
            windows::core::Error::from_thread()
        ));
    }
    Ok(())
}

fn move_cursor(x: i32, y: i32) -> Result<(), String> {
    super::automated_input(|| {
        // SAFETY: 좌표 값만 넘긴다.
        unsafe { SetCursorPos(x, y) }
    })
    .map_err(|error| format!("SetCursorPos failed: {error}"))?;
    super::pause(30);
    Ok(())
}

pub fn click(x: i32, y: i32, button: Button, double: bool) -> Result<(), String> {
    move_cursor(x, y)?;
    let (down, up) = button.flags();
    let once = [mouse(down, 0), mouse(up, 0)];
    send(&once)?;
    if double {
        super::pause(60);
        send(&once)?;
    }
    Ok(())
}

/// `dy`가 양수면 아래로, `dx`가 양수면 오른쪽으로 한 칸씩 굴린다.
pub fn scroll(x: i32, y: i32, dx: i32, dy: i32) -> Result<(), String> {
    move_cursor(x, y)?;
    if dy != 0 {
        // 휠을 앞으로(양수) 굴리면 위로 스크롤된다.
        send(&[mouse(MOUSEEVENTF_WHEEL, -dy.saturating_mul(WHEEL_DELTA))])?;
    }
    if dx != 0 {
        send(&[mouse(MOUSEEVENTF_HWHEEL, dx.saturating_mul(WHEEL_DELTA))])?;
    }
    Ok(())
}

/// 글자를 유니코드 입력으로 보낸다(IME를 거치지 않아 한글도 그대로 들어간다).
/// 줄바꿈은 Enter, 탭은 Tab 키로 보낸다.
pub fn type_text(text: &str) -> Result<(), String> {
    let enter = Key {
        vk: 0x0D,
        extended: false,
    };
    let tab = Key {
        vk: 0x09,
        extended: false,
    };
    let chars: Vec<char> = text.chars().filter(|&c| c != '\r').collect();
    for chunk in chars.chunks(TEXT_CHUNK) {
        let mut inputs = Vec::new();
        for &c in chunk {
            match c {
                '\n' => inputs.extend([key_event(enter, false), key_event(enter, true)]),
                '\t' => inputs.extend([key_event(tab, false), key_event(tab, true)]),
                _ => {
                    let mut units = [0u16; 2];
                    for &unit in c.encode_utf16(&mut units).iter() {
                        inputs.push(keyboard(0, unit, KEYEVENTF_UNICODE));
                        inputs.push(keyboard(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                    }
                }
            }
        }
        send(&inputs)?;
        super::pause(20);
    }
    Ok(())
}

/// 수정자 키를 누른 채로 키를 한 번 누른다.
pub fn press_keys(modifiers: &[Key], key: Key) -> Result<(), String> {
    let mut inputs: Vec<INPUT> = modifiers.iter().map(|&m| key_event(m, false)).collect();
    inputs.push(key_event(key, false));
    inputs.push(key_event(key, true));
    inputs.extend(modifiers.iter().rev().map(|&m| key_event(m, true)));
    send(&inputs)
}
