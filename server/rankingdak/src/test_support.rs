//! 테스트용 UI 요소 만들기.

use device_android::{Bounds, UiElement};

pub fn element(text: &str, clickable: bool, [left, top, right, bottom]: [u32; 4]) -> UiElement {
    UiElement {
        id: 0,
        depth: 0,
        class: "View".into(),
        text: text.into(),
        description: String::new(),
        resource_id: String::new(),
        bounds: Bounds {
            left,
            top,
            right,
            bottom,
        },
        clickable,
        long_clickable: false,
        scrollable: false,
        checkable: false,
        checked: false,
        editable: false,
        focused: false,
        selected: false,
        enabled: true,
    }
}
