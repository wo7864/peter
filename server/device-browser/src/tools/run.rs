//! 도구 실행. 실패는 모두 `ToolOutput::error`로 바꿔 모델이 보고 복구하게 한다.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use domain::{
    device::{DeviceError, Point},
    message::ToolResultContent,
    tool::ToolOutput,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::time::Instant;

use super::Action;
use crate::{
    browser::Browser,
    chrome::VIEWPORT,
    geometry::{fit, rescale},
    instance::{Instance, LOAD_TIMEOUT, Tab, normalize_url},
    keys,
    page_tree::{self, PageElement, PageSnapshot},
};

/// 모델에 보내는 스크린샷의 긴 변 최대 크기.
const SCREENSHOT_LONG_SIDE: u32 = 1280;
/// 조작 후 화면이 안정될 때까지 기다리는 시간.
const SETTLE: Duration = Duration::from_millis(500);
const DEFAULT_MAX_ELEMENTS: usize = 300;
const MAX_ELEMENTS: usize = 2000;
const DEFAULT_WAIT_MS: u64 = 10_000;
const MAX_WAIT_MS: u64 = 30_000;
const WAIT_POLL: Duration = Duration::from_millis(500);
/// `browser_wait_for`가 보여줄 최대 일치 요소 수.
const MAX_MATCHES: usize = 20;

type Outcome = Result<ToolOutput, ToolOutput>;

pub async fn run(browser: &Browser, action: Action, input: Value) -> ToolOutput {
    let instance = match browser.ensure().await {
        Ok(instance) => instance,
        Err(error) => return failed(error),
    };
    let outcome = match blocking_dialog(&instance, action) {
        Some(error) => Err(error),
        None => dispatch(&instance, action, input).await,
    };
    with_notices(&instance, outcome.unwrap_or_else(|error| error))
}

