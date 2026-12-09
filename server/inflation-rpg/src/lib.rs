//! `inflation_rpg` 툴셋: Inflation RPG(Android)를 화면 이미지 없이 글로 진행한다.
//!
//! 화면은 Windows OCR(일반 글꼴)과 세그먼트 숫자 해독(레벨·BP·능력치)으로 읽고,
//! 걷기→전투→결과 넘기기, 능력치 배분 같은 반복 조작을 도구 한 번으로 처리한다.

pub mod atomic;
mod game;
mod nav;
mod ocr;
mod parse;
pub mod rules;
mod seg;
mod shop;

use domain::sys::now_millis;
use domain::tool::parse_input;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use device_android::{AndroidCatalog, AndroidDevice};
use domain::{
    game::{GameInfo, GameStatus, GameStatusSource, Milestone, StrategyMeta, StrategySource},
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
const WALK_MS: u32 = 250;
/// 전투 하나에 이보다 오래 걸리면 멈춘다.
const BATTLE_TIMEOUT: Duration = Duration::from_secs(120);
/// `irpg_fight` 한 번의 시간 한도. 넘으면 다음 전투를 시작하지 않고 돌려준다.
/// Codex `exec`는 30초 뒤 "실행 중"으로 돌아오고 모델은 몇 분 뒤 스크립트를 끊는데,
/// 끊긴 뒤에도 도구는 계속 돌아 다음 도구와 기기를 같이 조작했다.
const FIGHT_BUDGET: Duration = Duration::from_secs(100);

/// 기기를 조작하는 게임 도구는 이 잠금을 잡고 하나씩 돈다.
static DEVICE_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 동적 스크립트 도구나 Maintainer 진단기가 `DEVICE_TURN`을 공유할 때 사용한다.
pub async fn lock_device_turn() -> tokio::sync::MutexGuard<'static, ()> {
    DEVICE_TURN.lock().await
}

/// 현재 `DEVICE_TURN`이 점유 중인지(비블로킹 확인).
pub fn is_device_busy() -> bool {
    DEVICE_TURN.try_lock().is_err()
}

const INSTRUCTIONS: &str = "\
- 생각과 답은 모두 한국어로 한다. 게임도 한국어로 설정되어 있다.
- 인플레이션 RPG는 스크린샷 대신 이 도구들로 한다. 도구가 화면 글을 읽어 숫자로 돌려주므로, 스크린샷은 도구가 '알 수 없음' 화면을 알리거나 도구가 다루지 않는 일에만 찍는다.
- `irpg_status`: 지금 화면 종류와 지도 정보(레벨, BP, 돈, 적정 LV, 지역 보너스, 경고).
- `irpg_fight`: 제자리에서 걸어 적을 만나고, 싸우고, 결과를 읽고, 지도로 돌아오기를 `battles`번 한다. 지면(`stop_on_loss`가 false가 아니면), 게임 오버, 경고 지역(`allow_warning: true`가 아니면), 모르는 화면에서 일찍 멈춘다. 장비·능력치가 충분하면 `allow_warning: true`로 경고 지역에서도 싸운다. `heal_below_pct`(예: 40)를 주면 전투 중 HP가 그 비율 아래로 내려갔을 때 자동으로 일시정지 → HP 회복을 산다. 전투 하나에 30~45초 걸리고, 한 번 부르면 약 100초가 지난 뒤에는 남은 전투를 하지 않고 돌려준다. 더 싸우려면 다시 부른다.
- `irpg_goto`: 맵 1~16·59·60 사이를 넘나들며 원하는 `area_level`(필요하면 `map` 지정) 지역까지 데려간다. 검증된 무패 성장 루트:
  1) Lv 1 → `irpg_goto(25)` 1~2전(Lv 46~60) + 배분 (절대 Lv 1에 172 직행 금지)
  2) Lv 55+ → `irpg_goto(172)` `allow_warning: true` 3전(Lv 215+) + 배분
  3) Lv 215+ → `irpg_goto(470, map: 4)` `allow_warning: true` 4~5전(Lv 650~750+) + 배분 (절대 Lv 200 미만에서 맵 4 직행 금지)
  4) Lv 650+ → `irpg_boss({boss: 0})`로 보스 0 격파(BP +3 반환·4000G·맵 5 개방)
  5) 보스 0 격파 후 → 남은 BP로 맵 4 LV 630·810 또는 맵 3(오른쪽) LV 777·1222·2222(돈벌이 명당 + 보스 1 BP +7)·맵 5(보스 2)·맵 6(보스 3)으로 진출한다.
