//! 장비·상점 화면과 새 판 시작. 좌표는 1080×2400 기준.

use std::{collections::BTreeMap, time::Duration};

use crate::{
    game::{self, Game, View, sleep},
    parse::{self, ListRow, Screen},
};

/// 화면 전환을 기다리는 시간. 에뮬레이터가 느릴 때 목록이 5초 넘게 걸려 열린 적이 있다.
const WAIT: Duration = Duration::from_secs(8);
const MENU_EQUIPMENT: (u32, u32) = (540, 739);
const GAME_OVER_EQUIPMENT: (u32, u32) = (853, 1140);
const GAME_OVER_TITLE: (u32, u32) = (838, 1560);
const TITLE_CONFIRM_OK: (u32, u32) = (540, 939);
const START_GAME: (u32, u32) = (741, 1314);
/// `다시 하기 / 계속 하기` 화면의 계속 하기.
const CONTINUE_RUN: (u32, u32) = (774, 1560);
/// `다시 하기 / 계속 하기` 화면의 다시 하기(지금 판을 버린다).
const RESTART_RUN: (u32, u32) = (774, 1305);
/// 메인 메뉴의 타이틀.
const MENU_TITLE: (u32, u32) = (540, 1206);
const CHARACTER_X: [u32; 4] = [236, 441, 641, 846];
const CHARACTER_Y: [u32; 4] = [829, 1031, 1236, 1440];
const EQUIPMENT_BACK: (u32, u32) = (540, 1500);
const LIST_CLOSE: (u32, u32) = (944, 228);
const DIALOG_BUY: (u32, u32) = (540, 706);
const DIALOG_EQUIP: (u32, u32) = (540, 1056);
const DIALOG_CLOSE: (u32, u32) = (540, 1210);
/// 장비 확인창의 예/아니요(글자를 못 찾을 때만 쓴다).
const CONFIRM_YES: (u32, u32) = (540, 789);
const CONFIRM_NO: (u32, u32) = (540, 915);
/// 목록을 한 번에 몇 행쯤 넘기는 스와이프.
const SCROLL_FROM: (u32, u32) = (540, 1700);
const SCROLL_TO: (u32, u32) = (540, 1000);
const SCROLL_MS: u32 = 700;
/// 후반 상점(무기·액세서리 100+개)을 끝까지 넘길 수 있도록 넉넉히 잡는다.
/// 새 행이 더 안 나오면 조기 종료하므로 짧은 목록에서는 느려지지 않는다.
const MAX_PAGES: usize = 35;
/// 장비 화면 상단 `장비세트 교체` 버튼(1080×2400 실측).
const PRESET_TOGGLE: (u32, u32) = (818, 222);
/// 장비세트 바의 `SET1..SET5` X 좌표와 Y 좌표(1080×2400 실측).
const PRESET_X: [u32; 5] = [124, 283, 442, 601, 760];
const PRESET_Y: u32 = 222;
/// 장비세트 바의 `MAP: OFF / ON` 토글 버튼(1080×2400 실측).
const PRESET_MAP_TOGGLE: (u32, u32) = (940, 222);
/// 장비세트 바 접기(`▲`) 버튼(1080×2400 실측).
const PRESET_CLOSE: (u32, u32) = (970, 312);
/// 난이도 선택 화면의 `일반` / `하드 모드` 기본 좌표.
const DIFFICULTY_NORMAL: (u32, u32) = (540, 780);
const DIFFICULTY_HARD: (u32, u32) = (540, 1080);

/// 새 판 난이도.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difficulty {
    Normal,
    Hard,
}

impl Difficulty {
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "normal" | "일반" => Some(Self::Normal),
            "hard" | "하드" => Some(Self::Hard),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "일반",
            Self::Hard => "하드",
        }
    }
}

/// 장비 화면의 칸.
#[derive(Clone, Copy)]
pub enum Slot {
    Weapon,
    Armor,
    /// 1~3은 왼쪽 열 위부터, 4~6은 오른쪽 열 위부터(열 우선), 7~10은 그 아래 작은 칸.
    Accessory(u8),
}

impl Slot {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "weapon" => Some(Self::Weapon),
            "armor" => Some(Self::Armor),
            other => {
                let number: u8 = other.strip_prefix("accessory")?.parse().ok()?;
                (1..=10)
                    .contains(&number)
                    .then_some(Self::Accessory(number))
            }
        }
    }

    fn point(self) -> (u32, u32) {
        let buttons = &crate::rules::current().buttons;
        match self {
            Self::Weapon => buttons.slot_weapon.unwrap_or((640, 420)),
            Self::Armor => buttons.slot_armor.unwrap_or((640, 580)),
            Self::Accessory(n @ 1..=6) => {
                if let Some(&pt) = buttons.accessory_points.get(&n) {
                    return pt;
                }
                let index = usize::from(n - 1);
                ([312, 768][index / 3], [780, 920, 1060][index % 3])
            }
            Self::Accessory(n) => {
                if let Some(&pt) = buttons.accessory_points.get(&n) {
                    return pt;
                }
                (
                    [166, 302, 454, 590][usize::from(n.saturating_sub(7).min(3))],
                    1180,
                )
            }
        }
    }
}

