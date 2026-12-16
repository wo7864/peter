//! 항상 위에 떠 있는 작은 창(Peter 위젯, 캘린더 위젯).
//!
//! 화면은 앱 UI와 같은 웹 번들을 `?widget=<이름>`으로 연다. 높이는 웹이 내용에 맞춰 알려 주고,
//! 띄웠는지와 자리는 앱 설정 폴더의 `widgets.json`에 남겨 다음에 켤 때 그대로 되살린다.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, Monitor, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Wry, menu::CheckMenuItem, window::Color,
};

use crate::notify::show_and_focus_main_window;

const OPEN_PAGE_EVENT: &str = "peter://open-page";
/// 처음 띄울 때 화면 가장자리와 위젯 사이에 두는 여백.
const MARGIN: f64 = 16.0;
/// 접은 위젯(머리 한 줄)의 높이. 화면이 뜨기 전에도 이 크기다.
const MIN_HEIGHT: f64 = 36.0;
/// 화면이 뜨기 전의 바탕색(어두운 테마의 `--bg`).
const BACKGROUND: Color = Color(0x1b, 0x1b, 0x1a, 0xff);
/// 옮기는 동안 자리를 계속 적지 않게 기다리는 시간.
const SAVE_DELAY: Duration = Duration::from_millis(600);

pub struct Kind {
    pub label: &'static str,
    pub title: &'static str,
    width: f64,
    /// 처음 띄울 때 화면 오른쪽 끝에서 떨어진 거리.
    right: f64,
}

pub const KINDS: [Kind; 2] = [
    Kind {
        label: "widget-peter",
        title: "Peter 위젯",
        width: 320.0,
        right: MARGIN,
    },
    Kind {
        label: "widget-calendar",
        title: "캘린더 위젯",
        width: 280.0,
        right: MARGIN * 2.0 + 320.0,
    },
];

fn kind(label: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.label == label)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Place {
    open: bool,
    /// 왼쪽 위 모서리(물리 픽셀). 옮긴 적이 없으면 없다.
    at: Option<(i32, i32)>,
}

/// 처음 설치한 뒤에는 두 위젯을 모두 띄운다.
impl Default for Place {
    fn default() -> Self {
        Self {
            open: true,
            at: None,
        }
    }
}

pub struct Widgets {
    places: Mutex<HashMap<String, Place>>,
    items: Mutex<HashMap<String, CheckMenuItem<Wry>>>,
    file: Option<PathBuf>,
    moves: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Widgets {
    pub fn load(app: &AppHandle) -> Self {
        let file = app
            .path()
            .app_config_dir()
            .ok()
            .map(|dir| dir.join("widgets.json"));
        let places = file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        Self {
            places: Mutex::new(places),
            items: Mutex::new(HashMap::new()),
            file,
            moves: AtomicU64::new(0),
        }
    }

    fn place(&self, label: &str) -> Place {
        lock(&self.places).get(label).copied().unwrap_or_default()
    }

    fn change(&self, label: &str, edit: impl FnOnce(&mut Place)) {
        edit(lock(&self.places).entry(label.to_owned()).or_default());
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let raw = serde_json::to_vec_pretty(&*lock(&self.places));
        let written = raw.map_err(std::io::Error::other).and_then(|raw| {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(file, raw)
        });
        if let Err(error) = written {
            tracing::warn!(%error, "failed to save the widget places");
        }
    }

    pub fn is_open(&self, label: &str) -> bool {
        self.place(label).open
    }

    /// 트레이 메뉴의 체크 표시를 위젯 상태와 맞추려고 들고 있는다.
    pub fn watch_item(&self, label: &str, item: CheckMenuItem<Wry>) {
        lock(&self.items).insert(label.to_owned(), item);
    }

    fn set_open(&self, label: &str, open: bool) {
        self.change(label, |place| place.open = open);
        self.save();
        if let Some(item) = lock(&self.items).get(label) {
            let _ = item.set_checked(open);
        }
    }
}

/// 지난번에 띄워 둔 위젯을 되살린다.
pub fn restore(app: &AppHandle) {
    let widgets = app.state::<Widgets>();
    for kind in KINDS.iter().filter(|kind| widgets.is_open(kind.label)) {
        open(app, kind);
    }
}

/// 트레이 메뉴에서 켜고 끈다.
pub fn toggle(app: &AppHandle, label: &str) {
    let Some(kind) = kind(label) else { return };
    let widgets = app.state::<Widgets>();
    let open_now = !widgets.is_open(label);
    widgets.set_open(label, open_now);
    if open_now {
        open(app, kind);
    } else if let Some(window) = app.get_webview_window(label) {
        let _ = window.destroy();
    }
}

/// 창은 다른 스레드에서 만든다. Windows에서는 이벤트 처리 중에 웹뷰를 만들면 멈춘다.
fn open(app: &AppHandle, kind: &'static Kind) {
    if app.get_webview_window(kind.label).is_some() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(error) = create(&app, kind) {
            tracing::warn!(%error, label = kind.label, "failed to create the widget");
        }
    });
}

