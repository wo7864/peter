//! 실행 중인 전용 Chrome 하나. 탭 관리, 입력, 페이지 트리, 대화상자·다운로드 알림을 맡는다.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, PoisonError, Weak},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use domain::device::{DeviceError, Point};
use futures_util::future::join_all;
use serde_json::{Value, json};
use tokio::{
    process::Child,
    sync::{broadcast, watch},
};

use crate::{
    cdp::{Cdp, Event},
    chrome::{self, BrowserConfig, VIEWPORT},
    inspect::{self, Log},
    page_tree::{self, AxNode, PageSnapshot},
};

/// 이동 후 로드 완료를 기다리는 최대 시간.
pub const LOAD_TIMEOUT: Duration = Duration::from_secs(10);
const JPEG_QUALITY: u32 = 80;
/// 앱 안 브라우저에서 에이전트의 마지막 조작 뒤 자동화 표시를 끄는 시간.
const MARK_IDLE: Duration = Duration::from_secs(5);
/// 같은 기준으로 연결까지 푸는 시간.
const DETACH_IDLE: Duration = Duration::from_secs(60);

/// 탭 하나. `number`는 모델과 사람이 부르는 짧은 번호다.
#[derive(Debug, Clone)]
pub struct Tab {
    pub number: u32,
    pub target: String,
    pub title: String,
    pub url: String,
}

/// 떠 있는 JS 대화상자.
#[derive(Debug, Clone)]
pub struct Dialog {
    pub session: String,
    pub kind: String,
    pub message: String,
    pub default_prompt: String,
}

impl Dialog {
    fn from_event(session: &str, params: &Value) -> Self {
        Self {
            session: session.to_owned(),
            kind: params["type"].as_str().unwrap_or("alert").to_owned(),
            message: params["message"].as_str().unwrap_or_default().to_owned(),
            default_prompt: params["defaultPrompt"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        }
    }

    /// `alert "메시지"` 형태의 설명. prompt면 기본 답도 적는다.
    pub fn describe(&self) -> String {
        let mut text = format!("{} \"{}\"", self.kind, self.message);
        if self.kind == "prompt" && !self.default_prompt.is_empty() {
            text.push_str(&format!(" (default answer \"{}\")", self.default_prompt));
        }
        text
    }
}

/// 스크린샷 한 장(JPEG). 크기는 CSS 픽셀 뷰포트와 같다.
pub struct Screenshot {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
struct State {
    /// target id → flatten 세션 id.
    sessions: HashMap<String, String>,
    /// target id → 탭 번호.
    numbers: HashMap<String, u32>,
    next_number: u32,
    snapshot: Option<PageSnapshot>,
    dialog: Option<Dialog>,
    /// flatten 세션 id → 콘솔·네트워크 기록.
    logs: HashMap<String, Log>,
    /// 다음 도구 결과에 붙일 알림(새 탭, 다운로드 등).
    notices: Vec<String>,
    /// 다운로드 guid → 저장 경로.
    downloads: HashMap<String, String>,
    /// 현재 뷰포트 크기(CSS 픽셀). 지정하지 않으면 `VIEWPORT`.
    viewport: Option<(u32, u32)>,
    /// 실제 창 모드에서 창 크기를 뷰포트에 한 번 맞췄는지.
    fitted: bool,
    /// 앱 안 브라우저의 자동화 표시가 켜져 있으면 마지막 조작 시각.
    driven: Option<tokio::time::Instant>,
    /// 실행 중인 조작 수, 마지막으로 끝난 시각, 한가한지 지켜보는 작업이 도는지.
    busy: u32,
    last_driven: Option<tokio::time::Instant>,
    watching: bool,
}

pub struct Instance {
    cdp: Arc<Cdp>,
    child: Mutex<Option<Child>>,
    state: Arc<Mutex<State>>,
    /// 현재 탭(target id). 스크린캐스트가 바뀐 탭으로 따라간다.
    current: watch::Sender<Option<String>>,
    pub(crate) screencast: tokio::sync::Mutex<Option<crate::screencast::Hub>>,
    /// 화면 없이 띄웠는지. `false`면 사용자가 보는 실제 Chrome 창이다.
    headless: bool,
    /// 데스크톱 앱 안의 웹뷰인지. 크기는 패널이 정하고 탭은 하나다.
    embedded: bool,
}

impl Drop for Instance {
    fn drop(&mut self) {
        if let Some(child) = self.child.get_mut().unwrap_or_else(PoisonError::into_inner) {
            let _ = child.start_kill();
        }
    }
}

impl Instance {
    pub async fn launch(config: &BrowserConfig) -> Result<Arc<Self>, DeviceError> {
        let launched = chrome::launch(config).await?;
        let cdp = Arc::new(Cdp::connect(&launched.websocket).await?);
        let state = Arc::new(Mutex::new(State {
            next_number: 1,
            ..State::default()
        }));
        tokio::spawn(watch_events(cdp.subscribe(), Arc::clone(&state)));
        let instance = Arc::new(Self {
            cdp,
            child: Mutex::new(launched.child),
            state,
            current: watch::Sender::new(None),
            screencast: tokio::sync::Mutex::new(None),
            headless: config.headless,
            embedded: launched.embedded,
        });
        instance.setup(&config.downloads).await?;
        Ok(instance)
    }

