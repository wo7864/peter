//! 도구 이름, 설명, 입력 스키마.

use domain::provider::ToolSpec;
use serde_json::{Map, Value, json};

use super::Action;
use crate::command::KEYS;

pub fn spec(action: Action) -> ToolSpec {
    let (name, description, properties, required): (&str, &str, Value, &[&str]) = match action {
        Action::ListDevices => (
            "android_list_devices",
            "List Android devices known to adb with their state (device, offline, unauthorized).",
            json!({}),
            &[],
        ),
        Action::Screenshot => (
            "android_screenshot",
            "Capture the current screen. Coordinates for other android tools are pixels of this image.",
            json!({ "device": device() }),
            &[],
        ),
        Action::GetUiTree => (
            "android_get_ui_tree",
            "List the elements on screen (text, description, resource id, state, center) with numbered ids. Cheaper and more precise than a screenshot.",
            json!({ "device": device() }),
            &[],
        ),
        Action::WaitFor => (
            "android_wait_for",
            "Wait until an element whose text, description or resource id contains `text` appears (or disappears with `gone: true`). Returns the matching elements from a fresh UI tree.",
            json!({
                "device": device(),
                "text": { "type": "string", "description": "Case-insensitive text to look for." },
                "gone": { "type": "boolean", "description": "Wait for it to disappear instead. Default false." },
                "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 30000, "description": "Default 10000." }
            }),
            &["text"],
        ),
        Action::CurrentApp => (
            "android_current_app",
            "Show the foreground app as package/activity.",
            json!({ "device": device() }),
            &[],
        ),
        Action::ListApps => (
            "android_list_apps",
            "List installed app package names. By default only user-installed apps.",
            json!({
                "device": device(),
                "filter": { "type": "string", "description": "Only packages containing this text (case-insensitive)." },
                "include_system": { "type": "boolean", "description": "Include system apps. Default false." }
            }),
            &[],
        ),
        Action::Tap => (
            "android_tap",
            "Tap an element from the latest UI tree (`element_id`) or a point (`x`, `y`).",
            json!({
                "device": device(), "element_id": element_id(),
                "x": coordinate("X"), "y": coordinate("Y"), "screenshot": screenshot()
            }),
            &[],
        ),
        Action::LongPress => (
            "android_long_press",
            "Touch and hold an element from the latest UI tree (`element_id`) or a point (`x`, `y`).",
            json!({
                "device": device(), "element_id": element_id(),
                "x": coordinate("X"), "y": coordinate("Y"),
                "duration_ms": duration("Hold time. Default 800."), "screenshot": screenshot()
            }),
            &[],
        ),
        Action::Swipe => (
            "android_swipe",
            "Swipe from one point to another. Use it to scroll: swipe up to scroll down.",
            json!({
                "device": device(),
                "x1": coordinate("Start x"), "y1": coordinate("Start y"),
                "x2": coordinate("End x"), "y2": coordinate("End y"),
                "duration_ms": duration("Swipe time. Default 300."), "screenshot": screenshot()
            }),
            &["x1", "y1", "x2", "y2"],
        ),
        Action::TypeText => (
            "android_type_text",
            "Type text into the focused input field. Newlines press Enter.",
            json!({ "device": device(), "text": { "type": "string" }, "screenshot": screenshot() }),
            &["text"],
        ),
        Action::PressKey => (
            "android_press_key",
            "Press a hardware or navigation key.",
            json!({
                "device": device(),
                "key": { "type": "string", "enum": KEYS.iter().map(|(name, _)| *name).collect::<Vec<_>>() },
                "screenshot": screenshot()
            }),
            &["key"],
        ),
        Action::LaunchApp => (
            "android_launch_app",
            "Launch an app by package name (e.g. com.android.settings).",
            json!({ "device": device(), "package": { "type": "string" }, "screenshot": screenshot() }),
            &["package"],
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

fn device() -> Value {
    json!({ "type": "string", "description": "Device serial. Omit when only one device is connected." })
}

fn element_id() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "Element id from the latest android_get_ui_tree or android_wait_for result. Use instead of x/y." })
}

fn coordinate(label: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "description": format!("{label} in screenshot image pixels.") })
}

fn duration(description: &str) -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": 10000, "description": description })
}

fn screenshot() -> Value {
    json!({ "type": "boolean", "description": "Return a screenshot after the action. Default true." })
}