fn btn_menu_equipment() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .menu_equipment
        .unwrap_or(MENU_EQUIPMENT)
}
fn btn_game_over_equipment() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .game_over_equipment
        .unwrap_or(GAME_OVER_EQUIPMENT)
}
fn btn_game_over_title() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .game_over_title
        .unwrap_or(GAME_OVER_TITLE)
}
fn btn_title_confirm_ok() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .title_confirm_ok
        .unwrap_or(TITLE_CONFIRM_OK)
}
fn btn_start_game() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .start_game
        .unwrap_or(START_GAME)
}
fn btn_continue_run() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .continue_run
        .unwrap_or(CONTINUE_RUN)
}
fn btn_restart_run() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .restart_run
        .unwrap_or(RESTART_RUN)
}
fn btn_menu_title() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .menu_title
        .unwrap_or(MENU_TITLE)
}
/// 화면에서 `예`/`OK` 글자를 찾아 누를 자리. 못 찾으면 `fallback`.
fn yes_point(view: &View, fallback: (u32, u32)) -> (u32, u32) {
    view.placed()
        .into_iter()
        .find(|(text, _, _)| matches!(parse::key(text).as_str(), "예" | "ok"))
        .map_or(fallback, |(_, _, y)| (540, y as u32 + 25))
}
fn btn_character_point(character: usize) -> (u32, u32) {
    let rules = crate::rules::current();
    let xs = rules.buttons.character_x.unwrap_or(CHARACTER_X);
    let ys = rules.buttons.character_y.unwrap_or(CHARACTER_Y);
    (xs[character % 4], ys[character / 4])
}
fn btn_equipment_back() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .equipment_back
        .unwrap_or(EQUIPMENT_BACK)
}
fn btn_list_close() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .list_close
        .unwrap_or(LIST_CLOSE)
}
fn btn_dialog_buy() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .dialog_buy
        .unwrap_or(DIALOG_BUY)
}
fn btn_dialog_equip() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .dialog_equip
        .unwrap_or(DIALOG_EQUIP)
}
fn btn_dialog_close() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .dialog_close
        .unwrap_or(DIALOG_CLOSE)
}
fn btn_confirm_yes() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .confirm_yes
        .unwrap_or(CONFIRM_YES)
}
fn btn_confirm_no() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .confirm_no
        .unwrap_or(CONFIRM_NO)
}
fn btn_preset_toggle() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .preset_toggle
        .unwrap_or(PRESET_TOGGLE)
}
fn btn_preset_point(set: u8) -> (u32, u32) {
    let rules = crate::rules::current();
    let xs = rules.buttons.preset_x.unwrap_or(PRESET_X);
    let y = rules.buttons.preset_y.unwrap_or(PRESET_Y);
    let idx = usize::from(set.clamp(1, 5) - 1);
    (xs[idx], y)
}
fn btn_preset_map_toggle() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .preset_map_toggle
        .unwrap_or(PRESET_MAP_TOGGLE)
}
fn btn_preset_close() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .preset_close
        .unwrap_or(PRESET_CLOSE)
}
fn btn_difficulty_normal() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .difficulty_normal
        .unwrap_or(DIFFICULTY_NORMAL)
}
fn btn_difficulty_hard() -> (u32, u32) {
    crate::rules::current()
        .buttons
        .difficulty_hard
        .unwrap_or(DIFFICULTY_HARD)
}

/// 지도·메뉴·게임오버·상점 창 어디서든 장비 화면을 연다.
pub async fn open_equipment(game: &Game<'_>) -> Result<View, String> {
    let mut view = game.look().await?;
    for _ in 0..5 {
        let (press, expect): (_, &[Screen]) = match view.screen {
            Screen::Equipment => return Ok(view),
            Screen::ItemDialog => (
                button(&view, "닫는다", btn_dialog_close()),
                &[Screen::ItemList],
            ),
            // 산 뒤의 확인창은 닫으면 대화창이나 목록으로 돌아간다.
            Screen::ItemConfirm => (no_point(&view), &[Screen::ItemDialog, Screen::ItemList]),
            Screen::SlotConfirm => (no_point(&view), &[Screen::Equipment]),
            Screen::ItemList => (btn_list_close(), &[Screen::Equipment]),
            Screen::Map => (game::menu_point(), &[Screen::Menu]),
            Screen::Menu => (btn_menu_equipment(), &[Screen::Equipment]),
            Screen::GameOver => (btn_game_over_equipment(), &[Screen::Equipment]),
            _ => break,
        };
        game.press(press).await?;
        view = game.wait_for(expect, WAIT).await?;
    }
    Err(format!(
        "장비 화면을 열지 못했습니다(지도나 게임 오버 화면에서 여세요).\n{}",
        crate::describe(&view)
    ))
}

