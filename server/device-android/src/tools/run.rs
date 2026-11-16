//! 도구 실행. 실패는 모두 `ToolOutput::error`로 바꿔 모델이 보고 복구하게 한다.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use domain::{
    device::{CaptureOptions, Device, DeviceError, ImageFormat, Point},
    message::ToolResultContent,
    tool::ToolOutput,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::time::Instant;

use super::Action;
use crate::{
    catalog::AndroidCatalog,
    command::{fit, to_device},
    device::AndroidDevice,
    ui_tree::{self, UiElement, UiSnapshot},
};

/// 모델에 보내는 스크린샷의 긴 변 최대 크기.
pub const SCREENSHOT_LONG_SIDE: u32 = 1280;
/// 조작 후 화면이 안정될 때까지 기다리는 시간.
const SETTLE: Duration = Duration::from_millis(500);
const DEFAULT_LONG_PRESS_MS: u32 = 800;
const DEFAULT_SWIPE_MS: u32 = 300;
/// UI 트리에 보여줄 최대 요소 수.
const MAX_ELEMENTS: usize = 300;
const DEFAULT_WAIT_MS: u64 = 10_000;
const MAX_WAIT_MS: u64 = 30_000;
const WAIT_POLL: Duration = Duration::from_millis(700);

type Outcome = Result<ToolOutput, ToolOutput>;

pub async fn run(catalog: &AndroidCatalog, action: Action, input: Value) -> Outcome {
    match action {
        Action::ListDevices => list_devices(catalog).await,
        Action::Screenshot => {
            let input: Target = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            screenshot(&device, None).await
        }
        Action::GetUiTree => {
            let input: Target = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            let snapshot = device.ui_snapshot().await.map_err(failed)?;
            Ok(ToolOutput::text(describe_tree(&device, &snapshot)))
        }
        Action::WaitFor => {
            let input: WaitInput = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            wait_for(&device, &input).await
        }
        Action::CurrentApp => {
            let input: Target = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            let app = device.current_app().await.map_err(failed)?;
            Ok(ToolOutput::text(format!("Foreground: {app}")))
        }
        Action::ListApps => {
            let input: ListApps = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            list_apps(&device, input.filter, input.include_system.unwrap_or(false)).await
        }
        Action::Tap => {
            let input: PointInput = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            let (at, label) = target(&device, &input).await?;
            device.tap(at).await.map_err(failed)?;
            after(&device, input.screenshot, format!("Tapped {label}.")).await
        }
        Action::LongPress => {
            let input: PointInput = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            let (at, label) = target(&device, &input).await?;
            let duration = input.duration_ms.unwrap_or(DEFAULT_LONG_PRESS_MS);
            device.long_press(at, duration).await.map_err(failed)?;
            let message = format!("Long-pressed {label} for {duration} ms.");
            after(&device, input.screenshot, message).await
        }
        Action::Swipe => {
            let input: SwipeInput = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            let from = device_point(&device, input.x1, input.y1).await?;
            let to = device_point(&device, input.x2, input.y2).await?;
            let duration = input.duration_ms.unwrap_or(DEFAULT_SWIPE_MS);
            device.swipe(from, to, duration).await.map_err(failed)?;
            let message = format!(
                "Swiped ({}, {}) → ({}, {}).",
                input.x1, input.y1, input.x2, input.y2
            );
            after(&device, input.screenshot, message).await
        }
        Action::TypeText => {
            let input: TextInput = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            device.type_text(&input.text).await.map_err(failed)?;
            let message = format!("Typed {} characters.", input.text.chars().count());
            after(&device, input.screenshot, message).await
        }
        Action::PressKey => {
            let input: KeyInput = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            device.press_key(&input.key).await.map_err(failed)?;
            after(&device, input.screenshot, format!("Pressed {}.", input.key)).await
        }
        Action::LaunchApp => {
            let input: AppInput = parse(input)?;
            let device = resolve(catalog, input.device.as_deref()).await?;
            device.launch_app(&input.package).await.map_err(failed)?;
            after(
                &device,
                input.screenshot,
                format!("Launched {}.", input.package),
            )
            .await
        }
    }
}

#[derive(Deserialize)]
struct Target {
    device: Option<String>,
}

