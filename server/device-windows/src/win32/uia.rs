//! UI Automation으로 창의 요소 트리를 읽고, 요소를 InvokePattern으로 누른다.
//! 트리는 캐시 요청 하나로 한 번에 받아(프로세스 간 호출 한 번) 빠르게 읽는다.

use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
            Variant::{VARIANT, VariantClear, VariantToBoolean, VariantToInt32, VariantToStringAlloc},
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
            IUIAutomationElement, IUIAutomationInvokePattern, TreeScope_Subtree,
            UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
            UIA_ControlTypePropertyId, UIA_HasKeyboardFocusPropertyId, UIA_InvokePatternId,
            UIA_IsEnabledPropertyId, UIA_IsInvokePatternAvailablePropertyId,
            UIA_IsOffscreenPropertyId, UIA_IsTogglePatternAvailablePropertyId,
            UIA_IsValuePatternAvailablePropertyId, UIA_NamePropertyId, UIA_PROPERTY_ID,
            UIA_ToggleToggleStatePropertyId, UIA_ValueIsReadOnlyPropertyId,
            UIA_ValueValuePropertyId,
        },
    },
    core::Interface,
};

use crate::{
    geometry::Rect,
    ui_tree::{UiElement, UiSnapshot, control_type_name},
};

/// UIA 서버(대상 앱)가 응답하지 않을 때 기다리는 최대 시간.
const CONNECTION_TIMEOUT_MS: u32 = 2_000;
const TRANSACTION_TIMEOUT_MS: u32 = 5_000;

const PROPERTIES: [UIA_PROPERTY_ID; 13] = [
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_AutomationIdPropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
];

pub struct Automation {
    automation: IUIAutomation,
    request: IUIAutomationCacheRequest,
}

/// 마지막 트리의 요소. COM 객체라 만든 스레드 밖으로 보내지 않는다.
pub struct Element(IUIAutomationElement);

impl Automation {
    pub fn new() -> Result<Self, String> {
        let failed = |error: windows::core::Error| format!("UI Automation is unavailable: {error}");
        // SAFETY: COM은 `State::new`에서 이 스레드에 초기화했다. 아래 호출은 모두 COM 메서드다.
        unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(failed)?;
            if let Ok(automation2) = automation.cast::<IUIAutomation2>() {
                let _ = automation2.SetConnectionTimeout(CONNECTION_TIMEOUT_MS);
                let _ = automation2.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS);
            }
            let request = automation.CreateCacheRequest().map_err(failed)?;
            for property in PROPERTIES {
                request.AddProperty(property).map_err(failed)?;
            }
            request.SetTreeScope(TreeScope_Subtree).map_err(failed)?;
            request
                .SetTreeFilter(&automation.ControlViewCondition().map_err(failed)?)
                .map_err(failed)?;
            Ok(Self {
                automation,
                request,
            })
        }
    }

    /// 창의 컨트롤 뷰 트리. 글자가 있거나 조작할 수 있는 화면 안 요소만 번호를 매긴다.
    pub fn snapshot(
        &self,
        handle: isize,
        max_depth: usize,
        max_elements: usize,
    ) -> Result<(UiSnapshot, Vec<Element>), String> {
        // SAFETY: 창 핸들은 값으로만 넘긴다. 잘못된 핸들이면 에러가 돌아온다.
        let root = unsafe {
            self.automation
                .ElementFromHandleBuildCache(HWND(handle as *mut c_void), &self.request)
        }
        .map_err(|error| format!("cannot read the UI tree of window {handle:#x}: {error}"))?;
        let mut walk = Walk {
            max_depth,
            max_elements,
            elements: Vec::new(),
            handles: Vec::new(),
            truncated: false,
        };
        walk.visit(&root, 0, 0);
        Ok((
            UiSnapshot {
                window_title: String::new(),
                elements: walk.elements,
                truncated: walk.truncated,
            },
            walk.handles,
        ))
    }
}

impl Element {
    pub fn invoke(&self) -> Result<(), String> {
        // SAFETY: 이 스레드에서 얻은 COM 객체의 메서드를 부른다.
        unsafe {
            let pattern: IUIAutomationInvokePattern = self
                .0
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .map_err(|error| format!("element cannot be invoked: {error}"))?;
            pattern
                .Invoke()
                .map_err(|error| format!("invoke failed: {error}"))
        }
    }
}

struct Walk {
    max_depth: usize,
    max_elements: usize,
    elements: Vec<UiElement>,
    handles: Vec<Element>,
    truncated: bool,
}

