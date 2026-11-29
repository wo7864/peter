//! 에이전트가 플레이하는 게임의 정보. 웹 UI 게임존이 쓴다.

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
}
