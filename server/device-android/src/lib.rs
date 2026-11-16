//! Android 에뮬레이터 어댑터(ADB)와 `android` 툴셋.

mod adb;
mod catalog;
mod command;
mod device;
mod sdk;
mod tools;
mod ui_tree;
mod video;

pub use catalog::AndroidCatalog;
pub use device::AndroidDevice;
pub use sdk::AndroidSdk;
pub use tools::toolset;
pub use ui_tree::{Bounds, UiElement, UiSnapshot};
