//! 화면 읽기와 조작. 좌표는 1080×2400 기준이고 실제 해상도에 맞춰 늘리거나 줄인다.

use std::time::Duration;

use device_android::AndroidDevice;
use domain::device::{Device, Point};
use image::RgbaImage;
use tokio::time::Instant;

use crate::{
    ocr,
    parse::{self, Outcome, Screen},
    seg,
};

pub(crate) const BASE_W: u32 = 1080;
pub(crate) const BASE_H: u32 = 2400;
/// 이보다 위는 광고 배너와 실시간 랭킹이라 읽지 않는다.
const TOP: u32 = 280;
/// 지도 아래 정보칸(`현재 지도 정보`, `적정 LV`, `Encounter Gauge`, `Money`) 전체 띠.
/// 사막·동굴처럼 거친 맵 배경은 전체 화면 OCR을 망가뜨리므로, 정보칸만 잘라 따로 읽는다.
const HUD_BAND: (u32, u32) = (1620, 2050);
/// 게임 앱 패키지. 광고를 눌러 다른 앱이 앞에 오면 이 앱으로 돌아온다.
const GAME_PACKAGE: &str = "air.infurerpgkuesuto";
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
/// 전투 중 일시정지를 열기 위해 누르는 전투 화면 가운데.
pub const BATTLE_PAUSE: (u32, u32) = (540, 900);
/// 일시정지 화면의 `HP돌아가기`(체력 회복) 기본 좌표.
pub const PAUSE_HEAL: (u32, u32) = (540, 615);
pub const REOPEN: (u32, u32) = (540, 1037);
pub const HALF_X: u32 = 808;
pub const ALL_X: u32 = 938;
/// 즉시 인카운트 반지 장착 시 지도 우상단에 나타나는 즉시 전투 버튼 기본 좌표.
pub const INSTANT_ENCOUNTER: (u32, u32) = (960, 440);
/// 지도 상단 `보너스` 버튼 기본 좌표.
pub const BONUS_BUTTON: (u32, u32) = (565, 240);
/// 보너스 창 윗칸(지도 전체 보너스 추가) `사용` 버튼 기본 좌표.
pub const BONUS_MAP_USE: (u32, u32) = (540, 695);
/// 보너스 창 아랫칸(금화 랜덤 획득) `사용` 버튼 기본 좌표.
pub const BONUS_GOLD_USE: (u32, u32) = (540, 1325);
/// 보너스 창 `닫는다` 버튼 기본 좌표.
pub const BONUS_CLOSE: (u32, u32) = (540, 1480);

