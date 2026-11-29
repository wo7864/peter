//! Windows 내장 OCR(Windows.Media.Ocr)로 화면 글자를 읽는다.
//! 게임의 일반 글꼴(전투 글, 골드, 메뉴)은 잘 읽지만, 세그먼트 숫자 글꼴은 `seg`가 맡는다.

use image::RgbaImage;

/// OCR이 찾은 한 줄과 그 위치(원본 픽셀).
#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub x: u32,
    pub y: u32,
}

#[cfg(windows)]
pub fn recognize(image: &RgbaImage) -> Result<Vec<Line>, String> {
    use windows::{
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };

    let run = || -> windows::core::Result<Vec<Line>> {
        let mut bgra = image.as_raw().clone();
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            // 원시 화면 캡처의 알파 값이 OCR을 방해할 수 있어 불투명으로 맞춘다.
            pixel[3] = 255;
        }
        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let buffer = writer.DetachBuffer()?;
        let width = i32::try_from(image.width()).unwrap_or(i32::MAX);
        let height = i32::try_from(image.height()).unwrap_or(i32::MAX);
        let bitmap =
            SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width, height)?;
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let result = engine.RecognizeAsync(&bitmap)?.join()?;
        let lines = result.Lines()?;
        let mut out = Vec::new();
        for index in 0..lines.Size()? {
            let line = lines.GetAt(index)?;
            let words = line.Words()?;
            if words.Size()? == 0 {
                continue;
            }
            let rect = words.GetAt(0)?.BoundingRect()?;
            out.push(Line {
                text: line.Text()?.to_string(),
                x: rect.X.max(0.0) as u32,
                y: rect.Y.max(0.0) as u32,
            });
        }
        Ok(out)
    };
    run().map_err(|error| format!("Windows OCR이 실패했습니다: {error}"))
}

#[cfg(not(windows))]
pub fn recognize(_image: &RgbaImage) -> Result<Vec<Line>, String> {
    Err("화면 글 읽기에는 Windows OCR이 필요합니다".into())
}
