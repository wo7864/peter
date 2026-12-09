//! 도구 이름, 설명, 입력 스키마.

use domain::provider::ToolSpec;
use serde_json::{Map, Value, json};

use super::Action;
use crate::keys::{self, MODIFIERS};

pub fn spec(action: Action) -> ToolSpec {
    let (name, description, properties, required): (&str, &str, Value, &[&str]) = match action {
        Action::ListTabs => (
            "browser_list_tabs",
            "List open tabs with their number, title and URL, marking the current tab.",
            json!({}),
            &[],
        ),
        Action::Screenshot => (
            "browser_screenshot",
            "Capture the current viewport. Coordinates for other browser tools are pixels of this image.",
            json!({ "tab": tab() }),
            &[],
        ),
        Action::GetPageTree => (
            "browser_get_page_tree",
            "List page elements (role, name, value, state, center) with numbered ids. The first line has the URL and title. Cheaper and more precise than a screenshot.",
            json!({
                "tab": tab(),
                "max_elements": { "type": "integer", "minimum": 1, "maximum": 2000, "description": "Maximum elements to list. Default 300." },
                "start": { "type": "integer", "minimum": 1, "description": "Element id to start listing from. Default 1. To read further down the same page, pass exactly the `start` from the previous tree's last line instead of a larger `max_elements`; a larger value skips unread elements." }
            }),
            &[],
        ),
        Action::WaitFor => (
            "browser_wait_for",
            "Wait until an element whose name or value contains `text` appears in the page tree (or disappears with `gone: true`). Returns the matching elements from a fresh page tree.",
            json!({
                "tab": tab(),
                "text": { "type": "string", "description": "Case-insensitive text to look for." },
                "gone": { "type": "boolean", "description": "Wait for it to disappear instead. Default false." },
                "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 30000, "description": "Default 10000." }
            }),
            &["text"],
        ),
        Action::Navigate => (
            "browser_navigate",
            "Open a URL, or go back, forward or reload, and wait for the page to load (up to 10 s).",
            json!({
                "tab": tab(),
                "url": { "type": "string", "description": "URL to open. `https://` is added when the scheme is missing." },
                "action": { "type": "string", "enum": ["back", "forward", "reload"], "description": "Use instead of `url`." },
                "screenshot": screenshot()
            }),
            &[],
        ),
        Action::NewTab => (
            "browser_new_tab",
            "Open a new tab (optionally at `url`) and make it the current tab.",
            json!({ "url": { "type": "string" }, "screenshot": screenshot() }),
            &[],
        ),
        Action::SwitchTab => (
            "browser_switch_tab",
            "Make another tab the current tab.",
            json!({ "tab": tab_required(), "screenshot": screenshot() }),
            &["tab"],
        ),
        Action::CloseTab => (
            "browser_close_tab",
            "Close a tab. When it was the current tab, another tab becomes current.",
            json!({ "tab": tab_required(), "screenshot": screenshot() }),
            &["tab"],
        ),
        Action::Click => (
            "browser_click",
            "Click an element from the latest page tree (`element_id`) or a point (`x`, `y`).",
            json!({
                "tab": tab(), "element_id": element_id(),
                "x": coordinate("X"), "y": coordinate("Y"),
                "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "Default left." },
                "double": { "type": "boolean", "description": "Double-click. Default false." },
                "screenshot": screenshot()
            }),
            &[],
        ),
        Action::TypeText => (
            "browser_type_text",
            "Type text into the focused field, or into `element_id` after clicking it. Any language works.",
            json!({
                "tab": tab(), "text": { "type": "string" }, "element_id": element_id(),
                "submit": { "type": "boolean", "description": "Press Enter after typing. Default false." },
                "screenshot": screenshot()
            }),
            &["text"],
        ),
        Action::PressKey => (
            "browser_press_key",
            "Press a key, optionally with modifiers (e.g. key `a` with modifiers [\"ctrl\"]).",
            json!({
                "tab": tab(),
                "key": { "type": "string", "description": format!("One of {}, or a single letter or digit.", keys::names().join(", ")) },
                "modifiers": {
                    "type": "array",
                    "items": { "type": "string", "enum": MODIFIERS.iter().map(|(name, _)| *name).collect::<Vec<_>>() }
                },
                "screenshot": screenshot()
            }),
            &["key"],
        ),
        Action::Scroll => (
            "browser_scroll",
            "Scroll with the mouse wheel over a point, an element, or the viewport center. Positive `dy` scrolls down.",
            json!({
                "tab": tab(),
                "dx": { "type": "integer", "description": "Horizontal pixels. Default 0." },
                "dy": { "type": "integer", "description": "Vertical pixels, e.g. 600 for about one screen down." },
                "x": coordinate("X"), "y": coordinate("Y"), "element_id": element_id(),
                "screenshot": screenshot()
            }),
            &[],
        ),
        Action::HandleDialog => (
            "browser_handle_dialog",
            "Accept or dismiss the open alert, confirm or prompt dialog.",
            json!({
                "accept": { "type": "boolean" },
                "text": { "type": "string", "description": "Answer for a prompt dialog." },
                "screenshot": screenshot()
            }),
            &["accept"],
        ),
        Action::Console => (
            "browser_console",
            "Read the page's console messages and uncaught errors, newest last.",
            json!({
                "tab": tab(),
                "pattern": { "type": "string", "description": "Only messages containing this text (case-insensitive)." }
            }),
            &[],
        ),
        Action::Network => (
            "browser_network",
            "List the tab's recent network requests with status, or return one response body with `request_id`.",
            json!({
                "tab": tab(),
                "pattern": { "type": "string", "description": "Only URLs containing this text (case-insensitive)." },
                "request_id": { "type": "string", "description": "Id in brackets from a previous list. Returns that response body." }
            }),
            &[],
        ),
        Action::Evaluate => (
            "browser_evaluate",
            "Run JavaScript in the page and return the value of the last expression as JSON. Top-level `await` works.",
            json!({ "tab": tab(), "expression": { "type": "string" } }),
            &["expression"],
        ),
    };
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema: object(properties, required),
    }
}

fn object(properties: Value, required: &[&str]) -> Value {
    let mut schema = Map::new();
    schema.insert("type".into(), "object".into());
    schema.insert("properties".into(), properties);
    if !required.is_empty() {
        schema.insert("required".into(), json!(required));
    }
    schema.insert("additionalProperties".into(), false.into());
    Value::Object(schema)
}

fn tab() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "Tab number from browser_list_tabs. Omit for the current tab; passing it makes that tab current." })
}

fn tab_required() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "Tab number from browser_list_tabs." })
}

fn element_id() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "Element id from the latest browser_get_page_tree or browser_wait_for result. Use instead of x/y." })
}

fn coordinate(label: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "description": format!("{label} in screenshot image pixels.") })
}

fn screenshot() -> Value {
    json!({ "type": "boolean", "description": "Return a screenshot after the action. Default true." })
}
