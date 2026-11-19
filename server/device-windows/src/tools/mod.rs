//! `windows` 툴셋. 동작 하나에 도구 하나를 둔다.

mod run;
mod spec;

use std::sync::Arc;

use async_trait::async_trait;
use domain::{
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput, Toolset},
};
use serde_json::Value;

use crate::desktop::WindowsDesktop;

const INSTRUCTIONS: &str = "\
- These tools drive the user's real Windows mouse and keyboard. Only touch windows and files the task needs.
- Observe with `windows_get_ui_tree` first. It lists the elements of a window as `[id] Type \"name\" ... @x,y` and costs far fewer tokens than a screenshot. Without `window` it reads the foreground window.
- Act on elements by `element_id` from the latest UI tree. Ids change with every new tree, so re-read the tree after the screen changes.
- The user may be using the computer at the same time. Actions run in the background where possible: elements are operated through UI Automation, and clicks, keys and text are sent to the window as messages without moving the cursor or changing focus. Each result says how the input was sent. Window messages can be ignored by some apps (browsers, Electron apps), so check the result, and retry with `foreground: true` only when nothing happened; that takes over the real mouse and keyboard. UWP apps such as Calculator and Settings ignore window messages, so prefer `element_id` there; coordinates and keys for them use the real mouse and keyboard.
- `window` takes a title substring or a handle from `windows_list_windows`. With `window`, `x`, `y` and `@x,y` are pixels of that window's screenshot, which shows the window even when other windows cover it. Without `window` they are pixels of a screenshot of the whole screen (all monitors side by side), which is scaled down a lot, so pass `window` to see and point precisely. Use the same `window` value for observing and acting so coordinates match.
- When you verify with the UI tree, pass `screenshot: false` to act tools. Use `windows_screenshot` when the tree is not enough: images, canvas, games, or an empty or failing tree.
- Start apps from the Run dialog: `windows_press_key` with `key: \"r\"`, `modifiers: [\"win\"]`, then `windows_type_text` with the program name (e.g. `notepad`) and `windows_press_key` `enter`.
- Pass `window` to `windows_type_text` and `windows_press_key` whenever you target a specific app; without it, keys go to the window in front, which the user may be using. Better still, pass the field's `element_id`: `windows_type_text` then replaces the field's text directly, and `windows_press_key` sends the key to that field.
- `windows_type_text` supports any language. Without `element_id`, click the field first. Use `windows_press_key` with `modifiers` for shortcuts such as ctrl+s.
- `windows_scroll` scrolls by wheel notches: positive `dy` scrolls down, positive `dx` scrolls right. Pass `element_id` of a list or document to scroll it through UI Automation.
- `windows_read_clipboard` returns the clipboard text. To read text the UI tree does not expose (e.g. a chat history drawn by a custom control), click inside it, press ctrl+a and ctrl+c, then read the clipboard. Pass `tail: true` to see the end of long text.
- If a UAC prompt, the lock screen or a window run as administrator blocks input, stop and ask the user to handle it.";

/// `windows` 툴셋을 만든다.
pub fn toolset(desktop: Arc<WindowsDesktop>) -> Toolset {
    let mut toolset = Toolset::new(
        "windows",
        "Windows",
        "Observe and operate Windows desktop apps with UI Automation and simulated input.",
    )
    .instructions(INSTRUCTIONS);
    for action in Action::ALL {
        toolset = toolset.with(WindowsTool {
            desktop: Arc::clone(&desktop),
            action,
        });
    }
    toolset
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    ListWindows,
    Screenshot,
    GetUiTree,
    Click,
    TypeText,
    PressKey,
    Scroll,
    ReadClipboard,
}

impl Action {
    const ALL: [Self; 8] = [
        Self::ListWindows,
        Self::Screenshot,
        Self::GetUiTree,
        Self::Click,
        Self::TypeText,
        Self::PressKey,
        Self::Scroll,
        Self::ReadClipboard,
    ];

    fn kind(self) -> ToolKind {
        match self {
            Self::ListWindows | Self::Screenshot | Self::GetUiTree | Self::ReadClipboard => {
                ToolKind::Observe
            }
            Self::Click | Self::TypeText | Self::PressKey | Self::Scroll => ToolKind::Act,
        }
    }
}

struct WindowsTool {
    desktop: Arc<WindowsDesktop>,
    action: Action,
}

#[async_trait]
impl Tool for WindowsTool {
    fn spec(&self) -> ToolSpec {
        spec::spec(self.action)
    }

    fn kind(&self) -> ToolKind {
        self.action.kind()
    }

    async fn call(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        run::run(&self.desktop, self.action, input)
            .await
            .unwrap_or_else(|error| error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_prefixed_unique_and_has_a_closed_schema() {
        let toolset = toolset(Arc::new(WindowsDesktop::default()));
        let specs: Vec<ToolSpec> = toolset.tools.iter().map(|tool| tool.spec()).collect();
        assert_eq!(specs.len(), Action::ALL.len());
        assert!(specs.iter().all(|spec| spec.name.starts_with("windows_")));
        assert!(
            specs
                .iter()
                .all(|spec| spec.input_schema["additionalProperties"] == false)
        );
        let mut names: Vec<&str> = specs.iter().map(|spec| spec.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), specs.len());
    }
}