/// 장비 화면을 닫고 지도나 게임오버 화면으로 돌아간다.
pub async fn close_equipment(game: &Game<'_>) -> Result<View, String> {
    let mut view = game.look().await?;
    for _ in 0..5 {
        let press = match view.screen {
            Screen::ItemConfirm | Screen::SlotConfirm => no_point(&view),
            Screen::ItemDialog => button(&view, "닫는다", btn_dialog_close()),
            Screen::ItemList => btn_list_close(),
            Screen::Equipment => btn_equipment_back(),
            Screen::Menu => game::menu_close_point(),
            _ => return Ok(view),
        };
        game.press(press).await?;
        sleep(900).await;
        view = game.look().await?;
    }
    Ok(view)
}

/// 장비 화면의 글(무기·방어구·액세서리 칸, 능력치).
pub fn equipment_text(view: &View) -> String {
    view.texts_in(0, 330, 1080, 1470).join(" / ")
}

/// 칸을 눌러 물건 목록을 연다.
pub async fn open_list(game: &Game<'_>, slot: Slot) -> Result<View, String> {
    let view = open_equipment(game).await?;
    game.press(slot.point()).await?;
    let list = game
        .wait_for(
            &[Screen::ItemList, Screen::ItemDialog, Screen::SlotConfirm],
            WAIT,
        )
        .await?;
    if list.screen == Screen::ItemList {
        return Ok(list);
    }
    if list.screen == Screen::SlotConfirm {
        // 잠긴 칸이다. 확인창을 열어 둔 채 끝내면 다음 조작이 모두 막히므로 닫는다.
        game.press(no_point(&list)).await?;
        sleep(900).await;
        return Err(format!(
            "잠긴 칸이라 잠금 해제 확인창이 떠서 `아니요`로 닫았습니다. 이 칸을 열려면 `unlock: true`로 부르세요.
장비: {}
확인창: {}",
            equipment_text(&view),
            crate::describe(&list)
        ));
    }
    Err(format!(
        "그 칸을 눌러도 아이템 목록이 열리지 않았습니다(잠긴 칸이면 `unlock: true`로 여세요).\n장비: {}\n지금: {}",
        equipment_text(&view),
        crate::describe(&list)
    ))
}

/// 잠긴 액세서리 슬롯의 잠금을 해제한다. 돈이 부족하면 `아니요`로 닫고 오류를 돌려준다.
pub async fn unlock_slot(game: &Game<'_>, slot: Slot) -> Result<String, String> {
    let before = open_equipment(game).await?;
    game.press(slot.point()).await?;
    let view = game
        .wait_for(&[Screen::SlotConfirm, Screen::ItemList], WAIT)
        .await?;
    if view.screen == Screen::ItemList {
        game.press(btn_list_close()).await?;
        let _ = game.wait_for(&[Screen::Equipment], WAIT).await;
        return Ok(format!(
            "이미 잠금이 해제된 칸입니다.\n장비: {}",
            equipment_text(&before)
        ));
    }
    if view.screen != Screen::SlotConfirm {
        return Err(format!(
            "슬롯 잠금 해제 확인창이 열리지 않았습니다.\n장비: {}\n지금: {}",
            equipment_text(&before),
            crate::describe(&view)
        ));
    }
    let lines = view.texts();
    let (cost, current) = slot_confirm_amounts(&lines);
    if let (Some(cost), Some(current)) = (cost, current)
        && current < cost
    {
        let _ = answer(game, &view, false).await;
        return Err(format!(
            "슬롯 잠금 해제에 돈이 부족합니다(필요 {cost}G, 소지 {current}G)."
        ));
    }
    let after = answer(game, &view, true).await?;
    let after = if after.screen == Screen::SlotConfirm {
        // 돈 부족 등으로 창이 안 닫혔으면 아니요로 닫는다.
        let _ = answer(game, &after, false).await;
        return Err(format!(
            "슬롯 잠금을 해제하지 못했습니다(돈이 부족할 수 있습니다).\n확인창: {}",
            lines.join(" / ")
        ));
    } else {
        after
    };
    Ok(format!(
        "슬롯 잠금을 해제했습니다({}).\n장비: {}",
        cost.map_or_else(|| "비용 미확인".into(), |c| format!("{c}G")),
        equipment_text(&after)
    ))
}

