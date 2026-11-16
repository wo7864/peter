//! `uiautomator dump` XML을 모델이 읽기 쉬운 짧은 텍스트로 바꾼다.
//! 레이아웃용 노드는 버리고, 글자가 있거나 조작할 수 있는 노드만 남겨 번호를 매긴다.

use domain::device::Point;
use quick_xml::{Reader, events::Event};

const MAX_TEXT: usize = 80;

/// 화면 픽셀 영역 `[left, top, right, bottom)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Bounds {
    fn parse(value: &str) -> Option<Self> {
        // "[0,136][1080,2400]"
        let numbers: Vec<u32> = value
            .split(['[', ']', ','])
            .filter(|part| !part.is_empty())
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        match numbers.as_slice() {
            &[left, top, right, bottom] => Some(Self {
                left,
                top,
                right,
                bottom,
            }),
            _ => None,
        }
    }

    pub fn center(self) -> Point {
        Point {
            x: (self.left + self.right) / 2,
            y: (self.top + self.bottom) / 2,
        }
    }

    fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
}

/// 남긴 노드 하나. `id`는 스냅샷 안에서 1부터 매긴 번호다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiElement {
    pub id: usize,
    pub depth: usize,
    pub class: String,
    pub text: String,
    pub description: String,
    pub resource_id: String,
    pub bounds: Bounds,
    pub clickable: bool,
    pub long_clickable: bool,
    pub scrollable: bool,
    pub checkable: bool,
    pub checked: bool,
    pub editable: bool,
    pub focused: bool,
    pub selected: bool,
    pub enabled: bool,
}

impl UiElement {
    /// 글자나 리소스 id에 `needle`(소문자)이 들어 있는지.
    pub fn matches(&self, needle: &str) -> bool {
        [&self.text, &self.description, &self.resource_id]
            .iter()
            .any(|value| value.to_lowercase().contains(needle))
    }
}

/// 파싱 결과. `screen`은 최상위 노드의 크기(현재 회전 기준 해상도)다.
#[derive(Debug, Clone, Default)]
pub struct UiSnapshot {
    pub package: Option<String>,
    pub screen: Option<(u32, u32)>,
    pub elements: Vec<UiElement>,
}

impl UiSnapshot {
    pub fn element(&self, id: usize) -> Option<&UiElement> {
        id.checked_sub(1).and_then(|index| self.elements.get(index))
    }
}

