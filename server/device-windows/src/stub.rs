//! Windows가 아닌 곳에서 컴파일만 되게 하는 자리. 모든 동작이 에러를 돌려준다.

use crate::{geometry::Rect, keys::Key, ui_tree::UiSnapshot};

const UNSUPPORTED: &str = "the windows toolset only works on Windows";

pub fn set_dpi_awareness() {}

pub struct Bgra {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub handle: isize,
    pub title: String,
    pub process: String,
    pub rect: Rect,
    pub foreground: bool,
    pub minimized: bool,
}

pub struct State;

impl State {
    pub fn new() -> Self {
        Self
    }

    pub fn virtual_screen(&self) -> Rect {
        Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        }
    }

    pub fn windows(&self) -> Vec<WindowInfo> {
        Vec::new()
    }

    pub fn window(&self, _handle: isize) -> Result<WindowInfo, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn foreground(&self) -> Option<isize> {
        None
    }

    pub fn activate(&self, _handle: isize) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn capture(&self, _rect: Rect) -> Result<Bgra, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn read_clipboard(&self) -> Result<Option<String>, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn click(&self, _x: i32, _y: i32, _button: Button, _double: bool) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn scroll(&self, _x: i32, _y: i32, _dx: i32, _dy: i32) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn type_text(&self, _text: &str) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn press_keys(&self, _modifiers: &[Key], _key: Key) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn ui_tree(
        &mut self,
        _handle: isize,
        _max_depth: usize,
        _max_elements: usize,
    ) -> Result<UiSnapshot, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn give_focus(&self, _handle: isize) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn capture_window(&self, _handle: isize, _rect: Rect) -> Result<(Bgra, bool), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn window_at(&self, _x: i32, _y: i32) -> Option<isize> {
        None
    }

    pub fn focus_of(&self, window: isize) -> isize {
        window
    }

    pub fn post_click(
        &self,
        _root: isize,
        _x: i32,
        _y: i32,
        _button: Button,
        _double: bool,
    ) -> Result<isize, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn post_scroll(
        &self,
        _root: isize,
        _x: i32,
        _y: i32,
        _dx: i32,
        _dy: i32,
    ) -> Result<isize, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn post_text(&self, _window: isize, _text: &str) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn post_keys(&self, _window: isize, _modifiers: &[Key], _key: Key) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn press(&self, _id: usize) -> Result<&'static str, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn set_value(&self, _id: usize, _text: &str) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn scroll_element(&self, _id: usize, _dx: i32, _dy: i32) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn element_window(&self, _id: usize) -> Result<Option<isize>, String> {
        Err(UNSUPPORTED.into())
    }
}
