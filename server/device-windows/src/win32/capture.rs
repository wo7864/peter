//! 화면 영역은 GDI BitBlt로 화면에 보이는 그대로(위에 덮인 창 포함) 찍는다.
//! 창 하나는 PrintWindow(PW_RENDERFULLCONTENT)로 가려져 있어도 그 창만 찍는다.

use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP, HDC,
        HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
    },
    Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
    UI::WindowsAndMessaging::{GetWindowRect, PW_RENDERFULLCONTENT},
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

/// 화면 영역을 찍는다.
pub fn capture(rect: Rect) -> Result<Bgra, String> {
    render(rect.width(), rect.height(), |memory, screen, w, h| {
        // SAFETY: 두 DC는 `render`가 살려 둔 유효한 DC다.
        unsafe {
            BitBlt(
                memory,
                0,
                0,
                w,
                h,
                Some(screen),
                rect.left,
                rect.top,
                SRCCOPY | CAPTUREBLT,
            )
        }
        .map_err(|error| format!("BitBlt failed: {error}"))
    })
}

/// 창 하나를 PrintWindow로 찍어 `rect`(화면 좌표, 창 안쪽) 부분만 잘라 낸다.
/// 다른 창에 가려져 있어도 그 창의 내용이 찍힌다. 빈 이미지가 오면 에러.
pub fn capture_window(handle: isize, rect: Rect) -> Result<Bgra, String> {
    let target = super::hwnd(handle);
    let mut full = RECT::default();
    // SAFETY: `full`은 이 호출 동안 살아 있는 지역 변수다.
    unsafe { GetWindowRect(target, &raw mut full) }
        .map_err(|error| format!("window {handle:#x} is gone: {error}"))?;
    let full = Rect {
        left: full.left,
        top: full.top,
        right: full.right,
        bottom: full.bottom,
    };
    let image = render(full.width(), full.height(), |memory, _, _, _| {
        // SAFETY: 창 핸들과 `render`가 살려 둔 메모리 DC를 넘긴다.
        let printed =
            unsafe { PrintWindow(target, memory, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)) };
        if printed.as_bool() {
            Ok(())
        } else {
            Err("PrintWindow failed".into())
        }
    })?;
    if image
        .pixels
        .chunks_exact(4)
        .all(|pixel| pixel[..3] == [0, 0, 0])
    {
        return Err("PrintWindow returned a blank image".into());
    }
    let area = rect
        .intersect(full)
        .ok_or_else(|| format!("window {handle:#x} does not cover the requested area"))?;
    Ok(crop(
        &image,
        area.left.abs_diff(full.left),
        area.top.abs_diff(full.top),
        area.width(),
        area.height(),
    ))
}

/// 이미지의 일부를 잘라 낸다. 호출하는 쪽이 범위를 이미지 안으로 맞춘다.
fn crop(image: &Bgra, x: u32, y: u32, width: u32, height: u32) -> Bgra {
    let stride = image.width as usize * 4;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for row in y..y + height {
        let start = row as usize * stride + x as usize * 4;
        pixels.extend_from_slice(&image.pixels[start..start + width as usize * 4]);
    }
    Bgra {
        width,
        height,
        pixels,
    }
}

/// `width`x`height` 비트맵을 만들어 `draw(메모리 DC, 화면 DC, 너비, 높이)`로 그린 뒤 픽셀을 읽는다.
fn render(
    width: u32,
    height: u32,
    draw: impl FnOnce(HDC, HDC, i32, i32) -> Result<(), String>,
) -> Result<Bgra, String> {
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
        let drawn = draw(memory.0, screen.0, w, h);
        SelectObject(memory.0, previous);
        drawn?;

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
