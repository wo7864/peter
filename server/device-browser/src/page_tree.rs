//! `Accessibility.getFullAXTree` 결과를 모델이 읽기 쉬운 짧은 텍스트로 바꾼다.
//! 무시된 노드와 레이아웃용 노드는 버리고, 이름·값이 있거나 조작할 수 있는 노드만 남겨 번호를 매긴다.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

/// 이 길이보다 긴 이름·값은 줄인다. 본문 문단을 요약할 수 있을 만큼은 남긴다.
const MAX_TEXT: usize = 300;

/// 이름이 없어도 남기는 조작 가능한 역할.
const INTERACTIVE: &[&str] = &[
    "button",
    "checkbox",
    "combobox",
    "link",
    "listbox",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "option",
    "radio",
    "searchbox",
    "slider",
    "spinbutton",
    "switch",
    "tab",
    "textbox",
    "treeitem",
];

/// 이름이 있어도 버리는 역할. 페이지 제목(`RootWebArea`)은 첫 줄에 따로 적는다.
const SKIPPED: &[&str] = &["RootWebArea", "InlineTextBox", "LineBreak", "none"];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AxNode {
    node_id: String,
    #[serde(default)]
    ignored: bool,
    role: Option<AxValue>,
    name: Option<AxValue>,
    value: Option<AxValue>,
    #[serde(default)]
    properties: Vec<AxProperty>,
    #[serde(default)]
    child_ids: Vec<String>,
    #[serde(rename = "backendDOMNodeId")]
    backend_dom_node_id: Option<i64>,
    parent_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AxValue {
    value: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct AxProperty {
    name: String,
    value: AxValue,
}

impl AxValue {
    fn text(&self) -> String {
        match &self.value {
            Some(Value::String(text)) => text.trim().to_owned(),
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::Bool(flag)) => flag.to_string(),
            _ => String::new(),
        }
    }
}

/// 남긴 노드 하나. `id`는 스냅샷 안에서 1부터 매긴 번호다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageElement {
    pub id: usize,
    pub depth: usize,
    pub role: String,
    pub name: String,
    pub value: String,
    pub states: Vec<String>,
    /// 클릭할 때 위치를 구하는 DOM 노드.
    pub backend_node_id: Option<i64>,
}

impl PageElement {
    /// 이름이나 값에 `needle`(소문자)이 들어 있는지.
    pub fn matches(&self, needle: &str) -> bool {
        self.name.to_lowercase().contains(needle) || self.value.to_lowercase().contains(needle)
    }
}

/// 탭 하나의 페이지 트리.
#[derive(Debug, Clone, Default)]
pub struct PageSnapshot {
    /// 트리를 읽은 탭(CDP target id).
    pub target: String,
    pub url: String,
    pub title: String,
    pub elements: Vec<PageElement>,
}

impl PageSnapshot {
    pub fn element(&self, id: usize) -> Option<&PageElement> {
        id.checked_sub(1).and_then(|index| self.elements.get(index))
    }
}

/// 접근성 트리를 깊이 우선으로 돌며 남길 노드를 고른다.
pub fn convert(nodes: &[AxNode]) -> Vec<PageElement> {
    let by_id: HashMap<&str, &AxNode> = nodes
        .iter()
        .map(|node| (node.node_id.as_str(), node))
        .collect();
    let Some(root) = nodes.iter().find(|node| node.parent_id.is_none()) else {
        return Vec::new();
    };
    let mut elements = Vec::new();
    // (노드, 남긴 조상 수, 가장 가까운 남긴 조상의 이름)
    let mut stack: Vec<(&AxNode, usize, String)> = vec![(root, 0, String::new())];
    while let Some((node, depth, parent_name)) = stack.pop() {
        let kept = if node.ignored {
            None
        } else {
            keep(node, &parent_name, elements.len() + 1, depth)
        };
        let (child_depth, child_parent) = match kept {
            Some(element) => {
                let name = element.name.clone();
                elements.push(element);
                (depth + 1, name)
            }
            None => (depth, parent_name),
        };
        // 스택이라 거꾸로 넣어야 문서 순서대로 나온다.
        for child in node.child_ids.iter().rev() {
            if let Some(child) = by_id.get(child.as_str()) {
                stack.push((child, child_depth, child_parent.clone()));
            }
        }
    }
    elements
}

