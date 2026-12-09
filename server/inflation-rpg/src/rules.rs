//! 외부 규칙 파일(`~/.agent/inflation-rpg-rules.json`)의 스키마·검증·핫 리로드·백업·롤백.
//!
//! 코드 내장 기본값 위에 오버라이드/확장만 병합하며, 매 호출 시 파일의 `mtime`과 길이를 확인해
//! 바뀌었을 때만 다시 읽는다. 손상된 파일이 들어오면 이전 정상 캐시를 유지한다.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    game::{BASE_H, BASE_W},
    parse::{self, Screen},
};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
const MAX_BACKUPS: usize = 20;
const MAX_WAIT_MS: u64 = 10_000;
const MAX_PRESS_MS: u32 = 5_000;

fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

fn default_dismiss_wait_ms() -> u64 {
    1_200
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RulesConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub screen_rules: Vec<ScreenRule>,
    #[serde(default)]
    pub auto_dismiss: Vec<AutoDismissRule>,
    #[serde(default)]
    pub new_run_actions: Vec<NewRunActionRule>,
    #[serde(default)]
    pub buttons: ButtonOverrides,
    #[serde(default)]
    pub extra_maps: Vec<ExtraMapDef>,
    #[serde(default)]
    pub extra_bosses: Vec<ExtraBossDef>,
    #[serde(default)]
    pub extra_warping_bosses: Vec<u32>,
}

impl Default for RulesConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            screen_rules: Vec::new(),
            auto_dismiss: Vec::new(),
            new_run_actions: Vec::new(),
            buttons: ButtonOverrides::default(),
            extra_maps: Vec::new(),
            extra_bosses: Vec::new(),
            extra_warping_bosses: Vec::new(),
        }
    }
}

/// OCR 줄에서 화면 종류를 추가 판별하는 규칙.
/// `priority >= 0`은 내장 규칙보다 먼저, `priority < 0`은 내장 규칙이 `Unknown`일 때 폴백으로 평가한다.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScreenRule {
    pub screen: String,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub all_keywords: Vec<String>,
    #[serde(default)]
    pub any_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
}

impl ScreenRule {
    pub fn matches(&self, keys: &[String]) -> bool {
        matches_keywords(
            keys,
            &self.all_keywords,
            &self.any_keywords,
            &self.exclude_keywords,
        )
    }

    pub fn parsed_screen(&self) -> Option<Screen> {
        parse::screen_from_id(&self.screen)
    }
}

/// `Game::look()`에서 자동으로 닫을 팝업·알림창 규칙.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AutoDismissRule {
    pub id: String,
    #[serde(default)]
    pub match_screens: Vec<String>,
    #[serde(default)]
    pub all_keywords: Vec<String>,
    #[serde(default)]
    pub any_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    #[serde(default)]
    pub button_keywords: Vec<String>,
    #[serde(default)]
    pub button_match_exact: bool,
    #[serde(default)]
    pub button_y_range: Option<(f32, f32)>,
    #[serde(default)]
    pub button_offset: Option<(i32, i32)>,
    #[serde(default)]
    pub center_x: bool,
    #[serde(default)]
    pub fallback_point: Option<(u32, u32)>,
    #[serde(default = "default_dismiss_wait_ms")]
    pub wait_ms: u64,
}

impl AutoDismissRule {
    pub fn matches(&self, screen: Screen, keys: &[String]) -> bool {
        if !self.match_screens.is_empty()
            && !self
                .match_screens
                .iter()
                .filter_map(|name| parse::screen_from_id(name))
                .any(|allowed| allowed == screen)
        {
            return false;
        }
        matches_keywords(
            keys,
            &self.all_keywords,
            &self.any_keywords,
            &self.exclude_keywords,
        )
    }
}

/// `irpg_new_run` 실행 중 특정 화면/키워드가 보이면 수행할 커스텀 조작 시퀀스.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewRunActionRule {
    pub id: String,
    #[serde(default)]
    pub match_screen: Option<String>,
    #[serde(default)]
    pub all_keywords: Vec<String>,
    #[serde(default)]
    pub any_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    pub steps: Vec<TapStep>,
}

impl NewRunActionRule {
    pub fn matches(&self, screen: Screen, keys: &[String]) -> bool {
        if let Some(expected) = &self.match_screen
            && parse::screen_from_id(expected) != Some(screen)
        {
            return false;
        }
        matches_keywords(
            keys,
            &self.all_keywords,
            &self.any_keywords,
            &self.exclude_keywords,
        )
    }
}

