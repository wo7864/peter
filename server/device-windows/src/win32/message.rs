//! 창에 마우스·키보드 메시지를 직접 보낸다(PostMessage). 실제 커서와 포커스를 건드리지 않아
//! 사용자가 컴퓨터를 쓰는 중에도 조작할 수 있다. 다만 받는 앱이 무시할 수 있어(Chromium 등)
//! 보냈다고 성공을 단정하지 않는다.

use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyboardState, IsWindowEnabled, MAPVK_VK_TO_VSC, MapVirtualKeyW, SetKeyboardState,
        },
        WindowsAndMessaging::{
            GA_ROOT, GUITHREADINFO, GW_CHILD, GW_HWNDNEXT, GWL_EXSTYLE, GetAncestor, GetClassNameW,
            GetGUIThreadInfo, GetWindow, GetWindowLongPtrW, GetWindowRect,
            GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CHAR, WM_KEYDOWN, WM_KEYUP,
            WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
            WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDBLCLK,
            WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_EX_LAYERED,
            WS_EX_TRANSPARENT, WindowFromPoint,
        },
    },
};

use super::{handle, hwnd, input::Button};
use crate::{
    geometry::pack_point,
    keys::{ALT, CONTROL, Key, SHIFT, WIN, key_lparam},
};

/// 휠 한 칸.
const WHEEL_DELTA: i32 = 120;
/// `WM_*BUTTON*`의 wParam에 넣는 버튼 상태(MK_LBUTTON 등).
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_MBUTTON: usize = 0x0010;
/// 수정자 키 상태를 잠깐 바꿔 둔 뒤, 대상 앱이 메시지를 처리하도록 기다리는 시간.
const MODIFIER_HOLD_MS: u64 = 150;

impl Button {
    /// (누름, 뗌, 더블클릭, 버튼 상태).
    fn messages(self) -> (u32, u32, u32, usize) {
        match self {
            Self::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, MK_LBUTTON),
            Self::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, WM_RBUTTONDBLCLK, MK_RBUTTON),
            Self::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MBUTTONDBLCLK, MK_MBUTTON),
        }
    }
}

fn post(target: HWND, message: u32, wparam: usize, lparam: isize) -> Result<(), String> {
    // SAFETY: 값만 넘긴다. 창이 사라졌거나 UIPI로 막히면 에러가 돌아온다.
    unsafe { PostMessageW(Some(target), message, WPARAM(wparam), LPARAM(lparam)) }.map_err(
        |error| {
            format!(
                "PostMessage to window {:#x} failed: {error}",
                handle(target)
            )
        },
    )
}

/// 화면 좌표 아래에 있는 최상위 창(가려진 창이 아니라 화면에 보이는 창).
pub fn window_at(x: i32, y: i32) -> Option<isize> {
    // SAFETY: 좌표 값만 넘기는 조회 함수다.
    let found = unsafe { WindowFromPoint(POINT { x, y }) };
    if found.is_invalid() {
        return None;
    }
    // SAFETY: 위에서 얻은 핸들의 조회다.
    let root = unsafe { GetAncestor(found, GA_ROOT) };
    Some(handle(if root.is_invalid() { found } else { root }))
}

/// `root` 창 안에서 화면 좌표 아래에 있는 가장 깊은 자식 창과 그 클라이언트 좌표.
/// 점이 창 밖이면 에러.
fn child_at(root: isize, x: i32, y: i32) -> Result<(HWND, POINT), String> {
    let mut current = hwnd(root);
    let mut rect = RECT::default();
    // SAFETY: `rect`는 이 호출 동안 살아 있는 지역 변수다.
    unsafe { GetWindowRect(current, &raw mut rect) }
        .map_err(|error| format!("window {root:#x} is gone: {error}"))?;
    if x < rect.left || y < rect.top || x >= rect.right || y >= rect.bottom {
        return Err(format!("({x}, {y}) is outside window {root:#x}"));
    }
    while let Some(child) = topmost_child_at(current, x, y) {
        current = child;
    }
    let mut point = POINT { x, y };
    // SAFETY: `point`는 지역 변수다. 실패하면 좌표가 그대로 남는다.
    let _ = unsafe { ScreenToClient(current, &raw mut point) };
    Ok((current, point))
}

