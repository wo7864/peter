//! Windows 데스크톱. Win32·COM 호출은 모두 전용 스레드 하나에서 차례로 실행한다.
//! UI Automation 객체가 그 스레드에 묶여 있고, 입력이 섞이지 않게 하기 위해서다.

use std::{
    fmt,
    io::Cursor,
    str::FromStr,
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

/// 입력을 보내는 방식(`AGENT_WINDOWS_INPUT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputMode {
    /// UI Automation과 창 메시지를 먼저 쓰고, 그럴 수 없을 때만 실제 입력(SendInput)을 쓴다.
    #[default]
    Auto,
    /// 사용자의 커서·포커스를 절대 건드리지 않는다. 실제 입력이 필요하면 실패로 알린다.
    Background,
    /// 창을 앞으로 가져오고 실제 입력을 쓴다(요소는 UI Automation 우선).
    Foreground,
}

impl FromStr for InputMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "background" => Ok(Self::Background),
            "foreground" => Ok(Self::Foreground),
            other => Err(format!(
                "unknown Windows input mode `{other}`; use auto, background or foreground"
            )),
        }
    }
}

impl fmt::Display for InputMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Auto => "auto",
            Self::Background => "background",
            Self::Foreground => "foreground",
        })
    }
}

pub struct WindowsDesktop {
    mode: InputMode,
    jobs: Mutex<mpsc::Sender<Job>>,
    /// 마지막 UI 트리. 요소 번호를 해석할 때 쓴다(COM 객체는 작업 스레드가 따로 들고 있다).
    tree: Mutex<Option<UiSnapshot>>,
}

impl WindowsDesktop {
    /// 프로세스를 DPI 인식으로 선언하고 작업 스레드를 띄운다. 서버 시작 시 한 번 만든다.
    pub fn new(mode: InputMode) -> Self {
        tracing::debug!(%mode, "windows input mode");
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
            mode,
            jobs: Mutex::new(sender),
            tree: Mutex::new(None),
        }
    }

    pub fn mode(&self) -> InputMode {
        self.mode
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

    /// 사용자가 쓰던 창으로 포커스를 돌려준다(제목 없는 창도 받는다).
    pub async fn give_focus(&self, handle: isize) -> Result<(), String> {
        self.call(move |state| state.give_focus(handle)).await
    }

    /// 화면 영역을 찍어 긴 변을 `max_long_side` 이하로 줄인 JPEG로 돌려준다.
    pub async fn capture(&self, rect: Rect, max_long_side: u32) -> Result<Frame, String> {
        self.call(move |state| {
            let bgra = state.capture(rect)?;
            encode(bgra, max_long_side)
        })
        .await
    }

    /// 창 하나를 찍는다(가려져 있어도). 두 번째 값은 PrintWindow로 찍었는지다.
    pub async fn capture_window(
        &self,
        handle: isize,
        rect: Rect,
        max_long_side: u32,
    ) -> Result<(Frame, bool), String> {
        self.call(move |state| {
            let (bgra, printed) = state.capture_window(handle, rect)?;
            Ok((encode(bgra, max_long_side)?, printed))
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

    pub async fn window_at(&self, x: i32, y: i32) -> Result<Option<isize>, String> {
        self.call(move |state| Ok(state.window_at(x, y))).await
    }

    pub async fn focus_of(&self, window: isize) -> Result<isize, String> {
        self.call(move |state| Ok(state.focus_of(window))).await
    }

    /// 창 메시지로 클릭한다. 메시지를 받은 자식 창 핸들을 돌려준다.
    pub async fn post_click(
        &self,
        root: isize,
        x: i32,
        y: i32,
        button: Button,
        double: bool,
    ) -> Result<isize, String> {
        self.call(move |state| state.post_click(root, x, y, button, double))
            .await
    }

    pub async fn post_scroll(
        &self,
        root: isize,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    ) -> Result<isize, String> {
        self.call(move |state| state.post_scroll(root, x, y, dx, dy))
            .await
    }

    pub async fn post_text(&self, window: isize, text: String) -> Result<(), String> {
        self.call(move |state| state.post_text(window, &text)).await
    }

    pub async fn post_keys(
        &self,
        window: isize,
        modifiers: Vec<Key>,
        key: Key,
    ) -> Result<(), String> {
        self.call(move |state| state.post_keys(window, &modifiers, key))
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

    /// 마지막 UI 트리의 요소를 커서 없이 누른다. 쓴 패턴 이름을 돌려준다.
    pub async fn press(&self, id: usize) -> Result<&'static str, String> {
        self.call(move |state| state.press(id)).await
    }

    /// 마지막 UI 트리의 요소 값을 ValuePattern으로 바꾼다.
    pub async fn set_value(&self, id: usize, text: String) -> Result<(), String> {
        self.call(move |state| state.set_value(id, &text)).await
    }

    /// 마지막 UI 트리의 요소(또는 조상)를 ScrollPattern으로 스크롤한다.
    pub async fn scroll_element(&self, id: usize, dx: i32, dy: i32) -> Result<(), String> {
        self.call(move |state| state.scroll_element(id, dx, dy))
            .await
    }

    /// 마지막 UI 트리의 요소가 속한 창 핸들.
    pub async fn element_window(&self, id: usize) -> Result<Option<isize>, String> {
        self.call(move |state| state.element_window(id)).await
    }
}

impl Default for WindowsDesktop {
    fn default() -> Self {
        Self::new(InputMode::default())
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
    let image =
        RgbImage::from_raw(width, height, rgb).ok_or("captured pixels do not match the size")?;
    let (target_width, target_height) = device_kit::geometry::fit(width, height, max_long_side);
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