/// OCR 글자 찾기 또는 고정 좌표 누르기 한 단계.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TapStep {
    #[serde(default)]
    pub button_keywords: Vec<String>,
    #[serde(default)]
    pub exact: bool,
    #[serde(default)]
    pub y_range: Option<(f32, f32)>,
    #[serde(default)]
    pub offset: Option<(i32, i32)>,
    #[serde(default)]
    pub center_x: bool,
    #[serde(default)]
    pub point: Option<(u32, u32)>,
    #[serde(default)]
    pub press_ms: Option<u32>,
    #[serde(default)]
    pub wait_ms: Option<u64>,
}

/// 1080×2400 기준 버튼 좌표 오버라이드.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ButtonOverrides {
    pub menu: Option<(u32, u32)>,
    pub menu_stats: Option<(u32, u32)>,
    pub menu_equipment: Option<(u32, u32)>,
    pub menu_close: Option<(u32, u32)>,
    pub stats_ok: Option<(u32, u32)>,
    pub stats_back: Option<(u32, u32)>,
    pub text_box: Option<(u32, u32)>,
    pub battle_pause: Option<(u32, u32)>,
    pub pause_heal: Option<(u32, u32)>,
    pub reopen: Option<(u32, u32)>,
    pub half_x: Option<u32>,
    pub all_x: Option<u32>,
    pub game_over_equipment: Option<(u32, u32)>,
    pub game_over_title: Option<(u32, u32)>,
    pub title_confirm_ok: Option<(u32, u32)>,
    pub start_game: Option<(u32, u32)>,
    pub continue_run: Option<(u32, u32)>,
    pub menu_title: Option<(u32, u32)>,
    pub restart_run: Option<(u32, u32)>,
    pub character_x: Option<[u32; 4]>,
    pub character_y: Option<[u32; 4]>,
    pub equipment_back: Option<(u32, u32)>,
    pub list_close: Option<(u32, u32)>,
    pub dialog_buy: Option<(u32, u32)>,
    pub dialog_equip: Option<(u32, u32)>,
    pub dialog_close: Option<(u32, u32)>,
    pub confirm_yes: Option<(u32, u32)>,
    pub confirm_no: Option<(u32, u32)>,
    pub slot_weapon: Option<(u32, u32)>,
    pub slot_armor: Option<(u32, u32)>,
    #[serde(default)]
    pub accessory_points: BTreeMap<u8, (u32, u32)>,
    pub walk_left: Option<(u32, u32)>,
    pub walk_right: Option<(u32, u32)>,
    pub walk_up: Option<(u32, u32)>,
    pub walk_down: Option<(u32, u32)>,
    #[serde(default)]
    pub instant_encounter: Option<(u32, u32)>,
    #[serde(default)]
    pub bonus_button: Option<(u32, u32)>,
    #[serde(default)]
    pub bonus_map_use: Option<(u32, u32)>,
    #[serde(default)]
    pub bonus_gold_use: Option<(u32, u32)>,
    #[serde(default)]
    pub bonus_close: Option<(u32, u32)>,
    #[serde(default)]
    pub preset_toggle: Option<(u32, u32)>,
    #[serde(default)]
    pub preset_x: Option<[u32; 5]>,
    #[serde(default)]
    pub preset_y: Option<u32>,
    #[serde(default)]
    pub preset_map_toggle: Option<(u32, u32)>,
    #[serde(default)]
    pub preset_close: Option<(u32, u32)>,
    #[serde(default)]
    pub difficulty_normal: Option<(u32, u32)>,
    #[serde(default)]
    pub difficulty_hard: Option<(u32, u32)>,
}

/// 추가/오버라이드 맵 정의(예: 맵 17~77 확장).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ExtraMapDef {
    pub id: u8,
    pub world: (u8, u8, u8, u8),
    pub zones: Vec<u64>,
    pub grid: Vec<String>,
    #[serde(default)]
    pub ponds: Vec<(usize, usize)>,
}

/// 추가/오버라이드 보스 정의(예: 보스 9~28 확장).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ExtraBossDef {
    pub id: u32,
    pub map: u8,
    pub px: f32,
    pub py: f32,
    pub area_level: u64,
}