pub fn menu_point() -> (u32, u32) {
    crate::rules::current().buttons.menu.unwrap_or(MENU)
}
pub fn menu_stats_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .menu_stats
        .unwrap_or(MENU_STATS)
}
pub fn menu_close_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .menu_close
        .unwrap_or(MENU_CLOSE)
}
pub fn stats_ok_point() -> (u32, u32) {
    crate::rules::current().buttons.stats_ok.unwrap_or(STATS_OK)
}
pub fn stats_back_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .stats_back
        .unwrap_or(STATS_BACK)
}
pub fn text_box_point() -> (u32, u32) {
    crate::rules::current().buttons.text_box.unwrap_or(TEXT_BOX)
}
pub fn battle_pause_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .battle_pause
        .unwrap_or(BATTLE_PAUSE)
}
pub fn pause_heal_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .pause_heal
        .unwrap_or(PAUSE_HEAL)
}
pub fn reopen_point() -> (u32, u32) {
    crate::rules::current().buttons.reopen.unwrap_or(REOPEN)
}
pub fn half_x() -> u32 {
    crate::rules::current().buttons.half_x.unwrap_or(HALF_X)
}
pub fn all_x() -> u32 {
    crate::rules::current().buttons.all_x.unwrap_or(ALL_X)
}
pub fn instant_encounter_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .instant_encounter
        .unwrap_or(INSTANT_ENCOUNTER)
}
pub fn bonus_button_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .bonus_button
        .unwrap_or(BONUS_BUTTON)
}
pub fn bonus_map_use_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .bonus_map_use
        .unwrap_or(BONUS_MAP_USE)
}
pub fn bonus_gold_use_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .bonus_gold_use
        .unwrap_or(BONUS_GOLD_USE)
}
pub fn bonus_close_point() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .bonus_close
        .unwrap_or(BONUS_CLOSE)
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
        let buttons = &crate::rules::current().buttons;
        match self {
            Self::Left => buttons.walk_left.unwrap_or((112, 1031)),
            Self::Right => buttons.walk_right.unwrap_or((975, 1031)),
            Self::Up => buttons.walk_up.unwrap_or((540, 431)),
            Self::Down => buttons.walk_down.unwrap_or((540, 1613)),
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

    /// OCR 줄과 그 위치(1080×2400 기준).
    pub fn placed(&self) -> Vec<(String, f32, f32)> {
        let (sx, sy) = self.scale();
        self.lines
            .iter()
            .map(|line| (line.text.clone(), line.x as f32 / sx, line.y as f32 / sy))
            .collect()
    }

    /// 1080×2400 기준 사각형 안에서 시작하는 줄들의 글.
    pub fn texts_in(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> Vec<String> {
        self.lines_in(x0, y0, x1, y1).map(str::to_owned).collect()
    }

    /// 지도 아래 정보칸. 전투·일시정지 화면에서도 보인다.
    pub fn hud(&self) -> Hud {
        // OCR이 알려 주는 줄 위치가 30픽셀쯤 흔들려 `적정 LV` 줄은 넓은 띠에서 찾는다.
        let (_, sy) = self.scale();
        let found = self.lines.iter().find(|line| {
            let y = line.y as f32 / sy;
            (1550.0..1850.0).contains(&y) && parse::key(&line.text).starts_with("적정")
        });
        let area_line = found.map_or("", |line| line.text.as_str());
        let area_key = parse::key(area_line);
        let (area, bonus) = match area_line.split_once(',') {
            Some((area, bonus)) => (area, bonus.trim()),
            None => (area_line, ""),
        };
        Hud {
            // `적정 LV : 72 , 보너스: ...`. `LV`가 잘못 읽혀도 `적정` 뒤 숫자를 지역 LV로 본다.
            area_level: area_key
                .starts_with("적정")
                .then(|| parse::numbers(area).last().copied())
                .flatten(),
            bonus: bonus
                .trim()
                .trim_start_matches("보너스")
                .trim_start_matches([':', ' ', '.'])
                .trim_start_matches("Bonus")
                .trim_start_matches([':', ' ', '.'])
                .trim()
                .to_owned(),
            level: self.seg(160, 1870, 540, 1945),
            battle_points: self.seg(800, 1800, 1000, 1935),
            money: self
                .lines_in(0, 1940, 560, 2020)
                .find_map(parse::money_amount),
            warning: self.red_edges()
                || self
                    .lines
                    .iter()
                    .any(|line| parse::key(&line.text).contains("위험")),
        }
    }

    /// 맵 화면에서 보스 마법진(밝은 하늘·흰색 육망성)의 중심 좌표(1080×2400 기준)를 찾는다.
    /// 일반 지역 경계선은 가늘어 밀도가 낮고(점수 25~36), 마법진은 밀도가 훨씬 높다(300+).
    pub fn magic_circle(&self) -> Option<(u32, u32)> {
        let (width, height) = self.image.dimensions();
        let (sx, sy) = self.scale();
        let step = ((width / 270).max(1)) as usize;
        let cell = ((40.0 * sx).round() as usize).max(1);
        let grid_w = (width as usize / cell) + 1;
        let grid_h = (height as usize / cell) + 1;
        let x0 = (width as f32 * 0.05) as usize;
        let x1 = (width as f32 * 0.95) as usize;
        let y0 = (height as f32 * 0.16) as usize;
        let y1 = (height as f32 * 0.68) as usize;
        let is_circle_pixel = |x: usize, y: usize| {
            let [r, g, b, _] = self.image.get_pixel(x as u32, y as u32).0;
            b >= 220 && g >= 210 && r >= 170 && b >= r.saturating_add(8)
        };
        let mut counts = vec![0u32; grid_w * grid_h];
        for y in (y0..y1).step_by(step) {
            for x in (x0..x1).step_by(step) {
                if is_circle_pixel(x, y) {
                    counts[(y / cell) * grid_w + (x / cell)] += 1;
                }
            }
        }
        let mut best = (0u32, 0usize, 0usize);
        for by in 0..grid_h {
            for bx in 0..grid_w {
                let mut sum = 0u32;
                let y_lo = by.saturating_sub(2);
                let y_hi = (by + 2).min(grid_h - 1);
                let x_lo = bx.saturating_sub(2);
                let x_hi = (bx + 2).min(grid_w - 1);
                for cy in y_lo..=y_hi {
                    for cx in x_lo..=x_hi {
                        sum += counts[cy * grid_w + cx];
                    }
                }
                if sum > best.0 {
                    best = (sum, bx * cell + cell / 2, by * cell + cell / 2);
                }
            }
        }
        let (score, cx, cy) = best;
        if score < 120 {
            return None;
        }
        let radius = (120.0 * sx) as usize;
        let rx0 = cx.saturating_sub(radius).max(x0);
        let rx1 = (cx + radius).min(x1);
        let ry0 = cy.saturating_sub(radius).max(y0);
        let ry1 = (cy + radius).min(y1);
        let (mut sum_x, mut sum_y, mut n) = (0u64, 0u64, 0u64);
        for y in (ry0..ry1).step_by(step) {
            for x in (rx0..rx1).step_by(step) {
                if is_circle_pixel(x, y) {
                    sum_x += x as u64;
                    sum_y += y as u64;
                    n += 1;
                }
            }
        }
        if n == 0 {
            return None;
        }
        let norm_x = ((sum_x / n) as f32 / sx).round() as u32;
        let norm_y = ((sum_y / n) as f32 / sy).round() as u32;
        Some((norm_x.clamp(40, BASE_W - 40), norm_y.clamp(380, 1640)))
    }

    /// 전투 중 플레이어 파란 HP 바(1080×2400 기준 x=254..824, y=1232..1244)의 남은 비율(0.0~1.0).
    /// 바 위 숫자(`100/100`)가 가려도 가장 오른쪽 파란 픽셀로 정확한 비율을 구한다.
    pub fn battle_hp_ratio(&self) -> Option<f32> {
        let (sx, sy) = self.scale();
        let x0 = (254.0 * sx) as u32;
        let x1 = ((824.0 * sx) as u32).min(self.image.width());
        let y0 = (1230.0 * sy) as u32;
        let y1 = ((1246.0 * sy) as u32).min(self.image.height());
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let mut max_blue: Option<u32> = None;
        for y in (y0..y1).step_by(2) {
            for x in (x0..x1).step_by(2) {
                let [r, g, b, _] = self.image.get_pixel(x, y).0;
                if b >= 180 && b >= r.saturating_add(50) && g >= 90 {
                    max_blue = Some(max_blue.map_or(x, |cur| cur.max(x)));
                }
            }
        }
        let Some(right) = max_blue else {
            return Some(0.0);
        };
        let span = (x1 - x0).max(1) as f32;
        Some(((right.saturating_sub(x0) + 2) as f32 / span).clamp(0.0, 1.0))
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
            level: self.seg(180, 360, 620, 430),
            values: Stat::ALL.map(|stat| {
                let (y0, y1) = stat.value_rows();
                self.seg(205, y0, 720, y1)
            }),
            points: self.seg(405, 990, 720, 1055),
            money: self
                .lines
                .iter()
                .filter(|line| parse::key(&line.text).starts_with("money"))
                .find_map(|line| parse::money_amount(&line.text)),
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
            "Lv {} | BP {} | {}G | 적정 LV {}",
            show(self.level),
            show(self.battle_points),
            show(self.money),
            show(self.area_level)
        );
        if !self.bonus.is_empty() {
            text.push_str(&format!(" | 지역 보너스: {}", self.bonus));
        }
        if self.warning {
            text.push_str(" | 경고: 내 레벨보다 훨씬 높은 지역");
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
            "Lv {} | {} | 남은 스테이터스 포인트 {}",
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
        let mut view = self.read_screen().await?;
        let rules = crate::rules::current();
        // 외부 규칙의 팝업 자동 닫기(최대 3회 연속 겹침 처리). 엔딩 알림창은 항상 보존한다.
        for _ in 0..3 {
            let keys: Vec<String> = view.texts().iter().map(|t| parse::key(t)).collect();
            let is_ending = keys.iter().any(|k| k.contains("최종보스를"));
            if is_ending {
                break;
            }
            let matched = rules
                .auto_dismiss
                .iter()
                .find(|rule| rule.matches(view.screen, &keys));
            let Some(rule) = matched else {
                break;
            };
            let pt = find_button_point(
                &view,
                &rule.button_keywords,
                rule.button_match_exact,
                rule.button_y_range,
                rule.button_offset,
                rule.center_x,
                rule.fallback_point,
            );
            let Some(pt) = pt else {
                break;
            };
            tracing::info!(rule = %rule.id, point = ?pt, "auto-dismissing screen via external rule");
            self.press(pt).await?;
            sleep(rule.wait_ms).await;
            view = self.read_screen().await?;
        }
        // 보스 첫 격파(베이스 레벨 상승 등) `예` 알림창은 자동으로 닫고 지도를 다시 읽는다.
        // 단, 엔딩(최종 보스 격파) 알림창은 에이전트가 읽을 수 있게 남겨 둔다.
        if view.screen == Screen::Notice
            && !view
                .texts()
                .iter()
                .any(|t| parse::key(t).contains("최종보스를"))
        {
            tracing::info!(texts = ?view.texts(), "dismissing an in-game notice dialog");
            let yes = view
                .placed()
                .into_iter()
                .find(|(text, _, y)| parse::key(text) == "예" && *y > 400.0 && *y < 1400.0)
                .map_or((540, 960), |(_, _, y)| (540, y as u32 + 25));
            self.press(yes).await?;
            sleep(1200).await;
            return self.read_screen().await;
        }
        if view.screen != Screen::Unknown {
            return Ok(view);
        }
        // 판이 끝난 뒤 가끔 뜨는 리뷰 요청창(`재미 있으면 꼭 리뷰를 부탁드립니다 / 평가 / 나중에 보기`).
        if let Some(later) = view
            .placed()
            .into_iter()
            .find(|(text, _, _)| parse::key(text).contains("나중에보기"))
        {
            tracing::info!("closing the review request");
            self.press((later.1 as u32 + 60, later.2 as u32 + 20))
                .await?;
            sleep(1500).await;
            return self.read_screen().await;
        }
        // 광고를 눌러 브라우저 등이 앞에 왔으면 게임으로 돌아온다(뒤로 가기는 게임을 끈다).
        let app = self
            .device
            .current_app()
            .await
            .map_err(|error| error.to_string())?;
        if app.contains("AdActivity") {
            // 게임 안의 전면 광고. 이 화면의 뒤로 가기는 광고만 닫는다.
            tracing::info!(app, "closing a full-screen ad");
            self.device
                .press_key("back")
                .await
                .map_err(|error| error.to_string())?;
            sleep(1500).await;
            return self.read_screen().await;
        }
        if app.starts_with(GAME_PACKAGE) {
            return Ok(view);
        }
        tracing::info!(app, "another app is in front; returning to the game");
        self.device
            .launch_app(GAME_PACKAGE)
            .await
            .map_err(|error| error.to_string())?;
        sleep(2500).await;
        self.read_screen().await
    }

    /// 규칙의 `TapStep` 한 단계를 실행한다.
    pub async fn execute_tap_step(
        &self,
        view: &View,
        step: &crate::rules::TapStep,
    ) -> Result<(), String> {
        let Some(pt) = find_button_point(
            view,
            &step.button_keywords,
            step.exact,
            step.y_range,
            step.offset,
            step.center_x,
            step.point,
        ) else {
            return Err("규칙 단계의 버튼이나 폴백 좌표를 찾지 못했습니다.".into());
        };
        if let Some(ms) = step.press_ms {
            self.hold(pt, ms).await?;
        } else {
            self.press(pt).await?;
        }
        if let Some(wait) = step.wait_ms
            && wait > 0
        {
            sleep(wait).await;
        }
        Ok(())
    }

    pub(crate) async fn read_raw_screen(&self) -> Result<View, String> {
        self.read_screen().await
    }

    async fn read_screen(&self) -> Result<View, String> {
        let image = self
            .device
            .screen_rgba()
            .await
            .map_err(|error| error.to_string())?;
        tokio::task::spawn_blocking(move || {
            let top = TOP * image.height() / BASE_H;
            let mut lines = ocr::recognize(&image)?
                .into_iter()
                .filter(|line| line.y >= top)
                .collect::<Vec<_>>();
            // 지도 정보칸은 위 거친 배경(맵 4 사막 등) 때문에 전체 화면 OCR에서 통째로 빠질 수 있다.
            // 전체 OCR에서 `적정 LV`가 없거나 화면을 못 알아보면 정보칸 띠만 잘라 다시 읽는다.
            let (band_top, band_bottom) = (
                HUD_BAND.0 * image.height() / BASE_H,
                HUD_BAND.1 * image.height() / BASE_H,
            );
            let initial_texts: Vec<String> = lines.iter().map(|line| line.text.clone()).collect();
            let initial_screen = parse::screen(&initial_texts);
            let has_area = lines.iter().any(|line| {
                (band_top..band_bottom).contains(&line.y)
                    && parse::key(&line.text).starts_with("적정")
            });
            let needs_hud_crop = initial_screen == Screen::Unknown
                || (!has_area
                    && matches!(
                        initial_screen,
                        Screen::Map | Screen::Battle | Screen::Encounter | Screen::Paused
                    ));
            if needs_hud_crop {
                let band = image::imageops::crop_imm(
                    &image,
                    0,
                    band_top,
                    image.width(),
                    band_bottom - band_top,
                )
                .to_image();
                lines.extend(ocr::recognize(&band)?.into_iter().map(|mut line| {
                    line.y += band_top;
                    line
                }));
            }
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
            crate::remember_hud(&view);
            Ok(view)
        })
        .await
        .map_err(|error| format!("화면 읽기 작업이 실패했습니다: {error}"))?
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

    pub async fn swipe(&self, from: (u32, u32), to: (u32, u32), millis: u32) -> Result<(), String> {
        let from = self.point(from).await?;
        let to = self.point(to).await?;
        self.device
            .swipe(from, to, millis)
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
            .point((if all { all_x() } else { half_x() }, stat.button_y()))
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
        Err(format!("{} 버튼이 눌리지 않았습니다.", stat.name()))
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

pub fn find_button_point(
    view: &View,
    keywords: &[String],
    exact: bool,
    y_range: Option<(f32, f32)>,
    offset: Option<(i32, i32)>,
    center_x: bool,
    fallback: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    if !keywords.is_empty() {
        let wanted: Vec<String> = keywords
            .iter()
            .map(|k| parse::key(k))
            .filter(|k| !k.is_empty())
            .collect();
        if let Some((_, x, y)) = view.placed().into_iter().find(|(text, _, y)| {
            if let Some((ymin, ymax)) = y_range
                && (*y < ymin || *y > ymax)
            {
                return false;
            }
            let k = parse::key(text);
            wanted
                .iter()
                .any(|w| if exact { k == *w } else { k.contains(w) })
        }) {
            let (ox, oy) = offset.unwrap_or((if center_x { 0 } else { 60 }, 25));
            let tx = if center_x {
                (BASE_W / 2) as i32 + ox
            } else {
                x as i32 + ox
            };
            let ty = y as i32 + oy;
            return Some((
                tx.clamp(0, BASE_W as i32) as u32,
                ty.clamp(0, BASE_H as i32) as u32,
            ));
        }
    }
    fallback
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

/// 두 지도 화면 사이에 배경이 실제로 움직였는지(벽·연못에 막히지 않았는지) 비교한다.
pub fn map_changed(before: &RgbaImage, after: &RgbaImage) -> bool {
    if before.dimensions() != after.dimensions() {
        return true;
    }
    let (w, h) = before.dimensions();
    let step = (w / 45).max(8);
    let (x0, x1) = (w * 15 / 100, w * 85 / 100);
    let (y0, y1) = (h * 22 / 100, h * 62 / 100);
    // 가운데 캐릭터 스프라이트(걷기 애니메이션)는 뺀다.
    let (cx0, cx1) = (w * 42 / 100, w * 58 / 100);
    let (cy0, cy1) = (h * 38 / 100, h * 48 / 100);
    let mut diff = 0u64;
    let mut samples = 0u64;
    for y in (y0..y1).step_by(step as usize) {
        for x in (x0..x1).step_by(step as usize) {
            if (cx0..cx1).contains(&x) && (cy0..cy1).contains(&y) {
                continue;
            }
            let a = before.get_pixel(x, y).0;
            let b = after.get_pixel(x, y).0;
            // 경고 빨간 테두리 깜빡임의 영향을 줄이려 초록(G) 채널 위주로 본다.
            diff += u64::from(a[1].abs_diff(b[1]));
            samples += 1;
        }
    }
    samples > 0 && diff / samples >= 8
}