/// 슬롯 잠금 해제 확인창의 (해제 비용, 현재 소지금).
fn slot_confirm_amounts(lines: &[String]) -> (Option<u64>, Option<u64>) {
    let mut cost = None;
    let mut current = None;
    for line in lines {
        let key = parse::key(line);
        if key.contains("현재소지금은") {
            current = current.or_else(|| parse::money_amount(line));
        } else if key.contains("슬롯의락을해제") {
            cost = cost.or_else(|| parse::money_amount(line));
        }
    }
    (cost, current)
}

fn rows(view: &View) -> Vec<ListRow> {
    parse::list_rows(&view.placed()).0
}

/// 목록의 돈(`Money 1234G`).
pub fn list_money(view: &View) -> Option<u64> {
    // `Money 8450G`가 한 줄로, 또는 `Money`와 `8450G` 두 줄로 읽힌다. 광고 띠가 있으면 아래로 밀린다.
    let texts = view.texts_in(0, 240, 760, 420);
    let at = texts
        .iter()
        .position(|text| parse::key(text).starts_with("money"))?;
    texts[at..]
        .iter()
        .take(3)
        .find_map(|text| parse::money_amount(text))
}

/// 목록을 끝까지 넘기며 모든 행을 모은다.
pub async fn read_list(game: &Game<'_>) -> Result<(Vec<ListRow>, Option<u64>), String> {
    let mut all: BTreeMap<u64, ListRow> = BTreeMap::new();
    let mut money = None;
    for _ in 0..MAX_PAGES {
        let view = game.look().await?;
        money = money.or_else(|| list_money(&view));
        let before = all.len();
        for row in rows(&view) {
            let entry = all.entry(row.number).or_insert_with(|| row.clone());
            entry.name = entry.name.take().or(row.name);
            entry.cost = entry.cost.or(row.cost);
            entry.owned = entry.owned.take().or(row.owned);
        }
        if all.len() == before && before > 0 {
            break;
        }
        game.swipe(SCROLL_FROM, SCROLL_TO, SCROLL_MS).await?;
        sleep(900).await;
    }
    Ok((all.into_values().collect(), money))
}

/// 목록에서 번호 행이 보일 때까지 넘긴 뒤 눌러 대화창을 연다.
pub async fn open_row(game: &Game<'_>, number: u64) -> Result<View, String> {
    for _ in 0..MAX_PAGES * 2 {
        let view = game.look().await?;
        if view.screen != Screen::ItemList {
            return Err(format!(
                "아이템 목록이 닫혀 {number}번 행을 찾지 못했습니다.
{}",
                crate::describe(&view)
            ));
        }
        let (visible, geometry) = parse::list_rows(&view.placed());
        // 그 번호 글을 OCR이 못 읽어도(특히 `1No`) 다른 행 번호들로 잰 배치로 화면 안에 있는지 안다.
        if let Some(geometry) = geometry.filter(|geometry| {
            geometry.visible(number) || visible.iter().any(|row| row.number == number)
        }) {
            // 행 가운데 = 번호 글 y + 약 20.
            let y = geometry.number_y(number) + geometry.scaled(20.0);
            game.press((540, y as u32)).await?;
            let dialog = game.wait_for(&[Screen::ItemDialog], WAIT).await?;
            if dialog.screen == Screen::ItemDialog {
                return Ok(dialog);
            }
            return Err(format!(
                "{number}번 행을 눌러도 아이템 대화창이 열리지 않았습니다.\n{}",
                crate::describe(&dialog)
            ));
        }
        let first = visible.first().map(|row| row.number);
        if first.is_some_and(|first| number < first) {
            game.swipe(SCROLL_TO, SCROLL_FROM, SCROLL_MS).await?;
        } else {
            game.swipe(SCROLL_FROM, SCROLL_TO, SCROLL_MS).await?;
        }
        sleep(900).await;
    }
    Err(format!("목록에서 {number}번 행을 찾지 못했습니다."))
}

/// 대화창의 글(이름, 가격, 돈 부족 여부, 가진 상태, 장착 전후 능력치).
pub fn dialog_text(view: &View) -> Vec<String> {
    view.texts_in(150, 440, 400, 1000)
        .into_iter()
        .filter(|text| !matches!(parse::key(text).as_str(), "buy" | "equlp" | "닫는다"))
        .collect()
}

/// 대화창 단추(`Buy`, `Equip`, `닫는다`) 자리. 가진 물건이면 단추가 위로 올라가므로 글자로 찾는다.
fn button(view: &View, key: &str, fallback: (u32, u32)) -> (u32, u32) {
    view.placed()
        .into_iter()
        .find(|(text, x, y)| (300.0..800.0).contains(x) && *y > 400.0 && parse::key(text) == key)
        .map_or(fallback, |(_, _, y)| (540, y as u32 + 22))
}