fn keep(node: &AxNode, parent_name: &str, id: usize, depth: usize) -> Option<PageElement> {
    let role = node.role.as_ref().map(AxValue::text).unwrap_or_default();
    if role.is_empty() || SKIPPED.contains(&role.as_str()) {
        return None;
    }
    let name = node.name.as_ref().map(AxValue::text).unwrap_or_default();
    // 링크 값은 주소라 길기만 하고, 이름으로 충분하다.
    let value = match role.as_str() {
        "link" => String::new(),
        _ => node.value.as_ref().map(AxValue::text).unwrap_or_default(),
    };
    let property = |key: &str| {
        node.properties
            .iter()
            .find(|property| property.name == key)
            .map(|property| property.value.text())
    };
    let focusable = property("focusable").as_deref() == Some("true");
    let interactive = INTERACTIVE.contains(&role.as_str()) || focusable;
    // 링크·제목 안의 글자 노드는 부모 이름과 같아서 겹친다.
    let duplicate = role == "StaticText" && !parent_name.is_empty() && parent_name.contains(&name);
    if duplicate || (name.is_empty() && value.is_empty() && !interactive) {
        return None;
    }
    Some(PageElement {
        id,
        depth,
        role: if role == "StaticText" {
            "text".to_owned()
        } else {
            role
        },
        name,
        value,
        states: states(&property),
        backend_node_id: node.backend_dom_node_id,
    })
}

fn states(property: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut states = Vec::new();
    if let Some(level) = property("level") {
        states.push(format!("level {level}"));
    }
    let flags = [
        ("focused", "focused"),
        ("disabled", "disabled"),
        ("selected", "selected"),
        ("required", "required"),
        ("readonly", "readonly"),
    ];
    for (key, label) in flags {
        if property(key).as_deref() == Some("true") {
            states.push(label.to_owned());
        }
    }
    match property("checked").as_deref() {
        Some("true") => states.push("checked".to_owned()),
        Some("false") => states.push("unchecked".to_owned()),
        Some("mixed") => states.push("mixed".to_owned()),
        _ => {}
    }
    match property("expanded").as_deref() {
        Some("true") => states.push("expanded".to_owned()),
        Some("false") => states.push("collapsed".to_owned()),
        _ => {}
    }
    states
}

