//! 조작 뒤 화면이 가라앉기를 기다렸다가 스크린샷을 붙이는 공통 흐름.

use std::{future::Future, time::Duration};

use domain::tool::ToolOutput;

/// 조작 뒤 화면이 바뀌어 가라앉기를 기다리는 시간.
pub const SETTLE: Duration = Duration::from_millis(500);

/// 행동 도구의 결과. 오류도 모델에게 돌려줄 `ToolOutput`이다.
pub type Outcome = Result<ToolOutput, ToolOutput>;

/// 행동 도구가 `screenshot` 인자(기본 `true`)에 따라 결과에 스크린샷을 붙이는 공통 흐름.
/// 붙이지 않으면 `message`만 돌려주고, 붙이면 [`SETTLE`]만큼 기다린 뒤 `shoot(message)`를 부른다.
pub async fn screenshot_after<F, Fut>(
    screenshot_after: Option<bool>,
    message: String,
    shoot: F,
) -> Outcome
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Outcome>,
{
    if !screenshot_after.unwrap_or(true) {
        return Ok(ToolOutput::text(message));
    }
    tokio::time::sleep(SETTLE).await;
    shoot(message).await
}