/// 돈이 모자라거나 품절이면 더 살 수 없다.
pub fn can_buy(view: &View) -> bool {
    !dialog_text(view).iter().any(|text| {
        let key = parse::key(text);
        key.contains("돈이부족") || key.contains("품절")
    })
}

/// 확인창의 `예`/`아니요` 줄을 찾아 누른다. 못 찾으면 알려진 자리를 누른다.
/// 확인창의 `아니요` 단추. 글을 못 찾으면 장비 확인창 자리를 누른다.
fn no_point(view: &View) -> (u32, u32) {
    view.placed()
        .into_iter()
        .find(|(text, _, y)| parse::key(text) == "아니요" && *y > 400.0)
        .map_or(btn_confirm_no(), |(_, _, y)| (540, y as u32 + 25))
}

async fn answer(game: &Game<'_>, view: &View, yes: bool) -> Result<View, String> {
    let wanted = if yes { "예" } else { "아니요" };
    let fallback = if yes {
        btn_confirm_yes()
    } else {
        btn_confirm_no()
    };
    let at = view
        .placed()
        .into_iter()
        .find(|(text, _, y)| parse::key(text) == wanted && *y > 400.0)
        .map_or(fallback, |(_, _, y)| (540, y as u32 + 25));
    game.press(at).await?;
    sleep(900).await;
    game.look().await
}

/// 대화창에서 사기. 화면이 대화창이 아니게 되면 멈추고 그 화면을 돌려준다.
/// 대화창에서 사기. 산 뒤 "장비하시겠습니까?"가 뜨면 `equip`대로 답한다.
/// 돌려주는 값: 산 개수, 확인창에서 장비했는지, 마지막 화면.
pub async fn buy(game: &Game<'_>, times: u32, equip: bool) -> Result<(u32, bool, View), String> {
    let mut view = game.look().await?;
    let mut bought = 0;
    let mut equipped = false;
    while bought < times && view.screen == Screen::ItemDialog && can_buy(&view) {
        game.press(button(&view, "buy", btn_dialog_buy())).await?;
        sleep(900).await;
        view = game.look().await?;
        bought += 1;
        if view.screen == Screen::ItemConfirm {
            // 첫 개만 장비하면 되고, 더 살 때는 다시 묻지 않게 아니요를 누른다.
            let yes = equip && !equipped;
            view = answer(game, &view, yes).await?;
            equipped |= yes;
        }
    }
    Ok((bought, equipped, view))
}

pub async fn equip(game: &Game<'_>, dialog: &View) -> Result<View, String> {
    game.press(button(dialog, "equlp", btn_dialog_equip()))
        .await?;
    sleep(900).await;
    let view = game.look().await?;
    if view.screen == Screen::ItemConfirm {
        return answer(game, &view, true).await;
    }
    Ok(view)
}

/// 장비 세트(프리셋 1~5) 바를 열어 조회·전환·잠금 해제·지도 토글을 수행한다.
pub async fn manage_preset(
    game: &Game<'_>,
    set: Option<u8>,
    unlock: bool,
    map_toggle: bool,
) -> Result<String, String> {
    let eq = open_equipment(game).await?;
    let toggle_pt = eq
        .placed()
        .into_iter()
        .find(|(text, _, y)| parse::key(text).contains("장비세트") && *y < 360.0)
        .map_or(btn_preset_toggle(), |(_, x, y)| {
            ((x as u32).clamp(580, 1020), (y as u32 + 20).clamp(190, 270))
        });
    game.press(toggle_pt).await?;
    sleep(900).await;

    let mut notes = Vec::new();
    if map_toggle {
        game.press(btn_preset_map_toggle()).await?;
        sleep(700).await;
        notes.push("지도 프리셋 표시(MAP: ON/OFF)를 전환했습니다.".to_owned());
    }

    if let Some(n) = set {
        if !(1..=5).contains(&n) {
            return Err("장비 세트 번호는 1~5 사이여야 합니다.".into());
        }
        game.press(btn_preset_point(n)).await?;
        sleep(900).await;
        let view = game.look().await?;
        if view.screen == Screen::SlotConfirm {
            if !unlock {
                let _ = answer(game, &view, false).await;
                let _ = game.press(btn_preset_close()).await;
                sleep(600).await;
                return Err(format!(
                    "SET{n}은 잠겨 있습니다. 해금하려면 `unlock: true`로 부르세요.\n확인창: {}",
                    view.texts().join(" / ")
                ));
            }
            let lines = view.texts();
            let (cost, current) = slot_confirm_amounts(&lines);
            if let (Some(cost), Some(current)) = (cost, current)
                && current < cost
            {
                let _ = answer(game, &view, false).await;
                let _ = game.press(btn_preset_close()).await;
                sleep(600).await;
                return Err(format!(
                    "SET{n} 잠금 해제에 돈이 부족합니다(필요 {cost}G, 소지 {current}G)."
                ));
            }
            let after = answer(game, &view, true).await?;
            if after.screen == Screen::SlotConfirm {
                let _ = answer(game, &after, false).await;
                return Err(format!(
                    "SET{n} 잠금을 해제하지 못했습니다(돈 부족 또는 이전 세트 미해금).\n확인창: {}",
                    lines.join(" / ")
                ));
            }
            notes.push(format!(
                "SET{n} 잠금을 해제하고 선택했습니다({}).",
                cost.map_or_else(|| "비용 미확인".into(), |c| format!("{c}G"))
            ));
        } else {
            notes.push(format!("SET{n}으로 전환했습니다."));
        }
    }

    // 프리셋 바를 접고 최종 장착 상태를 읽는다.
    let _ = game.press(btn_preset_close()).await;
    sleep(700).await;
    let final_view = game.look().await?;
    if notes.is_empty() {
        notes.push("장비 세트 바를 확인했습니다(SET1~SET5).".to_owned());
    }
    notes.push(format!("장비: {}", equipment_text(&final_view)));
    Ok(notes.join("\n"))
}