- `irpg_boss`: 보스(0~8, 20) 맵과 마법진으로 이동해 부딪혀 보스전을 치른다. 기본으로 전투 중 HP 40% 이하일 때 자동 회복(`heal_below_pct: 40`)을 시도한다. **보스 0**(맵 1 위쪽 710, HP 3.2만, ATK 1,440, 격파 시 BP +3·맵 5 개방)은 맵 4 LV 470·630에서 **Lv 600+**(최종 DEF 3,200+·HP 3,000+)까지 올린 뒤 치르면 안정적으로 이긴다. 가는 길에 일반 몹과 싸웠으면 다시 부른다. 보스를 이기면 `보스 N 격파`를 돌려준다.
- 게임 도구는 오래 걸린다. `exec`가 'Script running'으로 돌아오면 `wait`로 끝날 때까지 기다리고, 스크립트를 끊지(`terminate`) 않는다. 끊어도 도구는 기기에서 계속 돌고, 다음 도구는 그것이 끝날 때까지 기다린다. `exec` 하나에는 게임 도구를 하나만 넣는다.
- 기기가 연결되지 않았다는 오류면 진행 기록에 남기지 않고 바로 끝낸다(예약이 다시 돌 때마다 같은 기록이 쌓인다).
- `irpg_move`: 한 방향으로 걸어 다른 지역으로 가고 새 적정 LV을 알려 준다. 걷다가 전투가 시작되면 `irpg_fight`로 끝낸다.
- `irpg_allocate`: Half/All 버튼을 순서대로 눌러 스테이터스 포인트를 배분하고 결과 능력치를 돌려준다. ATK 2 : DEF 1 : HP 1은 [half atk, half def, all hp].
- `irpg_shop`: 지도나 게임 오버 화면에서 쓴다. slot 없이 부르면 장비 상태, slot만 주면 그 칸의 아이템 목록(행 번호 `No`, OCR 이름, 가격, 가진 개수. 행 번호는 아이템 표의 ID와 다를 수 있다. 예: Play Gem은 ID 44지만 31번 행), slot과 number를 주면 그 아이템 대화창을 열고 `buy`번 사거나 `equip`으로 장비한다. 잠긴 액세서리 슬롯을 열려면 `slot`과 `unlock: true`를 준다(액세서리 1~3은 왼쪽 열 위부터, 4~6은 오른쪽 열 위부터, 7~10은 아래 작은 칸. 예: 3번째 칸 `accessory3`은 30,000G). 목록의 OCR 이름은 첫 글자가 자주 빠지고 대화창 이름은 정확하므로, `expect`에 아이템 이름을 넣어 맞는 행인지 확인하고 산다.
- `irpg_new_run`: 게임 오버(또는 타이틀·캐릭터 선택)에서 고른 캐릭터로 새 판 지도까지 간다. 끝나지 않은 판이 있으면 '계속 하기'로 그 판을 이어 간다. `abandon: true`는 사용자가 새 판을 시킨 경우에만 쓴다(지금 판을 버림).
- `irpg_rules_get` / `irpg_rules_patch` / `irpg_rules_rollback`: 도구가 모르는 화면·새 팝업·확인창·좌표 변화로 막히면 스크린샷으로 확인한 뒤 재컴파일 없이 외부 규칙(`inflation-rpg-rules.json`)에 화면 판별(`screen_rules`), 팝업 자동 닫기(`auto_dismiss`), 새 판 조작(`new_run_actions`), 버튼 좌표(`buttons`), 확장 맵·보스(`extra_maps`/`extra_bosses`)를 패치하고 즉시 반영한다. 잘못된 패치는 저장 전 거부되며 언제든 롤백할 수 있다.
- `irpg_journal`: 판과 세션을 넘는 진행 기록. 시작할 때 읽고, 판이 끝날 때(결과, 산 것, 보스, 배운 점) 짧게 남긴다. 보스를 이기면 그 항목에 `보스 N 격파`(N은 보스 번호, 예: `보스 0 격파`)를 꼭 적는다. 게임존 엔딩 체크리스트가 이 글로 진행을 표시한다.
- `irpg_strategy_update`: 감독관의 지금 방향(전략 메모)을 바꾼다. 게임존 첫 화면에 그대로 보인다. 판이 끝나 방향이 바뀌었을 때 고친다. `irpg_journal`의 `[지금 방향 — 사용자와 대화해서 확정함]`은 사용자가 정한 것이므로 그대로 따르고 스스로 뒤집지 않는다.
- `irpg_request_self_improve`: 여러 판 연속 성장이 멈췄거나 이동/전투 도구에 반복 병목이 보일 때 Peter의 자기개선(Self-Evolution) 루프에 진단·개선을 요청한다(정상 성장 중에는 호출 금지).
- 자기개선·진행 결과를 사용자에게 보고할 때는 긴 글 대신 ```a2ui 화면으로 낸다: Callout(tone) 안에 `원인` `조치` `다음`을 한 줄씩, 숫자는 Stat(평균 레벨, 골드), 엔딩 진행은 Progress(segmented)·Steps, 시도 내역은 Table. 한 칸에는 한 문장만 쓴다.
- 규칙·지도·전략은 inflation-rpg 플레이북을 따른다.
- 이 도구들은 게임존 세션에서만 실행된다. 다른 대화에서는 시도하지 말고 게임존에서 시작하라고 안내한다.";

/// `journal`: 판과 세션을 넘어 남길 진행 기록 파일. 규칙 파일은 같은 폴더의 `inflation-rpg-rules.json`을 쓴다.
pub fn toolset(catalog: Arc<AndroidCatalog>, journal: PathBuf) -> Toolset {
    let rules_path = journal.with_file_name("inflation-rpg-rules.json");
    toolset_with_rules(catalog, journal, rules_path)
}

pub fn toolset_with_rules(
    catalog: Arc<AndroidCatalog>,
    journal: PathBuf,
    rules_path: PathBuf,
) -> Toolset {
    rules::configure_path(rules_path.clone());
    let strategy_path = domain::game::strategy_path(&journal);
    let requests_path = journal.with_file_name("self-heal").join("requests.json");
    Toolset::new(
        "inflation_rpg",
        "인플레이션 RPG",
        "안드로이드 게임 인플레이션 RPG를 화면 글 읽기로 진행한다.",
    )
    .instructions(INSTRUCTIONS)
    .game(GameInfo {
        id: "inflation-rpg".into(),
        name: "인플레이션 RPG".into(),
        platform: "안드로이드 · air.infurerpgkuesuto".into(),
        goal: "맵 74의 보스 28 처치(엔딩)".into(),
        toolset: "inflation_rpg".into(),
        playbook_prefix: "inflation-rpg-".into(),
        milestones: milestones(),
    })
    .game_journal(journal.clone())
    .game_status(StatusSource {
        catalog: catalog.clone(),
    })
    .with(StatusTool {
        catalog: catalog.clone(),
    })
    .with(FightTool {
        catalog: catalog.clone(),
    })
    .with(MoveTool {
        catalog: catalog.clone(),
    })
    .with(AllocateTool {
        catalog: catalog.clone(),
    })
    .with(ShopTool {
        catalog: catalog.clone(),
    })
    .with(PresetTool {
        catalog: catalog.clone(),
    })
    .with(BonusTool {
        catalog: catalog.clone(),
    })
    .with(GotoTool {
        catalog: catalog.clone(),
    })
    .with(BossTool {
        catalog: catalog.clone(),
    })
    .with(NewRunTool {
        catalog: catalog.clone(),
    })
    .with(ObserveTool {
        catalog: catalog.clone(),
    })
    .with(InputTool { catalog })
    .with(JournalTool {
        path: journal,
        strategy_path: strategy_path.clone(),
    })
    .with(StrategyUpdateTool {
        path: strategy_path,
    })
    .with(RequestSelfImproveTool { requests_path })
    .with(RulesGetTool {
        path: rules_path.clone(),
    })
    .with(RulesPatchTool {
        path: rules_path.clone(),
    })
    .with(RulesRollbackTool { path: rules_path })
}

/// 노하우북 5장 보스 공략 순서와 엔딩.
fn milestones() -> Vec<Milestone> {
    let step = |title: &str, detail: &str, bosses: &[u32]| Milestone {
        title: title.into(),
        detail: detail.into(),
        // `처치`는 계획(`보스 0 처치를 노린다`)이나 `보스 처치 없음`에도 쓰여 `격파`만 본다.
        marks: bosses.iter().map(|n| format!("보스{n}격파")).collect(),
    };
    vec![
        step(
            "보스 0",
            "맵 1 위쪽 · 쿠크리 나이프, 브론즈 아머 · BP +3",
            &[0],
        ),
        step("보스 1", "맵 3 · HP/ATK/DEF 보석+1 · BP +7", &[1]),
        step("보스 2", "맵 5 · 배틀 액스, 보석+2 · BP +4", &[2]),
        step("보스 3", "맵 6 · Lv 약 5,200 · EXP 보석", &[3]),
        step("보스 4~7", "맵 9·10·11 · 원소검 +1", &[4, 5, 6, 7]),
        step("보스 8", "맵 15 · 지역 2만 · 플레이 보석+1", &[8]),
        step("오로치(보스 20)", "맵 59 · 지역 2만 · EXP 보석+3·+4", &[20]),
        step("보스 28 (엔딩)", "맵 74 · HP 5.88억 · ATK 551만", &[28]),
    ]
}

const DEVICE_PROPERTY: &str = "기기 시리얼. 기기가 하나면 생략한다.";

async fn device(
    catalog: &AndroidCatalog,
    serial: Option<&str>,
) -> Result<Arc<AndroidDevice>, ToolOutput> {
    catalog
        .resolve(serial)
        .await
        .map_err(|error| ToolOutput::error(error.to_string()))
}

/// 화면 종류에 맞춰 필요한 것만 글로 만든다.
pub(crate) fn describe(view: &View) -> String {
    let mut text = format!("화면: {}", view.screen.name());
    match view.screen {
        Screen::Map | Screen::Battle | Screen::Paused | Screen::Encounter => {
            text.push_str(&format!("\n{}", view.hud().describe()));
        }
        Screen::Stats => text.push_str(&format!("\n{}", view.stats().describe())),
        Screen::Result => {
            text.push_str(&format!("\n{}", game::result_lines(view).join(" / ")));
        }
        Screen::Title
        | Screen::Menu
        | Screen::GameOver
        | Screen::CharacterSelect
        | Screen::Equipment
        | Screen::ItemList
        | Screen::ItemDialog
        | Screen::ItemConfirm
        | Screen::SlotConfirm
        | Screen::RunChoice
        | Screen::Notice
        | Screen::Bonus
        | Screen::DifficultySelect
        | Screen::Unknown => {
            text.push_str(&format!("\n화면 글: {}", view.texts().join(" / ")));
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
            description: "인플레이션 RPG 화면을 글로 읽는다: 화면 종류, 지도에서는 레벨·BP·돈·적정 LV·지역 보너스.".into(),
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
        // 한 번에 한 도구만 기기를 조작한다(앞 호출이 아직 돌고 있으면 기다린다).
        let _turn = DEVICE_TURN.lock().await;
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

/// 마지막으로 정보칸(레벨·BP·돈)을 읽은 값. 에이전트 도구와 게임존이 화면을 읽을 때마다 바뀐다.
/// 상점·게임 오버처럼 정보칸이 없는 화면에서도 게임존이 이 값을 보여 준다.
static LAST_HUD: Mutex<Option<GameStatus>> = Mutex::new(None);

fn shows_hud(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Map | Screen::Battle | Screen::Paused | Screen::Encounter
    )
}

/// 정보칸이 보이는 화면이고 레벨을 읽었으면 기억한다.
pub(crate) fn remember_hud(view: &View) {
    if !shows_hud(view.screen) {
        return;
    }
    let hud = view.hud();
    if hud.level.is_none() {
        return;
    }
    let read_at = now_millis();
    let status = GameStatus {
        screen: view.screen.name().to_owned(),
        level: hud.level,
        battle_points: hud.battle_points,
        money: hud.money,
        area_level: hud.area_level,
        bonus: hud.bonus,
        warning: hud.warning,
        summary: String::new(),
        read_at,
        hud_live: true,
        hud_read_at: Some(read_at),
    };
    if let Ok(mut last) = LAST_HUD.lock() {
        *last = Some(status);
    }
}

/// 게임존 개요가 에이전트 없이 쓰는 화면 읽기. `irpg_status`와 같은 화면을 같은 방식으로 읽는다.
struct StatusSource {
    catalog: Arc<AndroidCatalog>,
}

#[async_trait]
impl GameStatusSource for StatusSource {
    async fn status(&self) -> Result<GameStatus, String> {
        // 에이전트 도구가 기기를 조작하는 중이면 끼어들지 않고 마지막으로 읽은 값을 돌려준다.
        let Ok(_turn) = DEVICE_TURN.try_lock() else {
            let last = LAST_HUD.lock().ok().and_then(|last| last.clone());
            return Ok(GameStatus {
                screen: "에이전트가 조작 중".into(),
                read_at: now_millis(),
                hud_live: false,
                ..last.unwrap_or_default()
            });
        };
        let device = self
            .catalog
            .resolve(None)
            .await
            .map_err(|error| error.to_string())?;
        let view = Game { device: &device }.look().await?;
        let read_at = now_millis();
        let base = GameStatus {
            screen: view.screen.name().to_owned(),
            summary: describe(&view),
            read_at,
            ..GameStatus::default()
        };
        // 방금 읽은 화면에 정보칸이 있었으면 `remember_hud`가 이미 갱신했다.
        let last = LAST_HUD.lock().ok().and_then(|last| last.clone());
        Ok(match last {
            Some(hud) => GameStatus {
                level: hud.level,
                battle_points: hud.battle_points,
                money: hud.money,
                area_level: hud.area_level,
                bonus: hud.bonus,
                warning: hud.warning,
                hud_live: shows_hud(view.screen) && hud.read_at + 5_000 >= read_at,
                hud_read_at: hud.hud_read_at,
                ..base
            },
            None => base,
        })
    }
}

// ---------- irpg_goto ----------

struct GotoTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct GotoInput {
    device: Option<String>,
    area_level: u64,
    map: Option<u8>,
    #[serde(default)]
    allow_warning: bool,
}

/// 길을 가다 만나는 전투는 이만큼까지 치르고, 넘으면 멈춘다.
const GOTO_MAX_BATTLES: u32 = 4;
/// 한 번에 걷는 최대 시간. Movement Gem을 끼면 걸음이 빨라져 칸 수 어림이 틀리므로,
/// 반 칸쯤씩 걷고 매번 적정 LV을 보고 목표가 보이면 바로 멈춘다.
const GOTO_STEP_MS: u32 = 300;
/// 맵 경계를 넘을 때 한 번에 걷는 시간(1칸 ≈ 600ms보다 넉넉하게).
const GATE_CROSS_MS: u32 = 700;
/// 걷고 보기를 이만큼까지 한다(맵 2~3개 이동까지 커버, 시간은 FIGHT_BUDGET으로 제한).
const GOTO_MAX_STEPS: u32 = 60;
/// 목표 지역 경계를 막 넘었을 때 경계에서 떨어지려 안쪽으로 더 걷는 시간.
const GOTO_SETTLE_MS: u32 = 220;

#[async_trait]
impl Tool for GotoTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_goto".into(),
            description: "맵 1~77 사이를 이동하며 적정 LV이 `area_level`인 지역까지 걸어간다(예: 초반 맵 1~6, 중반 맵 7~16·59·60, 하늘 미로 맵 17~55, 브릿지·보너스 맵 56~58, 사신 맵 61~68, 탑 맵 69~72, 최종 영역 맵 73~77). 같은 LV이 여러 맵에 있으면 `map`으로 고를 수 있다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "area_level": { "type": "integer", "minimum": 1, "description": "가고 싶은 지역의 적정 LV." },
                    "map": { "type": "integer", "minimum": 1, "maximum": 100, "description": "목표 맵 번호(생략하면 지금 맵에서 가장 가까운 해당 LV 맵)." },
                    "allow_warning": { "type": "boolean", "description": "가는 길에 경고 지역 전투를 허용한다. 기본 false(목표 LV이 현재 레벨보다 높으면 자동 true)." }
                },
                "required": ["area_level"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: GotoInput = parse_input(input)?;
            if let Some(map_id) = input.map {
                let Some(m) = nav::map(map_id) else {
                    return Err(ToolOutput::error(format!(
                        "맵 {map_id}는 아직 길찾기를 지원하지 않습니다(지원: 1~12, 15, 16, 59, 60)."
                    )));
                };
                if !m.has_level(input.area_level) {
                    return Err(ToolOutput::error(format!(
                        "맵 {map_id}에는 적정 LV {} 지역이 없습니다(가능: {:?}).",
                        input.area_level, m.zones
                    )));
                }
            } else if !nav::is_known_level(input.area_level) {
                return Err(ToolOutput::error(format!(
                    "적정 LV {}는 지원하는 맵(1~12, 15, 16, 59, 60)에 없습니다.",
                    input.area_level
                )));
            }
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            goto(&game, input.area_level, input.map, input.allow_warning)
                .await
                .map_err(ToolOutput::error)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

fn sidestep_direction(blocked: Direction, here: nav::Pos, toggle: bool) -> Direction {
    match blocked {
        Direction::Left | Direction::Right => {
            if (here.v >= 0.55) ^ toggle {
                Direction::Up
            } else {
                Direction::Down
            }
        }
        Direction::Up | Direction::Down => {
            if (here.u >= 0.5) ^ toggle {
                Direction::Left
            } else {
                Direction::Right
            }
        }
    }
}

/// 벽에 막혔을 때 우회하는 시간(ms). 연속으로 막힐수록 탐색 폭을 넓혀 맵 경계 문을 놓치지 않는다.
fn sidestep_duration_ms(attempt: u32) -> u32 {
    match attempt {
        0 => 550,
        1 => 900,
        2 => 1300,
        _ => 1700,
    }
}
/// 인접 맵 문 쪽으로 한 걸음 걷는다. 문 축(가로 문이면 v, 세로 문이면 u)을 먼저 맞춘 뒤 경계를 넘는다.
fn next_step_to_neighbor(here: nav::Pos, nb: nav::Neighbor, my_level: u64) -> (Direction, u32) {
    let at_gate_edge = match nb.direction {
        Direction::Left => here.u <= 0.12 && (here.v - nb.gate.1).abs() <= 0.14,
        Direction::Right => here.u >= 0.88 && (here.v - nb.gate.1).abs() <= 0.14,
        Direction::Up => here.v <= 0.12 && (here.u - nb.gate.0).abs() <= 0.14,
        Direction::Down => here.v >= 0.88 && (here.u - nb.gate.0).abs() <= 0.14,
    };
    if at_gate_edge {
        return (nb.direction, GATE_CROSS_MS);
    }
    // 문 중심선에서 벗어나 있으면 수직 축부터 맞춰 벽에 걸리지 않게 한다.
    if let Some(m) = nav::map(here.map) {
        match nb.direction {
            Direction::Left | Direction::Right if (here.v - nb.gate.1).abs() > 0.12 => {
                let dir = if nb.gate.1 > here.v {
                    Direction::Down
                } else {
                    Direction::Up
                };
                let ms = ((nb.gate.1 - here.v).abs() * m.ms_height()) as u32;
                return (dir, ms.clamp(120, GOTO_STEP_MS));
            }
            Direction::Up | Direction::Down if (here.u - nb.gate.0).abs() > 0.12 => {
                let dir = if nb.gate.0 > here.u {
                    Direction::Right
                } else {
                    Direction::Left
                };
                let ms = ((nb.gate.0 - here.u).abs() * m.ms_width()) as u32;
                return (dir, ms.clamp(120, GOTO_STEP_MS));
            }
            _ => {}
        }
        let gate_cell = m.cell_of(nb.gate.0, nb.gate.1);
        if let Some(path) = nav::route_to_cell(here, gate_cell, my_level, false)
            && let Some(&next) = path.first()
            && let Some(&(dir, ms)) = nav::steps_to_cell(here, next).first()
        {
            return (dir, ms.min(GOTO_STEP_MS));
        }
    }
    if let Some(&(dir, ms)) = nav::steps_to_uv(here, nb.gate).first() {
        (dir, ms.min(GOTO_STEP_MS))
    } else {
        (nb.direction, GATE_CROSS_MS)
    }
}

async fn goto(
    game: &Game<'_>,
    target: u64,
    target_map_req: Option<u8>,
    allow_warning_req: bool,
) -> Result<String, String> {
    let mut log = Vec::new();
    let mut battles = 0;
    let mut unknowns = 0;
    let mut missing_area = 0;
    let mut prev_image: Option<image::RgbaImage> = None;
    let mut stuck_count = 0u32;
    let mut dodge_attempts = 0u32;
    let mut sidestep_toggle = false;
    let mut last_dir: Option<Direction> = None;
    let started = Instant::now();
    for _ in 0..GOTO_MAX_STEPS {
        if started.elapsed() > FIGHT_BUDGET {
            return Err(format!(
                "시간 한도라 {target} 지역 이동을 멈췄습니다(어림 위치 {:?}). 다시 irpg_goto를 부르세요.\n{}",
                nav::position(),
                log.join("\n")
            ));
        }
        let mut view = game.look().await?;
        // 전투가 붙는 순간처럼 화면이 바뀌는 중이면 잠깐 알 수 없게 읽힌다.
        if view.screen == Screen::Unknown && unknowns < 5 {
            unknowns += 1;
            sleep(1000).await;
            continue;
        }
        unknowns = 0;
        if matches!(
            view.screen,
            Screen::Encounter | Screen::Battle | Screen::Paused | Screen::Result
        ) {
            if battles >= GOTO_MAX_BATTLES {
                return Err(format!(
                    "가는 길에 전투가 {battles}번 붙어 멈췄습니다.\n{}",
                    log.join("\n")
                ));
            }
            battles += 1;
            let my_lv = view.hud().level.unwrap_or(1);
            let allow_warn = allow_warning_req || target > my_lv;
            let result = fight(
                game,
                1,
                true,
                allow_warn,
                0,
                [Direction::Left, Direction::Right],
                false,
            )
            .await;
            let first_line = result.lines().next().unwrap_or("");
            log.push(format!("가는 길 전투: {first_line}"));
            if first_line.contains("패배") {
                return Err(format!(
                    "가는 길 전투에서 져 이동을 멈췄습니다.\n{}",
                    log.join("\n")
                ));
            }
            prev_image = None;
            stuck_count = 0;
            view = game.look().await?;
        }
        if view.screen != Screen::Map {
            return Err(format!(
                "지도 화면이 아니라 멈췄습니다.\n{}\n{}",
                log.join("\n"),
                describe(&view)
            ));
        }
        let hud = view.hud();
        let Some(observed) = hud.area_level else {
            // 경고 지역 빨간 테두리 깜빡임 때문에 한 프레임 적정 LV을 놓칠 수 있다.
            if missing_area < 4 {
                missing_area += 1;
                sleep(400).await;
                continue;
            }
            return Err("적정 LV을 읽지 못했습니다.".into());
        };
        missing_area = 0;
        let here = nav::sync_position(nav::position(), observed).ok_or_else(|| {
            nav::set_position(None);
            format!("아직 길을 모르는 맵(적정 LV {observed})입니다.")
        })?;
        nav::set_position(Some(here));
        let target_map = target_map_req
            .or_else(|| nav::nearest_map_with_level(here.map, target))
            .ok_or("목표 지역이 있는 맵을 찾지 못했습니다.")?;
        if here.map == target_map && observed == target {
            // 방금 경계를 넘었으면 경계선에서 조금 안쪽으로 들어가 전투 중 이탈을 막는다.
            // 코너에서 목표 지역을 벗어났으면 바로 되돌아온다.
            let final_hud = if let Some(dir) = last_dir {
                game.walk(dir, GOTO_SETTLE_MS).await?;
                nav::set_position(Some(nav::walked(here, dir, GOTO_SETTLE_MS)));
                sleep(300).await;
                let mut after = game.look().await?;
                if after.screen == Screen::Map && after.hud().area_level != Some(target) {
                    game.walk(opposite(dir), GOTO_SETTLE_MS).await?;
                    nav::set_position(Some(here));
                    sleep(300).await;
                    after = game.look().await?;
                }
                if after.screen == Screen::Map {
                    after.hud().describe()
                } else {
                    describe(&after).replace('\n', " | ")
                }
            } else {
                hud.describe()
            };
            log.push(format!("도착(맵 {}): {final_hud}", here.map));
            return Ok(log.join("\n"));
        }
        let blocked = prev_image
            .as_ref()
            .is_some_and(|before| !game::map_changed(before, &view.image));
        if blocked {
            stuck_count += 1;
        } else {
            stuck_count = 0;
            dodge_attempts = 0;
        }
        prev_image = Some(view.image.clone());
        let my_level = hud.level.unwrap_or(1);
        let (direction, millis) = if here.map != target_map {
            let nb = nav::map_path_next(here.map, target_map)
                .ok_or_else(|| format!("맵 {}에서 맵 {target_map}로 걸어가는 길이 없습니다(보스 워프가 필요할 수 있습니다).", here.map))?;
            next_step_to_neighbor(here, nb, my_level)
        } else {
            let path = nav::route_in_map(here, target, my_level)
                .ok_or("그 지역으로 가는 길이 없습니다.")?;
            let Some(&next) = path.first() else {
                log.push(format!("도착(맵 {}): {}", here.map, hud.describe()));
                return Ok(log.join("\n"));
            };
            let Some(&(dir, ms)) = nav::steps_to_cell(here, next).first() else {
                continue;
            };
            (dir, ms.min(GOTO_STEP_MS))
        };
        if stuck_count >= 2 {
            // 연못·바위·맵 경계 벽에 막혔으면 수직 방향으로 점점 넓게 우회하며 문/통로를 찾는다.
            let dodge = sidestep_direction(direction, here, sidestep_toggle);
            let dodge_ms = sidestep_duration_ms(dodge_attempts);
            sidestep_toggle = !sidestep_toggle;
            dodge_attempts = dodge_attempts.saturating_add(1);
            stuck_count = 0;
            game.walk(dodge, dodge_ms).await?;
            nav::set_position(Some(nav::walked(here, dodge, dodge_ms)));
            last_dir = Some(dodge);
            sleep(300).await;
            continue;
        }
        game.walk(direction, millis).await?;
        nav::set_position(Some(nav::walked(here, direction, millis)));
        last_dir = Some(direction);
        sleep(300).await;
    }
    Err(format!(
        "{target} 지역에 닿지 못했습니다(어림 위치 {:?}).\n{}",
        nav::position(),
        log.join("\n")
    ))
}

// ---------- irpg_boss ----------

struct BossTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct BossInput {
    device: Option<String>,
    boss: u32,
    heal_below_pct: Option<u8>,
}

#[async_trait]
impl Tool for BossTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_boss".into(),
            description: "보스 맵과 마법진 위치로 이동해 부딪혀 보스전을 치른다. 보스 0~28 전체 지원(맵 1 보스 0 ~ 맵 74 최종 보스 28, 워프 보스 3·8·9·12·13·19·25·90 포함). 기본으로 전투 중 HP 40% 이하일 때 자동 회복을 시도한다. 보스를 이기면 `보스 N 격파`를 돌려준다. 약 100초 한도.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "boss": { "type": "integer", "minimum": 0, "maximum": 100, "description": "도전할 보스 번호(기본 0~28, 규칙 extra_bosses로 확장 가능)." },
                    "heal_below_pct": { "type": "integer", "minimum": 0, "maximum": 80, "description": "전투 중 HP가 이 비율(%) 아래로 떨어지면 일시정지 → HP 회복을 산다. 0이면 끔. 기본 40." }
                },
                "required": ["boss"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: BossInput = parse_input(input)?;
            let Some(boss) = nav::boss(input.boss) else {
                return Err(ToolOutput::error(format!(
                    "보스 {}는 아직 지원하지 않습니다(지원: 0~28 또는 규칙 extra_bosses).",
                    input.boss
                )));
            };
            let heal_below = input.heal_below_pct.unwrap_or(40).min(80);
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            fight_boss(&game, &boss, heal_below)
                .await
                .map_err(ToolOutput::error)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

struct BossBattleCheck {
    won: bool,
    on_boss_map: bool,
    saw_circle: bool,
    before_bp: Option<u64>,
    after_bp: Option<u64>,
    after_is_map: bool,
    after_has_circle: bool,
    after_area: Option<u64>,
}

fn is_boss_victory(boss: &nav::BossDef, check: &BossBattleCheck) -> bool {
    if !check.won {
        return false;
    }
    let bp_increased = matches!((check.before_bp, check.after_bp), (Some(b), Some(a)) if a > b);
    let circle_gone =
        check.on_boss_map && check.saw_circle && check.after_is_map && !check.after_has_circle;
    let warped = check.on_boss_map
        && check.saw_circle
        && nav::is_warping_boss(boss.id)
        && check
            .after_area
            .is_some_and(|lv| nav::map(boss.map).is_some_and(|m| !m.has_level(lv)));
    bp_increased || circle_gone || warped
}

/// 보스 마법진을 찾아가 부딪혀 싸운다(인접 맵 이동 포함).
async fn fight_boss(
    game: &Game<'_>,
    boss: &nav::BossDef,
    heal_below_pct: u8,
) -> Result<String, String> {
    let boss_pos = boss.pos().ok_or("보스 맵 정의가 없습니다.")?;
    let mut log = Vec::new();
    let mut unknowns = 0;
    let mut missing_area = 0;
    let mut prev_image: Option<image::RgbaImage> = None;
    let mut stuck_count = 0u32;
    let mut dodge_attempts = 0u32;
    let mut sidestep_toggle = false;
    let mut sweep_steps = 0u32;
    let mut on_boss_map = false;
    let mut saw_circle = false;
    let mut last_bp: Option<u64> = None;
    let started = Instant::now();

    for _ in 0..GOTO_MAX_STEPS {
        if started.elapsed() > FIGHT_BUDGET {
            log.push(format!(
                "시간 한도라 보스 {} 접근을 멈췄습니다. 다시 irpg_boss를 부르세요.",
                boss.id
            ));
            if let Ok(view) = game.look().await {
                log.push(format!("지금: {}", describe(&view).replace('\n', " | ")));
            }
            return Ok(log.join("\n"));
        }
        let view = game.look().await?;
        if view.screen == Screen::Unknown && unknowns < 5 {
            unknowns += 1;
            sleep(1000).await;
            continue;
        }
        unknowns = 0;
        if matches!(
            view.screen,
            Screen::Encounter | Screen::Battle | Screen::Paused | Screen::Result
        ) {
            let before_bp = view.hud().battle_points.or(last_bp);
            let heal_pct = if saw_circle { heal_below_pct } else { 0 };
            let result = fight(
                game,
                1,
                true,
                true,
                heal_pct,
                [Direction::Left, Direction::Right],
                false,
            )
            .await;
            let first_line = result.lines().next().unwrap_or("");
            log.push(format!("전투: {first_line}"));
            let after = game.look().await?;
            let after_hud = (after.screen == Screen::Map).then(|| after.hud());
            let after_bp = after_hud.as_ref().and_then(|h| h.battle_points);
            let after_area = after_hud.as_ref().and_then(|h| h.area_level);
            let won = first_line.contains("승리");
            let after_has_circle = after.screen == Screen::Map && after.magic_circle().is_some();
            let check = BossBattleCheck {
                won,
                on_boss_map,
                saw_circle,
                before_bp,
                after_bp,
                after_is_map: after.screen == Screen::Map,
                after_has_circle,
                after_area,
            };
            if is_boss_victory(boss, &check) {
                if nav::is_warping_boss(boss.id) {
                    if let Some(lv) = after_area {
                        nav::set_position(nav::sync_after_warp(boss.id, lv));
                    }
                } else if after_area
                    .is_some_and(|lv| nav::map(boss.map).is_some_and(|m| !m.has_level(lv)))
                {
                    nav::set_position(after_area.and_then(|lv| nav::sync_position(None, lv)));
                }
                log.push(format!(
                    "보스 {} 격파! 지금: {}",
                    boss.id,
                    describe(&after).replace('\n', " | ")
                ));
                return Ok(log.join("\n"));
            }
            if first_line.contains("패배") || after.screen != Screen::Map || after_bp == Some(0) {
                log.push(format!("지금: {}", describe(&after).replace('\n', " | ")));
                return Ok(log.join("\n"));
            }
            // 가는 길 일반 몹 전투였다. 계속 보스로 간다.
            last_bp = after_bp.or(last_bp);
            prev_image = None;
            stuck_count = 0;
            continue;
        }
        if view.screen != Screen::Map {
            return Err(format!(
                "지도 화면이 아니라 멈췄습니다.\n{}\n{}",
                log.join("\n"),
                describe(&view)
            ));
        }
        let hud = view.hud();
        last_bp = hud.battle_points.or(last_bp);
        let Some(observed) = hud.area_level else {
            if missing_area < 4 {
                missing_area += 1;
                sleep(400).await;
                continue;
            }
            return Err("적정 LV을 읽지 못했습니다.".into());
        };
        missing_area = 0;
        let here = nav::sync_position(nav::position(), observed).ok_or_else(|| {
            nav::set_position(None);
            format!(
                "아직 길을 모르는 맵(적정 LV {observed})이라 보스 {} 위치를 모릅니다.",
                boss.id
            )
        })?;
        nav::set_position(Some(here));
        on_boss_map = here.map == boss.map;
        // 목표 보스의 맵에 있고 화면에 마법진이 보이면 그 중심을 직접 길게 눌러 곧장 부딪힌다.
        if on_boss_map && let Some((cx, cy)) = view.magic_circle() {
            saw_circle = true;
            let dx = cx as f32 - 540.0;
            let dy = cy as f32 - 1030.0;
            let dist = dx.hypot(dy);
            let hold_ms = ((dist / 1.4).clamp(250.0, 650.0)) as u32;
            game.hold((cx, cy), hold_ms).await?;
            sleep(300).await;
            continue;
        }
        let blocked = prev_image
            .as_ref()
            .is_some_and(|before| !game::map_changed(before, &view.image));
        if blocked {
            stuck_count += 1;
        } else {
            stuck_count = 0;
            dodge_attempts = 0;
        }
        prev_image = Some(view.image.clone());
        let my_level = hud.level.unwrap_or(1);
        if here.map != boss.map {
            let nb = nav::map_path_next(here.map, boss.map).ok_or_else(|| {
                format!(
                    "맵 {}에서 보스 {}의 맵 {}로 걸어가는 길이 없습니다.",
                    here.map, boss.id, boss.map
                )
            })?;
            let (direction, millis) = next_step_to_neighbor(here, nb, my_level);
            if stuck_count >= 2 {
                let dodge = sidestep_direction(direction, here, sidestep_toggle);
                let dodge_ms = sidestep_duration_ms(dodge_attempts);
                sidestep_toggle = !sidestep_toggle;
                dodge_attempts = dodge_attempts.saturating_add(1);
                stuck_count = 0;
                game.walk(dodge, dodge_ms).await?;
                nav::set_position(Some(nav::walked(here, dodge, dodge_ms)));
                sleep(300).await;
                continue;
            }
            game.walk(direction, millis).await?;
            nav::set_position(Some(nav::walked(here, direction, millis)));
            sleep(300).await;
            continue;
        }
        let m = nav::map(boss.map).ok_or("보스 맵 정의가 없습니다.")?;
        let boss_cell = m.cell_of(boss_pos.u, boss_pos.v);
        if let Some(path) = nav::route_to_cell(here, boss_cell, my_level, true)
            && let Some(&next) = path.first()
            && let Some(&(direction, millis)) = nav::steps_to_cell(here, next).first()
        {
            if stuck_count >= 2 {
                let dodge = sidestep_direction(direction, here, sidestep_toggle);
                let dodge_ms = sidestep_duration_ms(dodge_attempts);
                sidestep_toggle = !sidestep_toggle;
                dodge_attempts = dodge_attempts.saturating_add(1);
                stuck_count = 0;
                game.walk(dodge, dodge_ms).await?;
                nav::set_position(Some(nav::walked(here, dodge, dodge_ms)));
                sleep(300).await;
                continue;
            }
            let millis = millis.min(GOTO_STEP_MS);
            game.walk(direction, millis).await?;
            nav::set_position(Some(nav::walked(here, direction, millis)));
            sleep(300).await;
            continue;
        }
        // 보스 칸 근처인데 마법진이 아직 안 보이면 주변을 조금 훑어 찾는다.
        if sweep_steps >= 6 {
            log.push(format!(
                "보스 {} 마법진이 보이지 않습니다(이번 판에서 이미 격파했거나 위치가 벗어났을 수 있습니다).",
                boss.id
            ));
            log.push(format!("지금: {}", hud.describe()));
            return Ok(log.join("\n"));
        }
        let dir = match sweep_steps {
            0 | 1 => Direction::Up,
            2 => Direction::Left,
            3 | 4 => Direction::Right,
            _ => Direction::Down,
        };
        sweep_steps += 1;
        game.walk(dir, 400).await?;
        nav::set_position(Some(nav::walked(here, dir, 400)));
        sleep(300).await;
    }
    Err(format!(
        "보스 {}에 닿지 못했습니다(어림 위치 {:?}).\n{}",
        boss.id,
        nav::position(),
        log.join("\n")
    ))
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
            description: "인플레이션 RPG 지도에서 한 방향을 누르고 걸은 뒤 화면과 지도 정보를 알려 준다. 700ms면 지역 안, 2000ms면 옆 지역까지 간다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "direction": { "type": "string", "enum": ["left", "right", "up", "down"] },
                    "duration_ms": { "type": "integer", "minimum": 100, "maximum": 5000, "description": "기본 1000." }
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
        // 한 번에 한 도구만 기기를 조작한다(앞 호출이 아직 돌고 있으면 기다린다).
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: MoveInput = parse_input(input)?;
            let direction = Direction::parse(&input.direction).ok_or_else(|| {
                ToolOutput::error("`direction`은 left, right, up, down 중 하나다.")
            })?;
            let millis = input.duration_ms.unwrap_or(1000).clamp(100, 5000);
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            let before = game.look().await.map_err(ToolOutput::error)?;
            if before.screen != Screen::Map {
                return Err(ToolOutput::error(format!(
                    "지도 화면이 아니라 움직이지 않았습니다.\n{}",
                    describe(&before)
                )));
            }
            game.walk(direction, millis)
                .await
                .map_err(ToolOutput::error)?;
            sleep(400).await;
            let view = game.look().await.map_err(ToolOutput::error)?;
            let observed = (view.screen == Screen::Map)
                .then(|| view.hud().area_level)
                .flatten();
            let moved = nav::position().map(|position| nav::walked(position, direction, millis));
            nav::set_position(match observed {
                Some(observed) => nav::sync_position(moved, observed),
                None => moved,
            });
            let mut text = describe(&view);
            if matches!(
                view.screen,
                Screen::Encounter | Screen::Battle | Screen::Paused
            ) {
                text.push_str("\n걷다가 전투가 시작됐습니다. irpg_fight(battles 1)로 끝내세요.");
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
    #[serde(default)]
    allow_warning: bool,
    #[serde(default)]
    heal_below_pct: u8,
    sweep: Option<String>,
    #[serde(default)]
    instant_encounter: bool,
}

#[async_trait]
impl Tool for FightTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_fight".into(),
            description: "지금 지역에서 싸운다: 적이 나올 때까지 제자리에서 오가고(또는 `instant_encounter: true`면 즉시 인카운트 반지 우상단 버튼을 눌러 바로 전투), 전투가 끝나면 결과를 읽고 지도로 돌아오기를 `battles`번 한다. 전투마다 결과(골드, EXP, 레벨, 스테이터스 포인트, BP)와 마지막 지도 정보를 돌려준다. 경고 지역은 `allow_warning: true`일 때만 싸운다. `heal_below_pct`를 주면 전투 중 HP가 그 비율(%) 아래로 내려갔을 때 일시정지 → HP 회복을 산다. 약 100초가 지나면 남은 전투를 하지 않고 돌려준다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "battles": { "type": "integer", "minimum": 1, "maximum": MAX_BATTLES, "description": "기본 1." },
                    "stop_on_loss": { "type": "boolean", "description": "지면 멈춘다. 기본 true." },
                    "allow_warning": { "type": "boolean", "description": "경고 지역(적정 LV이 내 레벨보다 훨씬 높음)에서도 싸운다. 기본 false." },
                    "heal_below_pct": { "type": "integer", "minimum": 0, "maximum": 80, "description": "전투 중 HP가 이 비율(%) 아래로 떨어지면 회복 구매. 0이면 끔(기본)." },
                    "sweep": { "type": "string", "enum": ["horizontal", "vertical"], "description": "적을 기다리며 좌우(기본) 또는 상하로 오간다." },
                    "instant_encounter": { "type": "boolean", "description": "즉시 인카운트 반지 장착 시 걷기 대신 우상단 즉시 전투 버튼을 탭한다(3번 반응 없으면 자동 걷기 폴백). 기본 false." }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        // 한 번에 한 도구만 기기를 조작한다(앞 호출이 아직 돌고 있으면 기다린다).
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: FightInput = parse_input(input)?;
            let battles = input.battles.unwrap_or(1).clamp(1, MAX_BATTLES);
            let sweep = match input.sweep.as_deref() {
                Some("vertical") => [Direction::Up, Direction::Down],
                _ => [Direction::Left, Direction::Right],
            };
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            Ok(fight(
                &game,
                battles,
                input.stop_on_loss.unwrap_or(true),
                input.allow_warning,
                input.heal_below_pct.min(80),
                sweep,
                input.instant_encounter,
            )
            .await)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

fn paused_button(view: &View, needle: &str, fallback: (u32, u32)) -> (u32, u32) {
    view.placed()
        .into_iter()
        .find(|(text, _, y)| *y > 350.0 && *y < 1400.0 && parse::key(text).contains(needle))
        .map_or(fallback, |(_, _, y)| (540, y as u32 + 25))
}

async fn fight(
    game: &Game<'_>,
    battles: u32,
    stop_on_loss: bool,
    allow_warning: bool,
    heal_below_pct: u8,
    mut sweep: [Direction; 2],
    instant_encounter: bool,
) -> String {
    let mut log = Vec::new();
    let mut done = 0;
    let mut walks = 0;
    let mut instant_active = instant_encounter;
    let mut instant_misses = 0u32;
    let mut battle_started: Option<Instant> = None;
    let mut unknowns = 0;
    // 시작 지역과 마지막 BP. 지역을 벗어나면 되돌아오고, BP가 1보다 많이 줄면 진 것으로 본다.
    let mut home: Option<u64> = None;
    let mut first_map = true;
    let mut last_walk = sweep[0];
    // 시작점에서 sweep[1] 쪽으로 걸은 시간(ms). 0 근처를 오가게 해서 옆 지역으로 밀려나지 않는다.
    let mut offset: i64 = 0;
    // 벽·기둥에 막혀 화면이 안 움직이면 왕복 축(가로↔세로)을 자동으로 바꾼다.
    let mut prev_map_image: Option<image::RgbaImage> = None;
    let mut stuck_walks = 0u32;
    // 전투 시작을 누른 직후에는 잠깐 지도처럼 보이므로 걷지 않는다.
    let mut pressed_start: Option<Instant> = None;
    let mut last_bp: Option<u64> = None;
    let mut last_money: Option<u64> = None;
    let mut want_heal = false;
    let mut heals_used = 0u32;
    let mut heal_failed = false;
    let fight_started = Instant::now();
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
                if pressed_start.is_some_and(|at| at.elapsed() < Duration::from_secs(6)) {
                    sleep(700).await;
                    continue;
                }
                let hud = view.hud();
                last_bp = hud.battle_points.or(last_bp);
                last_money = hud.money.or(last_money);
                if battle_started.is_none() && fight_started.elapsed() > FIGHT_BUDGET {
                    break Some(format!(
                        "시간 한도(약 {}초)라 {done}전에서 멈췄습니다. 더 싸우려면 다시 부르세요.",
                        FIGHT_BUDGET.as_secs()
                    ));
                }
                // 이미 전투를 시작한 직후(잠깐 지도로 오인된 순간)에는 경고 지역으로 중단하지 않는다.
                if first_map && battle_started.is_none() {
                    first_map = false;
                    home = hud.area_level;
                    if let Some(area) = home {
                        let synced = nav::sync_position(nav::position(), area);
                        nav::set_position(synced);
                        if let Some(pos) = synced {
                            sweep = nav::safe_sweep(pos, area, sweep, WALK_MS);
                            last_walk = sweep[0];
                        }
                    }
                    if hud.warning && !allow_warning {
                        break Some(format!(
                            "경고 지역(적이 내 레벨보다 훨씬 강함)이라 싸우지 않았습니다. 이길 수 있으면 `allow_warning: true`로, 아니면 벗어나세요. {}",
                            hud.describe()
                        ));
                    }
                }
                if walks >= MAX_WALKS {
                    break Some(format!("{MAX_WALKS}번 걸어도 적이 나오지 않았습니다."));
                }
                if instant_active {
                    if instant_misses >= 3 {
                        instant_active = false;
                        log.push(
                            "즉시 인카운트 버튼 반응이 없어(반지 미장착 가능) 일반 걷기로 전환합니다."
                                .to_owned(),
                        );
                        Ok(())
                    } else {
                        instant_misses += 1;
                        walks += 1;
                        let r = game.press(game::instant_encounter_point()).await;
                        sleep(600).await;
                        r
                    }
                } else {
                    if prev_map_image
                        .as_ref()
                        .is_some_and(|before| !game::map_changed(before, &view.image))
                    {
                        stuck_walks += 1;
                        if stuck_walks >= 2 {
                            sweep = match sweep[0] {
                                Direction::Left | Direction::Right => {
                                    [Direction::Up, Direction::Down]
                                }
                                Direction::Up | Direction::Down => {
                                    [Direction::Left, Direction::Right]
                                }
                            };
                            if let Some(area) = home
                                && let Some(pos) = nav::position()
                            {
                                sweep = nav::safe_sweep(pos, area, sweep, WALK_MS);
                            }
                            offset = 0;
                            last_walk = sweep[0];
                            stuck_walks = 0;
                        }
                    } else {
                        stuck_walks = 0;
                    }
                    prev_map_image = Some(view.image.clone());
                    walks += 1;
                    let strayed = (!allow_warning && hud.warning)
                        || matches!((home, hud.area_level), (Some(home), Some(now)) if home != now);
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
                        if let Some(pos) = nav::position() {
                            nav::set_position(Some(nav::walked(pos, direction, WALK_MS)));
                        }
                        if result.is_err() {
                            break;
                        }
                    }
                    result
                }
            }
            Screen::Encounter => {
                instant_misses = 0;
                last_money = view.hud().money.or(last_money);
                battle_started.get_or_insert_with(Instant::now);
                pressed_start = Some(Instant::now());
                want_heal = false;
                heals_used = 0;
                heal_failed = false;
                game.press(game::text_box_point()).await
            }
            Screen::Paused => {
                if want_heal {
                    want_heal = false;
                    let texts = view.texts();
                    let heal_cost = texts
                        .iter()
                        .filter(|line| {
                            let k = parse::key(line);
                            k.contains("hp돌아가기") || k.contains("회복")
                        })
                        .find_map(|line| parse::money_amount(line));
                    let cant_afford = texts.iter().any(|l| parse::key(l).contains("돈이부족"))
                        || matches!((heal_cost, last_money), (Some(cost), Some(money)) if money < cost);
                    if cant_afford {
                        heal_failed = true;
                        let reopen = paused_button(&view, "전투로돌아가기", game::reopen_point());
                        game.press(reopen).await
                    } else {
                        let heal_btn = paused_button(&view, "hp돌아가기", game::pause_heal_point());
                        if let Err(e) = game.press(heal_btn).await {
                            Err(e)
                        } else {
                            heals_used += 1;
                            sleep(700).await;
                            // 회복 후 여전히 일시정지 화면이면 전투로 돌아간다.
                            if let Ok(after) = game.look().await
                                && after.screen == Screen::Paused
                            {
                                let reopen =
                                    paused_button(&after, "전투로돌아가기", game::reopen_point());
                                game.press(reopen).await
                            } else {
                                Ok(())
                            }
                        }
                    }
                } else {
                    let reopen = paused_button(&view, "전투로돌아가기", game::reopen_point());
                    game.press(reopen).await
                }
            }
            Screen::Battle => {
                let started = *battle_started.get_or_insert_with(Instant::now);
                if started.elapsed() > BATTLE_TIMEOUT {
                    break Some("전투가 2분 안에 끝나지 않았습니다.".into());
                }
                if heal_below_pct > 0
                    && !heal_failed
                    && heals_used < 2
                    && let Some(ratio) = view.battle_hp_ratio()
                    && ratio > 0.0
                    && ratio < f32::from(heal_below_pct) / 100.0
                {
                    want_heal = true;
                    game.press(game::battle_pause_point()).await
                } else {
                    sleep(1200).await;
                    Ok(())
                }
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
                if let Err(error) = game.press(game::text_box_point()).await {
                    break Some(error);
                }
                sleep(1000).await;
                // 결과 글의 BP는 OCR이 잘못 읽을 수 있다. 지도로 돌아왔으면 지도 아래 BP(세그먼트 숫자)를 믿는다.
                if let Ok(after) = game.look().await
                    && after.screen == Screen::Map
                {
                    let hud = after.hud();
                    outcome.battle_points = hud.battle_points.or(outcome.battle_points);
                    outcome.level = hud.level.or(outcome.level);
                }
                if let (Some(before), Some(after)) = (last_bp, outcome.battle_points)
                    && before > after + 1
                {
                    outcome.lost = true;
                }
                last_bp = outcome.battle_points.or(last_bp);
                done += 1;
                walks = 0;
                offset = 0;
                prev_map_image = None;
                stuck_walks = 0;
                want_heal = false;
                heals_used = 0;
                heal_failed = false;
                pressed_start = None;
                battle_started = None;
                log.push(format!("{done}. {}", summarize(&outcome, &view)));
                if outcome.game_over || outcome.battle_points == Some(0) {
                    break Some("BP가 0이 되어 게임 오버입니다. irpg_status로 결과를 읽고 irpg_shop으로 상점을 쓰세요.".into());
                }
                if outcome.lost && stop_on_loss {
                    break Some("져서 멈췄습니다.".into());
                }
                Ok(())
            }
            // 화면이 바뀌는 중이면 잠깐 알 수 없게 읽힌다.
            Screen::Unknown if unknowns < 4 => {
                unknowns += 1;
                sleep(1000).await;
                continue;
            }
            _ => {
                break Some(format!(
                    "이 도구가 다루지 않는 화면이라 멈췄습니다.\n{}",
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
        "끝난 전투가 없습니다.".to_owned()
    } else {
        log.join("\n")
    };
    if let Some(reason) = stop {
        text.push_str(&format!("\n{reason}"));
    }
    if let Ok(view) = game.look().await {
        text.push_str(&format!("\n지금: {}", describe(&view).replace('\n', " | ")));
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
            "패배 → BP {}",
            outcome
                .battle_points
                .map_or_else(|| "?".into(), |bp| bp.to_string())
        );
    }
    let mut parts = vec!["승리".to_owned()];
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
        parts.push(format!("스테이터스 포인트 +{points}"));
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
            description: "지도에서 스테이터스 포인트를 배분한다: 메뉴 → 스테이터스를 열고 단계마다 Half/All을 순서대로 누른 뒤 OK, 능력치를 읽고 지도로 돌아온다. steps가 없으면 능력치만 읽는다.".into(),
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
                                "amount": { "type": "string", "enum": ["half", "all"], "description": "남은 포인트의 절반(half) 또는 전부(all)." }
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
        // 한 번에 한 도구만 기기를 조작한다(앞 호출이 아직 돌고 있으면 기다린다).
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: AllocateInput = parse_input(input)?;
            let mut steps = Vec::new();
            for step in &input.steps {
                let stat = Stat::parse(&step.stat)
                    .ok_or_else(|| ToolOutput::error(format!("모르는 능력치 `{}`.", step.stat)))?;
                let all = match step.amount.as_str() {
                    "all" => true,
                    "half" => false,
                    other => return Err(ToolOutput::error(format!("모르는 양 `{other}`."))),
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
        game.press(game::menu_point()).await?;
        view = game.wait_for(&[Screen::Menu], wait).await?;
    }
    if view.screen == Screen::Menu {
        game.press(game::menu_stats_point()).await?;
        view = game.wait_for(&[Screen::Stats], wait).await?;
    }
    if view.screen != Screen::Stats {
        return Err(format!(
            "스테이터스 화면을 열지 못했습니다.\n{}",
            describe(&view)
        ));
    }
    let before = view.stats();
    for (stat, all) in steps {
        game.press_stat(*stat, *all).await?;
        sleep(300).await;
    }
    if !steps.is_empty() {
        game.press(game::stats_ok_point()).await?;
        sleep(700).await;
    }
    let after = game.look().await?;
    let text = if after.screen == Screen::Stats {
        let stats = after.stats();
        if steps.is_empty() {
            stats.describe()
        } else if stats.points == before.points && before.points != Some(0) {
            return Err(format!(
                "버튼이 먹지 않아 능력치가 그대로입니다.
{}",
                stats.describe()
            ));
        } else {
            format!(
                "배분 전: {}\n배분 후: {}",
                before.describe(),
                stats.describe()
            )
        }
    } else {
        return Err(format!(
            "스테이터스 화면이 예상과 달리 닫혔습니다.\n{}",
            describe(&after)
        ));
    };
    game.press(game::stats_back_point()).await?;
    game.wait_for(&[Screen::Menu], wait).await?;
    game.press(game::menu_close_point()).await?;
    let end = game.wait_for(&[Screen::Map], wait).await?;
    if end.screen == Screen::Map {
        Ok(text)
    } else {
        Ok(format!(
            "{text}\n지도로 돌아오지 못했습니다.\n{}",
            describe(&end)
        ))
    }
}

// ---------- irpg_shop ----------

struct ShopTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct ShopInput {
    device: Option<String>,
    slot: Option<String>,
    number: Option<u64>,
    expect: Option<String>,
    #[serde(default)]
    buy: u32,
    #[serde(default)]
    equip: bool,
    #[serde(default)]
    unlock: bool,
}

#[async_trait]
impl Tool for ShopTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_shop".into(),
            description: "장비와 상점(지도나 게임 오버 화면에서). slot 없이: 장비 상태와 능력치. slot만: 그 칸의 아이템 목록. slot과 unlock=true: 잠긴 액세서리 슬롯 잠금 해제. slot과 number: 그 아이템을 열어 `buy`번 사고(돈이 모자라면 멈춤) `equip`이면 장비한 뒤 대화창 글을 전후로 돌려준다. 끝나면 시작한 화면으로 돌아온다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "slot": { "type": "string", "enum": ["weapon", "armor", "accessory1", "accessory2", "accessory3", "accessory4", "accessory5", "accessory6", "accessory7", "accessory8", "accessory9", "accessory10"], "description": "액세서리 1~3은 왼쪽 열 위부터, 4~6은 오른쪽 열 위부터, 7~10은 그 아래 작은 칸." },
                    "number": { "type": "integer", "minimum": 1, "description": "그 칸 목록의 행 번호(`No`)." },
                    "expect": { "type": "string", "description": "그 행에 있어야 할 아이템 이름. 대화창 이름이 다르면 사지도 장비하지도 않는다." },
                    "buy": { "type": "integer", "minimum": 0, "maximum": 30, "description": "살 개수. 같은 장비를 여러 개 가지면 강해진다." },
                    "equip": { "type": "boolean", "description": "산 뒤 장비한다." },
                    "unlock": { "type": "boolean", "description": "true면 잠긴 액세서리 슬롯의 잠금을 해제한다." }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        // 한 번에 한 도구만 기기를 조작한다(앞 호출이 아직 돌고 있으면 기다린다).
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: ShopInput = parse_input(input)?;
            let slot = match input.slot.as_deref() {
                Some(name) => Some(
                    shop::Slot::parse(name)
                        .ok_or_else(|| ToolOutput::error(format!("모르는 칸 `{name}`.")))?,
                ),
                None => None,
            };
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            let text = shop_flow(&game, slot, &input).await;
            // 실패해도 연 창은 닫고 시작한 화면으로 돌아간다.
            let now = match shop::close_equipment(&game).await {
                Ok(view) => describe(&view),
                Err(error) => error,
            };
            match text {
                Ok(text) => Ok(format!("{text}\n지금: {now}")),
                Err(error) => Err(ToolOutput::error(format!("{error}\n지금: {now}"))),
            }
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

fn gold(money: Option<u64>) -> String {
    money.map_or_else(|| "?".to_owned(), |money| format!("{money}G"))
}

async fn shop_flow(
    game: &Game<'_>,
    slot: Option<shop::Slot>,
    input: &ShopInput,
) -> Result<String, String> {
    let Some(slot) = slot else {
        let view = shop::open_equipment(game).await?;
        return Ok(format!("장비: {}", shop::equipment_text(&view)));
    };
    if input.unlock {
        return shop::unlock_slot(game, slot).await;
    }
    // 목록 화면의 돈은 `G`가 `6`으로 읽혀 믿기 어렵다. 지도에서 시작하면 정보칸의 돈을 쓴다.
    let start = game.look().await?;
    let map_money = (start.screen == Screen::Map)
        .then(|| start.hud().money)
        .flatten();
    let list = shop::open_list(game, slot).await?;
    let Some(number) = input.number else {
        let (rows, list_money) = shop::read_list(game).await?;
        let money = map_money.or(list_money);
        let mut known = Vec::new();
        let mut unknown = Vec::new();
        for row in rows {
            match &row.name {
                Some(name) => known.push(format!(
                    "No {} | 가진 수 {} | OCR 이름: {}{}",
                    row.number,
                    row.owned.as_deref().unwrap_or("?"),
                    name,
                    row.cost
                        .map_or_else(String::new, |cost| format!(", ~{cost}G")),
                )),
                None => unknown.push(row.number.to_string()),
            }
        }
        let mut text = format!(
            "돈: {}\n아이템(No는 목록에 보이는 번호로 아이템 표 ID와 다를 수 있다. 가격과 OCR 이름으로 고르고 `expect`로 확인한다. 대화창이 정확하다):\n{}",
            gold(money),
            known.join("\n")
        );
        if !unknown.is_empty() {
            text.push_str(&format!("\n아직 못 본 아이템: No {}", unknown.join(", ")));
        }
        return Ok(text);
    };
    let money = map_money.or_else(|| shop::list_money(&list));
    let dialog = shop::open_row(game, number).await?;
    let before = shop::dialog_text(&dialog);
    if let Some(expect) = &input.expect {
        // 이름 줄은 대화창 첫 줄이지만, 뒤 목록 글이 섞일 수 있어 줄 전체에서 찾는다.
        // 가진 물건이면 이름이 `[Iron Armor]은 품절입니다`처럼 한글 앞에만 나온다.
        let wanted = parse::key(expect);
        let names = |line: &String| {
            let key = parse::key(line);
            key == wanted
                || key
                    .strip_prefix(wanted.as_str())
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(|next| ('가'..='힣').contains(&next))
        };
        if wanted.is_empty() || !before.iter().any(names) {
            return Err(format!(
                "{number}번 행은 `{expect}`가 아니라서 사지 않았습니다.\n대화창: {}",
                before.join(" / ")
            ));
        }
    }
    let mut text = format!("돈: {}\n전: {}", gold(money), before.join(" / "));
    let mut view = dialog;
    let mut equipped = false;
    if input.buy > 0 {
        let (bought, confirmed, after) = shop::buy(game, input.buy, input.equip).await?;
        equipped = confirmed;
        text.push_str(&format!("\n{}개 중 {bought}개 샀습니다.", input.buy));
        if confirmed {
            text.push_str("\n산 뒤 확인창에서 장비했습니다.");
        }
        // 확인창에서 장비하면 게임이 목록으로 돌아간다. 그건 정상이다.
        if after.screen == Screen::ItemList {
            return Ok(text);
        }
        if after.screen != Screen::ItemDialog {
            return Ok(format!(
                "{text}\n사고 나서 대화창이 닫혔습니다. 화면을 확인하세요.\n{}",
                describe(&after)
            ));
        }
        view = after;
    }
    if input.equip && !equipped {
        view = shop::equip(game, &view).await?;
        text.push_str("\n장비 버튼을 눌렀습니다.");
    }
    if input.buy > 0 || input.equip {
        text.push_str(&format!("\n후: {}", shop::dialog_text(&view).join(" / ")));
    }
    Ok(text)
}

// ---------- irpg_preset ----------

struct PresetTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct PresetInput {
    device: Option<String>,
    set: Option<u8>,
    #[serde(default)]
    unlock: bool,
    #[serde(default)]
    map_toggle: bool,
}

#[async_trait]
impl Tool for PresetTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_preset".into(),
            description: "장비 세트(프리셋 SET1~SET5)를 전환·해금·조회한다. 이동용 ↔ 사냥/돈벌이용 ↔ 보스전용 장비 구성을 한 판 안에서 빠르게 바꿀 때 쓴다. 현재 선택된 세트의 장비 변경은 irpg_shop으로 장착하면 자동 저장된다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "set": { "type": "integer", "minimum": 1, "maximum": 5, "description": "전환(또는 해금)할 장비 세트 번호(1~5). 생략하면 현재 장착 상태만 확인." },
                    "unlock": { "type": "boolean", "description": "잠긴 세트(SET2~5)를 골드로 해금한다(가격: 30만/150만/210만/400만 G). 기본 false." },
                    "map_toggle": { "type": "boolean", "description": "지도 화면 상단 빠른 교체(MAP: ON/OFF)를 전환한다. 기본 false." }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: PresetInput = parse_input(input)?;
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            let out = shop::manage_preset(&game, input.set, input.unlock, input.map_toggle).await;
            let _ = shop::close_equipment(&game).await;
            out.map_err(ToolOutput::error)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

// ---------- irpg_bonus ----------

struct BonusTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct BonusInput {
    device: Option<String>,
    action: Option<String>,
}

#[async_trait]
impl Tool for BonusTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_bonus".into(),
            description: "지도 상단 `보너스` 창을 열어 빈 지역 보너스 추가(윗칸 `사용`: EXP×2·MONEY×7·Enemy ATK×0.5 등 랜덤 부여) 및 보너스 골드 수령(아랫칸 `사용`)을 실행하고 지도로 돌아온다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "action": { "type": "string", "enum": ["inspect", "map", "gold", "both"], "description": "inspect(남은 횟수 확인, 기본) / map(현재 맵 보너스 추가) / gold(보너스 골드 수령) / both(맵 보너스 + 골드 모두 사용)." }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: BonusInput = parse_input(input)?;
            let action = input.action.as_deref().unwrap_or("inspect");
            if !matches!(action, "inspect" | "map" | "gold" | "both") {
                return Err(ToolOutput::error(
                    "action은 inspect, map, gold, both 중 하나여야 합니다.",
                ));
            }
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            shop::use_bonus(&game, action)
                .await
                .map_err(ToolOutput::error)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

// ---------- irpg_new_run ----------

struct NewRunTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct NewRunInput {
    device: Option<String>,
    #[serde(default)]
    character: usize,
    difficulty: Option<String>,
    #[serde(default)]
    abandon: bool,
}

#[async_trait]
impl Tool for NewRunTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_new_run".into(),
            description: "새 판을 시작한다: 게임 오버 화면에서 타이틀로 가서 게임 스타트를 누르고 캐릭터와 난이도(`normal` 또는 `hard`)를 고른 뒤 새 지도 정보를 돌려준다. 끝나지 않은 판이 있으면 계속 하기로 이어 간다. `abandon: true`면 지금 판을 버린다(지도에서 메뉴 → 타이틀 → 다시 하기). 사용자가 새 판을 시키는 경우에만 쓴다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "character": { "type": "integer", "minimum": 0, "maximum": 15, "description": "캐릭터 선택 칸 번호. 0 = 왼쪽 위, 가로로 센다. 기본 0." },
                    "difficulty": { "type": "string", "enum": ["normal", "hard"], "description": "난이도 선택(베이스 레벨 해금 후 등장). normal(일반, 기본) 또는 hard(하드 모드, 최고 Lv 100,000+ 해금)." },
                    "abandon": { "type": "boolean", "description": "true면 끝나지 않은 판을 이어 가지 않고 버린다(그 판의 레벨·골드·새 장비가 사라진다). 사용자가 새 판을 지시했을 때만. 기본 false." }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        // 한 번에 한 도구만 기기를 조작한다(앞 호출이 아직 돌고 있으면 기다린다).
        let _turn = DEVICE_TURN.lock().await;
        let result = async {
            let input: NewRunInput = parse_input(input)?;
            if input.character > 15 {
                return Err(ToolOutput::error("character는 0~15다."));
            }
            let difficulty = match input.difficulty.as_deref() {
                None => shop::Difficulty::Normal,
                Some(raw) => shop::Difficulty::parse(raw).ok_or_else(|| {
                    ToolOutput::error("difficulty는 normal 또는 hard여야 합니다.")
                })?,
            };
            let device = device(&self.catalog, input.device.as_deref()).await?;
            let game = Game { device: &device };
            shop::new_run(&game, input.character, difficulty, input.abandon)
                .await
                .inspect(|view| {
                    // 새 판(Lv 1)은 맵 1 가운데에서 시작한다. 이어 간 판은 위치를 모른다.
                    let fresh = view.hud().level == Some(1);
                    nav::set_position(fresh.then_some(nav::SPAWN));
                })
                .map(|view| {
                    format!(
                        "지도에 도착했습니다(난이도: {}, 새 판이거나 이어 간 판).\n{}",
                        difficulty.name(),
                        describe(&view)
                    )
                })
                .map_err(ToolOutput::error)
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

// ---------- irpg_journal ----------

/// 읽을 때 돌려줄 최대 길이(전체 조회 `all: true` 기준 끝부분).
const JOURNAL_READ_CHARS: usize = 6000;
/// 기본 경량 조회에서 보여줄 최근 기록 수.
const JOURNAL_DEFAULT_RECENT: usize = 10;

struct JournalTool {
    path: PathBuf,
    strategy_path: PathBuf,
}

#[derive(Deserialize)]
struct JournalInput {
    append: Option<String>,
    #[serde(default)]
    all: bool,
    recent: Option<usize>,
}

/// 저널 원문에서 핵심 누적 요약(최고 레벨·격파 보스·최근 장비/슬롯)과 최근 N개 기록만 추린다.
fn summarize_journal(raw: &str, recent_limit: usize) -> String {
    let entries: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if entries.is_empty() {
        return "기록이 비어 있습니다.".to_owned();
    }

    let mut max_run: Option<u64> = None;
    let mut max_level: Option<u64> = None;
    let mut defeated_bosses = std::collections::BTreeSet::<u32>::new();
    let mut gear_notes: Vec<&str> = Vec::new();

    for &line in &entries {
        let is_run_line = line.starts_with("판 ");
        // 판 번호 추출 (`판 34 ...`)
        if let Some(rest) = line.strip_prefix("판 ")
            && let Some(num) = rest
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|s| s.parse::<u64>().ok())
        {
            max_run = Some(max_run.map_or(num, |cur| cur.max(num)));
        }

        // 최고 레벨 추출: 실제 플레이어 레벨(`Lv N`, `레벨 N`)만 읽고 지역 레벨(`LV N`, `적정 LV`)과 헤더(`목표:`)는 제외한다.
        if is_run_line {
            for token in ["Lv ", "레벨 "] {
                let mut cursor = line;
                while let Some(idx) = cursor.find(token) {
                    let prefix = &cursor[..idx];
                    let after = &cursor[idx + token.len()..];
                    cursor = after;
                    if prefix.ends_with("적정 ") || prefix.ends_with("지역 ") {
                        continue;
                    }
                    let digits: String = after
                        .chars()
                        .take_while(|c| c.is_ascii_digit() || *c == ',')
                        .filter(char::is_ascii_digit)
                        .collect();
                    if let Ok(lv) = digits.parse::<u64>()
                        && lv > 0
                    {
                        max_level = Some(max_level.map_or(lv, |cur| cur.max(lv)));
                    }
                }
            }
        }

        // 격파 보스 추출: 실제 판 기록(`판 N ...`)에서만 읽고 오인/미격파/목표 문구는 제외한다.
        if is_run_line && !line.contains("오인") && !line.contains("미격파") {
            let mut cursor = line;
            while let Some(idx) = cursor.find("보스 ") {
                let after = &cursor[idx + "보스 ".len()..];
                cursor = after;
                let num_str: String = after.chars().take_while(char::is_ascii_digit).collect();
                if num_str.is_empty() {
                    continue;
                }
                let tail = after[num_str.len()..].trim_start();
                if (tail.starts_with("격파") || tail.starts_with("처치"))
                    && let Ok(boss_id) = num_str.parse::<u32>()
                    && boss_id <= 100
                {
                    defeated_bosses.insert(boss_id);
                }
            }
        }

        // 장비/슬롯 해금·구매·장착 기록 추적
        if !line.starts_with("개발자 메모")
            && !line.contains("구매 없음")
            && (line.contains("해금")
                || line.contains("장착")
                || line.contains("구입")
                || line.contains("구매"))
        {
            gear_notes.push(line);
        }
    }

    // 최근 기록: 연속된 중단 노이즈는 줄이되, 맨 마지막 항목은 항상 유지한다.
    let mut filtered: Vec<&str> = Vec::new();
    for (idx, &line) in entries.iter().enumerate() {
        let is_last = idx + 1 == entries.len();
        let is_stall = line.contains("진행 중단") || line.contains("시작 중단");
        if !is_last && is_stall {
            continue;
        }
        filtered.push(line);
    }
    let keep = recent_limit.clamp(1, 50);
    let tail_start = filtered.len().saturating_sub(keep);
    let recent_entries = &filtered[tail_start..];

    let bosses_str = if defeated_bosses.is_empty() {
        "없음".to_owned()
    } else {
        defeated_bosses
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut out = Vec::new();
    out.push(format!(
        "[누적 요약] 총 {}개 기록 | 최근 판: {} | 최고 Lv: {} | 격파 보스: [{}]",
        entries.len(),
        max_run.map_or_else(|| "-".into(), |r| format!("판 {r}")),
        max_level.map_or_else(|| "-".into(), |lv| lv.to_string()),
        bosses_str
    ));
    if !gear_notes.is_empty() {
        let gear_start = gear_notes.len().saturating_sub(3);
        out.push("[최근 장비·슬롯 변경]".to_owned());
        for note in &gear_notes[gear_start..] {
            out.push(format!("- {note}"));
        }
    }
    out.push(format!(
        "[최근 {}개 주요 기록] (전체 조회: all: true)",
        recent_entries.len()
    ));
    for line in recent_entries {
        out.push((*line).to_owned());
    }
    let joined = out.join("\n");
    let chars: Vec<char> = joined.chars().collect();
    if chars.len() > JOURNAL_READ_CHARS {
        let start = chars.len() - JOURNAL_READ_CHARS;
        chars[start..].iter().collect()
    } else {
        joined
    }
}

#[async_trait]
impl Tool for JournalTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_journal".into(),
            description: "판과 세션을 넘는 인플레이션 RPG 진행 기록. `append` 없이 부르면 기본적으로 핵심 누적 요약(최고 레벨·격파 보스·최근 장비/슬롯) + 최근 N개 주요 기록만 경량 반환하고, `all: true`면 전체 끝부분을 돌려준다. `append`로 한 항목(판 번호, 최종 레벨, 패배 수, 산 것, 잡은 보스, 다음에 할 일 몇 줄)을 더한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "append": { "type": "string", "maxLength": 2000, "description": "더할 항목." },
                    "all": { "type": "boolean", "description": "true면 요약 없이 원문 끝부분(최대 6000자)을 반환한다. 기본 false." },
                    "recent": { "type": "integer", "minimum": 1, "maximum": 50, "description": "요약 조회 시 포함할 최근 주요 기록 개수. 기본 10." }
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
            let input: JournalInput = parse_input(input)?;
            let current = match tokio::fs::read_to_string(&self.path).await {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => {
                    return Err(ToolOutput::error(format!(
                        "기록을 읽지 못했습니다: {error}"
                    )));
                }
            };
            let Some(entry) = input.append else {
                if current.trim().is_empty() {
                    return Ok("기록이 비어 있습니다.".to_owned());
                }
                if input.all {
                    let chars: Vec<char> = current.chars().collect();
                    let start = chars.len().saturating_sub(JOURNAL_READ_CHARS);
                    return Ok(chars[start..].iter().collect());
                }
                let recent = input.recent.unwrap_or(JOURNAL_DEFAULT_RECENT);
                let mut body = summarize_journal(&current, recent);
                if let Ok(strategy) = tokio::fs::read_to_string(&self.strategy_path).await {
                    let trimmed = strategy.trim();
                    if !trimmed.is_empty() {
                        let by_user = read_strategy_meta(&self.strategy_path)
                            .await
                            .is_some_and(|meta| meta.source == StrategySource::User);
                        body.push_str(if by_user {
                            "\n\n[지금 방향 — 사용자와 대화해서 확정함. 이대로 따른다]\n"
                        } else {
                            "\n\n[지금 방향 (전략 메모)]\n"
                        });
                        body.push_str(trimmed);
                    }
                }
                return Ok(body);
            };
            let mut text = current;
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&format!("\n{}\n", entry.trim()));
            let save = |error: std::io::Error| {
                ToolOutput::error(format!("기록을 저장하지 못했습니다: {error}"))
            };
            if let Some(parent) = self.path.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(save)?;
            }
            tokio::fs::write(&self.path, text).await.map_err(save)?;
            Ok("저장했습니다.".to_owned())
        }
        .await;
        result.map_or_else(|error| error, ToolOutput::text)
    }
}

// ---------- irpg_strategy_update / irpg_request_self_improve ----------

async fn read_strategy_meta(strategy: &std::path::Path) -> Option<StrategyMeta> {
    let raw = tokio::fs::read_to_string(domain::game::strategy_meta_path(strategy))
        .await
        .ok()?;
    serde_json::from_str(&raw).ok()
}

struct StrategyUpdateTool {
    path: PathBuf,
}

#[derive(Deserialize)]
struct StrategyUpdateInput {
    content: String,
    #[serde(default)]
    note: Option<String>,
}

#[async_trait]
impl Tool for StrategyUpdateTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_strategy_update".into(),
            description: "감독관의 지금 방향(전략 메모 `inflation-rpg-strategy.md`)을 통째로 바꾼다. 게임존 첫 화면에 그대로 보이고, 다음 `irpg_journal` 조회부터 함께 로드된다. 형식: 첫 줄은 지금 목표 한 문장, 다음 줄은 그 이유 한 문장, 이어서 `- `로 시작하는 실행 항목 몇 줄(능력치 비율, 사냥터, 상점 우선순위 등). 사용자가 대화로 확정한 방향은 사용자에게 묻지 않고 뒤집지 않는다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "content": { "type": "string", "minLength": 10, "maxLength": 4000, "description": "새 전략 메모 전문(마크다운/핵심 지침)." },
                    "note": { "type": "string", "maxLength": 200, "description": "변경 이유 한 줄 요약(선택)." }
                },
                "required": ["content"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let result = async {
            let input: StrategyUpdateInput = parse_input(input)?;
            let trimmed = input.content.trim();
            if trimmed.is_empty() {
                return Err(ToolOutput::error("전략 메모 내용이 비어 있습니다."));
            }
            if let Some(parent) = self.path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| ToolOutput::error(format!("폴더 생성 실패: {e}")))?;
            }
            tokio::fs::write(&self.path, format!("{trimmed}\n"))
                .await
                .map_err(|e| ToolOutput::error(format!("전략 메모 저장 실패: {e}")))?;
            let meta = StrategyMeta {
                source: StrategySource::Supervisor,
                updated_at: now_millis(),
            };
            if let Ok(body) = serde_json::to_string(&meta)
                && let Err(error) =
                    tokio::fs::write(domain::game::strategy_meta_path(&self.path), body).await
            {
                tracing::warn!(%error, "failed to save the strategy meta");
            }
            let suffix = input
                .note
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or_else(String::new, |n| format!(" ({n})"));
            Ok(format!(
                "자율 전략 메모를 갱신했습니다({}자){suffix}. 다음 판 `irpg_journal` 조회부터 자동 반영됩니다.",
                trimmed.chars().count()
            ))
        }
        .await;
        result.map_or_else(|e| e, ToolOutput::text)
    }
}

struct RequestSelfImproveTool {
    requests_path: PathBuf,
}

#[derive(Deserialize)]
struct RequestSelfImproveInput {
    #[serde(default = "default_improve_category")]
    category: String,
    reason: String,
    #[serde(default)]
    suspected_layer: Option<String>,
    #[serde(default)]
    evidence: Option<String>,
}

fn default_improve_category() -> String {
    "plateau".to_owned()
}

#[async_trait]
impl Tool for RequestSelfImproveTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_request_self_improve".into(),
            description: "여러 판 연속 성장 정체나 이동·전투 시스템 병목이 확인되었을 때 Peter의 자기개선(Self-Evolution) 오케스트레이터에 원인 진단과 자율 개선(전략·동적 도구·규칙·Rust 코드)을 요청한다. 현재 세션이 끝나면 자동으로 실행된다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "category": { "type": "string", "enum": ["plateau", "bottleneck", "bug"], "description": "요청 분류. 기본 plateau." },
                    "reason": { "type": "string", "minLength": 10, "maxLength": 600, "description": "정체 또는 병목의 구체적 증상." },
                    "suspected_layer": { "type": "string", "enum": ["strategy", "tool", "rules", "rust"], "description": "의심되는 원인 계층(선택)." },
                    "evidence": { "type": "string", "maxLength": 1000, "description": "관련 판 번호·골드·레벨·도구 오류 등 근거(선택)." }
                },
                "required": ["reason"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let result = async {
            let input: RequestSelfImproveInput = parse_input(input)?;
            let reason = input.reason.trim();
            if reason.is_empty() {
                return Err(ToolOutput::error("개선 요청 사유(reason)가 비어 있습니다."));
            }
            if let Some(parent) = self.requests_path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| ToolOutput::error(format!("self-heal 폴더 생성 실패: {e}")))?;
            }
            let mut list: Vec<Value> = match tokio::fs::read_to_string(&self.requests_path).await {
                Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
            list.push(json!({
                "id": format!("req-{now_ms}"),
                "category": input.category,
                "reason": reason,
                "suspected_layer": input.suspected_layer,
                "evidence": input.evidence,
                "created_at_ms": now_ms,
            }));
            if list.len() > 10 {
                let drop_n = list.len() - 10;
                list.drain(0..drop_n);
            }
            let body = serde_json::to_string_pretty(&list)
                .map_err(|e| ToolOutput::error(format!("요청 직렬화 실패: {e}")))?;
            tokio::fs::write(&self.requests_path, body)
                .await
                .map_err(|e| ToolOutput::error(format!("요청 저장 실패: {e}")))?;
            Ok("자기개선(Self-Evolution) 요청을 등록했습니다. 현재 세션이 끝나면 Watchdog이 진단 번들을 수집하고 자율 개선을 실행합니다.".to_owned())
        }
        .await;
        result.map_or_else(|e| e, ToolOutput::text)
    }
}

// ---------- irpg_observe / irpg_input (저수준 원자 도구) ----------

struct ObserveTool {
    catalog: Arc<AndroidCatalog>,
}

#[async_trait]
impl Tool for ObserveTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_observe".into(),
            description: "저수준 원자 관찰 도구: DEVICE_TURN 잠금 하에 화면 캡처 + OCR(좌표 포함) + HUD + 마법진/HP바 + 지정 사각형 7-세그먼트 숫자(`seg_boxes`) + RGB 범위 픽셀 탐색(`pixel_queries`) + 선택적 스크린샷을 한 번에 돌려준다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "include_lines": { "type": "boolean", "description": "OCR 줄과 좌표(1080×2400 기준) 포함 여부. 기본 true." },
                    "include_screenshot": { "type": "boolean", "description": "true면 PNG 스크린샷 이미지도 함께 반환한다. 기본 false." },
                    "raw": { "type": "boolean", "description": "true면 팝업 자동 닫기를 건너뛰고 원시 화면을 읽는다. 기본 false." },
                    "seg_boxes": {
                        "type": "array", "maxItems": 24,
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "x0": { "type": "integer", "minimum": 0, "maximum": 1080 },
                                "y0": { "type": "integer", "minimum": 0, "maximum": 2400 },
                                "x1": { "type": "integer", "minimum": 0, "maximum": 1080 },
                                "y1": { "type": "integer", "minimum": 0, "maximum": 2400 },
                                "red": { "type": "boolean" }
                            },
                            "required": ["name", "x0", "y0", "x1", "y1"],
                            "additionalProperties": false
                        }
                    },
                    "pixel_queries": {
                        "type": "array", "maxItems": 24,
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "x0": { "type": "integer", "minimum": 0, "maximum": 1080 },
                                "y0": { "type": "integer", "minimum": 0, "maximum": 2400 },
                                "x1": { "type": "integer", "minimum": 0, "maximum": 1080 },
                                "y1": { "type": "integer", "minimum": 0, "maximum": 2400 },
                                "r_min": { "type": "integer", "minimum": 0, "maximum": 255 },
                                "r_max": { "type": "integer", "minimum": 0, "maximum": 255 },
                                "g_min": { "type": "integer", "minimum": 0, "maximum": 255 },
                                "g_max": { "type": "integer", "minimum": 0, "maximum": 255 },
                                "b_min": { "type": "integer", "minimum": 0, "maximum": 255 },
                                "b_max": { "type": "integer", "minimum": 0, "maximum": 255 },
                                "step": { "type": "integer", "minimum": 1, "maximum": 32 }
                            },
                            "required": ["name", "x0", "y0", "x1", "y1"],
                            "additionalProperties": false
                        }
                    }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let _turn = DEVICE_TURN.lock().await;
        let req: atomic::ObserveRequest = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match atomic::observe(&self.catalog, req).await {
            Ok((payload, screenshot)) => {
                let text = serde_json::to_string_pretty(&payload).unwrap_or_default();
                let mut content = vec![domain::message::ToolResultContent::Text { text }];
                if let Some(data) = screenshot {
                    content.push(domain::message::ToolResultContent::Image {
                        media_type: "image/png".into(),
                        data,
                    });
                }
                ToolOutput {
                    content,
                    is_error: false,
                }
            }
            Err(error) => ToolOutput::error(error),
        }
    }
}

struct InputTool {
    catalog: Arc<AndroidCatalog>,
}

#[derive(Deserialize)]
struct InputToolArgs {
    device: Option<String>,
    ops: Vec<atomic::InputOp>,
}

#[async_trait]
impl Tool for InputTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_input".into(),
            description: "저수준 원자 조작 도구: DEVICE_TURN 잠금 하에 1080×2400 기준 press / hold / swipe / sleep 시퀀스를 안전하게 실행한다(최대 15단계, 총 25초 이내).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": DEVICE_PROPERTY },
                    "ops": {
                        "type": "array", "minItems": 1, "maxItems": 15,
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": { "type": "string", "enum": ["press", "hold", "swipe", "sleep"] },
                                "x": { "type": "integer", "minimum": 0, "maximum": 1080 },
                                "y": { "type": "integer", "minimum": 0, "maximum": 2400 },
                                "from_x": { "type": "integer", "minimum": 0, "maximum": 1080 },
                                "from_y": { "type": "integer", "minimum": 0, "maximum": 2400 },
                                "to_x": { "type": "integer", "minimum": 0, "maximum": 1080 },
                                "to_y": { "type": "integer", "minimum": 0, "maximum": 2400 },
                                "duration_ms": { "type": "integer", "minimum": 50, "maximum": 5000 },
                                "ms": { "type": "integer", "minimum": 0, "maximum": 10000 }
                            },
                            "required": ["op"]
                        }
                    }
                },
                "required": ["ops"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let _turn = DEVICE_TURN.lock().await;
        let args: InputToolArgs = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match atomic::input_ops(&self.catalog, args.device.as_deref(), &args.ops).await {
            Ok(text) => ToolOutput::text(text),
            Err(error) => ToolOutput::error(error),
        }
    }
}

// ---------- irpg_rules_get / irpg_rules_patch / irpg_rules_rollback ----------

struct RulesGetTool {
    path: PathBuf,
}

#[async_trait]
impl Tool for RulesGetTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_rules_get".into(),
            description: "외부 핫 리로드 규칙 파일(`inflation-rpg-rules.json`)의 현재 설정, 백업 목록, 지원하는 화면 ID와 스키마 요약을 조회한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, _input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let path = self.path.clone();
        match tokio::task::spawn_blocking(move || {
            let current = rules::load_from_path(&path)?;
            let backups = rules::list_backups(&path);
            let payload = json!({
                "path": path.display().to_string(),
                "exists": path.is_file(),
                "valid_screens": parse::VALID_SCREEN_IDS,
                "rules": current,
                "backups": backups,
            });
            serde_json::to_string_pretty(&payload).map_err(|e| format!("규칙 직렬화 실패: {e}"))
        })
        .await
        {
            Ok(Ok(text)) => ToolOutput::text(text),
            Ok(Err(error)) => ToolOutput::error(error),
            Err(error) => ToolOutput::error(format!("규칙 조회 작업 실패: {error}")),
        }
    }
}

struct RulesPatchTool {
    path: PathBuf,
}

#[derive(Deserialize)]
struct RulesPatchInput {
    patch: Value,
    #[serde(default = "default_patch_mode")]
    mode: String,
    #[serde(default)]
    dry_run: bool,
    reason: Option<String>,
}

fn default_patch_mode() -> String {
    "merge".into()
}

#[async_trait]
impl Tool for RulesPatchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_rules_patch".into(),
            description: "외부 핫 리로드 규칙(`inflation-rpg-rules.json`)을 검증 후 갱신한다. `mode: \"merge\"`(기본, RFC 7396 JSON Merge Patch) 또는 `\"replace\"`(전체 교체). 스키마·좌표·화면명 검증을 통과해야만 기존 파일을 백업하고 원자적으로 저장하며, 재컴파일 없이 즉시 반영된다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "patch": {
                        "type": "object",
                        "description": "적용할 규칙 JSON 객체(screen_rules, auto_dismiss, new_run_actions, buttons, extra_maps, extra_bosses, extra_warping_bosses)."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["merge", "replace"],
                        "description": "merge(기본, 기존 규칙에 병합) 또는 replace(전체 교체)."
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "true면 저장하지 않고 검증 결과만 돌려준다."
                    },
                    "reason": {
                        "type": "string",
                        "maxLength": 300,
                        "description": "패치 이유(로그용)."
                    }
                },
                "required": ["patch"],
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input: RulesPatchInput = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let path = self.path.clone();
        match tokio::task::spawn_blocking(move || {
            let next_value = match input.mode.as_str() {
                "merge" => {
                    let current = rules::load_from_path(&path)?;
                    let mut base = serde_json::to_value(&current)
                        .map_err(|e| format!("현재 규칙 직렬화 실패: {e}"))?;
                    rules::merge_patch(&mut base, &input.patch);
                    base
                }
                "replace" => input.patch,
                other => return Err(format!("지원하지 않는 mode `{other}`(merge 또는 replace).")),
            };
            let raw = serde_json::to_string_pretty(&next_value)
                .map_err(|e| format!("패치 직렬화 실패: {e}"))?;
            let validated = rules::parse_and_validate(&raw)?;
            if input.dry_run {
                return Ok(format!(
                    "검증 통과(dry_run — 저장하지 않음).\n{}",
                    serde_json::to_string_pretty(&validated).unwrap_or_default()
                ));
            }
            let backup = rules::save_validated(&path, &validated)?;
            tracing::info!(
                path = %path.display(),
                backup = ?backup,
                reason = ?input.reason,
                "updated inflation-rpg rules via tool"
            );
            Ok(format!(
                "규칙을 검증·저장하고 즉시 핫 리로드했습니다(백업: {}).\nscreen_rules={}, auto_dismiss={}, new_run_actions={}, extra_maps={}, extra_bosses={}",
                backup.as_deref().unwrap_or("없음(최초 생성)"),
                validated.screen_rules.len(),
                validated.auto_dismiss.len(),
                validated.new_run_actions.len(),
                validated.extra_maps.len(),
                validated.extra_bosses.len(),
            ))
        })
        .await
        {
            Ok(Ok(text)) => ToolOutput::text(text),
            Ok(Err(error)) => ToolOutput::error(error),
            Err(error) => ToolOutput::error(format!("규칙 패치 작업 실패: {error}")),
        }
    }
}

