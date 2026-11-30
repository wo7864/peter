//! 에이전트가 플레이하는 게임의 정보. 웹 UI 게임존이 쓴다.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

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