/// 보너스 창을 열어 상태 확인 / 지도 보너스 추가 / 보너스 골드 수령을 수행한다.
pub async fn use_bonus(game: &Game<'_>, action: &str) -> Result<String, String> {
    let mut view = game.look().await?;
    if view.screen == Screen::Map {
        game.press(game::bonus_button_point()).await?;
        view = game.wait_for(&[Screen::Bonus], WAIT).await?;
    }
    if view.screen != Screen::Bonus {
        return Err(format!(
            "보너스 창을 열지 못했습니다(지도 화면에서 부르세요).\n{}",
            crate::describe(&view)
        ));
    }

    let mut notes = Vec::new();
    let initial_info: Vec<String> = view
        .texts_in(60, 260, 1020, 1400)
        .into_iter()
        .filter(|t| !matches!(parse::key(t).as_str(), "사용" | "닫는다"))
        .collect();

    let find_use_button = |v: &View, y_min: f32, y_max: f32, fallback: (u32, u32)| -> (u32, u32) {
        v.placed()
            .into_iter()
            .find(|(text, _, y)| parse::key(text) == "사용" && *y >= y_min && *y <= y_max)
            .map_or(fallback, |(_, _, y)| (540, y as u32 + 22))
    };

    if matches!(action, "map" | "both") {
        let pt = find_use_button(&view, 540.0, 900.0, game::bonus_map_use_point());
        game.press(pt).await?;
        sleep(1500).await;
        view = game.look().await?;
        notes.push("지도 보너스 추가(윗칸 `사용`)를 눌렀습니다.".to_owned());
    }

    if matches!(action, "gold" | "both") {
        if view.screen == Screen::Map {
            game.press(game::bonus_button_point()).await?;
            view = game.wait_for(&[Screen::Bonus], WAIT).await?;
        }
        if view.screen == Screen::Bonus {
            let pt = find_use_button(&view, 1140.0, 1420.0, game::bonus_gold_use_point());
            game.press(pt).await?;
            sleep(1500).await;
            view = game.look().await?;
            notes.push("보너스 골드 수령(아랫칸 `사용`)을 눌렀습니다.".to_owned());
        }
    }

    if action == "inspect" {
        notes.push(format!("보너스 현황: {}", initial_info.join(" / ")));
    }

    // 보너스 창 또는 보상 팝업이 아직 열려 있으면 닫고 지도로 돌아온다.
    for _ in 0..3 {
        if view.screen == Screen::Bonus {
            let close_pt = view
                .placed()
                .into_iter()
                .find(|(text, _, y)| parse::key(text) == "닫는다" && *y > 1360.0)
                .map_or(game::bonus_close_point(), |(_, _, y)| (540, y as u32 + 22));
            game.press(close_pt).await?;
            sleep(900).await;
            view = game.look().await?;
        } else if matches!(view.screen, Screen::Notice | Screen::Result) {
            let dismiss_pt = view
                .placed()
                .into_iter()
                .find(|(text, _, y)| {
                    matches!(parse::key(text).as_str(), "예" | "닫는다" | "ok") && *y > 400.0
                })
                .map_or(game::text_box_point(), |(_, _, y)| (540, y as u32 + 22));
            game.press(dismiss_pt).await?;
            sleep(900).await;
            view = game.look().await?;
        } else {
            break;
        }
    }

    notes.push(format!(
        "지금: {}",
        crate::describe(&view).replace('\n', " | ")
    ));
    Ok(notes.join("\n"))
}

