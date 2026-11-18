//! GDI BitBlt로 화면 영역을 캡처한다. 화면에 보이는 그대로(위에 덮인 창 포함) 찍힌다.

use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP,
        HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
    },
};

use crate::geometry::Rect;

/// 위에서 아래로 놓인 32비트 BGRA 픽셀.
pub struct Bgra {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// 화면 DC. 놓을 때 반납한다.
struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: `GetDC(None)`이 준 DC를 한 번만 반납한다.
        unsafe { ReleaseDC(None::<HWND>, self.0) };
    }
}

/// 메모리 DC. 놓을 때 지운다.
struct MemoryDc(HDC);

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: `CreateCompatibleDC`가 만든 DC를 한 번만 지운다.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// 비트맵. 놓을 때 지운다(먼저 DC에서 빠져 있어야 한다).
struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: `CreateCompatibleBitmap`이 만든 비트맵을 한 번만 지운다.
        let _ = unsafe { DeleteObject(HGDIOBJ::from(self.0)) };
    }
}

pub fn capture(rect: Rect) -> Result<Bgra, String> {
    let (width, height) = (rect.width(), rect.height());
    let (Ok(w), Ok(h)) = (i32::try_from(width), i32::try_from(height)) else {
        return Err("capture area is too large".into());
    };
    if width == 0 || height == 0 {
        return Err("capture area is empty".into());
    }
    // SAFETY: 아래 GDI 핸들은 모두 가드 구조체가 소유하고 역순으로 정리한다.
    // 비트맵은 DC에서 빼낸 뒤(SelectObject로 원래 객체를 돌려놓은 뒤)에 지워진다.
    unsafe {
        let screen = ScreenDc(GetDC(None::<HWND>));
        if screen.0.is_invalid() {
            return Err("GetDC failed".into());
        }
        let bitmap = Bitmap(CreateCompatibleBitmap(screen.0, w, h));
        if bitmap.0.is_invalid() {
            return Err("CreateCompatibleBitmap failed".into());
        }
        let memory = MemoryDc(CreateCompatibleDC(Some(screen.0)));
        if memory.0.is_invalid() {
            return Err("CreateCompatibleDC failed".into());
        }
        let previous = SelectObject(memory.0, HGDIOBJ::from(bitmap.0));
        let copied = BitBlt(
            memory.0,
            0,
            0,
            w,
            h,
            Some(screen.0),
            rect.left,
            rect.top,
            SRCCOPY | CAPTUREBLT,
        );
        SelectObject(memory.0, previous);
        copied.map_err(|error| format!("BitBlt failed: {error}"))?;

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // 음수 높이는 위에서 아래로 놓인 비트맵이다.
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..BITMAPINFOHEADER::default()
            },
            ..BITMAPINFO::default()
        };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let lines = GetDIBits(
            memory.0,
            bitmap.0,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &raw mut info,
            DIB_RGB_COLORS,
        );
        if lines != h {
            return Err(format!("GetDIBits copied {lines} of {h} lines"));
        }
        Ok(Bgra {
            width,
            height,
            pixels,
        })
    }
}
