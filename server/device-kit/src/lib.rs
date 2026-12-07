//! 디바이스 도구(Windows·브라우저·안드로이드)가 함께 쓰는 뼈대.
//!
//! - [`actions`]: 동작 하나에 도구 하나를 두는 툴셋을 만드는 틀.
//! - [`geometry`]: 스크린샷 이미지 좌표와 실제 화면 좌표 변환.
//! - [`wait`]: 화면에 글이 나타나거나 사라지기를 기다리는 반복.
//! - [`settle`]: 조작 뒤 화면이 가라앉기를 기다렸다가 스크린샷을 붙이는 공통 흐름.

pub mod actions;
pub mod geometry;
pub mod settle;
pub mod wait;