fn matches_keywords(
    keys: &[String],
    all_keywords: &[String],
    any_keywords: &[String],
    exclude_keywords: &[String],
) -> bool {
    let contains = |needle: &str| {
        let wanted = parse::key(needle);
        !wanted.is_empty() && keys.iter().any(|k| k.contains(&wanted))
    };
    if exclude_keywords.iter().any(|kw| contains(kw)) {
        return false;
    }
    if !all_keywords.iter().all(|kw| contains(kw)) {
        return false;
    }
    if !any_keywords.is_empty() && !any_keywords.iter().any(|kw| contains(kw)) {
        return false;
    }
    true
}

fn check_point(name: &str, (x, y): (u32, u32)) -> Result<(), String> {
    if x > BASE_W || y > BASE_H {
        return Err(format!(
            "`{name}` 좌표 ({x}, {y})가 기준 해상도(0..={BASE_W}, 0..={BASE_H})를 벗어났습니다."
        ));
    }
    Ok(())
}

/// 규칙 설정의 스키마·좌표·화면명·맵 그리드 무결성을 검증한다.
pub fn validate(config: &RulesConfig) -> Result<(), String> {
    if config.schema_version != CURRENT_SCHEMA_VERSION {
        return Err(format!(
            "지원하지 않는 schema_version {}입니다(지원: {CURRENT_SCHEMA_VERSION}).",
            config.schema_version
        ));
    }
    for (idx, rule) in config.screen_rules.iter().enumerate() {
        let Some(screen) = parse::screen_from_id(&rule.screen) else {
            return Err(format!(
                "screen_rules[{idx}].screen `{}`는 알 수 없는 화면입니다(가능: {}).",
                rule.screen,
                parse::VALID_SCREEN_IDS.join(", ")
            ));
        };
        if screen == Screen::Unknown {
            return Err(format!(
                "screen_rules[{idx}].screen에 Unknown은 지정할 수 없습니다."
            ));
        }
        if rule.all_keywords.is_empty() && rule.any_keywords.is_empty() {
            return Err(format!(
                "screen_rules[{idx}]에는 all_keywords 또는 any_keywords가 하나 이상 필요합니다."
            ));
        }
    }
    for (idx, rule) in config.auto_dismiss.iter().enumerate() {
        if rule.id.trim().is_empty() {
            return Err(format!("auto_dismiss[{idx}].id가 비어 있습니다."));
        }
        for name in &rule.match_screens {
            if parse::screen_from_id(name).is_none() {
                return Err(format!(
                    "auto_dismiss[{idx}].match_screens의 `{name}`는 알 수 없는 화면입니다."
                ));
            }
        }
        if rule.all_keywords.is_empty() && rule.any_keywords.is_empty() {
            return Err(format!(
                "auto_dismiss[{idx}] (`{}`)에는 매칭 키워드가 하나 이상 필요합니다.",
                rule.id
            ));
        }
        if rule.button_keywords.is_empty() && rule.fallback_point.is_none() {
            return Err(format!(
                "auto_dismiss[{idx}] (`{}`)에는 button_keywords 또는 fallback_point가 필요합니다.",
                rule.id
            ));
        }
        if let Some(pt) = rule.fallback_point {
            check_point(&format!("auto_dismiss[{idx}].fallback_point"), pt)?;
        }
        if rule.wait_ms > MAX_WAIT_MS {
            return Err(format!(
                "auto_dismiss[{idx}].wait_ms({})가 최대치({MAX_WAIT_MS}ms)를 넘습니다.",
                rule.wait_ms
            ));
        }
    }
    for (idx, rule) in config.new_run_actions.iter().enumerate() {
        if rule.id.trim().is_empty() {
            return Err(format!("new_run_actions[{idx}].id가 비어 있습니다."));
        }
        if let Some(name) = &rule.match_screen
            && parse::screen_from_id(name).is_none()
        {
            return Err(format!(
                "new_run_actions[{idx}].match_screen `{name}`는 알 수 없는 화면입니다."
            ));
        }
        if rule.match_screen.is_none()
            && rule.all_keywords.is_empty()
            && rule.any_keywords.is_empty()
        {
            return Err(format!(
                "new_run_actions[{idx}] (`{}`)에는 match_screen 또는 키워드가 필요합니다.",
                rule.id
            ));
        }
        if rule.steps.is_empty() || rule.steps.len() > 8 {
            return Err(format!(
                "new_run_actions[{idx}].steps는 1~8개여야 합니다(현재 {}).",
                rule.steps.len()
            ));
        }
        for (sidx, step) in rule.steps.iter().enumerate() {
            if step.button_keywords.is_empty() && step.point.is_none() {
                return Err(format!(
                    "new_run_actions[{idx}].steps[{sidx}]에는 button_keywords 또는 point가 필요합니다."
                ));
            }
            if let Some(pt) = step.point {
                check_point(&format!("new_run_actions[{idx}].steps[{sidx}].point"), pt)?;
            }
            if let Some(ms) = step.press_ms
                && (ms == 0 || ms > MAX_PRESS_MS)
            {
                return Err(format!(
                    "new_run_actions[{idx}].steps[{sidx}].press_ms({ms})는 1..={MAX_PRESS_MS} 범위여야 합니다."
                ));
            }
            if let Some(ms) = step.wait_ms
                && ms > MAX_WAIT_MS
            {
                return Err(format!(
                    "new_run_actions[{idx}].steps[{sidx}].wait_ms({ms})가 최대치({MAX_WAIT_MS}ms)를 넘습니다."
                ));
            }
        }
    }
    validate_buttons(&config.buttons)?;
    for (idx, m) in config.extra_maps.iter().enumerate() {
        if m.id == 0 {
            return Err(format!("extra_maps[{idx}].id는 1 이상이어야 합니다."));
        }
        if m.world.2 == 0 || m.world.3 == 0 {
            return Err(format!(
                "extra_maps[{idx}].world 크기({}, {})는 1 이상이어야 합니다.",
                m.world.2, m.world.3
            ));
        }
        if m.zones.is_empty() || m.zones.len() > 10 {
            return Err(format!(
                "extra_maps[{idx}].zones는 1~10개여야 합니다(현재 {}).",
                m.zones.len()
            ));
        }
        if m.grid.is_empty() {
            return Err(format!("extra_maps[{idx}].grid가 비어 있습니다."));
        }
        let cols = m.grid[0].len();
        if cols == 0 {
            return Err(format!("extra_maps[{idx}].grid 첫 행이 비어 있습니다."));
        }
        for (r, row) in m.grid.iter().enumerate() {
            if row.len() != cols {
                return Err(format!(
                    "extra_maps[{idx}].grid[{r}] 길이({})가 첫 행({cols})과 다릅니다.",
                    row.len()
                ));
            }
            for byte in row.bytes() {
                if !byte.is_ascii_digit() || usize::from(byte - b'0') >= m.zones.len() {
                    return Err(format!(
                        "extra_maps[{idx}].grid[{r}]에 zones 범위를 벗어난 문자가 있습니다."
                    ));
                }
            }
        }
        for &(c, r) in &m.ponds {
            if c >= cols || r >= m.grid.len() {
                return Err(format!(
                    "extra_maps[{idx}].ponds ({c}, {r})가 그리드 범위를 벗어났습니다."
                ));
            }
        }
    }
    for (idx, b) in config.extra_bosses.iter().enumerate() {
        if b.map == 0 || b.px < 0.0 || b.py < 0.0 || b.area_level == 0 {
            return Err(format!("extra_bosses[{idx}] 값이 올바르지 않습니다."));
        }
    }
    Ok(())
}