/// 요소 한 줄. `position`은 스크린샷 이미지 좌표의 중심이고, 뷰포트 밖이면 `None`이다.
pub fn format_element(element: &PageElement, position: Option<(u32, u32)>, indent: bool) -> String {
    let mut line = format!(
        "{}[{}] {}",
        if indent {
            "  ".repeat(element.depth)
        } else {
            String::new()
        },
        element.id,
        element.role
    );
    if !element.name.is_empty() {
        line.push_str(&format!(" \"{}\"", shorten(&element.name)));
    }
    if !element.value.is_empty() {
        line.push_str(&format!(" value=\"{}\"", shorten(&element.value)));
    }
    if !element.states.is_empty() {
        line.push_str(&format!(" ({})", element.states.join(", ")));
    }
    match position {
        Some((x, y)) => line.push_str(&format!(" @{x},{y}")),
        None => line.push_str(" @outside"),
    }
    line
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
    use serde_json::json;

    fn nodes() -> Vec<AxNode> {
        serde_json::from_value(json!([
            { "nodeId": "1", "ignored": false, "role": { "type": "role", "value": "RootWebArea" },
              "name": { "type": "computedString", "value": "위키백과" }, "childIds": ["2", "3"],
              "backendDOMNodeId": 1 },
            { "nodeId": "2", "ignored": true, "role": { "type": "role", "value": "none" },
              "childIds": ["4", "5"], "parentId": "1", "backendDOMNodeId": 2 },
            { "nodeId": "4", "ignored": false, "role": { "type": "role", "value": "searchbox" },
              "name": { "type": "computedString", "value": "위키백과 검색" },
              "value": { "type": "string", "value": "대한" },
              "properties": [{ "name": "focusable", "value": { "type": "booleanOrUndefined", "value": true } },
                             { "name": "focused", "value": { "type": "booleanOrUndefined", "value": true } }],
              "childIds": [], "parentId": "2", "backendDOMNodeId": 10 },
            { "nodeId": "5", "ignored": false, "role": { "type": "role", "value": "link" },
              "name": { "type": "computedString", "value": "대문" },
              "value": { "type": "string", "value": "https://ko.wikipedia.org/" },
              "childIds": ["6"], "parentId": "2", "backendDOMNodeId": 11 },
            { "nodeId": "6", "ignored": false, "role": { "type": "role", "value": "StaticText" },
              "name": { "type": "computedString", "value": "대문" }, "childIds": ["7"],
              "parentId": "5", "backendDOMNodeId": 12 },
            { "nodeId": "7", "ignored": false, "role": { "type": "role", "value": "InlineTextBox" },
              "name": { "type": "computedString", "value": "대문" }, "parentId": "6" },
            { "nodeId": "3", "ignored": false, "role": { "type": "role", "value": "paragraph" },
              "childIds": ["8", "9"], "parentId": "1", "backendDOMNodeId": 3 },
            { "nodeId": "8", "ignored": false, "role": { "type": "role", "value": "StaticText" },
              "name": { "type": "computedString", "value": "대한민국은 동아시아의\n공화국이다." },
              "parentId": "3", "backendDOMNodeId": 13 },
            { "nodeId": "9", "ignored": false, "role": { "type": "role", "value": "checkbox" },
              "name": { "type": "computedString", "value": "" },
              "properties": [{ "name": "checked", "value": { "type": "tristate", "value": "false" } },
                             { "name": "disabled", "value": { "type": "boolean", "value": true } }],
              "parentId": "3", "backendDOMNodeId": 14 }
        ]))
        .unwrap()
    }

    #[test]
    fn keeps_named_and_interactive_nodes_in_document_order() {
        let elements = convert(&nodes());
        let summary: Vec<(usize, usize, &str, &str)> = elements
            .iter()
            .map(|e| (e.id, e.depth, e.role.as_str(), e.name.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (1, 0, "searchbox", "위키백과 검색"),
                (2, 0, "link", "대문"),
                (3, 0, "text", "대한민국은 동아시아의\n공화국이다."),
                (4, 0, "checkbox", ""),
            ]
        );
        assert_eq!(elements[0].value, "대한");
        assert_eq!(elements[0].states, vec!["focused"]);
        assert_eq!(elements[1].value, "", "link URLs are dropped");
        assert_eq!(elements[3].states, vec!["disabled", "unchecked"]);
        assert_eq!(elements[1].backend_node_id, Some(11));
        assert!(elements[2].matches("공화국"));
        assert!(elements[0].matches("대한"));
    }

    #[test]
    fn formats_lines_with_position_or_outside() {
        let elements = convert(&nodes());
        assert_eq!(
            format_element(&elements[0], Some((640, 30)), true),
            "[1] searchbox \"위키백과 검색\" value=\"대한\" (focused) @640,30"
        );
        assert_eq!(
            format_element(&elements[2], None, true),
            "[3] text \"대한민국은 동아시아의 공화국이다.\" @outside"
        );
        let nested = PageElement {
            depth: 2,
            ..elements[1].clone()
        };
        assert_eq!(
            format_element(&nested, Some((1, 2)), true),
            "    [2] link \"대문\" @1,2"
        );
        assert_eq!(
            format_element(&nested, Some((1, 2)), false),
            "[2] link \"대문\" @1,2"
        );
    }

    #[test]
    fn shortens_long_text() {
        let long = "가".repeat(MAX_TEXT + 5);
        let short = shorten(&long);
        assert_eq!(short.chars().count(), MAX_TEXT + 1);
        assert!(short.ends_with('…'));
    }

    #[test]
    fn empty_tree_has_no_elements() {
        assert!(convert(&[]).is_empty());
    }
}