    async fn setup(&self, downloads: &Path) -> Result<(), DeviceError> {
        self.cdp
            .call(
                None,
                "Target.setDiscoverTargets",
                json!({ "discover": true }),
            )
            .await?;
        if std::fs::create_dir_all(downloads).is_ok() {
            self.cdp
                .call(
                    None,
                    "Browser.setDownloadBehavior",
                    json!({
                        "behavior": "allow",
                        "downloadPath": downloads.display().to_string(),
                        "eventsEnabled": true,
                    }),
                )
                .await?;
        }
        Ok(())
    }

    /// 연결과 프로세스가 살아 있는지.
    pub fn is_alive(&self) -> bool {
        if self.cdp.is_closed() {
            return false;
        }
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        !matches!(child.as_mut().map(Child::try_wait), Some(Ok(Some(_))))
    }

    pub fn cdp(&self) -> &Cdp {
        &self.cdp
    }

    pub fn current_watch(&self) -> watch::Receiver<Option<String>> {
        self.current.subscribe()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ---- 탭 ----

    /// 열린 탭 목록(문서 순서).
    pub async fn tabs(&self) -> Result<Vec<Tab>, DeviceError> {
        let result = self.cdp.call(None, "Target.getTargets", json!({})).await?;
        let infos = result["targetInfos"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut state = self.state();
        let mut tabs = infos
            .iter()
            .filter(|info| info["type"] == "page")
            .filter_map(|info| {
                let target = info["targetId"].as_str()?.to_owned();
                let number = number_for(&mut state, &target);
                Some(Tab {
                    number,
                    target,
                    title: info["title"].as_str().unwrap_or_default().to_owned(),
                    url: info["url"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect::<Vec<_>>();
        // Chrome은 최근 탭부터 돌려주므로 번호(연 순서)로 정렬한다.
        tabs.sort_by_key(|tab| tab.number);
        let open: Vec<&str> = tabs.iter().map(|tab| tab.target.as_str()).collect();
        state
            .numbers
            .retain(|target, _| open.contains(&target.as_str()));
        Ok(tabs)
    }

    /// 현재 탭. 정해지지 않았거나 닫혔으면 첫 탭을, 탭이 없으면 새 탭을 쓴다.
    pub async fn current_tab(&self) -> Result<Tab, DeviceError> {
        let tabs = self.tabs().await?;
        let current = self.current.borrow().clone();
        if let Some(tab) = current
            .and_then(|target| tabs.iter().find(|tab| tab.target == target))
            .or_else(|| tabs.first())
        {
            let tab = tab.clone();
            self.set_current(&tab.target);
            return Ok(tab);
        }
        self.new_tab(None).await
    }

    /// 번호로 탭을 찾는다.
    pub async fn tab(&self, number: u32) -> Result<Tab, DeviceError> {
        let tabs = self.tabs().await?;
        tabs.iter()
            .find(|tab| tab.number == number)
            .cloned()
            .ok_or_else(|| {
                let numbers: Vec<String> = tabs.iter().map(|tab| tab.number.to_string()).collect();
                DeviceError::NotFound(format!(
                    "tab {number} is not open (open tabs: {}). Call browser_list_tabs.",
                    numbers.join(", ")
                ))
            })
    }

    /// `number`가 있으면 그 탭을 현재 탭으로 삼고, 없으면 현재 탭을 쓴다.
    pub async fn select(&self, number: Option<u32>) -> Result<Tab, DeviceError> {
        match number {
            Some(number) => self.switch(number).await,
            None => self.current_tab().await,
        }
    }

    pub async fn switch(&self, number: u32) -> Result<Tab, DeviceError> {
        let tab = self.tab(number).await?;
        self.cdp
            .call(
                None,
                "Target.activateTarget",
                json!({ "targetId": tab.target }),
            )
            .await?;
        self.set_current(&tab.target);
        Ok(tab)
    }

    pub async fn new_tab(&self, url: Option<&str>) -> Result<Tab, DeviceError> {
        // 앱 안 브라우저는 화면이 하나라, 새 대상을 만들면 보이지 않는다. 지금 화면에서 연다.
        if self.embedded {
            let tabs = self.tabs().await?;
            let tab = tabs
                .first()
                .ok_or_else(|| DeviceError::Failed("the app browser has no page".into()))?;
            self.set_current(&tab.target);
            if let Some(url) = url {
                let session = self.session(&tab.target).await?;
                self.goto(&session, &tab.target, url).await?;
            }
            return self.tab_by_target(&tab.target).await;
        }
        let result = self
            .cdp
            .call(None, "Target.createTarget", json!({ "url": "about:blank" }))
            .await?;
        let target = result["targetId"]
            .as_str()
            .ok_or_else(|| DeviceError::Failed("Target.createTarget returned no id".into()))?
            .to_owned();
        self.set_current(&target);
        if let Some(url) = url {
            let session = self.session(&target).await?;
            self.goto(&session, &target, url).await?;
        }
        self.tab_by_target(&target).await
    }

    pub async fn close_tab(&self, number: u32) -> Result<Tab, DeviceError> {
        let tab = self.tab(number).await?;
        self.cdp
            .call(
                None,
                "Target.closeTarget",
                json!({ "targetId": tab.target }),
            )
            .await?;
        let mut state = self.state();
        state.sessions.remove(&tab.target);
        if state
            .snapshot
            .as_ref()
            .is_some_and(|s| s.target == tab.target)
        {
            state.snapshot = None;
        }
        drop(state);
        if self.current.borrow().as_deref() == Some(tab.target.as_str()) {
            self.current.send_replace(None);
        }
        Ok(tab)
    }

    async fn tab_by_target(&self, target: &str) -> Result<Tab, DeviceError> {
        self.tabs()
            .await?
            .into_iter()
            .find(|tab| tab.target == target)
            .ok_or_else(|| DeviceError::Failed("the new tab disappeared".into()))
    }

    fn set_current(&self, target: &str) {
        self.current.send_if_modified(|current| {
            if current.as_deref() == Some(target) {
                return false;
            }
            *current = Some(target.to_owned());
            true
        });
    }

    /// 탭에 붙은 flatten 세션. 처음 붙을 때 뷰포트를 고정하고 필요한 도메인을 켠다.
    pub async fn session(&self, target: &str) -> Result<String, DeviceError> {
        if let Some(session) = self.state().sessions.get(target) {
            return Ok(session.clone());
        }
        let result = self
            .cdp
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
            )
            .await?;
        let session = result["sessionId"]
            .as_str()
            .ok_or_else(|| DeviceError::Failed("Target.attachToTarget returned no session".into()))?
            .to_owned();
        let call = |method: &'static str, params: Value| {
            let session = session.clone();
            async move { self.cdp.call(Some(&session), method, params).await }
        };
        call("Page.enable", json!({})).await?;
        // 요청 기록은 지난 것을 되돌려 받을 수 없어 붙을 때 켠다. 페이지는 이를 알 수 없다.
        call("Network.enable", json!({})).await?;
        if !self.embedded {
            let (width, height) = self.viewport();
            if !self.headless {
                self.fit_window(target, &session, width, height).await;
            }
            call(
                "Emulation.setDeviceMetricsOverride",
                json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false }),
            )
            .await?;
        }
        call(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
        )
        .await?;
        self.state()
            .sessions
            .insert(target.to_owned(), session.clone());
        if self.embedded {
            if self.state().driven.is_some() {
                self.mark_automation(&session, true).await;
            }
            self.measure(&session).await?;
        }
        Ok(session)
    }

    pub fn embedded(&self) -> bool {
        self.embedded
    }

    /// 앱 안 웹뷰의 현재 크기를 읽는다. 화면 배율(`1.5` 등)을 함께 돌려준다.
    async fn measure(&self, session: &str) -> Result<Metrics, DeviceError> {
        let result = self
            .cdp
            .call(Some(session), "Page.getLayoutMetrics", json!({}))
            .await?;
        let metrics = Metrics::from(&result);
        if metrics.width >= 1.0 && metrics.height >= 1.0 {
            self.state().viewport = Some((metrics.width as u32, metrics.height as u32));
        }
        Ok(metrics)
    }

    // ---- 앱 안 브라우저의 조작 연결 ----
    //
    // 사람이 쓰는 동안에는 페이지에 붙지 않는다. 에이전트가 조작을 시작하면 붙어서 자동화 표시를 켜고,
    // 한동안 조작이 없으면 표시를 끄고 떼어 낸다.

    /// 에이전트 조작 시작. 돌려준 값이 버려질 때까지(취소 포함) 조작 중으로 본다.
    /// 패널 크기가 바뀌었을 수 있으니 뷰포트도 다시 읽는다.
    pub async fn drive(self: &Arc<Self>) -> Option<Driving> {
        if !self.embedded {
            return None;
        }
        let (started, watch, sessions) = {
            let mut state = self.state();
            state.busy += 1;
            let started = state.driven.replace(tokio::time::Instant::now()).is_none();
            let watch = !std::mem::replace(&mut state.watching, true);
            (
                started,
                watch,
                state.sessions.values().cloned().collect::<Vec<_>>(),
            )
        };
        let driving = Driving(Arc::clone(self));
        if watch {
            tokio::spawn(release_when_idle(Arc::downgrade(self)));
        }
        if started {
            for session in &sessions {
                self.mark_automation(session, true).await;
            }
        }
        if let Ok((_, session)) = self.current_session().await {
            let _ = self.measure(&session).await;
        }
        Some(driving)
    }

    /// 에이전트가 조작 중이 아니고 화면을 비추지도 않으면 페이지에서 떨어진다.
    pub async fn detach_if_idle(&self) {
        if !self.embedded || self.screencast.lock().await.is_some() {
            return;
        }
        let sessions: Vec<String> = {
            let mut state = self.state();
            if state.driven.is_some() {
                return;
            }
            state.logs.clear();
            state.sessions.drain().map(|(_, session)| session).collect()
        };
        for session in sessions {
            let _ = self
                .cdp
                .call(
                    None,
                    "Target.detachFromTarget",
                    json!({ "sessionId": session }),
                )
                .await;
        }
    }

    /// 자동화 표시를 끈다. 콘솔·네트워크 기록을 이어 가도록 연결은 남긴다.
    async fn unmark(&self) {
        let sessions: Vec<String> = {
            let mut state = self.state();
            state.driven = None;
            state.sessions.values().cloned().collect()
        };
        for session in &sessions {
            self.mark_automation(session, false).await;
            // 켜져 있으면 페이지가 알아챌 수 있다. 콘솔은 다음에 읽을 때 다시 켠다.
            let _ = self
                .cdp
                .call(Some(session), "Runtime.disable", json!({}))
                .await;
        }
    }

    async fn mark_automation(&self, session: &str, enabled: bool) {
        let result = self
            .cdp
            .call(
                Some(session),
                "Emulation.setAutomationOverride",
                json!({ "enabled": enabled }),
            )
            .await;
        if let Err(error) = result {
            tracing::warn!(%error, "failed to change the automation flag");
        }
    }

    /// 현재 탭과 그 세션.
    pub async fn current_session(&self) -> Result<(Tab, String), DeviceError> {
        let tab = self.current_tab().await?;
        let session = self.session(&tab.target).await?;
        Ok((tab, session))
    }

    /// 현재 뷰포트 크기(CSS 픽셀).
    pub fn viewport(&self) -> (u32, u32) {
        self.state().viewport.unwrap_or(VIEWPORT)
    }

    /// 실제 창 모드에서 창 크기를 뷰포트(`width`×`height`)에 맞춘다. 처음 한 번만 한다.
    /// 브라우저 테두리·주소창 크기를 재서 더하므로 창 안 페이지 영역이 뷰포트와 같아진다.
    async fn fit_window(&self, target: &str, session: &str, width: u32, height: u32) {
        if std::mem::replace(&mut self.state().fitted, true) {
            return;
        }
        let chrome = self
            .cdp
            .call(
                Some(session),
                "Runtime.evaluate",
                json!({
                    "expression": "[window.outerWidth - window.innerWidth, window.outerHeight - window.innerHeight]",
                    "returnByValue": true,
                }),
            )
            .await
            .ok();
        let frame = |index: usize| {
            chrome
                .as_ref()
                .and_then(|result| result["result"]["value"][index].as_u64())
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0)
        };
        let (extra_width, extra_height) = (frame(0), frame(1));
        let Ok(window) = self
            .cdp
            .call(
                None,
                "Browser.getWindowForTarget",
                json!({ "targetId": target }),
            )
            .await
        else {
            return;
        };
        let Some(window_id) = window["windowId"].as_u64() else {
            return;
        };
        let _ = self
            .cdp
            .call(
                None,
                "Browser.setWindowBounds",
                json!({
                    "windowId": window_id,
                    "bounds": {
                        "width": width + extra_width,
                        "height": height + extra_height,
                        "windowState": "normal",
                    },
                }),
            )
            .await;
    }

    /// 실제 Chrome 창을 앞으로 가져온다(최소화되어 있으면 되살린다).
    pub async fn bring_to_front(&self, target: &str, session: &str) -> Result<(), DeviceError> {
        if let Ok(window) = self
            .cdp
            .call(
                None,
                "Browser.getWindowForTarget",
                json!({ "targetId": target }),
            )
            .await
            && let Some(window_id) = window["windowId"].as_u64()
        {
            let _ = self
                .cdp
                .call(
                    None,
                    "Browser.setWindowBounds",
                    json!({ "windowId": window_id, "bounds": { "windowState": "normal" } }),
                )
                .await;
        }
        self.cdp
            .call(Some(session), "Page.bringToFront", json!({}))
            .await
            .map(drop)
    }

    /// 패널 크기에 맞춰 브라우저 뷰포트를 조절한다. 실제 창 모드에서는 창 크기를 따르므로 하지 않는다.
    pub async fn resize(&self, width: u32, height: u32) -> Result<(), DeviceError> {
        if !self.headless || self.embedded {
            return Ok(());
        }
        let width = width.clamp(360, 2560);
        let height = height.clamp(240, 2560);
        if self.viewport() == (width, height) {
            return Ok(());
        }
        let sessions: Vec<String> = {
            let mut state = self.state();
            state.viewport = Some((width, height));
            state.sessions.values().cloned().collect()
        };
        let params = json!({
            "width": width,
            "height": height,
            "deviceScaleFactor": 1,
            "mobile": false,
        });
        if sessions.is_empty() {
            let (_, session) = self.current_session().await?;
            self.cdp
                .call(Some(&session), "Emulation.setDeviceMetricsOverride", params)
                .await?;
        } else {
            for session in sessions {
                let _ = self
                    .cdp
                    .call(
                        Some(&session),
                        "Emulation.setDeviceMetricsOverride",
                        params.clone(),
                    )
                    .await;
            }
        }
        Ok(())
    }

    // ---- 이동 ----

    /// URL로 이동하고 로드를 기다린다. 기다리다 시간이 지나면 `false`.
    pub async fn goto(&self, session: &str, target: &str, url: &str) -> Result<bool, DeviceError> {
        let url = normalize_url(url);
        let events = self.cdp.subscribe();
        let result = self
            .cdp
            .call(Some(session), "Page.navigate", json!({ "url": url }))
            .await?;
        if let Some(error) = result["errorText"].as_str().filter(|e| !e.is_empty()) {
            return Err(DeviceError::Failed(format!(
                "failed to open {url}: {error}"
            )));
        }
        // loaderId가 없으면 같은 문서 안의 이동(#앵커)이라 로드가 없다.
        if result.get("loaderId").is_none() {
            return Ok(true);
        }
        Ok(wait_loaded(events, session, target).await)
    }

    /// 뒤로·앞으로(`delta` -1·1). 기록이 없으면 에러.
    pub async fn history(
        &self,
        session: &str,
        target: &str,
        delta: i64,
    ) -> Result<bool, DeviceError> {
        let history = self
            .cdp
            .call(Some(session), "Page.getNavigationHistory", json!({}))
            .await?;
        let index = history["currentIndex"].as_i64().unwrap_or(0) + delta;
        let entry = usize::try_from(index)
            .ok()
            .and_then(|index| history["entries"].get(index))
            .and_then(|entry| entry["id"].as_i64())
            .ok_or_else(|| {
                DeviceError::InvalidInput(format!(
                    "there is no page to go {}",
                    if delta < 0 { "back to" } else { "forward to" }
                ))
            })?;
        let events = self.cdp.subscribe();
        self.cdp
            .call(
                Some(session),
                "Page.navigateToHistoryEntry",
                json!({ "entryId": entry }),
            )
            .await?;
        Ok(wait_loaded(events, session, target).await)
    }

    pub async fn reload(&self, session: &str, target: &str) -> Result<bool, DeviceError> {
        let events = self.cdp.subscribe();
        self.cdp
            .call(Some(session), "Page.reload", json!({}))
            .await?;
        Ok(wait_loaded(events, session, target).await)
    }

    // ---- 관찰 ----

    pub async fn screenshot(&self, session: &str) -> Result<Screenshot, DeviceError> {
        let mut params = json!({ "format": "jpeg", "quality": JPEG_QUALITY });
        // 좌표가 CSS 픽셀이 되도록 화면 배율만큼 줄여서 찍는다.
        if self.embedded {
            let metrics = self.measure(session).await?;
            if (metrics.scale - 1.0).abs() > 0.01 {
                params["clip"] = json!({
                    "x": metrics.x, "y": metrics.y,
                    "width": metrics.width, "height": metrics.height,
                    "scale": 1.0 / metrics.scale,
                });
            }
        }
        let result = self
            .cdp
            .call(Some(session), "Page.captureScreenshot", params)
            .await?;
        let bytes = decode_image(&result["data"])?;
        let (width, height) = crate::screencast::dimensions(&bytes).unwrap_or(VIEWPORT);
        Ok(Screenshot {
            bytes,
            width,
            height,
        })
    }

    /// 페이지 트리를 새로 읽어 마지막 스냅샷으로 저장한다.
    pub async fn snapshot(&self, tab: &Tab, session: &str) -> Result<PageSnapshot, DeviceError> {
        let result = self
            .cdp
            .call(Some(session), "Accessibility.getFullAXTree", json!({}))
            .await?;
        let nodes: Vec<AxNode> =
            serde_json::from_value(result["nodes"].clone()).map_err(|error| {
                DeviceError::Failed(format!("unexpected accessibility tree: {error}"))
            })?;
        // 제목·URL은 트리를 읽은 뒤의 값을 쓴다(그사이 이동했을 수 있다).
        let tab = self
            .tab_by_target(&tab.target)
            .await
            .unwrap_or_else(|_| tab.clone());
        let snapshot = PageSnapshot {
            target: tab.target.clone(),
            url: tab.url,
            title: tab.title,
            elements: page_tree::convert(&nodes),
        };
        self.state().snapshot = Some(snapshot.clone());
        Ok(snapshot)
    }

    pub fn last_snapshot(&self) -> Option<PageSnapshot> {
        self.state().snapshot.clone()
    }

    /// DOM 노드들의 뷰포트 기준 중심(CSS 픽셀). 위치를 모르거나 뷰포트 밖이면 `None`.
    pub async fn centers(&self, session: &str, nodes: &[Option<i64>]) -> Vec<Option<Point>> {
        join_all(nodes.iter().map(|node| async move {
            let node = (*node)?;
            let (x, y) = self.node_center(session, node).await.ok()?;
            in_viewport(x, y, self.viewport())
        }))
        .await
    }

    /// 노드를 화면 안으로 스크롤한 뒤 중심 좌표를 구한다.
    pub async fn reveal(&self, session: &str, node: i64) -> Result<Point, DeviceError> {
        let _ = self
            .cdp
            .call(
                Some(session),
                "DOM.scrollIntoViewIfNeeded",
                json!({ "backendNodeId": node }),
            )
            .await;
        let (x, y) = self.node_center(session, node).await?;
        in_viewport(x, y, self.viewport()).ok_or_else(|| {
            DeviceError::Failed("the element is still outside the viewport after scrolling".into())
        })
    }

    async fn node_center(&self, session: &str, node: i64) -> Result<(f64, f64), DeviceError> {
        // 글자 노드도 다룰 수 있는 getContentQuads를 먼저 쓰고, 안 되면 getBoxModel을 쓴다.
        let quads = self
            .cdp
            .call(
                Some(session),
                "DOM.getContentQuads",
                json!({ "backendNodeId": node }),
            )
            .await;
        if let Ok(quads) = quads
            && let Some(center) = quads["quads"]
                .as_array()
                .and_then(|q| q.first())
                .and_then(quad_center)
        {
            return Ok(center);
        }
        let model = self
            .cdp
            .call(
                Some(session),
                "DOM.getBoxModel",
                json!({ "backendNodeId": node }),
            )
            .await?;
        quad_center(&model["model"]["border"])
            .ok_or_else(|| DeviceError::Failed("the element has no box".into()))
    }

    // ---- 개발자 도구 ----

    /// 콘솔 메시지(오래된 것부터). 처음 부를 때 `Runtime`을 켜며, Chrome이 쌓아 둔 지난 메시지를 보내 준다.
    /// `Runtime`을 늘 켜 두면 자동화 탐지에 걸리기 쉬워 필요할 때만 켠다.
    pub async fn console(&self, session: &str) -> Result<Vec<String>, DeviceError> {
        self.cdp
            .call(Some(session), "Runtime.enable", json!({}))
            .await?;
        // 응답 앞에 온 이벤트가 기록에 반영될 틈을 준다.
        tokio::time::sleep(Duration::from_millis(100)).await;
        Ok(self
            .state()
            .logs
            .get(session)
            .map(|log| log.console.iter().cloned().collect())
            .unwrap_or_default())
    }

    pub fn requests(&self, session: &str) -> Vec<inspect::Request> {
        self.state()
            .logs
            .get(session)
            .map(|log| log.requests.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub async fn response_body(&self, session: &str, request: &str) -> Result<String, DeviceError> {
        let result = self
            .cdp
            .call(
                Some(session),
                "Network.getResponseBody",
                json!({ "requestId": request }),
            )
            .await?;
        if result["base64Encoded"] == true {
            return Ok("(binary response body)".to_owned());
        }
        Ok(inspect::clip(
            result["body"].as_str().unwrap_or_default(),
            inspect::MAX_OUTPUT,
        ))
    }

    pub async fn evaluate(&self, session: &str, expression: &str) -> Result<String, DeviceError> {
        let result = self
            .cdp
            .call(
                Some(session),
                "Runtime.evaluate",
                inspect::evaluate_params(expression),
            )
            .await?;
        inspect::evaluation(&result)
    }

    // ---- 대화상자·알림 ----

    pub(crate) fn record_dialog(&self, session: &str, params: &Value) {
        self.state().dialog = Some(Dialog::from_event(session, params));
    }

    pub fn dialog(&self) -> Option<Dialog> {
        self.state().dialog.clone()
    }

    pub async fn handle_dialog(
        &self,
        accept: bool,
        text: Option<&str>,
    ) -> Result<Dialog, DeviceError> {
        let dialog = self
            .dialog()
            .ok_or_else(|| DeviceError::InvalidInput("no JavaScript dialog is open".into()))?;
        let mut params = json!({ "accept": accept });
        if let Some(text) = text {
            params["promptText"] = text.into();
        }
        self.cdp
            .call(Some(&dialog.session), "Page.handleJavaScriptDialog", params)
            .await?;
        self.state().dialog = None;
        Ok(dialog)
    }

    /// 쌓인 알림을 꺼낸다.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut self.state().notices)
    }
}

/// `Page.getLayoutMetrics`에서 읽은 보이는 영역(CSS 픽셀)과 화면 배율.
struct Metrics {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
}

impl From<&Value> for Metrics {
    fn from(result: &Value) -> Self {
        let css = &result["cssVisualViewport"];
        let number = |key: &str| css[key].as_f64().unwrap_or(0.0);
        let width = number("clientWidth");
        let device = result["visualViewport"]["clientWidth"].as_f64();
        Self {
            x: number("pageX"),
            y: number("pageY"),
            width,
            height: number("clientHeight"),
            scale: device.filter(|_| width > 0.0).map_or(1.0, |d| d / width),
        }
    }
}

fn number_for(state: &mut State, target: &str) -> u32 {
    if let Some(number) = state.numbers.get(target) {
        return *number;
    }
    let number = state.next_number;
    state.next_number += 1;
    state.numbers.insert(target.to_owned(), number);
    number
}

/// 조작 중인 동안 살아 있는 표시.
pub struct Driving(Arc<Instance>);

impl Drop for Driving {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.busy -= 1;
        // 조작이 끝난 시각부터 다시 기다린다.
        state.last_driven = Some(tokio::time::Instant::now());
        if state.driven.is_some() {
            state.driven = state.last_driven;
        }
    }
}

/// 조작이 없으면 먼저 자동화 표시를 끄고, 더 지나면 페이지에서 떨어진다.
async fn release_when_idle(instance: Weak<Instance>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(instance) = instance.upgrade() else {
            return;
        };
        let (busy, driven, last) = {
            let state = instance.state();
            (state.busy, state.driven, state.last_driven)
        };
        if busy > 0 {
            continue;
        }
        if driven.is_some_and(|at| at.elapsed() >= MARK_IDLE) {
            instance.unmark().await;
        } else if driven.is_none() && last.is_none_or(|at| at.elapsed() >= DETACH_IDLE) {
            instance.state().watching = false;
            return instance.detach_if_idle().await;
        }
    }
}

/// 대화상자, 새 탭, 다운로드, 닫힌 탭을 상태에 반영한다.
async fn watch_events(mut events: broadcast::Receiver<Event>, state: Arc<Mutex<State>>) {
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        let params = &event.params;
        if let Some(session) = &event.session
            && (event.method.starts_with("Network.") || event.method.starts_with("Runtime."))
        {
            state
                .logs
                .entry(session.clone())
                .or_default()
                .record(&event);
            continue;
        }
        match event.method.as_str() {
            "Page.javascriptDialogOpening" => {
                if let Some(session) = &event.session {
                    state.dialog = Some(Dialog::from_event(session, params));
                }
            }
            "Page.javascriptDialogClosed" => state.dialog = None,
            "Target.targetCreated" => {
                let info = &params["targetInfo"];
                if info["type"] == "page"
                    && info.get("openerId").is_some()
                    && let Some(target) = info["targetId"].as_str()
                {
                    let number = number_for(&mut state, target);
                    state.notices.push(format!(
                        "The page opened a new tab {number}. Call browser_switch_tab with tab {number} to use it."
                    ));
                }
            }
            "Target.targetDestroyed" | "Target.detachedFromTarget" => {
                if let Some(target) = params["targetId"].as_str() {
                    state.sessions.remove(target);
                }
            }
            "Browser.downloadWillBegin" => {
                if let (Some(guid), Some(name)) = (
                    params["guid"].as_str(),
                    params["suggestedFilename"].as_str(),
                ) {
                    state.downloads.insert(guid.to_owned(), name.to_owned());
                }
            }
            "Browser.downloadProgress" => {
                let finished = params["state"].as_str();
                if let Some(guid) = params["guid"].as_str()
                    && matches!(finished, Some("completed" | "canceled"))
                    && let Some(name) = state.downloads.remove(guid)
                {
                    let text = if finished == Some("completed") {
                        format!("Downloaded `{name}` into the downloads folder.")
                    } else {
                        format!("The download of `{name}` was canceled.")
                    };
                    state.notices.push(text);
                }
            }
            _ => {}
        }
    }
}

/// 로드 완료, 메인 프레임 로딩 끝, 같은 문서 안 이동 중 하나를 기다린다.
async fn wait_loaded(mut events: broadcast::Receiver<Event>, session: &str, target: &str) -> bool {
    let wait = async {
        loop {
            match events.recv().await {
                Ok(event) if event.session.as_deref() == Some(session) => {
                    let main_frame = event.params["frameId"].as_str() == Some(target);
                    match event.method.as_str() {
                        "Page.loadEventFired" => return true,
                        "Page.frameStoppedLoading" | "Page.navigatedWithinDocument"
                            if main_frame =>
                        {
                            return true;
                        }
                        _ => {}
                    }
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return false,
            }
        }
    };
    tokio::time::timeout(LOAD_TIMEOUT, wait)
        .await
        .unwrap_or(false)
}

/// 스킴이 없으면 `https://`를 붙인다.
pub fn normalize_url(url: &str) -> String {
    let url = url.trim();
    if url.contains("://") || url.starts_with("about:") || url.starts_with("data:") {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}

/// `[x1,y1,x2,y2,x3,y3,x4,y4]` 사각형의 중심.
fn quad_center(quad: &Value) -> Option<(f64, f64)> {
    let points: Vec<f64> = quad.as_array()?.iter().filter_map(Value::as_f64).collect();
    if points.len() != 8 {
        return None;
    }
    let x = points.iter().step_by(2).sum::<f64>() / 4.0;
    let y = points.iter().skip(1).step_by(2).sum::<f64>() / 4.0;
    Some((x, y))
}

fn in_viewport(x: f64, y: f64, (width, height): (u32, u32)) -> Option<Point> {
    let inside = x >= 0.0 && y >= 0.0 && x < f64::from(width) && y < f64::from(height);
    inside.then_some(Point {
        x: x as u32,
        y: y as u32,
    })
}

pub fn decode_image(data: &Value) -> Result<Vec<u8>, DeviceError> {
    let data = data
        .as_str()
        .ok_or_else(|| DeviceError::Failed("the browser returned no image".into()))?;
    STANDARD.decode(data).map_err(|error| {
        DeviceError::Failed(format!("the browser returned an invalid image: {error}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_urls() {
        assert_eq!(
            normalize_url("ko.wikipedia.org"),
            "https://ko.wikipedia.org"
        );
        assert_eq!(normalize_url(" http://a.b/c "), "http://a.b/c");
        assert_eq!(normalize_url("about:blank"), "about:blank");
    }

    #[test]
    fn finds_quad_centers_inside_the_viewport() {
        let quad = json!([10.0, 20.0, 30.0, 20.0, 30.0, 40.0, 10.0, 40.0]);
        assert_eq!(quad_center(&quad), Some((20.0, 30.0)));
        assert_eq!(quad_center(&json!([1, 2])), None);
        assert_eq!(
            in_viewport(20.0, 30.0, VIEWPORT),
            Some(Point { x: 20, y: 30 })
        );
        assert_eq!(in_viewport(20.0, 900.0, VIEWPORT), None);
        assert_eq!(
            in_viewport(20.0, 900.0, (600, 1000)).map(|p| p.y),
            Some(900)
        );
        assert_eq!(in_viewport(-1.0, 3.0, VIEWPORT), None);
    }
}
