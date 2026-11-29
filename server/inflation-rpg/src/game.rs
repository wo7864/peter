//! 화면 읽기와 조작. 좌표는 1080×2400 기준이고 실제 해상도에 맞춰 늘리거나 줄인다.

use std::time::Duration;

use device_android::AndroidDevice;
use domain::device::Point;
use image::RgbaImage;
use tokio::time::Instant;

use crate::{
    ocr,
    parse::{self, Outcome, Screen},
    seg,
};

const BASE_W: u32 = 1080;
const BASE_H: u32 = 2400;
/// 이보다 위는 광고 배너와 실시간 랭킹이라 읽지 않는다.
const TOP: u32 = 280;
/// 버튼은 짧게 누르면 안 먹을 때가 있다.
const PRESS_MS: u32 = 150;
/// 능력치 Half/All 버튼은 이 길이로 누를 때 꼭 한 번 먹는다.
const STAT_PRESS_MS: u32 = 100;

pub const MENU: (u32, u32) = (893, 242);
pub const MENU_STATS: (u32, u32) = (540, 443);
pub const MENU_CLOSE: (u32, u32) = (540, 1453);
pub const STATS_OK: (u32, u32) = (758, 1343);
pub const STATS_BACK: (u32, u32) = (540, 1491);
pub const TEXT_BOX: (u32, u32) = (540, 1500);
pub const REOPEN: (u32, u32) = (540, 1037);
pub const HALF_X: u32 = 808;
pub const ALL_X: u32 = 938;

#[derive(Clone, Copy)]
pub enum Stat {
    Hp,
    Atk,
    Def,
    Agi,
    Luc,
}

impl Stat {
    pub const ALL: [Self; 5] = [Self::Hp, Self::Atk, Self::Def, Self::Agi, Self::Luc];

    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "hp" => Self::Hp,
            "atk" => Self::Atk,
            "def" => Self::Def,
            "agi" => Self::Agi,
            "luc" => Self::Luc,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Hp => "HP",
            Self::Atk => "ATK",
            Self::Def => "DEF",
            Self::Agi => "AGI",
            Self::Luc => "LUC",
        }
    }

    /// 능력치 화면에서 이 줄의 Half/All 버튼 y.
    fn button_y(self) -> u32 {
        match self {
            Self::Hp => 497,
            Self::Atk => 593,
            Self::Def => 686,
            Self::Agi => 782,
            Self::Luc => 893,
        }
    }

    /// 능력치 화면에서 값 숫자의 y 범위.
    fn value_rows(self) -> (u32, u32) {
        match self {
            Self::Hp => (465, 515),
            Self::Atk => (560, 610),
            Self::Def => (655, 705),
            Self::Agi => (740, 795),
            Self::Luc => (840, 890),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            _ => return None,
        })
    }

    fn point(self) -> (u32, u32) {
        match self {
            Self::Left => (112, 1031),
            Self::Right => (975, 1031),
            Self::Up => (540, 431),
            Self::Down => (540, 1613),
        }
    }
}

/// 한 번 읽은 화면.
pub struct View {
    pub image: RgbaImage,
    pub lines: Vec<ocr::Line>,
    pub screen: Screen,
}

impl View {
    pub fn texts(&self) -> Vec<String> {
        self.lines.iter().map(|line| line.text.clone()).collect()
    }

    fn scale(&self) -> (f32, f32) {
        (
            self.image.width() as f32 / BASE_W as f32,
            self.image.height() as f32 / BASE_H as f32,
        )
    }

