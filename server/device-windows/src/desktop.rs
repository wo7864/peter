//! Windows 데스크톱. Win32·COM 호출은 모두 전용 스레드 하나에서 차례로 실행한다.
//! UI Automation 객체가 그 스레드에 묶여 있고, 입력이 섞이지 않게 하기 위해서다.

use std::{
    io::Cursor,
    sync::{Mutex, PoisonError, mpsc},
    thread,
};

use domain::device::{Frame, ImageFormat};
use image::{DynamicImage, RgbImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
use tokio::sync::oneshot;

use crate::{
    geometry::Rect,
    keys::Key,
    ui_tree::{UiElement, UiSnapshot},
    win32::{self, Bgra, State},
};

pub use crate::win32::{Button, WindowInfo};

const JPEG_QUALITY: u8 = 80;

type Job = Box<dyn FnOnce(&mut State) + Send>;

pub struct WindowsDesktop {
    jobs: Mutex<mpsc::Sender<Job>>,
    /// 마지막 UI 트리. 요소 번호를 해석할 때 쓴다(COM 객체는 작업 스레드가 따로 들고 있다).
    tree: Mutex<Option<UiSnapshot>>,
}

impl WindowsDesktop {
    /// 프로세스를 DPI 인식으로 선언하고 작업 스레드를 띄운다. 서버 시작 시 한 번 만든다.
    pub fn new() -> Self {
        win32::set_dpi_awareness();
        let (sender, receiver) = mpsc::channel::<Job>();
        let spawned = thread::Builder::new()
            .name("windows-desktop".into())
            .spawn(move || {
                let mut state = State::new();
                while let Ok(job) = receiver.recv() {
                    job(&mut state);
                }
            });
        if let Err(error) = spawned {
            tracing::error!(%error, "failed to start the Windows desktop thread");
        }
        Self {
            jobs: Mutex::new(sender),
            tree: Mutex::new(None),
        }
    }

    /// 작업 스레드에서 `job`을 실행하고 결과를 기다린다.
    async fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut State) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (reply, result) = oneshot::channel();
        let job: Job = Box::new(move |state| {
            let _ = reply.send(job(state));
        });
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(job)
            .map_err(|_| "the Windows desktop thread has stopped".to_owned())?;
        result
            .await
            .map_err(|_| "the Windows desktop thread has stopped".to_owned())?
    }

    pub async fn virtual_screen(&self) -> Result<Rect, String> {
        self.call(|state| Ok(state.virtual_screen())).await
    }

    pub async fn windows(&self) -> Result<Vec<WindowInfo>, String> {
        self.call(|state| Ok(state.windows())).await
    }

    pub async fn window(&self, handle: isize) -> Result<WindowInfo, String> {
        self.call(move |state| state.window(handle)).await
    }

    pub async fn foreground(&self) -> Result<Option<isize>, String> {
        self.call(|state| Ok(state.foreground())).await
    }

    pub async fn activate(&self, handle: isize) -> Result<(), String> {
        self.call(move |state| state.activate(handle)).await
    }

    /// 화면 영역을 찍어 긴 변을 `max_long_side` 이하로 줄인 JPEG로 돌려준다.
    pub async fn capture(&self, rect: Rect, max_long_side: u32) -> Result<Frame, String> {
        self.call(move |state| {
            let bgra = state.capture(rect)?;
            encode(bgra, max_long_side)
        })
        .await
    }

    /// 클립보드의 텍스트. 텍스트가 없으면 `None`.
    pub async fn read_clipboard(&self) -> Result<Option<String>, String> {
        self.call(|state| state.read_clipboard()).await
    }

    pub async fn click(&self, x: i32, y: i32, button: Button, double: bool) -> Result<(), String> {
        self.call(move |state| state.click(x, y, button, double))
            .await
    }

    pub async fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<(), String> {
        self.call(move |state| state.scroll(x, y, dx, dy)).await
    }

    pub async fn type_text(&self, text: String) -> Result<(), String> {
        self.call(move |state| state.type_text(&text)).await
    }

    pub async fn press_keys(&self, modifiers: Vec<Key>, key: Key) -> Result<(), String> {
        self.call(move |state| state.press_keys(&modifiers, key))
            .await
    }

    /// 창의 UI 트리를 읽고 마지막 트리로 남긴다.
    pub async fn ui_tree(
        &self,
        handle: isize,
        max_depth: usize,
        max_elements: usize,
    ) -> Result<UiSnapshot, String> {
        let snapshot = self
            .call(move |state| state.ui_tree(handle, max_depth, max_elements))
            .await?;
        *self.tree.lock().unwrap_or_else(PoisonError::into_inner) = Some(snapshot.clone());
        Ok(snapshot)
    }

    /// 마지막 UI 트리의 요소.
    pub fn element(&self, id: usize) -> Result<UiElement, String> {
        let tree = self.tree.lock().unwrap_or_else(PoisonError::into_inner);
        let snapshot = tree
            .as_ref()
            .ok_or("No UI tree yet. Call windows_get_ui_tree first.")?;
        snapshot.element(id).cloned().ok_or_else(|| {
            format!(
                "Element [{id}] is not in the latest UI tree ({} elements). Read the tree again.",
                snapshot.elements.len()
            )
        })
    }

    /// 마지막 UI 트리의 요소를 InvokePattern으로 누른다.
    pub async fn invoke(&self, id: usize) -> Result<(), String> {
        self.call(move |state| state.invoke(id)).await
    }
}

impl Default for WindowsDesktop {
    fn default() -> Self {
        Self::new()
    }
}

fn encode(bgra: Bgra, max_long_side: u32) -> Result<Frame, String> {
    let Bgra {
        width,
        height,
        pixels,
    } = bgra;
    let rgb: Vec<u8> = pixels
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0]])
        .collect();
    let image = RgbImage::from_raw(width, height, rgb).ok_or("captured pixels do not match the size")?;
    let (target_width, target_height) = crate::geometry::fit(width, height, max_long_side);
    let image = if (target_width, target_height) == (width, height) {
        image
    } else {
        image::imageops::resize(&image, target_width, target_height, FilterType::Triangle)
    };
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(Cursor::new(&mut bytes), JPEG_QUALITY)
        .encode_image(&DynamicImage::ImageRgb8(image))
        .map_err(|error| format!("failed to encode the screenshot: {error}"))?;
    Ok(Frame {
        bytes,
        format: ImageFormat::Jpeg,
        width: target_width,
        height: target_height,
        device_width: width,
        device_height: height,
    })
}