struct RulesRollbackTool {
    path: PathBuf,
}

#[derive(Deserialize)]
struct RulesRollbackInput {
    backup: Option<String>,
    #[serde(default)]
    reset_to_default: bool,
}

#[async_trait]
impl Tool for RulesRollbackTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_rules_rollback".into(),
            description: "외부 규칙 파일(`inflation-rpg-rules.json`)을 직전(또는 지정) 백업으로 되돌리거나, 기본값(오버라이드 없음)으로 초기화한다.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "backup": { "type": "string", "description": "복원할 백업 파일명(생략하면 가장 최근 백업)." },
                    "reset_to_default": { "type": "boolean", "description": "true면 현재 규칙을 백업하고 기본값(빈 오버라이드)으로 되돌린다." }
                },
                "additionalProperties": false
            }),
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Act
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        let input: RulesRollbackInput = match parse_input(input) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let path = self.path.clone();
        match tokio::task::spawn_blocking(move || -> Result<String, String> {
            if input.reset_to_default {
                let backup = rules::reset_to_default(&path)?;
                return Ok(format!(
                    "규칙을 기본값으로 초기화했습니다(이전 설정 백업: {}).",
                    backup.as_deref().unwrap_or("없음")
                ));
            }
            let restored = rules::rollback(&path, input.backup.as_deref())?;
            Ok(format!(
                "백업 `{restored}`으로 규칙을 복원하고 핫 리로드했습니다."
            ))
        })
        .await
        {
            Ok(Ok(text)) => ToolOutput::text(text),
            Ok(Err(error)) => ToolOutput::error(error),
            Err(error) => ToolOutput::error(format!("규칙 롤백 작업 실패: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_false_positive_boss_victory_on_other_map() {
        let b0 = nav::boss(0).unwrap();
        // 맵 4(LV 470)에서 보스 0(맵 1)로 가는 길 일반 몹 승리: 보스 격파가 아니다!
        assert!(!is_boss_victory(
            &b0,
            &BossBattleCheck {
                won: true,
                on_boss_map: false,
                saw_circle: false,
                before_bp: Some(17),
                after_bp: Some(16),
                after_is_map: true,
                after_has_circle: false,
                after_area: Some(470),
            },
        ));
        // 보스 0 실제 격파: BP +3 반환(17 → 19) 또는 마법진 소멸.
        assert!(is_boss_victory(
            &b0,
            &BossBattleCheck {
                won: true,
                on_boss_map: true,
                saw_circle: true,
                before_bp: Some(17),
                after_bp: Some(19),
                after_is_map: true,
                after_has_circle: false,
                after_area: Some(710),
            },
        ));
        // 보스 3(맵 6 → 맵 7 워프) 격파.
        let b3 = nav::boss(3).unwrap();
        assert!(is_boss_victory(
            &b3,
            &BossBattleCheck {
                won: true,
                on_boss_map: true,
                saw_circle: true,
                before_bp: Some(10),
                after_bp: Some(12),
                after_is_map: true,
                after_has_circle: false,
                after_area: Some(7000),
            },
        ));
    }

    #[test]
    fn external_screen_rule_overrides_and_falls_back() {
        let cfg = rules::parse_and_validate(
            r#"{
                "schema_version": 1,
                "screen_rules": [
                    { "screen": "Notice", "priority": 10, "any_keywords": ["신규팝업알림"] },
                    { "screen": "CharacterSelect", "priority": -5, "any_keywords": ["베이스레벨확인"] }
                ]
            }"#,
        )
        .unwrap();
        let high_lines = vec!["신규 팝업 알림".to_owned(), "현재 지도 정보".to_owned()];
        assert_eq!(parse::screen_with_rules(&high_lines, &cfg), Screen::Notice);

        let fallback_lines = vec!["베이스 레벨 확인".to_owned()];
        assert_eq!(
            parse::screen_with_rules(&fallback_lines, &cfg),
            Screen::CharacterSelect
        );
    }

    #[test]
    fn summarize_journal_extracts_summary_and_filters_stalls() {
        let raw = "\
목표: 맵 74 보스 28 처치(엔딩). 판마다 한 항목.
판 13 종료: BP 0, Lv 551, 1패, LV 1222에서 1패.
판 28 진행: 도구 오인으로 보스 1 보고됨(실제 미격파). Lv 974, BP 9, 맵 4 적정 LV 470.
판 28 종료: Lv 1207, BP 0, 보스 처치 0, 18250G. 구매 없음.
판 30 진행: 보스 0 격파. Lv 746, BP 7.
판 30 종료 후 진행 중단: 캐릭터 선택 화면에서 시간 초과.
판 30 종료 후 진행 중단: 재시도 실패.
판 34 종료: Lv 798, BP 0, 보스 0 격파, 총 31800G. 액세서리 3번 슬롯(30000G) 해금 후 EXP Gem 장착.
";
        let summary = summarize_journal(raw, 3);
        assert!(summary.contains("최근 판: 판 34"), "{summary}");
        assert!(summary.contains("최고 Lv: 1207"), "{summary}");
        assert!(summary.contains("격파 보스: [0]"), "{summary}");
        assert!(!summary.contains("보스: [0, 28]"), "{summary}");
        assert!(summary.contains("액세서리 3번 슬롯"), "{summary}");
        assert!(
            !summary.contains("캐릭터 선택 화면에서 시간 초과"),
            "{summary}"
        );
    }
}
