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
- To open a known app, call `android_launch_app` directly; do not read the current screen first.
- Observe with `android_get_ui_tree` before acting on on-screen elements. It lists on-screen elements as `[id] Class \"text\" ... @x,y` and costs far fewer tokens than a screenshot.
- Act on elements by `element_id` from the latest UI tree. Ids change with every new tree, so re-read the tree after the screen changes.
- When you verify with the UI tree, pass `screenshot: false` to act tools. Use `android_screenshot` only when the tree is not enough: images, maps, games, canvas views, or an empty or failing tree.
- After an action that loads something, use `android_wait_for` with text you expect instead of polling with screenshots.
- `android_current_app` tells you which app and screen is in front.
- Coordinates (`x`, `y`) are pixels of the screenshot image (the same space as `@x,y` in the UI tree), not device pixels.
- Prefer `android_launch_app` over tapping through the launcher. Use `android_list_apps` to find package names.
- Scroll with `android_swipe`: to scroll down, swipe from the lower part of the screen to the upper part.
- `android_type_text` types into the focused field; tap the field first.
- Omit `device` when only one device is connected.";

/// `android` 툴셋을 만든다.
pub fn toolset(catalog: Arc<AndroidCatalog>) -> Toolset {
    let mut toolset = Toolset::new(
        "android",
        "Android",
        "Observe and operate Android emulators through adb.",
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
