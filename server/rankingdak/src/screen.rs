//! UI 트리로 화면을 읽고 조작하는 작은 도우미.

use std::time::Duration;

use device_android::{AndroidDevice, Bounds, UiElement, UiSnapshot};
use domain::device::{Device, Point};
use tokio::time::Instant;

use crate::parse;

/// 화면에서 보이는 영역의 위·아래 경계. 이 밖에 걸친 요소는 누르기 전에 스크롤한다.
const VISIBLE_TOP: u32 = 300;
const POLL: Duration = Duration::from_millis(600);

/// 단계가 실패한 이유. 모델에 그대로 보여준다.
pub type StepError = String;

pub struct Screen<'a> {
    pub device: &'a AndroidDevice,
}

impl Screen<'_> {
    /// UI 트리를 읽는다. 모델이 `android_get_ui_tree`로 받은 요소 번호는 바꾸지 않는다.
    pub async fn snapshot(&self) -> Result<UiSnapshot, StepError> {
        self.device
            .read_ui_tree()
            .await
            .map_err(|error| error.to_string())
    }

    /// `at` 주변 평균 색(RGB).
    pub async fn color_at(&self, at: Point, radius: u32) -> Result<[u8; 3], StepError> {
        self.device
            .sample_color(at, radius)
            .await
            .map_err(|error| error.to_string())
    }

    /// 조건에 맞는 요소가 나올 때까지 UI 트리를 다시 읽는다.
    pub async fn wait_for(
        &self,
        what: &str,
        timeout: Duration,
        matches: impl Fn(&UiElement) -> bool,
    ) -> Result<(UiSnapshot, UiElement), StepError> {
        let started = Instant::now();
        loop {
            if let Ok(snapshot) = self.snapshot().await
                && let Some(element) = snapshot.elements.iter().find(|e| matches(e)).cloned()
            {
                return Ok((snapshot, element));
            }
            if started.elapsed() >= timeout {
                return Err(format!(
                    "{what} did not appear within {}s",
                    timeout.as_secs()
                ));
            }
            tokio::time::sleep(POLL).await;
        }
    }

    pub async fn tap(&self, element: &UiElement) -> Result<(), StepError> {
        self.tap_point(element.bounds.center()).await
    }

    pub async fn tap_point(&self, at: Point) -> Result<(), StepError> {
        self.device.tap(at).await.map_err(|error| error.to_string())
    }

    /// 내용을 위로 밀어 아래쪽을 보이게 한다.
    pub async fn scroll_down(&self, distance: u32) -> Result<(), StepError> {
        let (width, height) = self
            .device
            .size()
            .await
            .map_err(|error| error.to_string())?;
        let x = width / 2;
        let from = height * 3 / 4;
        let to = from.saturating_sub(distance.min(from.saturating_sub(VISIBLE_TOP)));
        self.device
            .swipe(Point { x, y: from }, Point { x, y: to }, 400)
            .await
            .map_err(|error| error.to_string())?;
        tokio::time::sleep(Duration::from_millis(700)).await;
        Ok(())
    }

    pub async fn sleep(&self, millis: u64) {
        tokio::time::sleep(Duration::from_millis(millis)).await;
    }
}

/// 화면 안에 다 보이는지(위쪽 머리 영역과 아래로 잘린 요소 제외).
pub fn fully_visible(bounds: Bounds, bottom_limit: u32) -> bool {
    bounds.top >= VISIBLE_TOP && bounds.bottom < bottom_limit && bounds.bottom > bounds.top
}

pub fn texts(snapshot: &UiSnapshot) -> Vec<&str> {
    snapshot
        .elements
        .iter()
        .flat_map(|e| [e.text.as_str(), e.description.as_str()])
        .filter(|text| !text.is_empty())
        .collect()
}

/// 글자(본문 또는 설명)가 정확히 `label`인 요소.
pub fn label_is(element: &UiElement, label: &str) -> bool {
    element.text.trim() == label || element.description.trim() == label
}

/// 글자에 `needle`이 들어 있는 요소(공백 무시).
pub fn label_contains(element: &UiElement, needle: &str) -> bool {
    parse::contains(&element.text, needle) || parse::contains(&element.description, needle)
}

pub fn label(element: &UiElement) -> &str {
    if element.text.is_empty() {
        &element.description
    } else {
        &element.text
    }
}
