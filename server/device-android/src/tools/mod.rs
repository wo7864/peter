//! `android` 툴셋. 동작 하나에 도구 하나를 둔다.

mod run;
mod spec;

use std::sync::Arc;

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolKind, ToolOutput, Toolset},
};
use serde_json::Value;

use crate::catalog::AndroidCatalog;

const INSTRUCTIONS: &str = "\
- Start by calling `android_screenshot` to see the current screen. Act tools return a fresh screenshot after the action; check it before the next step.
- Coordinates (`x`, `y`) are pixels of the most recent screenshot image, not device pixels. Aim at the center of the element.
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
    ListApps,
    Tap,
    LongPress,
    Swipe,
    TypeText,
    PressKey,
    LaunchApp,
}

impl Action {
    const ALL: [Self; 9] = [
        Self::ListDevices,
        Self::Screenshot,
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
            Self::ListDevices | Self::Screenshot | Self::ListApps => ToolKind::Observe,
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

    async fn call(&self, input: Value) -> ToolOutput {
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
