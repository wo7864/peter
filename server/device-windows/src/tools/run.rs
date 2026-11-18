//! 도구 실행. 실패는 모두 `ToolOutput::error`로 바꿔 모델이 보고 복구하게 한다.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use domain::{message::ToolResultContent, tool::ToolOutput};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use super::Action;
use crate::{
    desktop::{Button, WindowInfo, WindowsDesktop},
    geometry::{Rect, SCREENSHOT_LONG_SIDE},
    keys::{parse_key, parse_modifier},
    ui_tree::{UiElement, format_element},
};

/// 조작 후 화면이 안정될 때까지 기다리는 시간.
const SETTLE: Duration = Duration::from_millis(500);
const DEFAULT_MAX_DEPTH: usize = 25;
const MAX_DEPTH: usize = 50;
/// UI 트리에 보여줄 최대 요소 수.
const MAX_ELEMENTS: usize = 300;
const MAX_NOTCHES: i32 = 50;
/// 클립보드 텍스트를 보여줄 최대 글자 수.
const MAX_CLIPBOARD_CHARS: usize = 20_000;

type Outcome = Result<ToolOutput, ToolOutput>;

pub async fn run(desktop: &WindowsDesktop, action: Action, input: Value) -> Outcome {
    match action {
        Action::ListWindows => list_windows(desktop).await,
        Action::Screenshot => {
            let input: WindowInput = parse(input)?;
            let target = target(desktop, input.window.as_deref(), true).await?;
            screenshot(desktop, &target, None).await
        }
        Action::GetUiTree => {
            let input: TreeInput = parse(input)?;
            ui_tree(desktop, &input).await
        }
        Action::Click => {
            let input: ClickInput = parse(input)?;
            let target = target(desktop, input.window.as_deref(), true).await?;
            let message = click(desktop, &target, &input).await?;
            after(desktop, &target, input.screenshot, message).await
        }
        Action::TypeText => {
            let input: TextInput = parse(input)?;
            let target = target(desktop, input.window.as_deref(), true).await?;
            let count = input.text.chars().count();
            desktop.type_text(input.text).await.map_err(failed)?;
            after(desktop, &target, input.screenshot, format!("Typed {count} characters.")).await
        }
        Action::PressKey => {
            let input: KeyInput = parse(input)?;
            let key = parse_key(&input.key).map_err(failed)?;
            let modifiers = input
                .modifiers
                .iter()
                .map(|name| parse_modifier(name))
                .collect::<Result<Vec<_>, _>>()
                .map_err(failed)?;
            let target = target(desktop, input.window.as_deref(), true).await?;
            desktop.press_keys(modifiers, key).await.map_err(failed)?;
            let combo: Vec<&str> = input
                .modifiers
                .iter()
                .map(String::as_str)
                .chain([input.key.as_str()])
                .collect();
            let message = format!("Pressed {}.", combo.join("+"));
            after(desktop, &target, input.screenshot, message).await
        }
        Action::ReadClipboard => {
            let input: ClipboardInput = parse(input)?;
            let text = desktop.read_clipboard().await.map_err(failed)?;
            Ok(ToolOutput::text(clipboard_text(text, input.tail)))
        }
        Action::Scroll => {
            let input: ScrollInput = parse(input)?;
            let (dx, dy) = (input.dx.unwrap_or(0), input.dy.unwrap_or(0));
            if dx == 0 && dy == 0 {
                return Err(ToolOutput::error("Pass a non-zero `dx` or `dy`."));
            }
            if dx.abs() > MAX_NOTCHES || dy.abs() > MAX_NOTCHES {
                return Err(ToolOutput::error(format!(
                    "`dx` and `dy` must be between -{MAX_NOTCHES} and {MAX_NOTCHES}."
                )));
            }
            let target = target(desktop, input.window.as_deref(), true).await?;
            let (x, y) = target.rect.to_screen(input.x, input.y).map_err(failed)?;
            desktop.scroll(x, y, dx, dy).await.map_err(failed)?;
            let message = format!("Scrolled dx={dx}, dy={dy} at ({}, {}).", input.x, input.y);
            after(desktop, &target, input.screenshot, message).await
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowInput {
    window: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TreeInput {
    window: Option<String>,
    max_depth: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClickInput {
    window: Option<String>,
    element_id: Option<usize>,
    x: Option<u32>,
    y: Option<u32>,
    button: Option<String>,
    #[serde(default)]
    double: bool,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextInput {
    window: Option<String>,
    text: String,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyInput {
    window: Option<String>,
    key: String,
    #[serde(default)]
    modifiers: Vec<String>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScrollInput {
    window: Option<String>,
    x: u32,
    y: u32,
    dx: Option<i32>,
    dy: Option<i32>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipboardInput {
    #[serde(default)]
    tail: bool,
}

fn parse<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}

fn failed(error: String) -> ToolOutput {
    ToolOutput::error(error)
}

/// 좌표의 기준이 되는 영역: 지정한 창, 또는 화면 전체.
struct Target {
    rect: Rect,
    /// 창을 지정했을 때 그 핸들.
    handle: Option<isize>,
    label: String,
}

/// `window`를 해석해 대상 영역을 정한다. `activate`면 창을 맨 앞으로 가져온다.
async fn target(
    desktop: &WindowsDesktop,
    window: Option<&str>,
    activate: bool,
) -> Result<Target, ToolOutput> {
    let Some(query) = window else {
        return whole(desktop).await;
    };
    let screen = desktop.virtual_screen().await.map_err(failed)?;
    let windows = desktop.windows().await.map_err(failed)?;
    let handle = find_window(&windows, query).map_err(failed)?;
    if activate {
        desktop.activate(handle).await.map_err(failed)?;
    }
    let info = desktop.window(handle).await.map_err(failed)?;
    window_target(&info, screen).map_err(failed)
}

/// 창을 지정하지 않았을 때의 기준: 모든 모니터를 합친 가상 화면.
async fn whole(desktop: &WindowsDesktop) -> Result<Target, ToolOutput> {
    Ok(Target {
        rect: desktop.virtual_screen().await.map_err(failed)?,
        handle: None,
        label: "the whole screen (all monitors)".into(),
    })
}

fn window_target(info: &WindowInfo, screen: Rect) -> Result<Target, String> {
    let label = format!("window {:#x} \"{}\"", info.handle, info.title);
    if info.minimized {
        return Err(format!("{label} is minimized."));
    }
    let rect = info
        .rect
        .intersect(screen)
        .ok_or_else(|| format!("{label} is outside the screen."))?;
    Ok(Target {
        rect,
        handle: Some(info.handle),
        label,
    })
}

/// 제목 일부나 핸들(`0x1a2b` 또는 10진수)로 창을 찾는다.
/// 제목이 정확히 같은 창이 있으면 그 창을, 아니면 제목에 포함된 창이 하나일 때 그 창을 고른다.
fn find_window(windows: &[WindowInfo], query: &str) -> Result<isize, String> {
    let query = query.trim();
    if let Some(handle) = parse_handle(query)
        && let Some(window) = windows.iter().find(|window| window.handle == handle)
    {
        return Ok(window.handle);
    }
    let lower = query.to_lowercase();
    if lower.is_empty() {
        return Err("`window` must not be empty.".into());
    }
    let exact: Vec<&WindowInfo> = windows
        .iter()
        .filter(|window| window.title.to_lowercase() == lower)
        .collect();
    let matches = if exact.is_empty() {
        windows
            .iter()
            .filter(|window| window.title.to_lowercase().contains(&lower))
            .collect()
    } else {
        exact
    };
    match matches.as_slice() {
        [window] => Ok(window.handle),
        [] => Err(format!(
            "No window matches \"{query}\". Call windows_list_windows to see open windows."
        )),
        many => Err(format!(
            "{} windows match \"{query}\". Pass a handle instead:\n{}",
            many.len(),
            many.iter()
                .map(|window| format!("{:#x}\t{}", window.handle, window.title))
                .collect::<Vec<_>>()
                .join("\n")
        )),
    }
}

fn parse_handle(text: &str) -> Option<isize> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => isize::from_str_radix(hex, 16).ok(),
        None if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) => text.parse().ok(),
        None => None,
    }
}

async fn list_windows(desktop: &WindowsDesktop) -> Outcome {
    let windows = desktop.windows().await.map_err(failed)?;
    if windows.is_empty() {
        return Ok(ToolOutput::text("No visible windows."));
    }
    let lines: Vec<String> = windows
        .iter()
        .map(|window| {
            let state = if window.foreground {
                "foreground".to_owned()
            } else if window.minimized {
                "minimized".to_owned()
            } else {
                format!(
                    "{}x{} at ({}, {})",
                    window.rect.width(),
                    window.rect.height(),
                    window.rect.left,
                    window.rect.top
                )
            };
            let process = if window.process.is_empty() {
                "-"
            } else {
                &window.process
            };
            format!(
                "{:#x}\t{process}\t{state}\t{}",
                window.handle, window.title
            )
        })
        .collect();
    Ok(ToolOutput::text(format!(
        "handle\tprocess\tstate\ttitle\n{}",
        lines.join("\n")
    )))
}

async fn ui_tree(desktop: &WindowsDesktop, input: &TreeInput) -> Outcome {
    let max_depth = input.max_depth.unwrap_or(DEFAULT_MAX_DEPTH).clamp(1, MAX_DEPTH);
    let (handle, area) = match input.window.as_deref() {
        Some(query) => {
            let target = target(desktop, Some(query), false).await?;
            let handle = target.handle.ok_or_else(|| failed("window not found".into()))?;
            (handle, target.rect)
        }
        None => {
            let handle = desktop
                .foreground()
                .await
                .map_err(failed)?
                .ok_or_else(|| failed("No window is in the foreground.".into()))?;
            (handle, whole(desktop).await?.rect)
        }
    };
    let snapshot = desktop
        .ui_tree(handle, max_depth, MAX_ELEMENTS)
        .await
        .map_err(failed)?;
    let (width, height) = area.image_size();
    let space = if input.window.is_some() {
        "that window's screenshot"
    } else {
        "the whole-screen screenshot"
    };
    let mut text = format!(
        "UI tree of window {handle:#x} \"{}\": {} elements. `@x,y` is the element center in pixels of {space} ({width}x{height}). Pass `element_id` to windows_click.\n",
        snapshot.window_title,
        snapshot.elements.len(),
    );
    let lines: Vec<String> = snapshot
        .elements
        .iter()
        .map(|element| format_element(element, |x, y| area.to_image(x, y)))
        .collect();
    text.push_str(&lines.join("\n"));
    if snapshot.truncated {
        text.push_str(&format!(
            "\n… tree truncated (max {MAX_ELEMENTS} elements, depth {max_depth})."
        ));
    }
    Ok(ToolOutput::text(text))
}

async fn click(desktop: &WindowsDesktop, target: &Target, input: &ClickInput) -> Result<String, ToolOutput> {
    let button = match input.button.as_deref().unwrap_or("left") {
        "left" => Button::Left,
        "right" => Button::Right,
        "middle" => Button::Middle,
        other => {
            return Err(ToolOutput::error(format!(
                "Unknown button `{other}`. Use left, right or middle."
            )));
        }
    };
    let verb = if input.double { "Double-clicked" } else { "Clicked" };
    match (input.element_id, input.x, input.y) {
        (Some(id), None, None) => {
            let element = desktop.element(id).map_err(failed)?;
            let label = element_label(&element);
            if button == Button::Left && !input.double && element.invokable {
                match desktop.invoke(id).await {
                    Ok(()) => return Ok(format!("Invoked {label}.")),
                    Err(error) => tracing::debug!(%error, "invoke failed; clicking instead"),
                }
            }
            let (x, y) = element
                .bounds
                .map(Rect::center)
                .ok_or_else(|| failed(format!("{label} has no position on screen.")))?;
            let screen = desktop.virtual_screen().await.map_err(failed)?;
            if screen.to_image(x, y).is_none() {
                return Err(failed(format!(
                    "{label} is outside the screen. Scroll it into view first."
                )));
            }
            desktop.click(x, y, button, input.double).await.map_err(failed)?;
            Ok(format!("{verb} {label}."))
        }
        (None, Some(x), Some(y)) => {
            let (screen_x, screen_y) = target.rect.to_screen(x, y).map_err(failed)?;
            desktop
                .click(screen_x, screen_y, button, input.double)
                .await
                .map_err(failed)?;
            Ok(format!("{verb} ({x}, {y}) in {}.", target.label))
        }
        _ => Err(ToolOutput::error(
            "Pass either `element_id` or both `x` and `y`.",
        )),
    }
}

/// 클립보드 텍스트를 결과 문장으로. 길면 앞(또는 `tail`이면 뒤)만 남기고 전체 길이를 알린다.
fn clipboard_text(text: Option<String>, tail: bool) -> String {
    let Some(text) = text else {
        return "The clipboard has no text.".into();
    };
    if text.is_empty() {
        return "The clipboard text is empty.".into();
    }
    let total = text.chars().count();
    if total <= MAX_CLIPBOARD_CHARS {
        return format!("Clipboard text ({total} characters):
{text}");
    }
    let (part, which) = if tail {
        let shown: String = text.chars().skip(total - MAX_CLIPBOARD_CHARS).collect();
        (shown, "last")
    } else {
        let shown: String = text.chars().take(MAX_CLIPBOARD_CHARS).collect();
        (shown, "first")
    };
    format!(
        "Clipboard text is {total} characters; showing the {which} {MAX_CLIPBOARD_CHARS}{}:
{part}",
        if tail { "" } else { " (pass `tail: true` for the end)" }
    )
}

fn element_label(element: &UiElement) -> String {
    let name = [&element.name, &element.automation_id]
        .into_iter()
        .find(|value| !value.trim().is_empty())
        .map(|value| format!(" \"{value}\""))
        .unwrap_or_default();
    format!("element [{}] {}{name}", element.id, element.control_type)
}

/// 조작 결과. 요청하면(기본) 화면이 안정된 뒤 대상 영역을 다시 찍어 붙인다.
async fn after(
    desktop: &WindowsDesktop,
    target: &Target,
    screenshot_after: Option<bool>,
    message: String,
) -> Outcome {
    if !screenshot_after.unwrap_or(true) {
        return Ok(ToolOutput::text(message));
    }
    tokio::time::sleep(SETTLE).await;
    // 조작으로 창이 닫히거나 움직였을 수 있어 영역을 다시 읽는다.
    let screen = desktop.virtual_screen().await.map_err(failed)?;
    let fresh = match target.handle {
        Some(handle) => match desktop.window(handle).await {
            Ok(info) => window_target(&info, screen).ok(),
            Err(_) => None,
        },
        None => None,
    };
    let (target, message) = match fresh {
        Some(fresh) => (fresh, message),
        None if target.handle.is_some() => (
            whole(desktop).await?,
            format!("{message}\nThe window closed or was minimized, so this shows the whole screen; coordinates now refer to it (omit `window`)."),
        ),
        None => (whole(desktop).await?, message),
    };
    screenshot(desktop, &target, Some(message)).await
}

async fn screenshot(desktop: &WindowsDesktop, target: &Target, message: Option<String>) -> Outcome {
    let frame = desktop
        .capture(target.rect, SCREENSHOT_LONG_SIDE)
        .await
        .map_err(failed)?;
    let mut text = message
        .map(|message| format!("{message}\n"))
        .unwrap_or_default();
    text.push_str(&format!(
        "Screenshot of {}: {}x{} image (screen area {}x{} at ({}, {})). Use this image's pixel coordinates{}.",
        target.label,
        frame.width,
        frame.height,
        frame.device_width,
        frame.device_height,
        target.rect.left,
        target.rect.top,
        if target.handle.is_some() {
            " with the same `window`"
        } else {
            " without `window`"
        },
    ));
    Ok(ToolOutput {
        content: vec![
            ToolResultContent::Text { text },
            ToolResultContent::Image {
                media_type: frame.format.media_type().into(),
                data: STANDARD.encode(&frame.bytes),
            },
        ],
        is_error: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(handle: isize, title: &str) -> WindowInfo {
        WindowInfo {
            handle,
            title: title.into(),
            process: "notepad.exe".into(),
            rect: Rect {
                left: 100,
                top: 100,
                right: 900,
                bottom: 700,
            },
            foreground: false,
            minimized: false,
        }
    }

    #[test]
    fn finds_windows_by_handle_exact_title_or_unique_substring() {
        let windows = [
            window(0x10, "제목 없음 - 메모장"),
            window(0x20, "메모장"),
            window(0x30, "다른 이름으로 저장"),
        ];
        assert_eq!(find_window(&windows, "0x30"), Ok(0x30));
        assert_eq!(find_window(&windows, "32"), Ok(0x20));
        assert_eq!(find_window(&windows, "메모장"), Ok(0x20));
        assert_eq!(find_window(&windows, "저장"), Ok(0x30));
        assert!(find_window(&windows, "없는 창").is_err());
        let ambiguous = find_window(&windows, "메모")
            .err()
            .unwrap_or_default();
        assert!(ambiguous.contains("0x10") && ambiguous.contains("0x20"));
    }

    #[test]
    fn window_targets_are_clipped_to_the_screen() {
        let screen = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let mut info = window(0x10, "메모장");
        info.rect.left = -8;
        let target = window_target(&info, screen).map_err(|_| ()).map(|t| t.rect);
        assert_eq!(
            target,
            Ok(Rect {
                left: 0,
                top: 100,
                right: 900,
                bottom: 700
            })
        );
        info.minimized = true;
        assert!(window_target(&info, screen).is_err());
    }

    #[test]
    fn cuts_long_clipboard_text() {
        assert_eq!(clipboard_text(None, false), "The clipboard has no text.");
        assert_eq!(
            clipboard_text(Some("안녕".into()), false),
            "Clipboard text (2 characters):
안녕"
        );
        let long: String = "가".repeat(MAX_CLIPBOARD_CHARS) + "끝";
        let head = clipboard_text(Some(long.clone()), false);
        assert!(head.starts_with("Clipboard text is 20001 characters; showing the first 20000"));
        assert!(!head.ends_with('끝'));
        let tail = clipboard_text(Some(long), true);
        assert!(tail.contains("showing the last 20000:") && tail.ends_with('끝'));
    }

    #[test]
    fn rejects_unknown_fields() {
        let result: Result<ClickInput, _> = parse(serde_json::json!({ "x": 1, "y": 2, "z": 3 }));
        assert!(result.is_err());
    }
}
