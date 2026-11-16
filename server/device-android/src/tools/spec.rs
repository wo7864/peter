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
            "Tap a point on the screen.",
            json!({ "device": device(), "x": coordinate("X"), "y": coordinate("Y"), "screenshot": screenshot() }),
            &["x", "y"],
        ),
        Action::LongPress => (
            "android_long_press",
            "Touch and hold a point on the screen.",
            json!({
                "device": device(), "x": coordinate("X"), "y": coordinate("Y"),
                "duration_ms": duration("Hold time. Default 800."), "screenshot": screenshot()
            }),
            &["x", "y"],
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

fn coordinate(label: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "description": format!("{label} in screenshot image pixels.") })
}

fn duration(description: &str) -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": 10000, "description": description })
}

fn screenshot() -> Value {
    json!({ "type": "boolean", "description": "Return a screenshot after the action. Default true." })
}
