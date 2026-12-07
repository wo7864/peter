//! 동적 스크립트 도구와 에이전트가 공용으로 쓰는 저수준 원자 관찰·조작 프리미티브.
//!
//! 모든 기기 접근은 호출자(또는 도구 래퍼)가 `DEVICE_TURN` 잠금을 잡은 상태에서 수행한다.

use base64::Engine;
use device_android::AndroidCatalog;
use image::ImageFormat;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    game::{BASE_H, BASE_W, Game, sleep},
    seg,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SegBox {
    pub name: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    #[serde(default)]
    pub red: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PixelQuery {
    pub name: String,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    #[serde(default)]
    pub r_min: u8,
    #[serde(default = "max_u8")]
    pub r_max: u8,
    #[serde(default)]
    pub g_min: u8,
    #[serde(default = "max_u8")]
    pub g_max: u8,
    #[serde(default)]
    pub b_min: u8,
    #[serde(default = "max_u8")]
    pub b_max: u8,
    #[serde(default = "default_step")]
    pub step: u32,
}

fn max_u8() -> u8 {
    255
}

fn default_step() -> u32 {
    4
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ObserveRequest {
    pub device: Option<String>,
    #[serde(default)]
    pub seg_boxes: Vec<SegBox>,
    #[serde(default)]
    pub pixel_queries: Vec<PixelQuery>,
    #[serde(default = "default_true")]
    pub include_lines: bool,
    #[serde(default)]
    pub include_screenshot: bool,
    /// true면 팝업 자동 닫기를 건너뛰고 원시 화면을 그대로 읽는다.
    #[serde(default)]
    pub raw: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum InputOp {
    Press {
        x: u32,
        y: u32,
    },
    Hold {
        x: u32,
        y: u32,
        duration_ms: u32,
    },
    Swipe {
        from_x: u32,
        from_y: u32,
        to_x: u32,
        to_y: u32,
        duration_ms: u32,
    },
    Sleep {
        ms: u64,
    },
}

const MAX_INPUT_OPS: usize = 15;
const MAX_TOTAL_INPUT_MS: u64 = 25_000;

/// 화면 캡처 + OCR + 세그먼트 숫자 + 픽셀/색상 탐색을 한 번에 수행한다.
/// 반환: `(JSON 관찰 결과, 선택적 PNG base64)`.
pub async fn observe(
    catalog: &AndroidCatalog,
    req: ObserveRequest,
) -> Result<(Value, Option<String>), String> {
    if req.seg_boxes.len() > 24 {
        return Err("seg_boxes는 최대 24개까지 지정할 수 있습니다.".into());
    }
    if req.pixel_queries.len() > 24 {
        return Err("pixel_queries는 최대 24개까지 지정할 수 있습니다.".into());
    }
    let device = catalog
        .resolve(req.device.as_deref())
        .await
        .map_err(|error| error.to_string())?;
    let game = Game { device: &device };
    let view = if req.raw {
        game.read_raw_screen().await?
    } else {
        game.look().await?
    };

    let (w, h) = view.image.dimensions();
    let sx = w as f32 / BASE_W as f32;
    let sy = h as f32 / BASE_H as f32;
    let scale = |v: u32, k: f32| (v as f32 * k) as u32;

    let hud = view.hud();
    let lines_json: Vec<Value> = if req.include_lines {
        view.placed()
            .into_iter()
            .map(|(text, x, y)| {
                json!({
                    "text": text,
                    "x": x.round() as u32,
                    "y": y.round() as u32,
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut seg_results = serde_json::Map::new();
    for box_req in &req.seg_boxes {
        let x0 = scale(box_req.x0.min(BASE_W), sx);
        let y0 = scale(box_req.y0.min(BASE_H), sy);
        let x1 = scale(box_req.x1.min(BASE_W), sx);
        let y1 = scale(box_req.y1.min(BASE_H), sy);
        let val = if box_req.red {
            seg::read_red(&view.image, x0, y0, x1, y1)
        } else {
            seg::read(&view.image, x0, y0, x1, y1)
        };
        seg_results.insert(box_req.name.clone(), json!(val));
    }

    let mut pixel_results = serde_json::Map::new();
    for q in &req.pixel_queries {
        let x0 = scale(q.x0.min(BASE_W), sx);
        let y0 = scale(q.y0.min(BASE_H), sy);
        let x1 = scale(q.x1.min(BASE_W), sx).min(w);
        let y1 = scale(q.y1.min(BASE_H), sy).min(h);
        let step = q.step.clamp(1, 32) as usize;
        let (mut count, mut sum_x, mut sum_y) = (0u64, 0u64, 0u64);
        let (mut sum_r, mut sum_g, mut sum_b, mut total) = (0u64, 0u64, 0u64, 0u64);
        if x0 < x1 && y0 < y1 {
            for py in (y0..y1).step_by(step) {
                for px in (x0..x1).step_by(step) {
                    let [r, g, b, _] = view.image.get_pixel(px, py).0;
                    sum_r += u64::from(r);
                    sum_g += u64::from(g);
                    sum_b += u64::from(b);
                    total += 1;
                    if r >= q.r_min
                        && r <= q.r_max
                        && g >= q.g_min
                        && g <= q.g_max
                        && b >= q.b_min
                        && b <= q.b_max
                    {
                        count += 1;
                        sum_x += u64::from(px);
                        sum_y += u64::from(py);
                    }
                }
            }
        }
        let centroid = (count > 0).then(|| {
            let cx = ((sum_x / count) as f32 / sx).round() as u32;
            let cy = ((sum_y / count) as f32 / sy).round() as u32;
            [cx, cy]
        });
        let avg_rgb = (total > 0).then(|| {
            [
                (sum_r / total) as u8,
                (sum_g / total) as u8,
                (sum_b / total) as u8,
            ]
        });
        pixel_results.insert(
            q.name.clone(),
            json!({
                "count": count,
                "sampled": total,
                "centroid": centroid,
                "avg_rgb": avg_rgb,
            }),
        );
    }

    let screenshot_b64 = if req.include_screenshot {
        let mut buf = std::io::Cursor::new(Vec::new());
        view.image
            .write_to(&mut buf, ImageFormat::Png)
            .map_err(|error| format!("스크린샷 PNG 인코딩 실패: {error}"))?;
        Some(base64::engine::general_purpose::STANDARD.encode(buf.into_inner()))
    } else {
        None
    };

    let payload = json!({
        "screen": view.screen.name(),
        "screen_id": format!("{:?}", view.screen),
        "size": [w, h],
        "hud": {
            "level": hud.level,
            "battle_points": hud.battle_points,
            "money": hud.money,
            "area_level": hud.area_level,
            "bonus": hud.bonus,
            "warning": hud.warning,
        },
        "magic_circle": view.magic_circle().map(|(x, y)| [x, y]),
        "battle_hp_ratio": view.battle_hp_ratio(),
        "lines": lines_json,
        "seg": seg_results,
        "pixels": pixel_results,
    });
    Ok((payload, screenshot_b64))
}

/// 안전한 입력 시퀀스(`press`, `hold`, `swipe`, `sleep`)를 실행한다.
pub async fn input_ops(
    catalog: &AndroidCatalog,
    device_serial: Option<&str>,
    ops: &[InputOp],
) -> Result<String, String> {
    if ops.is_empty() || ops.len() > MAX_INPUT_OPS {
        return Err(format!("ops는 1~{MAX_INPUT_OPS}개여야 합니다."));
    }
    let mut total_ms = 0u64;
    for op in ops {
        match op {
            InputOp::Press { x, y } => {
                check_coord(*x, *y)?;
                total_ms = total_ms.saturating_add(150);
            }
            InputOp::Hold { x, y, duration_ms } => {
                check_coord(*x, *y)?;
                let ms = (*duration_ms).clamp(50, 5_000);
                total_ms = total_ms.saturating_add(u64::from(ms));
            }
            InputOp::Swipe {
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
            } => {
                check_coord(*from_x, *from_y)?;
                check_coord(*to_x, *to_y)?;
                let ms = (*duration_ms).clamp(100, 3_000);
                total_ms = total_ms.saturating_add(u64::from(ms));
            }
            InputOp::Sleep { ms } => {
                total_ms = total_ms.saturating_add((*ms).min(10_000));
            }
        }
    }
    if total_ms > MAX_TOTAL_INPUT_MS {
        return Err(format!(
            "입력 시퀀스 총 시간({total_ms}ms)이 한도({MAX_TOTAL_INPUT_MS}ms)를 넘습니다."
        ));
    }
    let device = catalog
        .resolve(device_serial)
        .await
        .map_err(|error| error.to_string())?;
    let game = Game { device: &device };
    for op in ops {
        match *op {
            InputOp::Press { x, y } => game.press((x, y)).await?,
            InputOp::Hold { x, y, duration_ms } => {
                game.hold((x, y), duration_ms.clamp(50, 5_000)).await?
            }
            InputOp::Swipe {
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
            } => {
                game.swipe(
                    (from_x, from_y),
                    (to_x, to_y),
                    duration_ms.clamp(100, 3_000),
                )
                .await?
            }
            InputOp::Sleep { ms } => sleep(ms.min(10_000)).await,
        }
    }
    Ok(format!(
        "입력 {}단계 실행 완료(약 {}ms).",
        ops.len(),
        total_ms
    ))
}

fn check_coord(x: u32, y: u32) -> Result<(), String> {
    if x > BASE_W || y > BASE_H {
        return Err(format!(
            "좌표 ({x}, {y})가 기준 해상도(0..={BASE_W}, 0..={BASE_H})를 벗어났습니다."
        ));
    }
    Ok(())
}