/// 게임오버·타이틀·캐릭터 선택·난이도 선택 어디서든 새 판을 시작해 지도까지 간다.
/// `abandon`이면 끝나지 않은 판을 버린다: 지도에서 메뉴 → 타이틀로 가고, `다시 하기`를 누른다.
pub async fn new_run(
    game: &Game<'_>,
    character: usize,
    difficulty: Difficulty,
    abandon: bool,
) -> Result<View, String> {
    let mut view = game.look().await?;
    let mut unknowns = 0;
    let mut char_attempts = 0u32;
    // 버리는 경우 처음 보는 지도는 버릴 판이다. 새 판 지도에 닿아야 끝난다.
    let mut left_old_run = !abandon;
    for _ in 0..24 {
        if view.screen == Screen::Map && left_old_run {
            return Ok(view);
        }
        // 외부 규칙의 `new_run_actions`가 현재 화면과 키워드에 맞으면 우선 수행한다.
        let rules = crate::rules::current();
        if !rules.new_run_actions.is_empty() {
            let keys: Vec<String> = view.texts().iter().map(|t| parse::key(t)).collect();
            if let Some(action) = rules
                .new_run_actions
                .iter()
                .find(|a| a.matches(view.screen, &keys))
                .cloned()
            {
                tracing::info!(rule = %action.id, screen = view.screen.name(), "running new_run external rule");
                let mut cur = view;
                for step in &action.steps {
                    game.execute_tap_step(&cur, step).await?;
                    cur = game.look().await?;
                    if cur.screen == Screen::Map {
                        return Ok(cur);
                    }
                }
                view = cur;
                continue;
            }
        }
        match view.screen {
            Screen::Map if left_old_run => return Ok(view),
            Screen::Map => {
                game.press(game::menu_point()).await?;
                view = game.wait_for(&[Screen::Menu], WAIT).await?;
            }
            Screen::Menu if !left_old_run => {
                game.press(btn_menu_title()).await?;
                sleep(1500).await;
                view = game.look().await?;
                if !matches!(view.screen, Screen::Title | Screen::Unknown) {
                    // "타이틀 화면으로 돌아가시겠습니까?" 확인창.
                    game.press(yes_point(&view, btn_title_confirm_ok())).await?;
                    view = game.wait_for(&[Screen::Title], WAIT).await?;
                }
            }
            // 버릴 판이 전투 중이면 끝날 때까지 기다리고, 결과·알림은 닫는다.
            Screen::Encounter | Screen::Battle if !left_old_run => {
                sleep(3000).await;
                view = game.look().await?;
            }
            Screen::Paused if !left_old_run => {
                game.press(game::reopen_point()).await?;
                sleep(1500).await;
                view = game.look().await?;
            }
            Screen::Result if !left_old_run => {
                game.press(game::text_box_point()).await?;
                sleep(1200).await;
                view = game.look().await?;
            }
            Screen::Notice | Screen::Bonus | Screen::Stats if !left_old_run => {
                view = close_equipment(game).await?;
                if matches!(view.screen, Screen::Notice | Screen::Bonus | Screen::Stats) {
                    game.press(yes_point(&view, game::menu_close_point())).await?;
                    sleep(900).await;
                    view = game.look().await?;
                }
            }
            // 타이틀로 갈 때 전면 광고가 뜬다. 몇 초 지나야 닫히므로 기다렸다 다시 본다.
            Screen::Unknown if unknowns < 6 => {
                unknowns += 1;
                sleep(3000).await;
                view = game.look().await?;
            }
            Screen::Equipment
            | Screen::ItemList
            | Screen::ItemDialog
            | Screen::ItemConfirm
            | Screen::SlotConfirm => {
                view = close_equipment(game).await?;
                continue;
            }
            Screen::GameOver => {
                left_old_run = true;
                game.press(btn_game_over_title()).await?;
                sleep(1500).await;
                view = game.look().await?;
                if view.screen != Screen::Title {
                    // "타이틀 화면으로 돌아가시겠습니까?" 확인창. `예`(또는 OK) 글자를 찾아 누르고, 못 찾으면 알려진 자리를 누른다.
                    let yes = view
                        .placed()
                        .into_iter()
                        .find(|(text, _, _)| matches!(parse::key(text).as_str(), "예" | "ok"))
                        .map_or(btn_title_confirm_ok(), |(_, _, y)| (540, y as u32 + 25));
                    game.press(yes).await?;
                    view = game.wait_for(&[Screen::Title], WAIT).await?;
                }
            }
            Screen::Title => {
                game.press(btn_start_game()).await?;
                view = game
                    .wait_for(&[Screen::CharacterSelect, Screen::RunChoice], WAIT)
                    .await?;
            }
            Screen::RunChoice if abandon => {
                // 사용자가 지금 판을 버리라고 했다. 그 판에서 새로 얻은 장비도 사라진다.
                left_old_run = true;
                game.press(btn_restart_run()).await?;
                sleep(1500).await;
                view = game.look().await?;
                if !matches!(
                    view.screen,
                    Screen::CharacterSelect | Screen::DifficultySelect | Screen::Map | Screen::Unknown
                ) {
                    game.press(yes_point(&view, btn_confirm_yes())).await?;
                    view = game
                        .wait_for(&[Screen::CharacterSelect, Screen::DifficultySelect, Screen::Map], WAIT)
                        .await?;
                }
            }
            Screen::RunChoice => {
                // 끝나지 않은 판이 있다. 다시 하기는 그 판의 새 장비를 버리므로 계속 하기를 누른다.
                game.press(btn_continue_run()).await?;
                view = game
                    .wait_for(&[Screen::Map], Duration::from_secs(8))
                    .await?;
            }
            Screen::CharacterSelect => {
                left_old_run = true;
                if char_attempts >= 3 {
                    break;
                }
                char_attempts += 1;
                game.press(btn_character_point(character)).await?;
                // 누른 뒤 확인창·알림창·다른 화면이 뜨면 즉시 다음 루프에서 처리할 수 있게 짧게 확인한다.
                sleep(1500).await;
                view = game.look().await?;
                if view.screen == Screen::CharacterSelect {
                    let keys: Vec<String> = view.texts().iter().map(|t| parse::key(t)).collect();
                    let has_rule = rules
                        .new_run_actions
                        .iter()
                        .any(|a| a.matches(view.screen, &keys));
                    if !has_rule {
                        view = game
                            .wait_for(
                                &[Screen::Map, Screen::DifficultySelect],
                                Duration::from_secs(4),
                            )
                            .await?;
                    }
                }
            }
            Screen::DifficultySelect => {
                left_old_run = true;
                let target_pt = match difficulty {
                    Difficulty::Normal => view
                        .placed()
                        .into_iter()
                        .find(|(text, _, y)| {
                            parse::key(text) == "일반" && (600.0..=1100.0).contains(y)
                        })
                        .map_or(btn_difficulty_normal(), |(_, _, y)| (540, y as u32 + 22)),
                    Difficulty::Hard => view
                        .placed()
                        .into_iter()
                        .find(|(text, _, y)| {
                            let k = parse::key(text);
                            (k.contains("하드") || k.contains("hard"))
                                && (800.0..=1550.0).contains(y)
                        })
                        .map_or(btn_difficulty_hard(), |(_, _, y)| (540, y as u32 + 22)),
                };
                game.press(target_pt).await?;
                view = game
                    .wait_for(&[Screen::Map], Duration::from_secs(6))
                    .await?;
                if view.screen == Screen::DifficultySelect && difficulty == Difficulty::Hard {
                    return Err(format!(
                        "하드 모드로 진입하지 못했습니다(최고 Lv 100,000 미만 미해금 또는 횟수 소진 가능).\n{}",
                        crate::describe(&view)
                    ));
                }
            }
            _ => break,
        }
    }
    Err(format!(
        "이 화면에서 새 판을 시작하지 못했습니다.\n{}",
        crate::describe(&view)
    ))
}

