//! 클립보드의 텍스트를 읽는다.

use windows::Win32::{
    Foundation::{HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        },
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
};

/// 다른 앱이 클립보드를 잡고 있을 때 다시 시도하는 횟수와 간격.
const OPEN_ATTEMPTS: u32 = 10;
const OPEN_RETRY_MS: u64 = 50;

/// 연 클립보드. 놓을 때 닫는다.
struct Opened;

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: `OpenClipboard`가 성공한 뒤에만 만들어지므로 한 번만 닫는다.
        let _ = unsafe { CloseClipboard() };
    }
}

/// 클립보드의 유니코드 텍스트. 텍스트가 없으면 `None`.
pub fn read_text() -> Result<Option<String>, String> {
    let _opened = open()?;
    let format = u32::from(CF_UNICODETEXT.0);
    // SAFETY: 클립보드를 연 상태에서 형식 값만 넘기는 조회 함수다.
    if unsafe { IsClipboardFormatAvailable(format) }.is_err() {
        return Ok(None);
    }
    // SAFETY: 클립보드를 연 상태다. 돌려받은 핸들은 클립보드가 소유하므로 해제하지 않는다.
    let data = unsafe { GetClipboardData(format) }
        .map_err(|error| format!("GetClipboardData failed: {error}"))?;
    let memory = HGLOBAL(data.0);
    // SAFETY: CF_UNICODETEXT 데이터는 전역 메모리 핸들이다. 잠근 동안만 읽고,
    // `GlobalSize`가 알려 준 크기 안에서만 읽은 뒤 잠금을 푼다.
    unsafe {
        let pointer = GlobalLock(memory).cast::<u16>();
        if pointer.is_null() {
            return Err("GlobalLock failed on the clipboard data".into());
        }
        let units = GlobalSize(memory) / size_of::<u16>();
        let slice = std::slice::from_raw_parts(pointer, units);
        let length = slice.iter().position(|&unit| unit == 0).unwrap_or(units);
        let text = String::from_utf16_lossy(&slice[..length]);
        let _ = GlobalUnlock(memory);
        Ok(Some(text))
    }
}

fn open() -> Result<Opened, String> {
    let mut last_error = None;
    for _ in 0..OPEN_ATTEMPTS {
        // SAFETY: 소유 창 없이 연다. 성공하면 `Opened`가 닫는다.
        match unsafe { OpenClipboard(None::<HWND>) } {
            Ok(()) => return Ok(Opened),
            Err(error) => last_error = Some(error),
        }
        super::pause(OPEN_RETRY_MS);
    }
    Err(format!(
        "Another app is holding the clipboard: {}",
        last_error
            .map(|error| error.to_string())
            .unwrap_or_default()
    ))
}