/// `parent`의 바로 아래 자식 중 화면 좌표를 덮는 맨 위 창. 숨겨졌거나 꺼진 창과,
/// 클릭이 통과하는 겹침 창(투명이면서 레이어드, 예: Chromium의 `Intermediate D3D Window`)은 건너뛴다.
/// `ChildWindowFromPointEx(CWP_SKIPTRANSPARENT)`는 투명 스타일만 보고 Chromium의 콘텐츠 창
/// (`Chrome_RenderWidgetHostHWND`)까지 건너뛰어 쓰지 않는다.
fn topmost_child_at(parent: HWND, x: i32, y: i32) -> Option<HWND> {
    let click_through = (WS_EX_TRANSPARENT | WS_EX_LAYERED).0 as isize;
    // SAFETY: 창 핸들의 조회다. 자식이 없으면 에러가 온다.
    let mut child = unsafe { GetWindow(parent, GW_CHILD) }.ok();
    while let Some(current) = child {
        let mut rect = RECT::default();
        // SAFETY: 아래는 모두 창 핸들의 조회이고, `rect`는 지역 변수다.
        let hit = unsafe {
            IsWindowVisible(current).as_bool()
                && IsWindowEnabled(current).as_bool()
                && GetWindowLongPtrW(current, GWL_EXSTYLE) & click_through != click_through
                && GetWindowRect(current, &raw mut rect).is_ok()
        } && x >= rect.left
            && y >= rect.top
            && x < rect.right
            && y < rect.bottom;
        if hit {
            return Some(current);
        }
        // SAFETY: 위와 같다. 마지막 형제 다음에는 에러가 온다.
        child = unsafe { GetWindow(current, GW_HWNDNEXT) }.ok();
    }
    None
}

/// UWP 앱(`ApplicationFrameWindow`)은 보낸 마우스·키 메시지를 처리하지 않는다(계산기에서 확인).
/// 보내 놓고 성공처럼 알리지 않도록 미리 거른다.
fn check_accepts_messages(window: HWND) -> Result<(), String> {
    // SAFETY: 창 핸들의 조회다.
    let root = unsafe { GetAncestor(window, GA_ROOT) };
    let root = if root.is_invalid() { window } else { root };
    let mut class = [0u16; 64];
    // SAFETY: 버퍼 길이를 슬라이스로 넘긴다.
    let length = unsafe { GetClassNameW(root, &mut class) };
    let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)]);
    if class == "ApplicationFrameWindow" {
        return Err(format!(
            "window {:#x} is a UWP app, which ignores window messages; use `element_id` from the UI tree",
            handle(root)
        ));
    }
    Ok(())
}

/// 창 안의 화면 좌표를 클릭한다. 메시지를 받은 자식 창 핸들을 돌려준다.
pub fn click(root: isize, x: i32, y: i32, button: Button, double: bool) -> Result<isize, String> {
    check_accepts_messages(hwnd(root))?;
    let (target, point) = child_at(root, x, y)?;
    let lparam = pack_point(point.x, point.y);
    let (down, up, double_click, state) = button.messages();
    post(target, WM_MOUSEMOVE, 0, lparam)?;
    post(target, down, state, lparam)?;
    post(target, up, 0, lparam)?;
    if double {
        post(target, double_click, state, lparam)?;
        post(target, up, 0, lparam)?;
    }
    Ok(handle(target))
}

/// 화면 좌표 아래 자식 창에 휠 메시지를 보낸다. `dy`가 양수면 아래로, `dx`가 양수면 오른쪽으로.
pub fn scroll(root: isize, x: i32, y: i32, dx: i32, dy: i32) -> Result<isize, String> {
    check_accepts_messages(hwnd(root))?;
    let (target, _) = child_at(root, x, y)?;
    // 휠 메시지의 lParam은 화면 좌표다. wParam 위 16비트에 부호 있는 휠 양을 넣는다.
    let lparam = pack_point(x, y);
    let wheel = |delta: i32| (delta as i16 as u16 as usize) << 16;
    // 휠을 앞으로(양수) 굴리면 위로 스크롤된다.
    for _ in 0..dy.unsigned_abs() {
        post(
            target,
            WM_MOUSEWHEEL,
            wheel(-dy.signum() * WHEEL_DELTA),
            lparam,
        )?;
    }
    for _ in 0..dx.unsigned_abs() {
        post(
            target,
            WM_MOUSEHWHEEL,
            wheel(dx.signum() * WHEEL_DELTA),
            lparam,
        )?;
    }
    Ok(handle(target))
}

/// 창이 속한 스레드에서 키보드 포커스를 가진 창. 알 수 없거나 다른 창의 것이면 창 자신.
pub fn focus_of(window: isize) -> isize {
    let root = hwnd(window);
    // SAFETY: 창 핸들의 조회다.
    let thread = unsafe { GetWindowThreadProcessId(root, None) };
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..GUITHREADINFO::default()
    };
    // SAFETY: `info`는 크기를 채운 지역 변수다.
    if thread == 0 || unsafe { GetGUIThreadInfo(thread, &raw mut info) }.is_err() {
        return window;
    }
    let focus = info.hwndFocus;
    // SAFETY: 조회 함수다.
    if focus.is_invalid() || unsafe { GetAncestor(focus, GA_ROOT) } != root {
        return window;
    }
    handle(focus)
}

