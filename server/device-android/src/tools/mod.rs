//! `android` 툴셋. 동작 하나에 도구 하나를 둔다.

mod run;
mod spec;

use std::sync::Arc;

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset},
};
use serde_json::Value;

use crate::catalog::AndroidCatalog;

const INSTRUCTIONS: &str = "\
- 이미 아는 앱을 열 때는 지금 화면을 먼저 읽지 말고 바로 `android_launch_app`을 부른다.
- 화면 요소를 다루기 전에 `android_get_ui_tree`로 본다. 화면 요소를 `[id] Class \"text\" ... @x,y`로 보여 주며 스크린샷보다 토큰이 훨씬 적게 든다.
- 요소는 최근 UI 트리의 `element_id`로 다룬다. id는 트리마다 바뀌니 화면이 바뀌면 트리를 다시 읽는다.
- UI 트리로 확인할 때는 행동 도구에 `screenshot: false`를 준다. `android_screenshot`은 트리로 부족할 때만 쓴다: 이미지, 지도, 게임, 캔버스, 비었거나 실패한 트리.
- 무언가를 불러오는 행동 뒤에는 스크린샷으로 확인을 반복하지 말고 기대하는 글로 `android_wait_for`를 쓴다.
- `android_current_app`은 앞에 떠 있는 앱과 화면을 알려 준다.
- 좌표(`x`, `y`)는 기기 픽셀이 아니라 스크린샷 이미지 픽셀이다(UI 트리의 `@x,y`와 같은 기준).
- 런처를 눌러 들어가기보다 `android_launch_app`을 쓴다. 패키지 이름은 `android_list_apps`로 찾는다.
- 스크롤은 `android_swipe`로 한다: 아래로 내리려면 화면 아래쪽에서 위쪽으로 민다.
- `android_type_text`는 포커스된 칸에 친다. 칸을 먼저 누른다.
- 기기가 하나면 `device`를 생략한다.";

/// `android` 툴셋을 만든다.
pub fn toolset(catalog: Arc<AndroidCatalog>) -> Toolset {
    let mut toolset = Toolset::new(
        "android",
        "안드로이드",
        "adb로 안드로이드 에뮬레이터를 보고 조작한다.",
    )
    .instructions(INSTRUCTIONS);
    for action in Action::ALL {
        toolset = toolset.with(AndroidTool {
            catalog: Arc::clone(&catalog),
            action,
        });
    }
    toolset
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    ListDevices,
    Screenshot,
    GetUiTree,
    WaitFor,
    CurrentApp,
    ListApps,
    Tap,
    LongPress,
    Swipe,
    TypeText,
    PressKey,
    LaunchApp,
}

impl Action {
    const ALL: [Self; 12] = [
        Self::ListDevices,
        Self::Screenshot,
        Self::GetUiTree,
        Self::WaitFor,
        Self::CurrentApp,
        Self::ListApps,
        Self::Tap,
        Self::LongPress,
        Self::Swipe,
        Self::TypeText,
        Self::PressKey,
        Self::LaunchApp,
    ];

    fn kind(self) -> ToolKind {
        match self {
            Self::ListDevices
            | Self::Screenshot
            | Self::GetUiTree
            | Self::WaitFor
            | Self::CurrentApp
            | Self::ListApps => ToolKind::Observe,
            Self::Tap
            | Self::LongPress
            | Self::Swipe
            | Self::TypeText
            | Self::PressKey
            | Self::LaunchApp => ToolKind::Act,
        }
    }
}

struct AndroidTool {
    catalog: Arc<AndroidCatalog>,
    action: Action,
}

#[async_trait]
impl Tool for AndroidTool {
    fn spec(&self) -> ToolSpec {
        spec::spec(self.action)
    }

    fn kind(&self) -> ToolKind {
        self.action.kind()
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        run::run(&self.catalog, self.action, input)
            .await
            .unwrap_or_else(|error| error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdk::AndroidSdk;

    #[test]
    fn every_tool_is_prefixed_and_unique() {
        let toolset = toolset(Arc::new(AndroidCatalog::new(AndroidSdk::locate())));
        let names: Vec<String> = toolset.tools.iter().map(|tool| tool.spec().name).collect();
        assert_eq!(names.len(), Action::ALL.len());
        assert!(names.iter().all(|name| name.starts_with("android_")));
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len());
    }
}