fn validate_buttons(b: &ButtonOverrides) -> Result<(), String> {
    for (name, pt) in [
        ("menu", b.menu),
        ("menu_stats", b.menu_stats),
        ("menu_equipment", b.menu_equipment),
        ("menu_close", b.menu_close),
        ("stats_ok", b.stats_ok),
        ("stats_back", b.stats_back),
        ("text_box", b.text_box),
        ("battle_pause", b.battle_pause),
        ("pause_heal", b.pause_heal),
        ("reopen", b.reopen),
        ("game_over_equipment", b.game_over_equipment),
        ("game_over_title", b.game_over_title),
        ("title_confirm_ok", b.title_confirm_ok),
        ("start_game", b.start_game),
        ("continue_run", b.continue_run),
        ("menu_title", b.menu_title),
        ("restart_run", b.restart_run),
        ("equipment_back", b.equipment_back),
        ("list_close", b.list_close),
        ("dialog_buy", b.dialog_buy),
        ("dialog_equip", b.dialog_equip),
        ("dialog_close", b.dialog_close),
        ("confirm_yes", b.confirm_yes),
        ("confirm_no", b.confirm_no),
        ("slot_weapon", b.slot_weapon),
        ("slot_armor", b.slot_armor),
        ("walk_left", b.walk_left),
        ("walk_right", b.walk_right),
        ("walk_up", b.walk_up),
        ("walk_down", b.walk_down),
    ] {
        if let Some(pt) = pt {
            check_point(&format!("buttons.{name}"), pt)?;
        }
    }
    if let Some(x) = b.half_x
        && x > BASE_W
    {
        return Err(format!("buttons.half_x({x})가 {BASE_W}를 넘습니다."));
    }
    if let Some(x) = b.all_x
        && x > BASE_W
    {
        return Err(format!("buttons.all_x({x})가 {BASE_W}를 넘습니다."));
    }
    if let Some(xs) = b.character_x {
        for (i, x) in xs.into_iter().enumerate() {
            if x > BASE_W {
                return Err(format!(
                    "buttons.character_x[{i}]({x})가 {BASE_W}를 넘습니다."
                ));
            }
        }
    }
    if let Some(ys) = b.character_y {
        for (i, y) in ys.into_iter().enumerate() {
            if y > BASE_H {
                return Err(format!(
                    "buttons.character_y[{i}]({y})가 {BASE_H}를 넘습니다."
                ));
            }
        }
    }
    for (&slot, &pt) in &b.accessory_points {
        if !(1..=10).contains(&slot) {
            return Err(format!(
                "buttons.accessory_points 키 `{slot}`는 1..=10이어야 합니다."
            ));
        }
        check_point(&format!("buttons.accessory_points.{slot}"), pt)?;
    }
    Ok(())
}

