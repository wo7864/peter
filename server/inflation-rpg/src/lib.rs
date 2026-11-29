//! `inflation_rpg` 툴셋: Inflation RPG(Android)를 화면 이미지 없이 글로 진행한다.
//!
//! 화면은 Windows OCR(일반 글꼴)과 세그먼트 숫자 해독(레벨·BP·능력치)으로 읽고,
//! 걷기→전투→결과 넘기기, 능력치 배분 같은 반복 조작을 도구 한 번으로 처리한다.

mod game;
mod ocr;
mod parse;
mod seg;

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use device_android::{AndroidCatalog, AndroidDevice};
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::{
    game::{Direction, Game, Stat, View, sleep},
    parse::Screen,
};

const MAX_BATTLES: u32 = 30;
/// 인카운트 없이 이만큼 걸으면 멈춘다.
const MAX_WALKS: u32 = 40;
const WALK_MS: u32 = 350;
/// 전투 하나에 이보다 오래 걸리면 멈춘다.
const BATTLE_TIMEOUT: Duration = Duration::from_secs(120);

const INSTRUCTIONS: &str = "\
- Play Inflation RPG with these tools instead of screenshots. They read the screen as text and return numbers, so take a screenshot only when a tool reports an unknown screen or you must read something they do not cover (shop, equipment, title).
- `irpg_status` tells which screen is shown and the map info (level, BP, money, area level, area bonus, warning).
- `irpg_fight` walks in place until an enemy appears, fights, reads the result and returns to the map, repeated `battles` times. It stops early on a loss (unless `stop_on_loss` is false), at game over, on a WARNING area, or on a screen it does not know.
- `irpg_move` holds a direction to walk to another area and reports the new area level. Battles can start while walking; `irpg_fight` finishes one in progress.
- `irpg_allocate` spends stat points with the Half/All buttons in order and returns the resulting stats. Example for ATK 2 : DEF 1 : HP 1: [half atk, half def, all hp].
- Follow the inflation-rpg playbooks for rules, maps and strategy.";

pub fn toolset(catalog: Arc<AndroidCatalog>) -> Toolset {
    Toolset::new(
        "inflation_rpg",
        "Inflation RPG",
        "Text-based play of the Inflation RPG Android game.",
    )
    .instructions(INSTRUCTIONS)
    .with(StatusTool {
        catalog: catalog.clone(),
    })
    .with(FightTool {
        catalog: catalog.clone(),
    })
    .with(MoveTool {
        catalog: catalog.clone(),
    })
    .with(AllocateTool { catalog })
}

const DEVICE_PROPERTY: &str = "Device serial. Omit when only one device is connected.";

async fn device(
    catalog: &AndroidCatalog,
    serial: Option<&str>,
) -> Result<Arc<AndroidDevice>, ToolOutput> {
    catalog
        .resolve(serial)
        .await
        .map_err(|error| ToolOutput::error(error.to_string()))
}

fn parse_input<T: for<'de> Deserialize<'de>>(input: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(input)
        .map_err(|error| ToolOutput::error(format!("Invalid input: {error}")))
}

/// 화면 종류에 맞춰 필요한 것만 글로 만든다.
fn describe(view: &View) -> String {
    let mut text = format!("Screen: {}", view.screen.name());
    match view.screen {
        Screen::Map | Screen::Battle | Screen::Paused | Screen::Encounter => {
            text.push_str(&format!("\n{}", view.hud().describe()));
        }
        Screen::Stats => text.push_str(&format!("\n{}", view.stats().describe())),
        Screen::Result => {
            text.push_str(&format!("\n{}", game::result_lines(view).join(" / ")));
        }
        Screen::Title | Screen::Menu | Screen::GameOver | Screen::Unknown => {
            text.push_str(&format!("\nText on screen: {}", view.texts().join(" / ")));
        }
    }
    text
}

// ---------- irpg_status ----------

struct StatusTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct DeviceInput {
    device: Option<String>,
}

#[async_trait]
impl Tool for StatusTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_status".into(),
            description: "Read the Inflation RPG screen as text: which screen it is, and level, Battle Points, money, area level and bonus on the map.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "device": { "type": "string", "description": DEVICE_PROPERTY } },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let result = async {
            let input: DeviceInput = parse_input(input)?;
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            game.look()
                .await
                .map(|view| describe(&view))
                .map_err(ToolOutput::error)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

// ---------- irpg_move ----------

struct MoveTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct MoveInput {
    device: Option<String>,
    direction: String,
    duration_ms: Option<u32>,
}