/// 글자를 WM_CHAR로 보낸다. 줄바꿈과 탭은 키 메시지로 보낸다.
pub fn type_text(window: isize, text: &str) -> Result<(), String> {
    let target = hwnd(window);
    check_accepts_messages(target)?;
    let enter = Key {
        vk: 0x0D,
        extended: false,
    };
    let tab = Key {
        vk: 0x09,
        extended: false,
    };
    for c in text.chars().filter(|&c| c != '\r') {
        match c {
            '\n' => post_key(target, enter, false)?,
            '\t' => post_key(target, tab, false)?,
            _ => {
                let mut units = [0u16; 2];
                for &unit in c.encode_utf16(&mut units).iter() {
                    post(target, WM_CHAR, usize::from(unit), 1)?;
                }
            }
        }
    }
    Ok(())
}

fn post_key(target: HWND, key: Key, alt: bool) -> Result<(), String> {
    // SAFETY: 값만 넘기는 변환 함수다.
    let scan = unsafe { MapVirtualKeyW(u32::from(key.vk), MAPVK_VK_TO_VSC) };
    let (down, up) = if alt {
        (WM_SYSKEYDOWN, WM_SYSKEYUP)
    } else {
        (WM_KEYDOWN, WM_KEYUP)
    };
    let vk = usize::from(key.vk);
    post(target, down, vk, key_lparam(scan, key.extended, false, alt))?;
    post(target, up, vk, key_lparam(scan, key.extended, true, alt))
}

/// 수정자 키를 누른 채로 키를 한 번 누른다. 수정자는 대상 스레드의 키보드 상태를 잠깐 바꿔
/// 흉내 낸다(앱은 보통 GetKeyState로 수정자를 확인한다). Win 키는 메시지로 보낼 수 없다.
pub fn press_keys(window: isize, modifiers: &[Key], key: Key) -> Result<(), String> {
    if modifiers.contains(&WIN) || key == WIN {
        return Err("the Win key cannot be sent as a window message".into());
    }
    let target = hwnd(window);
    check_accepts_messages(target)?;
    let alt = modifiers.contains(&ALT);
    if modifiers.is_empty() {
        return post_key(target, key, false);
    }
    let held = HeldModifiers::hold(target, modifiers)?;
    for &modifier in modifiers {
        // SAFETY: 값만 넘기는 변환 함수다.
        let scan = unsafe { MapVirtualKeyW(u32::from(modifier.vk), MAPVK_VK_TO_VSC) };
        let message = if alt { WM_SYSKEYDOWN } else { WM_KEYDOWN };
        post(
            target,
            message,
            usize::from(modifier.vk),
            key_lparam(scan, modifier.extended, false, alt),
        )?;
    }
    post_key(target, key, alt)?;
    for &modifier in modifiers.iter().rev() {
        // SAFETY: 위와 같다.
        let scan = unsafe { MapVirtualKeyW(u32::from(modifier.vk), MAPVK_VK_TO_VSC) };
        let message = if alt { WM_SYSKEYUP } else { WM_KEYUP };
        post(
            target,
            message,
            usize::from(modifier.vk),
            key_lparam(scan, modifier.extended, true, alt),
        )?;
    }
    super::pause(MODIFIER_HOLD_MS);
    drop(held);
    Ok(())
}

/// 대상 스레드의 입력 상태에 붙어 수정자 키를 눌린 상태로 바꿔 둔다. 놓을 때 되돌리고 떨어진다.
struct HeldModifiers {
    ours: u32,
    theirs: u32,
    saved: [u8; 256],
}

impl HeldModifiers {
    fn hold(target: HWND, modifiers: &[Key]) -> Result<Self, String> {
        // SAFETY: 창 핸들과 스레드 id만 넘긴다. 붙은 입력 상태는 `Drop`에서 되돌리고 뗀다.
        unsafe {
            let theirs = GetWindowThreadProcessId(target, None);
            let ours = GetCurrentThreadId();
            if theirs == 0 || theirs == ours || !AttachThreadInput(ours, theirs, true).as_bool() {
                return Err("cannot attach to the window's input to hold modifier keys".into());
            }
            let mut saved = [0u8; 256];
            let _ = GetKeyboardState(&mut saved);
            let mut state = saved;
            for &modifier in modifiers {
                for vk in sided(modifier) {
                    state[usize::from(vk)] |= 0x80;
                }
            }
            let held = Self {
                ours,
                theirs,
                saved,
            };
            SetKeyboardState(&state)
                .map_err(|error| format!("SetKeyboardState failed: {error}"))?;
            Ok(held)
        }
    }
}

impl Drop for HeldModifiers {
    fn drop(&mut self) {
        // SAFETY: `hold`에서 붙은 두 스레드를 되돌리고 뗀다.
        unsafe {
            let _ = SetKeyboardState(&self.saved);
            let _ = AttachThreadInput(self.ours, self.theirs, false);
        }
    }
}

/// 수정자 키와 그 왼쪽 키(VK_LCONTROL 등). 앱이 어느 쪽을 확인해도 눌린 것으로 보이게 한다.
fn sided(modifier: Key) -> [u16; 2] {
    match modifier {
        CONTROL => [CONTROL.vk, 0xA2],
        SHIFT => [SHIFT.vk, 0xA0],
        ALT => [ALT.vk, 0xA4],
        other => [other.vk, other.vk],
    }
}
