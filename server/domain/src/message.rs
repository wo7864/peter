//! 도구가 돌려주는 결과 내용.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ToolResultContent {
    Text { text: String },
    Image { media_type: String, data: String },
}