    /// 1080×2400 기준 사각형 안의 세그먼트 숫자.
    fn seg(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<u64> {
        let (sx, sy) = self.scale();
        let s = |v: u32, k: f32| (v as f32 * k) as u32;
        seg::read(&self.image, s(x0, sx), s(y0, sy), s(x1, sx), s(y1, sy))
    }

    /// 1080×2400 기준 사각형 안에서 시작하는 OCR 줄들.
    fn lines_in(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> impl Iterator<Item = &str> {
        let (sx, sy) = self.scale();
        self.lines
            .iter()
            .filter(move |line| {
                let x = line.x as f32 / sx;
                let y = line.y as f32 / sy;
                x >= x0 as f32 && x < x1 as f32 && y >= y0 as f32 && y < y1 as f32
            })
            .map(|line| line.text.as_str())
    }

    fn line_in(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<&str> {
        self.lines_in(x0, y0, x1, y1).next()
    }

    /// 지도 아래 정보칸. 전투·일시정지 화면에서도 보인다.
    pub fn hud(&self) -> Hud {
        let area_line = self.line_in(0, 1700, 1080, 1760).unwrap_or_default();
        let area_key = parse::key(area_line);
        let (area, bonus) = match area_line.split_once(',') {
            Some((area, bonus)) => (area, bonus.trim()),
            None => (area_line, ""),
        };
        Hud {
            // `LV`가 `Ⅵ`처럼 영숫자가 아닌 글자로 읽혀도 `area` 뒤 숫자를 지역 LV로 본다.
            area_level: area_key
                .starts_with("area")
                .then(|| parse::numbers(area).last().copied())
                .flatten(),
            bonus: bonus
                .trim()
                .trim_start_matches("Bonus")
                .trim_start_matches([':', ' ', '.'])
                .trim()
                .to_owned(),
            level: self.seg(160, 1870, 540, 1945),
            battle_points: self.seg(800, 1800, 1000, 1935),
            money: self
                .lines_in(0, 1940, 560, 2020)
                .find_map(|text| parse::amount_before(text, 'G')),
            warning: self.red_edges()
                || self
                    .lines
                    .iter()
                    .any(|line| parse::key(&line.text).contains("warnlng")),
        }
    }

    /// 레벨보다 훨씬 높은 지역에서는 화면 테두리가 빨갛게 번쩍인다.
    fn red_edges(&self) -> bool {
        let (width, height) = self.image.dimensions();
        let strip = width / 40;
        let mut sum = [0u64; 3];
        let mut count = 0u64;
        for y in (height / 5..height * 2 / 3).step_by(4) {
            for x in (0..strip).chain(width - strip..width) {
                let pixel = self.image.get_pixel(x, y).0;
                for (total, channel) in sum.iter_mut().zip(pixel) {
                    *total += u64::from(channel);
                }
                count += 1;
            }
        }
        let [r, g, _] = sum.map(|total| total / count.max(1));
        r > 150 && r > g * 2
    }

    /// 능력치 화면에서 OK 전에 배분한 포인트(Stat Points 옆 빨간 `-N`).
    pub fn pending(&self) -> Option<u64> {
        let (sx, sy) = self.scale();
        let s = |v: u32, k: f32| (v as f32 * k) as u32;
        seg::read_red(&self.image, s(405, sx), s(990, sy), s(720, sx), s(1055, sy))
    }

    /// 능력치 화면의 값.
    pub fn stats(&self) -> StatsView {
        StatsView {
            level: self.seg(180, 360, 500, 430),
            values: Stat::ALL.map(|stat| {
                let (y0, y1) = stat.value_rows();
                self.seg(205, y0, 600, y1)
            }),
            points: self.seg(405, 990, 600, 1055),
            money: self
                .lines
                .iter()
                .filter(|line| parse::key(&line.text).starts_with("money"))
                .find_map(|line| parse::amount_before(&line.text, 'G')),
        }
    }
}

pub struct Hud {
    pub area_level: Option<u64>,
    pub bonus: String,
    pub level: Option<u64>,
    pub battle_points: Option<u64>,
    pub money: Option<u64>,
    pub warning: bool,
}

impl Hud {
    pub fn describe(&self) -> String {
        let show = |value: Option<u64>| value.map_or_else(|| "?".to_owned(), |v| v.to_string());
        let mut text = format!(
            "Lv {} | BP {} | {}G | area Lv {}",
            show(self.level),
            show(self.battle_points),
            show(self.money),
            show(self.area_level)
        );
        if !self.bonus.is_empty() {
            text.push_str(&format!(" | area bonus: {}", self.bonus));
        }
        if self.warning {
            text.push_str(" | WARNING: this area is far above your level");
        }
        text
    }
}

pub struct StatsView {
    pub level: Option<u64>,
    pub values: [Option<u64>; 5],
    pub points: Option<u64>,
    pub money: Option<u64>,
}

impl StatsView {
    pub fn describe(&self) -> String {
        let show = |value: Option<u64>| value.map_or_else(|| "?".to_owned(), |v| v.to_string());
        let values: Vec<String> = Stat::ALL
            .iter()
            .zip(self.values)
            .map(|(stat, value)| format!("{} {}", stat.name(), show(value)))
            .collect();
        let mut text = format!(
            "Lv {} | {} | unspent stat points {}",
            show(self.level),
            values.join(", "),
            show(self.points)
        );
        if let Some(money) = self.money {
            text.push_str(&format!(" | {money}G"));
        }
        text
    }
}

pub struct Game<'a> {
    pub device: &'a AndroidDevice,
}

impl Game<'_> {
    pub async fn look(&self) -> Result<View, String> {
        let image = self
            .device
            .screen_rgba()
            .await
            .map_err(|error| error.to_string())?;
        tokio::task::spawn_blocking(move || {
            let top = TOP * image.height() / BASE_H;
            let lines = ocr::recognize(&image)?
                .into_iter()
                .filter(|line| line.y >= top)
                .collect::<Vec<_>>();
            let texts: Vec<String> = lines.iter().map(|line| line.text.clone()).collect();
            let mut view = View {
                image,
                lines,
                screen: parse::screen(&texts),
            };
            // 경고 지역은 빨간 테두리 때문에 정보칸 글을 못 읽는다.
            if view.screen == Screen::Unknown && view.red_edges() {
                view.screen = Screen::Map;
            }
            Ok(view)
        })
        .await
        .map_err(|error| format!("screen reading task failed: {error}"))?
    }

    async fn point(&self, (x, y): (u32, u32)) -> Result<Point, String> {
        let (width, height) = self
            .device
            .size()
            .await
            .map_err(|error| error.to_string())?;
        Ok(Point {
            x: x * width / BASE_W,
            y: y * height / BASE_H,
        })
    }

    pub async fn press(&self, at: (u32, u32)) -> Result<(), String> {
        self.hold(at, PRESS_MS).await
    }

    pub async fn hold(&self, at: (u32, u32), millis: u32) -> Result<(), String> {
        let point = self.point(at).await?;
        self.device
            .long_press(point, millis)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn walk(&self, direction: Direction, millis: u32) -> Result<(), String> {
        self.hold(direction.point(), millis).await
    }

    /// Half/All 버튼. 누르고 있으면 연속으로 먹으므로 짧게 탭한다.
    /// 바뀐 값은 OK를 누르기 전까지 작은 글씨로만 보인다.
    /// 빨간 대기 값(`-N`)이 바뀌었는지 보고, 안 바뀌었으면 다시 누른다.
    pub async fn press_stat(&self, stat: Stat, all: bool) -> Result<(), String> {
        let at = self
            .point((if all { ALL_X } else { HALF_X }, stat.button_y()))
            .await?;
        let view = self.look().await?;
        let before = view.pending();
        let remaining = view
            .stats()
            .points
            .unwrap_or(0)
            .saturating_sub(before.unwrap_or(0));
        if remaining == 0 {
            return Ok(());
        }
        for _ in 0..3 {
            // 탭은 Half에서 안 먹고, 130ms 이상 누르면 두 번 먹는다.
            self.device
                .long_press(at, STAT_PRESS_MS)
                .await
                .map_err(|error| error.to_string())?;
            // 화면이 늦게 바뀔 수 있으니, 다시 누르기 전에 두 번 확인한다.
            for _ in 0..2 {
                sleep(400).await;
                if self.look().await?.pending() != before {
                    return Ok(());
                }
            }
        }
        if remaining <= 1 {
            return Ok(());
        }
        Err(format!("The {} button did not respond.", stat.name()))
    }

    /// 원하는 화면이 나올 때까지 다시 읽는다.
    pub async fn wait_for(&self, screens: &[Screen], timeout: Duration) -> Result<View, String> {
        let started = Instant::now();
        loop {
            let view = self.look().await?;
            if screens.contains(&view.screen) || started.elapsed() >= timeout {
                return Ok(view);
            }
            sleep(500).await;
        }
    }
}

pub async fn sleep(millis: u64) {
    tokio::time::sleep(Duration::from_millis(millis)).await;
}

/// 결과 글만 골라 짧게 만든다(지도 정보칸 줄 제외).
pub fn result_lines(view: &View) -> Vec<String> {
    let (_, sy) = view.scale();
    view.lines
        .iter()
        .filter(|line| (line.y as f32 / sy) < 1650.0)
        .map(|line| line.text.clone())
        .collect()
}

pub fn outcome(view: &View) -> Outcome {
    parse::outcome(&result_lines(view))
}
