//! 도구 이름, 설명, 입력 스키마.

use domain::provider::ToolSpec;
use serde_json::{Map, Value, json};

use super::Action;
use crate::keys::{MODIFIERS, NAMED_KEYS};

pub fn spec(action: Action) -> ToolSpec {
    let (name, description, properties, required): (&str, &str, Value, &[&str]) = match action {
        Action::ListWindows => (
            "windows_list_windows",
            "List visible top-level windows, front first, with handle, process, title, position and size.",
            json!({}),
            &[],
        ),
        Action::Screenshot => (
            "windows_screenshot",
            "Capture the whole screen (all monitors), or one window (brought to the front first). Coordinates for other windows tools are pixels of this image.",
            json!({ "window": window() }),
            &[],
        ),
        Action::GetUiTree => (
            "windows_get_ui_tree",
            "List the elements of a window (type, name, value, state, center) with numbered ids. Reads the foreground window when `window` is omitted. Cheaper and more precise than a screenshot.",
            json!({
                "window": window(),
                "max_depth": { "type": "integer", "minimum": 1, "maximum": 50, "description": "How deep to walk the tree. Default 25." }
            }),
            &[],
        ),
        Action::Click => (
            "windows_click",
            "Click an element from the latest UI tree (`element_id`) or a point (`x`, `y`). Elements are pressed through UI Automation when they support it; otherwise the click is sent to the window without moving the user's cursor.",
            json!({
                "window": window(), "element_id": element_id(),
                "x": coordinate("X"), "y": coordinate("Y"),
                "button": { "type": "string", "enum": ["left", "right", "middle"], "description": "Default left." },
                "double": { "type": "boolean", "description": "Double-click. Default false." },
                "screenshot": screenshot(), "foreground": foreground()
            }),
            &[],
        ),
        Action::TypeText => (
            "windows_type_text",
            "Type text into the focused control, or into `element_id`, whose whole text is replaced when it supports it. Any language works. Newlines press Enter.",
            json!({
                "window": window(), "element_id": element_id(), "text": { "type": "string" },
                "screenshot": screenshot(), "foreground": foreground()
            }),
            &["text"],
        ),
        Action::PressKey => (
            "windows_press_key",
            "Press a key, optionally with modifiers held (e.g. key `s` with modifiers [`ctrl`]). Goes to the focused control of `window`, or to `element_id`.",
            json!({
                "window": window(), "element_id": element_id(),
                "key": {
                    "type": "string",
                    "description": format!(
                        "A letter, a digit, f1-f24 or one of: {}.",
                        NAMED_KEYS.map(|(name, _)| name).join(", ")
                    )
                },
                "modifiers": { "type": "array", "items": { "type": "string", "enum": MODIFIERS } },
                "screenshot": screenshot(), "foreground": foreground()
            }),
            &["key"],
        ),
        Action::Scroll => (
            "windows_scroll",
            "Scroll an element from the latest UI tree (`element_id`) or the point (`x`, `y`) by wheel notches. Positive `dy` scrolls down, positive `dx` scrolls right.",
            json!({
                "window": window(), "element_id": element_id(),
                "x": coordinate("X"), "y": coordinate("Y"),
                "dx": notches("Horizontal wheel notches. Default 0."),
                "dy": notches("Vertical wheel notches. Default 0."),
                "screenshot": screenshot(), "foreground": foreground()
            }),
            &[],
        ),
        Action::ReadClipboard => (
            "windows_read_clipboard",
            "Read the text on the clipboard. Long text is cut and its full length reported.",
            json!({
                "tail": { "type": "boolean", "description": "Show the end of long text instead of the beginning. Default false." }
            }),
            &[],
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

fn window() -> Value {
    json!({ "type": "string", "description": "Window title substring or handle (e.g. 0x1a2b) from windows_list_windows. Coordinates are relative to its screenshot, which shows the window even when it is covered. Omit for the whole screen (all monitors)." })
}

fn foreground() -> Value {
    json!({ "type": "boolean", "description": "Use the real mouse and keyboard: brings the window to the front and moves the user's cursor. Only when the background action had no effect. Default false." })
}

fn element_id() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "Element id from the latest windows_get_ui_tree result. Use instead of x/y." })
}

fn coordinate(label: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "description": format!("{label} in screenshot image pixels.") })
}

fn notches(description: &str) -> Value {
    json!({ "type": "integer", "minimum": -50, "maximum": 50, "description": description })
}

fn screenshot() -> Value {
    json!({ "type": "boolean", "description": "Return a screenshot after the action. Default true." })
}
