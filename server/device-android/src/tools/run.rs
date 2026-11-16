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

use super::Action;
use crate::{
    catalog::AndroidCatalog,
    command::{fit, to_device},
    device::AndroidDevice,
};

/// 모델에 보내는 스크린샷의 긴 변 최대 크기.
pub const SCREENSHOT_LONG_SIDE: u32 = 1280;
/// 조작 후 화면이 안정될 때까지 기다리는 시간.
const SETTLE: Duration = Duration::from_millis(500);
const DEFAULT_LONG_PRESS_MS: u32 = 800;
const DEFAULT_SWIPE_MS: u32 = 300;

type Outcome = Result<ToolOutput, ToolOutput>;

pub async fn run(catalog: &AndroidCatalog, action: Action, input: Value) -> Outcome {
    match action {
        Action::ListDevices => list_devices(catalog).await,
        Action::Screenshot => {
            let input: Target = parse(input)?;
            let device = resolve(catalog, input.device).await?;
            screenshot(&device, None).await
        }
        Action::ListApps => {
            let input: ListApps = parse(input)?;
            let device = resolve(catalog, input.device).await?;
            list_apps(&device, input.filter, input.include_system.unwrap_or(false)).await
        }
        Action::Tap => {
            let input: PointInput = parse(input)?;
            let device = resolve(catalog, input.device).await?;
            let at = device_point(&device, input.x, input.y).await?;
            device.tap(at).await.map_err(failed)?;
            after(
                &device,
                input.screenshot,
                format!("Tapped ({}, {}).", input.x, input.y),
            )
            .await
        }
        Action::LongPress => {
            let input: PointInput = parse(input)?;
            let device = resolve(catalog, input.device).await?;
            let at = device_point(&device, input.x, input.y).await?;
            let duration = input.duration_ms.unwrap_or(DEFAULT_LONG_PRESS_MS);
            device.long_press(at, duration).await.map_err(failed)?;
            let message = format!("Long-pressed ({}, {}) for {duration} ms.", input.x, input.y);
            after(&device, input.screenshot, message).await
        }
        Action::Swipe => {
            let input: SwipeInput = parse(input)?;
            let device = resolve(catalog, input.device).await?;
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
            let device = resolve(catalog, input.device).await?;
            device.type_text(&input.text).await.map_err(failed)?;
            let message = format!("Typed {} characters.", input.text.chars().count());
            after(&device, input.screenshot, message).await
        }
        Action::PressKey => {
            let input: KeyInput = parse(input)?;
            let device = resolve(catalog, input.device).await?;
            device.press_key(&input.key).await.map_err(failed)?;
            after(&device, input.screenshot, format!("Pressed {}.", input.key)).await
        }
        Action::LaunchApp => {
            let input: AppInput = parse(input)?;
            let device = resolve(catalog, input.device).await?;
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
    x: u32,
    y: u32,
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

fn parse<T: DeserializeOwned>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}

fn failed(error: DeviceError) -> ToolOutput {
    ToolOutput::error(error.to_string())
}

async fn resolve(
    catalog: &AndroidCatalog,
    serial: Option<String>,
) -> Result<std::sync::Arc<AndroidDevice>, ToolOutput> {
    catalog.resolve(serial.as_deref()).await.map_err(failed)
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