#[cfg(test)]
mod tests {
    use super::{Difficulty, MAX_PAGES, Slot, btn_preset_point, slot_confirm_amounts};

    #[test]
    fn accessory_slots_are_column_major() {
        assert_eq!(Slot::Accessory(1).point(), (312, 780));
        assert_eq!(Slot::Accessory(2).point(), (312, 920));
        assert_eq!(Slot::Accessory(3).point(), (312, 1060));
        assert_eq!(Slot::Accessory(4).point(), (768, 780));
        assert_eq!(Slot::Accessory(5).point(), (768, 920));
        assert_eq!(Slot::Accessory(6).point(), (768, 1060));
    }

    #[test]
    fn reads_slot_confirm_cost_and_money() {
        let lines: Vec<String> = [
            "구입하는 것이나 장비, 액세서리 슬롯의 락을 해제합니다",
            "250000G로 슬롯의 락을 해제합니다",
            "ㅣ액k• 현재 소지금은 7650G",
            "아니요",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(slot_confirm_amounts(&lines), (Some(250_000), Some(7_650)));
    }

    #[test]
    fn difficulty_and_preset_points_parse_cleanly() {
        assert_eq!(Difficulty::parse("normal"), Some(Difficulty::Normal));
        assert_eq!(Difficulty::parse("일반"), Some(Difficulty::Normal));
        assert_eq!(Difficulty::parse("hard"), Some(Difficulty::Hard));
        assert_eq!(Difficulty::parse("하드"), Some(Difficulty::Hard));
        assert_eq!(Difficulty::parse("easy"), None);
        assert_eq!(btn_preset_point(1), (124, 222));
        assert_eq!(btn_preset_point(5), (760, 222));
        const { assert!(MAX_PAGES >= 35) };
    }
}