/// JSON 문자열을 파싱하고 검증한다.
pub fn parse_and_validate(raw: &str) -> Result<RulesConfig, String> {
    let config: RulesConfig =
        serde_json::from_str(raw).map_err(|error| format!("규칙 JSON 파싱 실패: {error}"))?;
    validate(&config)?;
    Ok(config)
}

/// RFC 7396 JSON Merge Patch.
pub fn merge_patch(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target_map), Value::Object(patch_map)) => {
            for (k, v) in patch_map {
                if v.is_null() {
                    target_map.remove(k);
                } else {
                    match target_map.get_mut(k) {
                        Some(existing) => merge_patch(existing, v),
                        None => {
                            let mut fresh = Value::Object(serde_json::Map::new());
                            merge_patch(&mut fresh, v);
                            target_map.insert(k.clone(), fresh);
                        }
                    }
                }
            }
        }
        (slot, patch_val) => {
            *slot = patch_val.clone();
        }
    }
}

/// 백업 디렉토리 경로(`<rules_path의 부모>/<stem>.backups`).
pub fn backups_dir(rules_path: &Path) -> PathBuf {
    let stem = rules_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("inflation-rpg-rules");
    rules_path.with_file_name(format!("{stem}.backups"))
}

/// 백업 목록(최신순 파일명).
pub fn list_backups(rules_path: &Path) -> Vec<String> {
    let dir = backups_dir(rules_path);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.ends_with(".json").then_some(name)
        })
        .collect();
    names.sort();
    names.reverse();
    names
}

/// 현재 규칙 파일을 백업 디렉토리에 복사하고 오래된 백업을 정리한다.
fn backup_existing(rules_path: &Path) -> Result<Option<String>, String> {
    let existing = match std::fs::read_to_string(rules_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("기존 규칙 파일을 읽지 못했습니다: {error}")),
    };
    let dir = backups_dir(rules_path);
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("백업 폴더를 만들지 못했습니다: {error}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let name = format!("{stamp}.json");
    let dst = dir.join(&name);
    std::fs::write(&dst, existing)
        .map_err(|error| format!("규칙 백업을 저장하지 못했습니다: {error}"))?;
    prune_backups(&dir);
    Ok(Some(name))
}

