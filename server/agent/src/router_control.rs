//! 라우터의 역할(생각·코딩)이 쓰는 모델을 실행 중에 바꾸는 포트. 선택은 저장되어 재시작 뒤에도 남는다.

use serde::Serialize;

/// 고를 수 있는 모델 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoleOption {
    /// `claude:claude-opus-5-5`처럼 CLI와 모델을 합친 값.
    pub id: String,
    /// 화면에 보일 이름.
    pub label: String,
}

/// 지금 고른 모델과 고를 수 있는 모델.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouterRoles {
    /// 생각·계획(오케스트레이터) 역할이 쓰는 모델의 `id`.
    pub think: String,
    /// 코딩·가벼운 일 역할이 쓰는 모델의 `id`.
    pub code: String,
    pub options: Vec<RoleOption>,
}

pub trait RouterControl: Send + Sync {
    fn roles(&self) -> RouterRoles;

    /// `role`(`think`|`code`)의 모델을 `id`로 바꾼다. 다음 턴부터 적용된다.
    fn select(&self, role: &str, id: &str) -> Result<RouterRoles, String>;
}