fn create(app: &AppHandle, kind: &Kind) -> tauri::Result<()> {
    let monitors = app.available_monitors()?;
    let saved = app.state::<Widgets>().place(kind.label).at.and_then(|at| {
        let monitor = monitors.iter().find(|monitor| holds(monitor, at))?;
        Some((at, monitor.scale_factor()))
    });
    let place = match saved {
        Some(place) => Some(place),
        None => app.primary_monitor()?.map(|monitor| {
            let (area, scale) = (monitor.work_area(), monitor.scale_factor());
            let left = f64::from(area.size.width) - (kind.width + kind.right) * scale;
            #[allow(clippy::cast_possible_truncation)]
            let (left, top) = (left as i32, (MARGIN * scale) as i32);
            ((area.position.x + left, area.position.y + top), scale)
        }),
    };

    let name = kind.label.trim_start_matches("widget-");
    let url = WebviewUrl::App(format!("index.html?widget={name}").into());
    // 숨겼다가 `show()`로 보이면 쓰던 창의 포커스를 빼앗으므로 처음부터 보이게 만든다.
    let mut builder = WebviewWindowBuilder::new(app, kind.label, url)
        .title(kind.title)
        .inner_size(kind.width, MIN_HEIGHT)
        .background_color(BACKGROUND)
        .decorations(false)
        .shadow(true)
        .resizable(false)
        .maximizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false);
    if let Some(((x, y), scale)) = place {
        builder = builder.position(f64::from(x) / scale, f64::from(y) / scale);
    }
    let window = builder.build()?;
    // 배율이 다른 모니터에서는 위의 논리 좌표가 어긋날 수 있어 물리 좌표로 한 번 더 맞춘다.
    if let Some(((x, y), _)) = place {
        window.set_position(PhysicalPosition::new(x, y))?;
    }
    Ok(())
}

/// 저장한 자리의 위쪽(끌 수 있는 머리)이 아직 이 화면 안에 있는지.
fn holds(monitor: &Monitor, (x, y): (i32, i32)) -> bool {
    let area = monitor.work_area();
    let right = area.position.x + i32::try_from(area.size.width).unwrap_or(i32::MAX);
    let bottom = area.position.y + i32::try_from(area.size.height).unwrap_or(i32::MAX);
    (area.position.x - 100..right - 60).contains(&x)
        && (area.position.y - 10..bottom - 30).contains(&y)
}

/// 옮긴 자리를 기억한다. 옮기기가 끝나면 한 번만 적는다.
pub fn moved(app: &AppHandle, label: &str, at: PhysicalPosition<i32>) {
    if kind(label).is_none() {
        return;
    }
    // 최소화하면 화면 밖 좌표(-32000)로 옮겨진다.
    if at.x <= -30_000 {
        return;
    }
    let widgets = app.state::<Widgets>();
    widgets.change(label, |place| place.at = Some((at.x, at.y)));
    let mine = widgets.moves.fetch_add(1, Ordering::Relaxed) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SAVE_DELAY).await;
        let widgets = app.state::<Widgets>();
        if widgets.moves.load(Ordering::Relaxed) == mine {
            widgets.save();
        }
    });
}

/// 위젯 창이 스스로 닫혔다(닫기 버튼, Alt+F4).
pub fn closed(app: &AppHandle, label: &str) {
    if kind(label).is_some() {
        app.state::<Widgets>().set_open(label, false);
    }
}

/// 내용 높이에 창을 맞춘다. 화면보다 길면 화면 높이까지만 늘리고, 아래로 넘치면 위로 올린다.
#[tauri::command]
pub fn widget_fit(window: WebviewWindow, height: f64) -> Result<(), String> {
    let Some(kind) = kind(window.label()) else {
        return Err("not a widget".into());
    };
    fit(&window, kind, height).map_err(|error| error.to_string())
}

fn fit(window: &WebviewWindow, kind: &Kind, height: f64) -> tauri::Result<()> {
    let now = window.outer_position()?;
    let mut at = now;
    let monitor = window
        .available_monitors()?
        .into_iter()
        .find(|monitor| holds(monitor, (at.x, at.y)))
        .or(window.primary_monitor()?);
    let mut height = height.max(MIN_HEIGHT);
    if let Some(monitor) = monitor {
        let (area, scale) = (monitor.work_area(), monitor.scale_factor());
        height = height.min(f64::from(area.size.height) / scale);
        #[allow(clippy::cast_possible_truncation)]
        let tall = (height * scale).ceil() as i32;
        let bottom = area.position.y + i32::try_from(area.size.height).unwrap_or(i32::MAX);
        at.y = at.y.min(bottom - tall);
    }
    window.set_size(LogicalSize::new(kind.width, height))?;
    if at != now {
        window.set_position(at)?;
    }
    Ok(())
}

/// 큰 창을 앞으로 가져와 화면을 연다. `target`은 주소 해시(`#ledger`)나 `session:<id>`.
#[tauri::command]
pub fn open_page(app: AppHandle, target: String) {
    show_and_focus_main_window(&app);
    if let Err(error) = app.emit(OPEN_PAGE_EVENT, target) {
        tracing::warn!(%error, "failed to open the page from a widget");
    }
}