fn prune_backups(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    files.sort();
    if files.len() > MAX_BACKUPS {
        for old in &files[..files.len() - MAX_BACKUPS] {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// 검증된 규칙을 백업 후 원자적으로 저장한다.
pub fn save_validated(rules_path: &Path, config: &RulesConfig) -> Result<Option<String>, String> {
    validate(config)?;
    let serialized = serde_json::to_string_pretty(config)
        .map_err(|error| format!("규칙 JSON 직렬화 실패: {error}"))?;
    let backup = backup_existing(rules_path)?;
    if let Some(parent) = rules_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("규칙 폴더를 만들지 못했습니다: {error}"))?;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = rules_path.with_extension(format!("tmp.{}.{stamp}", std::process::id()));
    std::fs::write(&tmp, &serialized)
        .map_err(|error| format!("임시 규칙 파일을 쓰지 못했습니다: {error}"))?;
    if let Err(rename_err) = std::fs::rename(&tmp, rules_path) {
        // Windows에서 대상 파일이 잠깐 열려 있을 때 폴백.
        let copy_res = std::fs::copy(&tmp, rules_path);
        let _ = std::fs::remove_file(&tmp);
        if let Err(copy_err) = copy_res {
            return Err(format!(
                "규칙 파일 교체 실패: rename={rename_err}, copy={copy_err}"
            ));
        }
    }
    invalidate_cache();
    Ok(backup)
}

/// 지정 백업(없으면 가장 최근 백업)으로 롤백한다.
pub fn rollback(rules_path: &Path, backup_name: Option<&str>) -> Result<String, String> {
    let backups = list_backups(rules_path);
    let chosen = match backup_name {
        Some(name) => {
            if name.contains(['/', '\\']) || name.contains("..") {
                return Err("잘못된 백업 파일명입니다.".into());
            }
            if !backups.iter().any(|b| b == name) {
                return Err(format!("백업 `{name}`을 찾지 못했습니다."));
            }
            name.to_owned()
        }
        None => backups
            .first()
            .cloned()
            .ok_or_else(|| "되돌릴 백업이 없습니다.".to_owned())?,
    };
    let src = backups_dir(rules_path).join(&chosen);
    let raw = std::fs::read_to_string(&src)
        .map_err(|error| format!("백업 `{chosen}`을 읽지 못했습니다: {error}"))?;
    let config = parse_and_validate(&raw)?;
    let _ = save_validated(rules_path, &config)?;
    Ok(chosen)
}

/// 현재 규칙을 백업하고 기본값(빈 오버라이드)으로 되돌린다.
pub fn reset_to_default(rules_path: &Path) -> Result<Option<String>, String> {
    let config = RulesConfig::default();
    save_validated(rules_path, &config)
}

/// 디스크의 규칙 파일을 직접 읽는다(없으면 기본값).
pub fn load_from_path(rules_path: &Path) -> Result<RulesConfig, String> {
    match std::fs::read_to_string(rules_path) {
        Ok(raw) => parse_and_validate(&raw),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(RulesConfig::default()),
        Err(error) => Err(format!("규칙 파일을 읽지 못했습니다: {error}")),
    }
}

// ---------- 전역 mtime 캐시 (핫 리로드) ----------

#[derive(Clone)]
struct CacheState {
    path: Option<PathBuf>,
    stamp: Option<(Option<SystemTime>, u64)>,
    rules: Arc<RulesConfig>,
}

impl Default for CacheState {
    fn default() -> Self {
        Self {
            path: None,
            stamp: None,
            rules: Arc::new(RulesConfig::default()),
        }
    }
}

static CACHE: std::sync::LazyLock<RwLock<CacheState>> =
    std::sync::LazyLock::new(|| RwLock::new(CacheState::default()));

/// 서버 시작 시 규칙 파일 경로를 등록한다.
pub fn configure_path(path: PathBuf) {
    if let Ok(mut guard) = CACHE.write() {
        guard.path = Some(path);
        guard.stamp = None;
    }
}

/// 현재 등록된 규칙 파일 경로.
pub fn configured_path() -> Option<PathBuf> {
    CACHE.read().ok().and_then(|g| g.path.clone())
}

pub fn invalidate_cache() {
    if let Ok(mut guard) = CACHE.write() {
        guard.stamp = None;
    }
}

/// 현재 유효한 규칙 스냅샷. 파일의 `mtime`/크기가 바뀌었으면 즉시 핫 리로드한다.
pub fn current() -> Arc<RulesConfig> {
    let (path, cached_stamp, cached_rules) = {
        let Ok(guard) = CACHE.read() else {
            return Arc::new(RulesConfig::default());
        };
        (guard.path.clone(), guard.stamp, Arc::clone(&guard.rules))
    };
    let Some(path) = path else {
        return cached_rules;
    };
    let disk_stamp = match std::fs::metadata(&path) {
        Ok(meta) => Some((meta.modified().ok(), meta.len())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "failed to stat rules file; keeping cached rules");
            return cached_rules;
        }
    };
    if disk_stamp == cached_stamp
        && (disk_stamp.is_some() || *cached_rules == RulesConfig::default())
    {
        return cached_rules;
    }
    let next = match disk_stamp {
        None => Arc::new(RulesConfig::default()),
        Some(_) => match std::fs::read_to_string(&path).and_then(|raw| {
            parse_and_validate(&raw)
                .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg))
        }) {
            Ok(config) => {
                tracing::info!(
                    path = %path.display(),
                    screen_rules = config.screen_rules.len(),
                    auto_dismiss = config.auto_dismiss.len(),
                    new_run_actions = config.new_run_actions.len(),
                    extra_maps = config.extra_maps.len(),
                    extra_bosses = config.extra_bosses.len(),
                    "hot-reloaded inflation-rpg rules"
                );
                Arc::new(config)
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    path = %path.display(),
                    "invalid inflation-rpg rules file; keeping last valid rules"
                );
                return cached_rules;
            }
        },
    };
    if let Ok(mut guard) = CACHE.write() {
        guard.stamp = disk_stamp;
        guard.rules = Arc::clone(&next);
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_rules_path(name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("irpg-rules-test-{name}-{stamp}"))
            .join("inflation-rpg-rules.json")
    }

    #[test]
    fn validates_and_rejects_bad_rules() {
        let valid = r#"{
            "schema_version": 1,
            "screen_rules": [{ "screen": "Notice", "priority": 10, "any_keywords": ["베이스"] }],
            "auto_dismiss": [{
                "id": "pop1",
                "match_screens": ["Notice", "Unknown"],
                "any_keywords": ["확인"],
                "button_keywords": ["확인"],
                "fallback_point": [540, 960],
                "wait_ms": 1200
            }],
            "buttons": { "start_game": [741, 1314] }
        }"#;
        assert!(parse_and_validate(valid).is_ok());

        // 잘못된 화면명 거부
        let bad_screen = r#"{ "schema_version": 1, "screen_rules": [{ "screen": "NotAScreen", "any_keywords": ["a"] }] }"#;
        assert!(parse_and_validate(bad_screen).is_err());

        // 해상도 초과 좌표 거부
        let bad_coord = r#"{ "schema_version": 1, "buttons": { "start_game": [2000, 100] } }"#;
        assert!(parse_and_validate(bad_coord).is_err());

        // 알 수 없는 필드 거부
        let unknown_field = r#"{ "schema_version": 1, "typo_field": 123 }"#;
        assert!(parse_and_validate(unknown_field).is_err());
    }

    #[test]
    fn saves_backs_up_and_rolls_back() {
        let path = temp_rules_path("rollback");
        let r1 = parse_and_validate(
            r#"{ "schema_version": 1, "buttons": { "start_game": [700, 1300] } }"#,
        )
        .unwrap();
        let r2 = parse_and_validate(
            r#"{ "schema_version": 1, "buttons": { "start_game": [750, 1350] } }"#,
        )
        .unwrap();

        assert!(save_validated(&path, &r1).unwrap().is_none());
        let backup = save_validated(&path, &r2).unwrap();
        assert!(backup.is_some());
        assert_eq!(
            load_from_path(&path).unwrap().buttons.start_game,
            Some((750, 1350))
        );

        let restored = rollback(&path, None).unwrap();
        assert_eq!(Some(restored), backup);
        assert_eq!(
            load_from_path(&path).unwrap().buttons.start_game,
            Some((700, 1300))
        );

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn merge_patch_updates_nested_buttons_and_deletes_nulls() {
        let mut base = serde_json::to_value(RulesConfig::default()).unwrap();
        merge_patch(
            &mut base,
            &serde_json::json!({
                "buttons": { "start_game": [740, 1310], "pause_heal": [540, 620] }
            }),
        );
        let parsed: RulesConfig = serde_json::from_value(base.clone()).unwrap();
        assert_eq!(parsed.buttons.start_game, Some((740, 1310)));
        assert_eq!(parsed.buttons.pause_heal, Some((540, 620)));

        merge_patch(
            &mut base,
            &serde_json::json!({ "buttons": { "start_game": null } }),
        );
        let parsed: RulesConfig = serde_json::from_value(base).unwrap();
        assert_eq!(parsed.buttons.start_game, None);
        assert_eq!(parsed.buttons.pause_heal, Some((540, 620)));
    }
}