#[derive(Deserialize)]
struct ListApps {
    device: Option<String>,
    filter: Option<String>,
    include_system: Option<bool>,
}

#[derive(Deserialize)]
struct PointInput {
    device: Option<String>,
    x: Option<u32>,
    y: Option<u32>,
    element_id: Option<usize>,
    duration_ms: Option<u32>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct SwipeInput {
    device: Option<String>,
    x1: u32,
    y1: u32,
    x2: u32,
    y2: u32,
    duration_ms: Option<u32>,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct TextInput {
    device: Option<String>,
    text: String,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct KeyInput {
    device: Option<String>,
    key: String,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct AppInput {
    device: Option<String>,
    package: String,
    screenshot: Option<bool>,
}

#[derive(Deserialize)]
struct WaitInput {
    device: Option<String>,
    text: String,
    #[serde(default)]
    gone: bool,
    timeout_ms: Option<u64>,
}

fn parse<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}

fn failed(error: DeviceError) -> ToolOutput {
    ToolOutput::error(error.to_string())
}

async fn resolve(
    catalog: &AndroidCatalog,
    serial: Option<&str>,
) -> Result<std::sync::Arc<AndroidDevice>, ToolOutput> {
    catalog.resolve(serial).await.map_err(failed)
}

async fn list_devices(catalog: &AndroidCatalog) -> Outcome {
    let lines = catalog.device_lines().await.map_err(failed)?;
    if lines.is_empty() {
        return Ok(ToolOutput::text(
            "No Android devices are connected. Ask the user to start an emulator.",
        ));
    }
    let text = lines
        .iter()
        .map(|line| {
            let model = line.model.as_deref().unwrap_or("-");
            format!("{}\t{}\t{model}", line.serial, line.state)
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(ToolOutput::text(format!("serial\tstate\tmodel\n{text}")))
}

async fn list_apps(
    device: &AndroidDevice,
    filter: Option<String>,
    include_system: bool,
) -> Outcome {
    let mut packages = device.packages(include_system).await.map_err(failed)?;
    if let Some(filter) = filter.map(|filter| filter.to_lowercase()) {
        packages.retain(|package| package.to_lowercase().contains(&filter));
    }
    if packages.is_empty() {
        return Ok(ToolOutput::text("No matching packages."));
    }
    Ok(ToolOutput::text(packages.join("\n")))
}

/// 디바이스 좌표를 스크린샷 이미지 좌표로 바꾸는 함수.
fn to_image(screen: (u32, u32)) -> impl Fn(Point) -> Point {
    let (device_width, device_height) = screen;
    let (width, height) = fit(device_width, device_height, SCREENSHOT_LONG_SIDE);
    // `to_device`는 크기가 다른 두 좌표계 사이의 비례 변환이라 반대 방향에도 쓸 수 있다.
    move |point| Point {
        x: to_device(point.x, device_width.max(1), width),
        y: to_device(point.y, device_height.max(1), height),
    }
}

fn describe_tree(device: &AndroidDevice, snapshot: &UiSnapshot) -> String {
    let screen = snapshot.screen.unwrap_or((1, 1));
    let (width, height) = fit(screen.0, screen.1, SCREENSHOT_LONG_SIDE);
    let mut text = format!(
        "UI tree of {} ({}): {} elements. `@x,y` is the element center in screenshot image pixels ({width}x{height}). Pass `element_id` to android_tap / android_long_press.\n",
        device.serial(),
        snapshot.package.as_deref().unwrap_or("unknown app"),
        snapshot.elements.len(),
    );
    text.push_str(&format_elements(
        snapshot.elements.iter().take(MAX_ELEMENTS),
        screen,
    ));
    if snapshot.elements.len() > MAX_ELEMENTS {
        text.push_str(&format!(
            "\n… {} more elements omitted.",
            snapshot.elements.len() - MAX_ELEMENTS
        ));
    }
    text
}

fn format_elements<'a>(
    elements: impl Iterator<Item = &'a UiElement>,
    screen: (u32, u32),
) -> String {
    let mapper = to_image(screen);
    elements
        .map(|element| ui_tree::format_element(element, &mapper))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 텍스트가 나타날 때까지(`gone`이면 사라질 때까지) UI 트리를 반복해서 읽는다.
async fn wait_for(device: &AndroidDevice, input: &WaitInput) -> Outcome {
    let needle = input.text.trim().to_lowercase();
    if needle.is_empty() {
        return Err(ToolOutput::error("`text` must not be empty."));
    }
    let timeout =
        Duration::from_millis(input.timeout_ms.unwrap_or(DEFAULT_WAIT_MS).min(MAX_WAIT_MS));
    let started = Instant::now();
    loop {
        let error = match device.ui_snapshot().await {
            Ok(snapshot) => {
                let matches: Vec<&UiElement> = snapshot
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
                    let screen = snapshot.screen.unwrap_or((1, 1));
                    let lines = format_elements(matches.into_iter(), screen);
                    // 일치한 요소만 보여주므로 트리 들여쓰기는 뺀다.
                    let lines: Vec<&str> = lines.lines().map(str::trim_start).collect();
                    return Ok(ToolOutput::text(format!(
                        "Found \"{}\" after {seconds:.1}s (element ids refer to this new UI tree):\n{}",
                        input.text,
                        lines.join("\n")
                    )));
                }
                None
            }
            Err(error) => Some(error.to_string()),
        };
        if started.elapsed() >= timeout {
            let state = if input.gone {
                "still visible"
            } else {
                "not found"
            };
            let detail = error
                .map(|error| format!(" Last error: {error}"))
                .unwrap_or_default();
            return Err(ToolOutput::error(format!(
                "\"{}\" was {state} after {:.1}s.{detail} Take a screenshot to see the screen.",
                input.text,
                timeout.as_secs_f32()
            )));
        }
        tokio::time::sleep(WAIT_POLL).await;
    }
}

/// 탭할 위치: 좌표(`x`,`y`) 또는 마지막 UI 트리의 요소(`element_id`) 중 하나.
async fn target(device: &AndroidDevice, input: &PointInput) -> Result<(Point, String), ToolOutput> {
    match (input.element_id, input.x, input.y) {
        (Some(id), None, None) => {
            let element = device.element(id).map_err(failed)?;
            let name = [&element.text, &element.description, &element.resource_id]
                .into_iter()
                .find(|value| !value.is_empty())
                .map(|value| format!(" \"{value}\""))
                .unwrap_or_default();
            Ok((
                element.bounds.center(),
                format!("element [{id}] {}{name}", element.class),
            ))
        }
        (None, Some(x), Some(y)) => Ok((device_point(device, x, y).await?, format!("({x}, {y})"))),
        _ => Err(ToolOutput::error(
            "Pass either `element_id` or both `x` and `y`.",
        )),
    }
}

/// 스크린샷 이미지 좌표를 디바이스 좌표로 바꾼다.
async fn device_point(device: &AndroidDevice, x: u32, y: u32) -> Result<Point, ToolOutput> {
    let (device_width, device_height) = device.size().await.map_err(failed)?;
    let (width, height) = fit(device_width, device_height, SCREENSHOT_LONG_SIDE);
    if x >= width || y >= height {
        return Err(ToolOutput::error(format!(
            "({x}, {y}) is outside the {width}x{height} screenshot."
        )));
    }
    Ok(Point {
        x: to_device(x, width, device_width),
        y: to_device(y, height, device_height),
    })
}

/// 조작 결과. 요청하면(기본) 화면이 안정된 뒤 스크린샷을 붙인다.
async fn after(device: &AndroidDevice, screenshot_after: Option<bool>, message: String) -> Outcome {
    if !screenshot_after.unwrap_or(true) {
        return Ok(ToolOutput::text(message));
    }
    tokio::time::sleep(SETTLE).await;
    screenshot(device, Some(message)).await
}

async fn screenshot(device: &AndroidDevice, message: Option<String>) -> Outcome {
    let frame = device
        .capture(CaptureOptions {
            max_long_side: Some(SCREENSHOT_LONG_SIDE),
            format: ImageFormat::Jpeg,
        })
        .await
        .map_err(failed)?;
    let mut text = message
        .map(|message| format!("{message}\n"))
        .unwrap_or_default();
    text.push_str(&format!(
        "Screenshot of {}: {}x{} image (device {}x{}). Use this image's pixel coordinates.",
        device.serial(),
        frame.width,
        frame.height,
        frame.device_width,
        frame.device_height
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