#[async_trait]
impl Tool for MoveTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_move".into(),
            description: "Walk on the Inflation RPG map by holding a direction, then report the screen and map info. About 700 ms moves within an area, 2000 ms to the next area.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "direction": { "type": "string", "enum": ["left", "right", "up", "down"] },
                    "duration_ms": { "type": "integer", "minimum": 100, "maximum": 5000, "description": "Default 1000." }
                },
                "required": ["direction"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let result = async {
            let input: MoveInput = parse_input(input)?;
            let direction = Direction::parse(&input.direction)
                .ok_or_else(|| ToolOutput::error("`direction` must be left, right, up or down."))?;
            let millis = input.duration_ms.unwrap_or(1000).clamp(100, 5000);
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            let before = game.look().await.map_err(ToolOutput::error)?;
            if before.screen != Screen::Map {
                return Err(ToolOutput::error(format!(
                    "Not on the map, so did not move.\n{}",
                    describe(&before)
                )));
            }
            game.walk(direction, millis).await.map_err(ToolOutput::error)?;
            sleep(400).await;
            let view = game.look().await.map_err(ToolOutput::error)?;
            let mut text = describe(&view);
            if matches!(view.screen, Screen::Encounter | Screen::Battle | Screen::Paused) {
                text.push_str("\nA battle started while walking. Call irpg_fight with battles 1 to finish it.");
            }
            Ok(text)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

// ---------- irpg_fight ----------

struct FightTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct FightInput {
    device: Option<String>,
    battles: Option<u32>,
    stop_on_loss: Option<bool>,
    sweep: Option<String>,
}

#[async_trait]
impl Tool for FightTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_fight".into(),
            description: "Fight battles in the current Inflation RPG area: walk back and forth until an enemy appears, let the battle run, read the result and return to the map. Repeats `battles` times and returns each result (gold, EXP, level, stat points, BP) and the final map info.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "battles": { "type": "integer", "minimum": 1, "maximum": MAX_BATTLES, "description": "Default 1." },
                    "stop_on_loss": { "type": "boolean", "description": "Stop after a lost battle. Default true." },
                    "sweep": { "type": "string", "enum": ["horizontal", "vertical"], "description": "Walk left-right (default) or up-down while waiting for an enemy." }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let result = async {
            let input: FightInput = parse_input(input)?;
            let battles = input.battles.unwrap_or(1).clamp(1, MAX_BATTLES);
            let sweep = match input.sweep.as_deref() {
                Some("vertical") => [Direction::Up, Direction::Down],
                _ => [Direction::Left, Direction::Right],
            };
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            Ok(fight(&game, battles, input.stop_on_loss.unwrap_or(true), sweep).await)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

async fn fight(game: &Game<'_>, battles: u32, stop_on_loss: bool, sweep: [Direction; 2]) -> String {
    let mut log = Vec::new();
    let mut done = 0;
    let mut walks = 0;
    let mut battle_started: Option<Instant> = None;
    let mut unknowns = 0;
    // 시작 지역과 마지막 BP. 지역을 벗어나면 되돌아오고, BP가 1보다 많이 줄면 진 것으로 본다.
    let mut home: Option<u64> = None;
    let mut first_map = true;
    let mut last_walk = sweep[0];
    // 시작점에서 sweep[1] 쪽으로 걸은 시간(ms). 0 근처를 오가게 해서 옆 지역으로 밀려나지 않는다.
    let mut offset: i64 = 0;
    // 전투 시작을 누른 직후에는 잠깐 지도처럼 보이므로 걷지 않는다.
    let mut pressed_start: Option<Instant> = None;
    let mut last_bp: Option<u64> = None;
    let stop = loop {
        if done >= battles {
            break None;
        }
        let view = match game.look().await {
            Ok(view) => view,
            Err(error) => break Some(error),
        };
        if view.screen != Screen::Unknown {
            unknowns = 0;
        }
        tracing::debug!(screen = view.screen.name(), done, walks, "irpg_fight");
        let step = match view.screen {
            Screen::Map => {
                if pressed_start.is_some_and(|at| at.elapsed() < Duration::from_secs(4)) {
                    sleep(700).await;
                    continue;
                }
                let hud = view.hud();
                last_bp = hud.battle_points.or(last_bp);
                if first_map {
                    first_map = false;
                    home = hud.area_level;
                    if hud.warning {
                        break Some(format!(
                            "This is a WARNING area (enemies far above your level), so no battle was started. Move away first. {}",
                            hud.describe()
                        ));
                    }
                }
                if walks >= MAX_WALKS {
                    break Some(format!("No enemy appeared after {MAX_WALKS} walks."));
                }
                walks += 1;
                let strayed = hud.warning
                    || matches!((home, hud.area_level), (Some(home), Some(now)) if home != now);
                // 지역을 벗어났으면 방금 온 길을 되돌아간다.
                // 지역을 벗어났으면 방금 온 길을 한 번 되돌아가고, 아니면 시작점을 사이에 두고 왕복한다.
                let steps = if strayed { 1 } else { 2 };
                let mut result = Ok(());
                for _ in 0..steps {
                    let direction = if strayed {
                        opposite(last_walk)
                    } else if offset > 0 {
                        sweep[0]
                    } else {
                        sweep[1]
                    };
                    last_walk = direction;
                    offset += if direction == sweep[1] { 1 } else { -1 } * i64::from(WALK_MS);
                    result = game.walk(direction, WALK_MS).await;
                    if result.is_err() {
                        break;
                    }
                }
                result
            }
            Screen::Encounter => {
                battle_started.get_or_insert_with(Instant::now);
                pressed_start = Some(Instant::now());
                game.press(game::TEXT_BOX).await
            }
            Screen::Paused => game.press(game::REOPEN).await,
            Screen::Battle => {
                let started = *battle_started.get_or_insert_with(Instant::now);
                if started.elapsed() > BATTLE_TIMEOUT {
                    break Some("The battle did not end within 2 minutes.".into());
                }
                sleep(1500).await;
                Ok(())
            }
            Screen::Result => {
                // 결과 글은 한 줄씩 나온다. 마지막 줄(BP)까지 나올 때까지 기다린다.
                let started = *battle_started.get_or_insert_with(Instant::now);
                if !parse::result_done(&game::result_lines(&view))
                    && started.elapsed() <= BATTLE_TIMEOUT
                {
                    sleep(700).await;
                    continue;
                }
                let mut outcome = game::outcome(&view);
                if let Err(error) = game.press(game::TEXT_BOX).await {
                    break Some(error);
                }
                sleep(1000).await;
                // 결과 글의 BP는 OCR이 잘못 읽을 수 있다. 지도로 돌아왔으면 지도 아래 BP(세그먼트 숫자)를 믿는다.
                if let Ok(after) = game.look().await
                    && after.screen == Screen::Map
                    && let Some(bp) = after.hud().battle_points
                {
                    outcome.battle_points = Some(bp);
                }
                if let (Some(before), Some(after)) = (last_bp, outcome.battle_points)
                    && before > after + 1
                {
                    outcome.lost = true;
                }
                last_bp = outcome.battle_points.or(last_bp);
                done += 1;
                walks = 0;
                pressed_start = None;
                battle_started = None;
                log.push(format!("{done}. {}", summarize(&outcome, &view)));
                if outcome.game_over || outcome.battle_points == Some(0) {
                    break Some("Battle Points reached 0: game over. Use a screenshot for the results and shop.".into());
                }
                if outcome.lost && stop_on_loss {
                    break Some("Stopped after a lost battle.".into());
                }
                Ok(())
            }
            // 화면이 바뀌는 중이면 잠깐 알 수 없게 읽힌다.
            Screen::Unknown if unknowns < 4 => {
                unknowns += 1;
                sleep(1000).await;
                continue;
            }
            Screen::GameOver | Screen::Title | Screen::Menu | Screen::Stats | Screen::Unknown => {
                break Some(format!(
                    "Stopped on a screen this tool does not handle.\n{}",
                    describe(&view)
                ));
            }
        };
        if let Err(error) = step {
            break Some(error);
        }
        sleep(300).await;
    };

    let mut text = if log.is_empty() {
        "No battle finished.".to_owned()
    } else {
        log.join("\n")
    };
    if let Some(reason) = stop {
        text.push_str(&format!("\n{reason}"));
    }
    if let Ok(view) = game.look().await {
        text.push_str(&format!("\nNow: {}", describe(&view).replace('\n', " | ")));
    }
    text
}

fn opposite(direction: Direction) -> Direction {
    match direction {
        Direction::Left => Direction::Right,
        Direction::Right => Direction::Left,
        Direction::Up => Direction::Down,
        Direction::Down => Direction::Up,
    }
}

fn summarize(outcome: &parse::Outcome, view: &View) -> String {
    if outcome.lost {
        return format!(
            "LOST → BP {}",
            outcome
                .battle_points
                .map_or_else(|| "?".into(), |bp| bp.to_string())
        );
    }
    let mut parts = vec!["WIN".to_owned()];
    if let (Some(gold), Some(exp)) = (outcome.gold, outcome.exp) {
        parts.push(format!("+{gold}G +{exp}EXP"));
    }
    if let Some(level) = outcome.level {
        parts.push(match outcome.levels_gained {
            Some(gained) => format!("Lv {level} (+{gained})"),
            None => format!("Lv {level}"),
        });
    }
    if let Some(points) = outcome.stat_points {
        parts.push(format!("+{points} stat points"));
    }
    if let Some(bp) = outcome.battle_points {
        parts.push(format!("BP {bp}"));
    }
    parts.extend(outcome.notes.iter().cloned());
    if parts.len() == 1 {
        // 결과를 못 읽었으면 글을 그대로 준다.
        parts.push(game::result_lines(view).join(" / "));
    }
    parts.join(", ")
}

// ---------- irpg_allocate ----------

struct AllocateTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct AllocateInput {
    device: Option<String>,
    #[serde(default)]
    steps: Vec<AllocateStep>,
}

#[derive(Deserialize)]
struct AllocateStep {
    stat: String,
    amount: String,
}

#[async_trait]
impl Tool for AllocateTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_allocate".into(),
            description: "Spend Inflation RPG stat points from the map: open Menu → Stats, press Half/All per step in order, confirm OK, read the stats, and go back to the map. With no steps it only reads the stats.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "steps": {
                        "type": "array", "maxItems": 10,
                        "items": {
                            "type": "object",
                            "properties": {
                                "stat": { "type": "string", "enum": ["hp", "atk", "def", "agi", "luc"] },
                                "amount": { "type": "string", "enum": ["half", "all"], "description": "Half or all of the unspent points." }
                            },
                            "required": ["stat", "amount"],
                            "additionalProperties": false
                        }
                    }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let result = async {
            let input: AllocateInput = parse_input(input)?;
            let mut steps = Vec::new();
            for step in &input.steps {
                let stat = Stat::parse(&step.stat)
                    .ok_or_else(|| ToolOutput::error(format!("Unknown stat `{}`.", step.stat)))?;
                let all = match step.amount.as_str() {
                    "all" => true,
                    "half" => false,
                    other => return Err(ToolOutput::error(format!("Unknown amount `{other}`."))),
                };
                steps.push((stat, all));
            }
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            allocate(&game, &steps).await.map_err(ToolOutput::error)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

async fn allocate(game: &Game<'_>, steps: &[(Stat, bool)]) -> Result<String, String> {
    let wait = Duration::from_secs(4);
    let mut view = game.look().await?;
    if view.screen == Screen::Map {
        game.press(game::MENU).await?;
        view = game.wait_for(&[Screen::Menu], wait).await?;
    }
    if view.screen == Screen::Menu {
        game.press(game::MENU_STATS).await?;
        view = game.wait_for(&[Screen::Stats], wait).await?;
    }
    if view.screen != Screen::Stats {
        return Err(format!(
            "Could not open the stats screen.\n{}",
            describe(&view)
        ));
    }
    let before = view.stats();
    for (stat, all) in steps {
        game.press_stat(*stat, *all).await?;
        sleep(300).await;
    }
    if !steps.is_empty() {
        game.press(game::STATS_OK).await?;
        sleep(700).await;
    }
    let after = game.look().await?;
    let text = if after.screen == Screen::Stats {
        let stats = after.stats();
        if steps.is_empty() {
            stats.describe()
        } else if stats.points == before.points && before.points != Some(0) {
            return Err(format!(
                "The buttons did not take effect; stats are unchanged.
{}",
                stats.describe()
            ));
        } else {
            format!("Before: {}\nAfter: {}", before.describe(), stats.describe())
        }
    } else {
        return Err(format!(
            "The stats screen closed unexpectedly.\n{}",
            describe(&after)
        ));
    };
    game.press(game::STATS_BACK).await?;
    game.wait_for(&[Screen::Menu], wait).await?;
    game.press(game::MENU_CLOSE).await?;
    let end = game.wait_for(&[Screen::Map], wait).await?;
    if end.screen == Screen::Map {
        Ok(text)
    } else {
        Ok(format!(
            "{text}\nDid not get back to the map.\n{}",
            describe(&end)
        ))
    }
}