async fn dispatch(instance: &Instance, action: Action, input: Value) -> Outcome {
    match action {
        Action::ListTabs => list_tabs(instance).await,
        Action::Screenshot => {
            let input: TabInput = parse(input)?;
            let tab = instance.select(input.tab).await.map_err(failed)?;
            screenshot(instance, &tab, None).await
        }
        Action::GetPageTree => {
            let input: TreeInput = parse(input)?;
            let tab = instance.select(input.tab).await.map_err(failed)?;
            let session = instance.session(&tab.target).await.map_err(failed)?;
            let snapshot = instance.snapshot(&tab, &session).await.map_err(failed)?;
            let limit = input
                .max_elements
                .unwrap_or(DEFAULT_MAX_ELEMENTS)
                .clamp(1, MAX_ELEMENTS);
            let range = page_range(snapshot.elements.len(), input.start.unwrap_or(1), limit);
            Ok(ToolOutput::text(
                describe_tree(instance, &tab, &session, &snapshot, range).await,
            ))
        }
        Action::WaitFor => {
            let input: WaitInput = parse(input)?;
            wait_for(instance, &input).await
        }
        Action::Navigate => {
            let input: NavigateInput = parse(input)?;
            navigate(instance, input).await
        }
        Action::NewTab => {
            let input: NewTabInput = parse(input)?;
            let tab = instance
                .new_tab(input.url.as_deref())
                .await
                .map_err(failed)?;
            let message = format!("Opened tab {} at {}.", tab.number, tab.url);
            after(instance, input.screenshot, message).await
        }
        Action::SwitchTab => {
            let input: TabRequired = parse(input)?;
            let tab = instance.switch(input.tab).await.map_err(failed)?;
            let message = format!("Switched to tab {} ({}).", tab.number, tab.url);
            after(instance, input.screenshot, message).await
        }
        Action::CloseTab => {
            let input: TabRequired = parse(input)?;
            let closed = instance.close_tab(input.tab).await.map_err(failed)?;
            let current = instance.current_tab().await.map_err(failed)?;
            let message = format!(
                "Closed tab {}. Current tab: {} ({}).",
                closed.number, current.number, current.url
            );
            after(instance, input.screenshot, message).await
        }
        Action::Click => {
            let input: ClickInput = parse(input)?;
            let (tab, session) = selected(instance, input.tab).await?;
            let (at, label) =
                target(instance, &tab, &session, input.element_id, input.x, input.y).await?;
            let button = input.button.as_deref().unwrap_or("left");
            if !["left", "right", "middle"].contains(&button) {
                return Err(ToolOutput::error("`button` must be left, right or middle."));
            }
            let count = if input.double.unwrap_or(false) { 2 } else { 1 };
            instance
                .click(&session, at, button, count)
                .await
                .map_err(failed)?;
            let verb = if count == 2 {
                "Double-clicked"
            } else {
                "Clicked"
            };
            after(instance, input.screenshot, format!("{verb} {label}.")).await
        }
        Action::TypeText => {
            let input: TypeInput = parse(input)?;
            let (tab, session) = selected(instance, input.tab).await?;
            let mut message = String::new();
            if let Some(id) = input.element_id {
                let (at, label) = target(instance, &tab, &session, Some(id), None, None).await?;
                instance
                    .click(&session, at, "left", 1)
                    .await
                    .map_err(failed)?;
                message.push_str(&format!("Clicked {label}. "));
            }
            instance
                .insert_text(&session, &input.text)
                .await
                .map_err(failed)?;
            message.push_str(&format!("Typed {} characters", input.text.chars().count()));
            if input.submit.unwrap_or(false) {
                let enter = keys::parse("enter").map_err(failed)?;
                instance.key(&session, &enter).await.map_err(failed)?;
                message.push_str(" and pressed Enter");
            }
            message.push('.');
            after(instance, input.screenshot, message).await
        }
        Action::PressKey => {
            let input: KeyInput = parse(input)?;
            let (_, session) = selected(instance, input.tab).await?;
            let mut combo = input.modifiers.unwrap_or_default();
            combo.push(input.key);
            let combo = combo.join("+");
            let key = keys::parse(&combo).map_err(failed)?;
            instance.key(&session, &key).await.map_err(failed)?;
            after(instance, input.screenshot, format!("Pressed {combo}.")).await
        }
        Action::Scroll => {
            let input: ScrollInput = parse(input)?;
            let (tab, session) = selected(instance, input.tab).await?;
            let (at, label) = match (input.element_id, input.x, input.y) {
                (None, None, None) => (
                    Point {
                        x: VIEWPORT.0 / 2,
                        y: VIEWPORT.1 / 2,
                    },
                    "the viewport center".to_owned(),
                ),
                (id, x, y) => target(instance, &tab, &session, id, x, y).await?,
            };
            let (dx, dy) = (input.dx.unwrap_or(0), input.dy.unwrap_or(0));
            instance.wheel(&session, at, dx, dy).await.map_err(failed)?;
            let message = format!("Scrolled by ({dx}, {dy}) over {label}.");
            after(instance, input.screenshot, message).await
        }
        Action::HandleDialog => {
            let input: DialogInput = parse(input)?;
            let dialog = instance
                .handle_dialog(input.accept, input.text.as_deref())
                .await
                .map_err(failed)?;
            let verb = if input.accept {
                "Accepted"
            } else {
                "Dismissed"
            };
            let message = format!("{verb} the {}.", dialog.describe());
            after(instance, input.screenshot, message).await
        }
    }
}

#[derive(Deserialize)]
struct TabInput {
    tab: Option<u32>,
}

