//! 에이전트가 플레이하는 게임의 정보. 웹 UI 게임존이 쓴다.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::{
    ids::SessionId,
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};

/// 게임존 세션의 백엔드 이름(`SessionMeta::backend`). 라우터 설정과 상관없이 늘 Gemini(agy)로 돈다.
pub const GAME_BACKEND: &str = "game";

/// 지시문이 Inflation RPG 일을 시키는지. 이런 예약은 게임존 세션으로만 돌린다.
pub fn is_inflation_rpg_work(text: &str) -> bool {
    let text = text.to_lowercase();
    [
        "irpg_",
        "inflation-rpg",
        "inflation_rpg",
        "inflation rpg",
        "inflationrpg",
        "인플레이션 rpg",
        "인플레이션rpg",
        "air.infurerpgkuesuto",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// 부른 대화가 게임존 세션인지 확인한다.
pub type GameGate = Arc<dyn Fn(Option<&SessionId>) -> bool + Send + Sync>;

/// 게임존 세션이 아니면 실행을 거절하는 도구로 감싼다.
pub fn game_only(tool: Arc<dyn Tool>, gate: GameGate) -> Arc<dyn Tool> {
    Arc::new(GameOnly { tool, gate })
}

struct GameOnly {
    tool: Arc<dyn Tool>,
    gate: GameGate,
}

#[async_trait]
impl Tool for GameOnly {
    fn spec(&self) -> ToolSpec {
        self.tool.spec()
    }

    fn kind(&self) -> ToolKind {
        self.tool.kind()
    }

    async fn call(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutput {
        if !(self.gate)(ctx.session_id) {
            return ToolOutput::error(
                "Inflation RPG는 게임존 세션에서만 실행할 수 있습니다. 여기서는 실행하지 말고, 다른 스레드에 맡기지도 말고, 사용자에게 게임존에서 시작하라고 알리세요.",
            );
        }
        self.tool.call(input, ctx).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GameInfo {
    /// 주소에 쓰는 식별자(예: `inflation-rpg`).
    pub id: String,
    pub name: String,
    /// 어디서 도는지(예: `안드로이드 · air.infurerpgkuesuto`).
    pub platform: String,
    /// 최종 목표(엔딩 조건).
    pub goal: String,
    /// 이 게임을 다루는 툴셋 id.
    pub toolset: String,
    /// 이 게임 플레이북 이름의 접두사(예: `inflation-rpg-`).
    pub playbook_prefix: String,
    /// 엔딩까지 거칠 단계(공략 순서). 진행 기록에 표시 글이 있으면 이룬 것으로 본다.
    pub milestones: Vec<Milestone>,
}

/// 엔딩 체크리스트의 한 단계.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Milestone {
    pub title: String,
    /// 위치·보상 같은 한 줄 설명.
    pub detail: String,
    /// 진행 기록에 이 중 하나가 있으면 이룬 것이다(공백 무시, 예: `보스0격파`).
    pub marks: Vec<String>,
}

/// 게임 화면에서 읽은 지금 상태. 에이전트 없이 게임존 개요에 보여 준다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GameStatus {
    /// 화면 종류(예: `지도`, `전투`, `게임 오버`).
    pub screen: String,
    #[ts(type = "number | null")]
    pub level: Option<u64>,
    #[ts(type = "number | null")]
    pub battle_points: Option<u64>,
    #[ts(type = "number | null")]
    pub money: Option<u64>,
    /// 지금 지역의 적정 레벨.
    #[ts(type = "number | null")]
    pub area_level: Option<u64>,
    /// 지역 보너스 글(없으면 빈 문자열).
    pub bonus: String,
    /// 내 레벨보다 훨씬 높은 지역인지.
    pub warning: bool,
    /// 에이전트가 `irpg_status`로 받는 것과 같은 글.
    pub summary: String,
    /// 읽은 시각(Unix 밀리초).
    #[ts(type = "number")]
    pub read_at: u64,
    /// 레벨·BP·돈·적정 LV을 지금 화면에서 읽었는지. 아니면 `hud_read_at`에 읽은 마지막 값이다.
    pub hud_live: bool,
    /// 레벨·BP·돈·적정 LV을 읽은 시각(Unix 밀리초). 서버가 켜진 뒤 한 번도 못 읽었으면 없다.
    #[ts(type = "number | null")]
    pub hud_read_at: Option<u64>,
}

/// 게임 화면을 읽어 지금 상태를 알려 주는 포트. 게임 툴셋이 구현한다.
#[async_trait]
pub trait GameStatusSource: Send + Sync {
    /// 실패하면 사람이 읽을 이유.
    async fn status(&self) -> Result<GameStatus, String>;
}

/// 감독관의 지금 방향(전략 메모)을 누가 마지막으로 고쳤는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StrategySource {
    /// 감독관(플레이 세션·자기개선)이 스스로 고쳤다.
    Supervisor,
    /// 사용자가 감독관과 대화해서 확정했다.
    User,
}

/// 전략 메모 옆에 두는 정보(`<메모>.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StrategyMeta {
    pub source: StrategySource,
    #[ts(type = "number")]
    pub updated_at: u64,
}

/// 진행 기록 파일 옆의 전략 메모(감독관의 지금 방향) 경로.
pub fn strategy_path(journal: &std::path::Path) -> std::path::PathBuf {
    journal.with_file_name("inflation-rpg-strategy.md")
}

/// 전략 메모 정보 파일 경로.
pub fn strategy_meta_path(strategy: &std::path::Path) -> std::path::PathBuf {
    strategy.with_extension("json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_inflation_rpg_work() {
        assert!(is_inflation_rpg_work("인플레이션 RPG 진행"));
        assert!(is_inflation_rpg_work("`irpg_journal`부터 읽어"));
        assert!(!is_inflation_rpg_work("추노 키우기 보상 받아줘"));
    }
}
