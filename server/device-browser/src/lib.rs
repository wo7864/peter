//! 내장 브라우저 어댑터(CDP로 전용 Chrome 제어)와 `browser` 툴셋.

mod browser;
mod cdp;
mod chrome;
mod geometry;
mod input;
mod instance;
mod keys;
mod page_tree;
mod screencast;
mod tools;

pub use browser::{BROWSER_ID, Browser};
pub use chrome::BrowserConfig;
pub use tools::toolset;