#[derive(Deserialize)]
struct TabRequired {
    tab: u32,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct TreeInput {
    tab: Option<u32>,
    max_elements: Option<usize>,
    start: Option<usize>,
}

#[derive(Deserialize)]
struct WaitInput {
    tab: Option<u32>,
    text: String,
    #[serde(default)]
    gone: bool,
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
struct NavigateInput {
    tab: Option<u32>,
    url: Option<String>,
    action: Option<String>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct NewTabInput {
    url: Option<String>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct ClickInput {
    tab: Option<u32>,
    element_id: Option<usize>,
    x: Option<u32>,
    y: Option<u32>,
    button: Option<String>,
    double: Option<bool>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct TypeInput {
    tab: Option<u32>,
    text: String,
    element_id: Option<usize>,
    submit: Option<bool>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct KeyInput {
    tab: Option<u32>,
    key: String,
    modifiers: Option<Vec<String>>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct ScrollInput {
    tab: Option<u32>,
    dx: Option<i32>,
    dy: Option<i32>,
    x: Option<u32>,
    y: Option<u32>,
    element_id: Option<usize>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct DialogInput {
    accept: bool,
    text: Option<String>,
    screenshot: Option<bool>,
}

fn parse<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}

fn failed(error: DeviceError) -> ToolOutput {
    ToolOutput::error(error.to_string())
}

async fn selected(instance: &Instance, tab: Option<u32>) -> Result<(Tab, String), ToolOutput> {
    let tab = instance.select(tab).await.map_err(failed)?;
    let session = instance.session(&tab.target).await.map_err(failed)?;
    Ok((tab, session))
}

/// 대화상자가 떠 있으면 페이지가 멈춰 있으므로, 처리하는 도구 말고는 먼저 막는다.
fn blocking_dialog(instance: &Instance, action: Action) -> Option<ToolOutput> {
    if matches!(action, Action::HandleDialog | Action::ListTabs) {
        return None;
    }
    instance.dialog().map(|dialog| {
        ToolOutput::error(format!(
            "A JavaScript {} dialog is open. Call browser_handle_dialog first.",
            dialog.describe()
        ))
    })
}

/// 쌓인 알림(새 탭, 다운로드)을 결과 앞에 붙인다.
fn with_notices(instance: &Instance, mut output: ToolOutput) -> ToolOutput {
    let notices = instance.take_notices();
    if notices.is_empty() {
        return output;
    }
    let notice = notices.join("\n");
    match output.content.first_mut() {
        Some(ToolResultContent::Text { text }) => *text = format!("{notice}\n{text}"),
        _ => output
            .content
            .insert(0, ToolResultContent::Text { text: notice }),
    }
    output
}

async fn list_tabs(instance: &Instance) -> Outcome {
    let current = instance.current_tab().await.map_err(failed)?;
    let tabs = instance.tabs().await.map_err(failed)?;
    let lines: Vec<String> = tabs
        .iter()
        .map(|tab| {
            let mark = if tab.target == current.target {
                " (current)"
            } else {
                ""
            };
            format!("[{}] \"{}\" {}{mark}", tab.number, tab.title, tab.url)
        })
        .collect();
    Ok(ToolOutput::text(lines.join("\n")))
}

async fn navigate(instance: &Instance, input: NavigateInput) -> Outcome {
    let (tab, session) = selected(instance, input.tab).await?;
    let (loaded, what) = match (input.url.as_deref(), input.action.as_deref()) {
        (Some(url), None) => {
            let loaded = instance
                .goto(&session, &tab.target, url)
                .await
                .map_err(failed)?;
            (loaded, format!("Opened {}", normalize_url(url)))
        }
        (None, Some("back")) => (
            instance
                .history(&session, &tab.target, -1)
                .await
                .map_err(failed)?,
            "Went back".to_owned(),
        ),
        (None, Some("forward")) => (
            instance
                .history(&session, &tab.target, 1)
                .await
                .map_err(failed)?,
            "Went forward".to_owned(),
        ),
        (None, Some("reload")) => (
            instance
                .reload(&session, &tab.target)
                .await
                .map_err(failed)?,
            "Reloaded".to_owned(),
        ),
        _ => {
            return Err(ToolOutput::error(
                "Pass either `url` or `action` (back, forward or reload).",
            ));
        }
    };
    let state = if loaded {
        "the page loaded".to_owned()
    } else {
        format!("still loading after {}s", LOAD_TIMEOUT.as_secs())
    };
    let tab = instance.current_tab().await.map_err(failed)?;
    let message = format!("{what}; {state}. Now at \"{}\" {}.", tab.title, tab.url);
    after(instance, input.screenshot, message).await
}

/// 스크린샷 이미지 크기. 뷰포트를 긴 변 기준으로 줄인 크기다.
fn image_size() -> (u32, u32) {
    fit(VIEWPORT.0, VIEWPORT.1, SCREENSHOT_LONG_SIDE)
}

fn to_image(point: Point) -> (u32, u32) {
    let (width, height) = image_size();
    (
        rescale(point.x, VIEWPORT.0, width),
        rescale(point.y, VIEWPORT.1, height),
    )
}

/// 스크린샷 이미지 좌표를 뷰포트 좌표로 바꾼다.
fn to_viewport(x: u32, y: u32) -> Result<Point, ToolOutput> {
    let (width, height) = image_size();
    if x >= width || y >= height {
        return Err(ToolOutput::error(format!(
            "({x}, {y}) is outside the {width}x{height} screenshot."
        )));
    }
    Ok(Point {
        x: rescale(x, width, VIEWPORT.0),
        y: rescale(y, height, VIEWPORT.1),
    })
}

/// `start`(1부터 매긴 요소 번호)부터 `limit`개를 보여 줄 범위(0부터 매긴 인덱스).
/// 앞부분을 다시 보내지 않고 이어서 읽게 하려는 것이다.
fn page_range(total: usize, start: usize, limit: usize) -> std::ops::Range<usize> {
    let from = start.saturating_sub(1).min(total);
    from..from.saturating_add(limit).min(total)
}

/// 보여 준 범위 밖에 남은 요소를 알려 주는 끝줄. 다음 `start`를 바로 쓸 수 있게 적는다.
fn omitted_note(total: usize, range: &std::ops::Range<usize>) -> Option<String> {
    let mut notes = Vec::new();
    if range.start > 0 {
        notes.push(format!(
            "{} elements before [{}] omitted.",
            range.start,
            range.start + 1
        ));
    }
    if range.end < total {
        notes.push(format!(
            "{} more elements after [{}]. Pass `start: {}` to continue; a larger `start` skips unread elements.",
            total - range.end,
            range.end,
            range.end + 1
        ));
    }
    (!notes.is_empty()).then(|| format!("… {}", notes.join(" ")))
}

async fn describe_tree(
    instance: &Instance,
    tab: &Tab,
    session: &str,
    snapshot: &PageSnapshot,
    range: std::ops::Range<usize>,
) -> String {
    let shown: Vec<&PageElement> = snapshot.elements[range.clone()].iter().collect();
    let (width, height) = image_size();
    let mut text = format!(
        "Page \"{}\" {} (tab {}): {} elements. `@x,y` is the element center in screenshot image pixels ({width}x{height}); `@outside` is outside the viewport. Pass `element_id` to browser_click / browser_type_text / browser_scroll.\n",
        snapshot.title,
        snapshot.url,
        tab.number,
        snapshot.elements.len(),
    );
    text.push_str(&format_elements(instance, session, &shown, true).await);
    if let Some(note) = omitted_note(snapshot.elements.len(), &range) {
        text.push('\n');
        text.push_str(&note);
    }
    text
}

async fn format_elements(
    instance: &Instance,
    session: &str,
    elements: &[&PageElement],
    indent: bool,
) -> String {
    let nodes: Vec<Option<i64>> = elements.iter().map(|e| e.backend_node_id).collect();
    let centers = instance.centers(session, &nodes).await;
    elements
        .iter()
        .zip(centers)
        .map(|(element, center)| page_tree::format_element(element, center.map(to_image), indent))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 텍스트가 나타날 때까지(`gone`이면 사라질 때까지) 페이지 트리를 반복해서 읽는다.
async fn wait_for(instance: &Instance, input: &WaitInput) -> Outcome {
    let needle = input.text.trim().to_lowercase();
    if needle.is_empty() {
        return Err(ToolOutput::error("`text` must not be empty."));
    }
    let tab = instance.select(input.tab).await.map_err(failed)?;
    let timeout =
        Duration::from_millis(input.timeout_ms.unwrap_or(DEFAULT_WAIT_MS).min(MAX_WAIT_MS));
    let started = Instant::now();
    loop {
        let error = match read_tree(instance, &tab).await {
            Ok((session, snapshot)) => {
                let matches: Vec<&PageElement> = snapshot
                    .elements
                    .iter()
                    .filter(|element| element.matches(&needle))
                    .collect();
                let seconds = started.elapsed().as_secs_f32();
                if input.gone && matches.is_empty() {
                    return Ok(ToolOutput::text(format!(
                        "\"{}\" is gone after {seconds:.1}s.",
                        input.text
                    )));
                }
                if !input.gone && !matches.is_empty() {
                    let total = matches.len();
                    let shown: Vec<&PageElement> = matches.into_iter().take(MAX_MATCHES).collect();
                    let lines = format_elements(instance, &session, &shown, false).await;
                    let more = if total > shown.len() {
                        format!("\n… {} more matches.", total - shown.len())
                    } else {
                        String::new()
                    };
                    return Ok(ToolOutput::text(format!(
                        "Found \"{}\" after {seconds:.1}s on \"{}\" {} (element ids refer to this new page tree):\n{lines}{more}",
                        input.text, snapshot.title, snapshot.url
                    )));
                }
                None
            }
            Err(error) => Some(error.to_string()),
        };
        if started.elapsed() >= timeout {
            let state = if input.gone {
                "still present"
            } else {
                "not found"
            };
            let detail = error
                .map(|error| format!(" Last error: {error}"))
                .unwrap_or_default();
            return Err(ToolOutput::error(format!(
                "\"{}\" was {state} after {:.1}s.{detail} Read the page tree or take a screenshot to see the page.",
                input.text,
                timeout.as_secs_f32()
            )));
        }
        tokio::time::sleep(WAIT_POLL).await;
    }
}

async fn read_tree(instance: &Instance, tab: &Tab) -> Result<(String, PageSnapshot), DeviceError> {
    let session = instance.session(&tab.target).await?;
    let snapshot = instance.snapshot(tab, &session).await?;
    Ok((session, snapshot))
}

/// 조작할 위치: 좌표(`x`,`y`) 또는 마지막 페이지 트리의 요소(`element_id`) 중 하나.
async fn target(
    instance: &Instance,
    tab: &Tab,
    session: &str,
    element_id: Option<usize>,
    x: Option<u32>,
    y: Option<u32>,
) -> Result<(Point, String), ToolOutput> {
    match (element_id, x, y) {
        (Some(id), None, None) => {
            let element = element(instance, tab, id)?;
            let node = element.backend_node_id.ok_or_else(|| {
                ToolOutput::error(format!("Element [{id}] has no position; use x/y instead."))
            })?;
            let at = instance.reveal(session, node).await.map_err(failed)?;
            let name = if element.name.is_empty() {
                String::new()
            } else {
                format!(" \"{}\"", element.name.chars().take(60).collect::<String>())
            };
            Ok((at, format!("element [{id}] {}{name}", element.role)))
        }
        (None, Some(x), Some(y)) => Ok((to_viewport(x, y)?, format!("({x}, {y})"))),
        _ => Err(ToolOutput::error(
            "Pass either `element_id` or both `x` and `y`.",
        )),
    }
}

fn element(instance: &Instance, tab: &Tab, id: usize) -> Result<PageElement, ToolOutput> {
    let snapshot = instance.last_snapshot().ok_or_else(|| {
        ToolOutput::error("Read the page with browser_get_page_tree before using `element_id`.")
    })?;
    if snapshot.target != tab.target {
        return Err(ToolOutput::error(
            "The latest page tree is from another tab. Call browser_get_page_tree again.",
        ));
    }
    snapshot.element(id).cloned().ok_or_else(|| {
        ToolOutput::error(format!(
            "Element [{id}] is not in the latest page tree ({} elements).",
            snapshot.elements.len()
        ))
    })
}

/// 조작 결과. 요청하면(기본) 화면이 안정된 뒤 스크린샷을 붙인다.
async fn after(instance: &Instance, screenshot_after: Option<bool>, message: String) -> Outcome {
    if let Some(note) = dialog_note(instance) {
        return Ok(ToolOutput::text(format!("{message}\n{note}")));
    }
    if !screenshot_after.unwrap_or(true) {
        return Ok(ToolOutput::text(message));
    }
    tokio::time::sleep(SETTLE).await;
    if let Some(note) = dialog_note(instance) {
        return Ok(ToolOutput::text(format!("{message}\n{note}")));
    }
    let tab = instance.current_tab().await.map_err(failed)?;
    screenshot(instance, &tab, Some(message)).await
}

fn dialog_note(instance: &Instance) -> Option<String> {
    instance.dialog().map(|dialog| {
        format!(
            "A JavaScript {} dialog opened. Handle it with browser_handle_dialog.",
            dialog.describe()
        )
    })
}

async fn screenshot(instance: &Instance, tab: &Tab, message: Option<String>) -> Outcome {
    let session = instance.session(&tab.target).await.map_err(failed)?;
    let shot = instance.screenshot(&session).await.map_err(failed)?;
    let mut text = message
        .map(|message| format!("{message}\n"))
        .unwrap_or_default();
    text.push_str(&format!(
        "Screenshot of tab {} \"{}\" {}: {}x{} image (viewport {}x{}). Use this image's pixel coordinates.",
        tab.number, tab.title, tab.url, shot.width, shot.height, VIEWPORT.0, VIEWPORT.1
    ));
    Ok(ToolOutput {
        content: vec![
            ToolResultContent::Text { text },
            ToolResultContent::Image {
                media_type: "image/jpeg".into(),
                data: STANDARD.encode(&shot.bytes),
            },
        ],
        is_error: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_continue_from_start_without_repeating() {
        assert_eq!(page_range(500, 1, 300), 0..300);
        assert_eq!(page_range(500, 301, 300), 300..500);
        assert_eq!(page_range(500, 900, 300), 500..500);
        assert_eq!(page_range(0, 1, 300), 0..0);
    }

    #[test]
    fn omitted_note_says_where_to_continue() {
        assert_eq!(omitted_note(300, &(0..300)), None);
        assert_eq!(
            omitted_note(500, &(0..300)).unwrap(),
            "… 200 more elements after [300]. Pass `start: 301` to continue; a larger `start` skips unread elements."
        );
        assert_eq!(
            omitted_note(500, &(300..500)).unwrap(),
            "… 300 elements before [301] omitted."
        );
    }
}
