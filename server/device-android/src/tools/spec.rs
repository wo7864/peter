//! 도구 이름, 설명, 입력 스키마.

use domain::provider::ToolSpec;
use serde_json::{Map, Value, json};

use super::Action;
use crate::command::KEYS;

pub fn spec(action: Action) -> ToolSpec {
    let (name, description, properties, required): (&str, &str, Value, &[&str]) = match action {
        Action::ListDevices => (
            "android_list_devices",
            "adb가 아는 안드로이드 기기와 상태(device, offline, unauthorized)를 보여 준다.",
            json!({}),
            &[],
        ),
        Action::Screenshot => (
            "android_screenshot",
            "지금 화면을 찍는다. 다른 android 도구의 좌표는 이 이미지의 픽셀이다.",
            json!({ "device": device() }),
            &[],
        ),
        Action::GetUiTree => (
            "android_get_ui_tree",
            "화면 요소(글, 설명, 리소스 id, 상태, 가운데 좌표)를 번호와 함께 보여 준다. 스크린샷보다 싸고 정확하다.",
            json!({ "device": device() }),
            &[],
        ),
        Action::WaitFor => (
            "android_wait_for",
            "글·설명·리소스 id에 `text`가 들어간 요소가 나타날 때까지(`gone: true`면 사라질 때까지) 기다린다. 새 UI 트리에서 맞는 요소를 돌려준다.",
            json!({
                "device": device(),
                "text": { "type": "string", "description": "찾을 글(대소문자 무시)." },
                "gone": { "type": "boolean", "description": "대신 사라질 때까지 기다린다. 기본 false." },
                "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 30000, "description": "기본 10000." }
            }),
            &["text"],
        ),
        Action::CurrentApp => (
            "android_current_app",
            "앞에 떠 있는 앱을 패키지/액티비티로 보여 준다.",
            json!({ "device": device() }),
            &[],
        ),
        Action::ListApps => (
            "android_list_apps",
            "설치된 앱 패키지 이름을 보여 준다. 기본은 사용자가 설치한 앱만.",
            json!({
                "device": device(),
                "filter": { "type": "string", "description": "이 글이 들어간 패키지만(대소문자 무시)." },
                "include_system": { "type": "boolean", "description": "시스템 앱도 포함. 기본 false." }
            }),
            &[],
        ),
        Action::Tap => (
            "android_tap",
            "최근 UI 트리의 요소(`element_id`)나 한 점(`x`, `y`)을 누른다.",
            json!({
                "device": device(), "element_id": element_id(),
                "x": coordinate("X"), "y": coordinate("Y"), "screenshot": screenshot()
            }),
            &[],
        ),
        Action::LongPress => (
            "android_long_press",
            "최근 UI 트리의 요소(`element_id`)나 한 점(`x`, `y`)을 길게 누른다.",
            json!({
                "device": device(), "element_id": element_id(),
                "x": coordinate("X"), "y": coordinate("Y"),
                "duration_ms": duration("누르는 시간. 기본 800."), "screenshot": screenshot()
            }),
            &[],
        ),
        Action::Swipe => (
            "android_swipe",
            "한 점에서 다른 점으로 민다. 스크롤에 쓴다: 아래로 내리려면 위로 민다.",
            json!({
                "device": device(),
                "x1": coordinate("시작 x"), "y1": coordinate("시작 y"),
                "x2": coordinate("끝 x"), "y2": coordinate("끝 y"),
                "duration_ms": duration("미는 시간. 기본 300."), "screenshot": screenshot()
            }),
            &["x1", "y1", "x2", "y2"],
        ),
        Action::TypeText => (
            "android_type_text",
            "포커스된 입력칸에 글을 친다. 줄바꿈은 Enter다.",
            json!({ "device": device(), "text": { "type": "string" }, "screenshot": screenshot() }),
            &["text"],
        ),
        Action::PressKey => (
            "android_press_key",
            "하드웨어·내비게이션 키를 누른다.",
            json!({
                "device": device(),
                "key": { "type": "string", "enum": KEYS.iter().map(|(name, _)| *name).collect::<Vec<_>>() },
                "screenshot": screenshot()
            }),
            &["key"],
        ),
        Action::LaunchApp => (
            "android_launch_app",
            "패키지 이름으로 앱을 실행한다(예: com.android.settings).",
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
    json!({ "type": "string", "description": "기기 시리얼. 기기가 하나면 생략한다." })
}

fn element_id() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "최근 android_get_ui_tree나 android_wait_for 결과의 요소 id. x/y 대신 쓴다." })
}

fn coordinate(label: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "description": format!("{label}(스크린샷 이미지 픽셀).") })
}

fn duration(description: &str) -> Value {
    json!({ "type": "integer", "minimum": 1, "maximum": 10000, "description": description })
}

fn screenshot() -> Value {
    json!({ "type": "boolean", "description": "행동 뒤 스크린샷을 돌려준다. 기본 true." })
}