impl Walk {
    /// `level`은 트리 깊이, `depth`는 목록에 남긴 조상 수다.
    fn visit(&mut self, element: &IUIAutomationElement, level: usize, depth: usize) {
        if self.elements.len() >= self.max_elements {
            self.truncated = true;
            return;
        }
        let (mut info, offscreen) = read(element);
        let mut child_depth = depth;
        if info.is_interesting() && !offscreen && info.bounds.is_some_and(|b| !b.is_empty()) {
            info.id = self.elements.len() + 1;
            info.depth = depth;
            self.elements.push(info);
            self.handles.push(Element(element.clone()));
            child_depth += 1;
        }
        // SAFETY: 캐시에서 자식을 읽는다. 자식이 없으면 에러나 빈 배열이 온다.
        let Ok(children) = (unsafe { element.GetCachedChildren() }) else {
            return;
        };
        // SAFETY: 위와 같다.
        let count = unsafe { children.Length() }.unwrap_or(0);
        if count > 0 && level >= self.max_depth {
            self.truncated = true;
            return;
        }
        for index in 0..count {
            // SAFETY: `index`는 0..Length 범위다.
            if let Ok(child) = unsafe { children.GetElement(index) } {
                self.visit(&child, level + 1, child_depth);
            }
        }
    }
}

/// 캐시된 속성으로 요소를 읽는다. 두 번째 값은 화면 밖 여부다.
fn read(element: &IUIAutomationElement) -> (UiElement, bool) {
    // SAFETY: 캐시된 속성만 읽는 COM 메서드들이다. 실패하면 기본값을 쓴다.
    unsafe {
        let bounds = element.CachedBoundingRectangle().ok().map(|rect| Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        });
        let has_value = cached_bool(element, UIA_IsValuePatternAvailablePropertyId);
        let value = if has_value {
            cached_string(element, UIA_ValueValuePropertyId)
        } else {
            String::new()
        };
        let editable = has_value && !cached_bool(element, UIA_ValueIsReadOnlyPropertyId);
        let toggled = cached_bool(element, UIA_IsTogglePatternAvailablePropertyId)
            .then(|| cached_i32(element, UIA_ToggleToggleStatePropertyId) == Some(1));
        let info = UiElement {
            id: 0,
            depth: 0,
            control_type: control_type_name(element.CachedControlType().map_or(0, |id| id.0)),
            name: element
                .CachedName()
                .map(|name| name.to_string())
                .unwrap_or_default(),
            automation_id: element
                .CachedAutomationId()
                .map(|id| id.to_string())
                .unwrap_or_default(),
            value,
            bounds,
            enabled: element.CachedIsEnabled().is_ok_and(|b| b.as_bool()),
            focused: element.CachedHasKeyboardFocus().is_ok_and(|b| b.as_bool()),
            editable,
            toggled,
            invokable: cached_bool(element, UIA_IsInvokePatternAvailablePropertyId),
        };
        let offscreen = element.CachedIsOffscreen().is_ok_and(|b| b.as_bool());
        (info, offscreen)
    }
}

/// 캐시된 속성 값을 읽어 `convert`로 바꾸고 VARIANT를 정리한다.
fn cached<T>(
    element: &IUIAutomationElement,
    property: UIA_PROPERTY_ID,
    convert: impl FnOnce(&VARIANT) -> Option<T>,
) -> Option<T> {
    // SAFETY: COM 메서드가 돌려준 VARIANT를 읽은 뒤 한 번만 정리한다.
    unsafe {
        let mut variant = element.GetCachedPropertyValue(property).ok()?;
        let value = convert(&variant);
        let _ = VariantClear(&raw mut variant);
        value
    }
}

fn cached_bool(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> bool {
    // SAFETY: 유효한 VARIANT를 읽기만 한다. 형식이 다르면(지원하지 않는 속성 등) 에러가 온다.
    cached(element, property, |variant| unsafe { VariantToBoolean(variant) }.ok())
        .is_some_and(|value| value.as_bool())
}

fn cached_i32(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> Option<i32> {
    // SAFETY: 위와 같다.
    cached(element, property, |variant| unsafe { VariantToInt32(variant) }.ok())
}

fn cached_string(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> String {
    cached(element, property, |variant| {
        // SAFETY: 성공하면 CoTaskMemAlloc으로 만든 문자열이 오므로 읽은 뒤 한 번만 해제한다.
        unsafe {
            let text = VariantToStringAlloc(variant).ok()?;
            let value = text.to_string().ok();
            CoTaskMemFree(Some(text.0 as *const c_void));
            value
        }
    })
    .unwrap_or_default()
}
