//! Windows 데스크톱 어댑터(GDI 캡처, UI Automation, SendInput)와 `windows` 툴셋.

mod desktop;
mod geometry;
mod keys;
mod tools;
mod ui_tree;

#[cfg(windows)]
mod win32;
#[cfg(not(windows))]
#[path = "stub.rs"]
mod win32;

pub use desktop::{InputMode, WindowsDesktop};
pub use tools::toolset;

#[cfg(windows)]
pub use win32::{idle_ms, pid_alive};
#[cfg(not(windows))]
pub fn idle_ms() -> Option<u32> {
    None
}
#[cfg(not(windows))]
pub fn pid_alive(_pid: u32) -> bool {
    false
}