pub fn parse(xml: &str) -> Result<UiSnapshot, String> {
    let mut reader = Reader::from_str(xml);
    let mut snapshot = UiSnapshot::default();
    // 열린 노드마다 남겼는지 기록한다. 남긴 조상 수가 들여쓰기 깊이다.
    let mut stack: Vec<bool> = Vec::new();
    loop {
        let event = reader
            .read_event()
            .map_err(|error| format!("invalid UI dump: {error}"))?;
        let (tag, is_empty) = match event {
            Event::Start(tag) => (tag, false),
            Event::Empty(tag) => (tag, true),
            Event::End(tag) => {
                if tag.name().as_ref() == b"node" {
                    stack.pop();
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        if tag.name().as_ref() != b"node" {
            continue;
        }
        let node = Node::read(&tag)?;
        if snapshot.screen.is_none()
            && let Some(bounds) = node.bounds
        {
            snapshot.screen = Some((bounds.right, bounds.bottom));
            snapshot.package = Some(node.package.clone()).filter(|p| !p.is_empty());
        }
        let depth = stack.iter().filter(|kept| **kept).count();
        let kept = match node.into_element(snapshot.elements.len() + 1, depth) {
            Some(element) => {
                snapshot.elements.push(element);
                true
            }
            None => false,
        };
        if !is_empty {
            stack.push(kept);
        }
    }
    if snapshot.screen.is_none() {
        return Err("the UI dump has no nodes".into());
    }
    Ok(snapshot)
}

#[derive(Default)]
struct Node {
    class: String,
    package: String,
    text: String,
    description: String,
    resource_id: String,
    bounds: Option<Bounds>,
    flags: Flags,
}

#[derive(Default)]
struct Flags {
    clickable: bool,
    long_clickable: bool,
    scrollable: bool,
    checkable: bool,
    checked: bool,
    focused: bool,
    selected: bool,
    enabled: bool,
}

impl Node {
    fn read(tag: &quick_xml::events::BytesStart<'_>) -> Result<Self, String> {
        let mut node = Self::default();
        for attribute in tag.attributes() {
            let attribute = attribute.map_err(|error| format!("invalid UI dump: {error}"))?;
            let value = attribute
                .unescape_value()
                .map_err(|error| format!("invalid UI dump: {error}"))?
                .into_owned();
            let flag = value == "true";
            match attribute.key.as_ref() {
                b"class" => node.class = value,
                b"package" => node.package = value,
                b"text" => node.text = value,
                b"content-desc" => node.description = value,
                b"resource-id" => node.resource_id = value,
                b"bounds" => node.bounds = Bounds::parse(&value),
                b"clickable" => node.flags.clickable = flag,
                b"long-clickable" => node.flags.long_clickable = flag,
                b"scrollable" => node.flags.scrollable = flag,
                b"checkable" => node.flags.checkable = flag,
                b"checked" => node.flags.checked = flag,
                b"focused" => node.flags.focused = flag,
                b"selected" => node.flags.selected = flag,
                b"enabled" => node.flags.enabled = flag,
                _ => {}
            }
        }
        Ok(node)
    }

    /// 보여줄 가치가 있는 노드면 요소로 만든다. 레이아웃 전용이거나 크기가 없으면 버린다.
    fn into_element(self, id: usize, depth: usize) -> Option<UiElement> {
        let bounds = self.bounds.filter(|bounds| !bounds.is_empty())?;
        let editable = self.class.ends_with("EditText");
        let flags = &self.flags;
        let interesting = !self.text.is_empty()
            || !self.description.is_empty()
            || editable
            || flags.clickable
            || flags.long_clickable
            || flags.scrollable
            || flags.checkable
            || flags.focused;
        if !interesting {
            return None;
        }
        // 같은 앱의 리소스 id는 패키지 접두사를 떼서 짧게 보여준다.
        let prefix = format!("{}:", self.package);
        let resource_id = self
            .resource_id
            .strip_prefix(&prefix)
            .map_or(self.resource_id.clone(), str::to_owned);
        Some(UiElement {
            id,
            depth,
            class: self
                .class
                .rsplit('.')
                .next()
                .unwrap_or(&self.class)
                .to_owned(),
            text: self.text,
            description: self.description,
            resource_id,
            bounds,
            clickable: flags.clickable,
            long_clickable: flags.long_clickable,
            scrollable: flags.scrollable,
            checkable: flags.checkable,
            checked: flags.checked,
            editable,
            focused: flags.focused,
            selected: flags.selected,
            enabled: flags.enabled,
        })
    }
}

/// 요소 한 줄. 중심 좌표는 `to_image`로 스크린샷 이미지 좌표로 바꿔 보여준다.
pub fn format_element(element: &UiElement, to_image: impl Fn(Point) -> Point) -> String {
    let mut line = format!(
        "{}[{}] {}",
        "  ".repeat(element.depth),
        element.id,
        element.class
    );
    if !element.text.is_empty() {
        line.push_str(&format!(" \"{}\"", shorten(&element.text)));
    }
    if !element.description.is_empty() {
        line.push_str(&format!(" desc=\"{}\"", shorten(&element.description)));
    }
    if !element.resource_id.is_empty() {
        line.push_str(&format!(" id={}", element.resource_id));
    }
    let flags = [
        (element.clickable, "clickable"),
        (element.long_clickable, "long-clickable"),
        (element.scrollable, "scrollable"),
        (element.editable, "editable"),
        (element.checkable && element.checked, "checked"),
        (element.checkable && !element.checked, "unchecked"),
        (element.focused, "focused"),
        (element.selected, "selected"),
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
    let center = to_image(element.bounds.center());
    line.push_str(&format!(" @{},{}", center.x, center.y));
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

/// `dumpsys window`에서 앞에 떠 있는 `패키지/액티비티`를 찾는다.
/// 전환 중이라 `mCurrentFocus`가 비어 있으면 `mFocusedApp`을 쓴다.
pub fn parse_focus(dumpsys: &str) -> Option<String> {
    ["mCurrentFocus=", "mFocusedApp="].iter().find_map(|key| {
        dumpsys
            .lines()
            .filter(|line| line.contains(key))
            .find_map(|line| {
                line.split_whitespace()
                    .find(|token| token.contains('/') && !token.contains('{'))
                    .map(|token| token.trim_end_matches('}').to_owned())
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation="0"><node class="android.widget.FrameLayout" package="com.android.settings" text="" content-desc="" resource-id="" clickable="false" enabled="true" bounds="[0,0][1080,2400]"><node class="android.widget.ScrollView" package="com.android.settings" text="" content-desc="" resource-id="com.android.settings:id/list" scrollable="true" enabled="true" bounds="[0,136][1080,2400]"><node class="android.widget.LinearLayout" package="com.android.settings" text="" content-desc="" resource-id="" clickable="true" enabled="true" bounds="[0,200][1080,400]"><node class="android.widget.TextView" package="com.android.settings" text="Display &amp; touch" content-desc="" resource-id="android:id/title" enabled="true" bounds="[40,220][600,300]" /></node><node class="android.widget.Switch" package="com.android.settings" text="" content-desc="" resource-id="" checkable="true" checked="true" clickable="true" enabled="false" bounds="[900,420][1040,500]" /><node class="android.view.View" package="com.android.settings" text="" content-desc="" resource-id="" bounds="[0,0][0,0]" /></node></node></hierarchy>"#;

    #[test]
    fn keeps_only_meaningful_nodes_with_nesting() {
        let snapshot = parse(DUMP).unwrap();
        assert_eq!(snapshot.screen, Some((1080, 2400)));
        assert_eq!(snapshot.package.as_deref(), Some("com.android.settings"));
        let summary: Vec<(usize, usize, &str)> = snapshot
            .elements
            .iter()
            .map(|e| (e.id, e.depth, e.class.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (1, 0, "ScrollView"),
                (2, 1, "LinearLayout"),
                (3, 2, "TextView"),
                (4, 1, "Switch"),
            ]
        );
        assert_eq!(snapshot.elements[2].text, "Display & touch");
        assert_eq!(
            snapshot.element(4).unwrap().bounds.center(),
            Point { x: 970, y: 460 }
        );
        assert!(snapshot.element(0).is_none());
    }

    #[test]
    fn formats_elements_with_flags_and_image_coordinates() {
        let snapshot = parse(DUMP).unwrap();
        let half = |p: Point| Point {
            x: p.x / 2,
            y: p.y / 2,
        };
        assert_eq!(
            format_element(&snapshot.elements[0], half),
            "[1] ScrollView id=id/list (scrollable) @270,634"
        );
        assert_eq!(
            format_element(&snapshot.elements[2], half),
            "    [3] TextView \"Display & touch\" id=android:id/title @160,130"
        );
        assert_eq!(
            format_element(&snapshot.elements[3], half),
            "  [4] Switch (clickable, checked, disabled) @485,230"
        );
        assert!(snapshot.elements[2].matches("display"));
    }

    #[test]
    fn finds_the_focused_activity() {
        let dumpsys = "  mCurrentFocus=Window{afec243 u0 com.android.settings/com.android.settings.SubSettings}\n  mFocusedApp=ActivityRecord{2088 u0 com.android.settings/.SubSettings t21}";
        assert_eq!(
            parse_focus(dumpsys).as_deref(),
            Some("com.android.settings/com.android.settings.SubSettings")
        );
        let transitioning = "  mCurrentFocus=null\n  mFocusedApp=ActivityRecord{2088 u0 com.android.chrome/.Main t3}";
        assert_eq!(
            parse_focus(transitioning).as_deref(),
            Some("com.android.chrome/.Main")
        );
        assert_eq!(parse_focus("nothing"), None);
    }
}
