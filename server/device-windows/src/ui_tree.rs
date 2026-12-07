//! UI Automation 트리의 공통 포맷과 텍스트 표현. Win32를 부르지 않는 순수 함수만 둔다.

use crate::geometry::Rect;

/// 요소 이름·값을 보여줄 최대 글자 수.
const MAX_TEXT: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiElement {
    /// 1부터 매기는 번호. 트리를 읽을 때마다 새로 매긴다.
    pub id: usize,
    /// 목록에 남긴 조상 수(들여쓰기 깊이).
    pub depth: usize,
    pub control_type: String,
    pub name: String,
    pub automation_id: String,
    pub value: String,
    pub bounds: Option<Rect>,
    pub enabled: bool,
    pub focused: bool,
    pub editable: bool,
    /// 토글 상태(체크박스 등). 토글할 수 없으면 `None`.
    pub toggled: Option<bool>,
    pub invokable: bool,
}

impl UiElement {
    /// 목록에 보여줄 만한 요소인지: 글자가 있거나 조작할 수 있어야 한다.
    pub fn is_interesting(&self) -> bool {
        !self.name.trim().is_empty()
            || !self.value.trim().is_empty()
            || self.invokable
            || self.editable
            || self.toggled.is_some()
    }
}

/// 마지막으로 읽은 트리.
#[derive(Debug, Clone, Default)]
pub struct UiSnapshot {
    /// 트리를 읽은 창의 핸들.
    pub window: isize,
    pub window_title: String,
    pub elements: Vec<UiElement>,
    /// 깊이 제한이나 개수 제한으로 잘렸는지.
    pub truncated: bool,
}

impl UiSnapshot {
    pub fn element(&self, id: usize) -> Option<&UiElement> {
        id.checked_sub(1).and_then(|index| self.elements.get(index))
    }
}

/// UIA 컨트롤 형식 id(`UIA_*ControlTypeId`)의 이름.
pub fn control_type_name(id: i32) -> String {
    const NAMES: [&str; 41] = [
        "Button",
        "Calendar",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "Image",
        "ListItem",
        "List",
        "Menu",
        "MenuBar",
        "MenuItem",
        "ProgressBar",
        "RadioButton",
        "ScrollBar",
        "Slider",
        "Spinner",
        "StatusBar",
        "Tab",
        "TabItem",
        "Text",
        "ToolBar",
        "ToolTip",
        "Tree",
        "TreeItem",
        "Custom",
        "Group",
        "Thumb",
        "DataGrid",
        "DataItem",
        "Document",
        "SplitButton",
        "Window",
        "Pane",
        "Header",
        "HeaderItem",
        "Table",
        "TitleBar",
        "Separator",
        "SemanticZoom",
        "AppBar",
    ];
    id.checked_sub(50000)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| NAMES.get(index))
        .map_or_else(|| format!("Control{id}"), |name| (*name).to_owned())
}

/// 한 줄 표현: `[id] 형식 "이름" value="값" id=자동화id (상태) @x,y`.
/// `to_image`는 화면 좌표를 스크린샷 이미지 좌표로 바꾸고, 영역 밖이면 `None`을 돌려준다.
pub fn format_element(
    element: &UiElement,
    to_image: impl Fn(i32, i32) -> Option<(u32, u32)>,
) -> String {
    let mut line = format!(
        "{}[{}] {}",
        "  ".repeat(element.depth),
        element.id,
        element.control_type
    );
    if !element.name.trim().is_empty() {
        line.push_str(&format!(" \"{}\"", shorten(&element.name)));
    }
    if !element.value.is_empty() && element.value != element.name {
        line.push_str(&format!(" value=\"{}\"", shorten(&element.value)));
    }
    if !element.automation_id.is_empty() && !is_generated_id(&element.automation_id) {
        line.push_str(&format!(" id={}", shorten(&element.automation_id)));
    }
    let flags = [
        (element.editable, "editable"),
        (element.toggled == Some(true), "checked"),
        (element.toggled == Some(false), "unchecked"),
        (element.focused, "focused"),
        (!element.enabled, "disabled"),
    ];
    let flags: Vec<&str> = flags
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .collect();
    if !flags.is_empty() {
        line.push_str(&format!(" ({})", flags.join(", ")));
    }
    match element.bounds.map(Rect::center) {
        Some((x, y)) => match to_image(x, y) {
            Some((x, y)) => line.push_str(&format!(" @{x},{y}")),
            None => line.push_str(" @outside"),
        },
        None => line.push_str(" @none"),
    }
    line
}

/// 숫자로만 된 자동화 id(Win32 컨트롤 id 등)는 모델에 쓸모가 없어 숨긴다.
fn is_generated_id(id: &str) -> bool {
    id.chars().all(|c| c.is_ascii_digit())
}

fn shorten(text: &str) -> String {
    let single_line = text.replace(['\n', '\r'], " ");
    if single_line.chars().count() <= MAX_TEXT {
        return single_line;
    }
    let cut: String = single_line.chars().take(MAX_TEXT).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button() -> UiElement {
        UiElement {
            id: 3,
            depth: 2,
            control_type: control_type_name(50000),
            name: "저장".into(),
            automation_id: "SaveButton".into(),
            bounds: Some(Rect {
                left: 100,
                top: 200,
                right: 140,
                bottom: 220,
            }),
            enabled: true,
            invokable: true,
            ..UiElement::default()
        }
    }

    #[test]
    fn names_control_types() {
        assert_eq!(control_type_name(50000), "Button");
        assert_eq!(control_type_name(50004), "Edit");
        assert_eq!(control_type_name(50040), "AppBar");
        assert_eq!(control_type_name(49999), "Control49999");
    }

    #[test]
    fn formats_an_element_line() {
        let line = format_element(&button(), |x, y| {
            Some((
                u32::try_from(x / 2).unwrap_or(0),
                u32::try_from(y / 2).unwrap_or(0),
            ))
        });
        assert_eq!(line, "    [3] Button \"저장\" id=SaveButton @60,105");
    }

    #[test]
    fn formats_state_value_and_outside_points() {
        let edit = UiElement {
            control_type: "Edit".into(),
            name: "Text editor".into(),
            value: "line one\nline two".into(),
            automation_id: "1001".into(),
            editable: true,
            focused: true,
            ..button()
        };
        let line = format_element(&edit, |_, _| None);
        assert_eq!(
            line,
            "    [3] Edit \"Text editor\" value=\"line one line two\" (editable, focused) @outside"
        );
    }

    #[test]
    fn keeps_only_elements_with_text_or_actions() {
        assert!(button().is_interesting());
        let pane = UiElement {
            control_type: "Pane".into(),
            ..UiElement::default()
        };
        assert!(!pane.is_interesting());
        let checkbox = UiElement {
            toggled: Some(false),
            ..pane
        };
        assert!(checkbox.is_interesting());
    }

    #[test]
    fn looks_up_elements_by_one_based_id() {
        let snapshot = UiSnapshot {
            elements: vec![button()],
            ..UiSnapshot::default()
        };
        assert!(snapshot.element(0).is_none());
        assert_eq!(snapshot.element(1).map(|e| e.name.as_str()), Some("저장"));
        assert!(snapshot.element(2).is_none());
    }
}
