//! 로그인한 브라우저 세션으로 화면을 읽는 포트. 실제 구현(내장 브라우저)은 앱이 넣는다.

use async_trait::async_trait;
use serde::Deserialize;

use crate::{Result, sites::Row};

#[async_trait]
pub trait PageReader: Send + Sync {
    /// 주소를 열고 다 뜰 때까지 기다린다.
    async fn open(&self, url: &str) -> Result<()>;
    /// 지금 열린 화면의 주소.
    async fn url(&self) -> Result<String>;
    /// 지금 열린 화면에서 식을 실행하고 값을 JSON으로 받는다.
    async fn eval(&self, script: &str) -> Result<serde_json::Value>;
}

/// 화면 스크립트가 돌려주는 값.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Page {
    #[serde(default)]
    pub rows: Vec<Row>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub login: bool,
    /// 목록이 비었다고 화면에 적혀 있다.
    #[serde(default)]
    pub none: bool,
    /// 화면에 보이는 글자 수.
    #[serde(default)]
    pub size: u64,
    /// 공고를 하나도 못 찾았을 때만 오는 화면 글.
    #[serde(default)]
    pub text: String,
    #[serde(skip)]
    pub url: String,
}

impl Page {
    /// 연 주소에 그대로 있는지(질의와 하위 주소는 따지지 않는다).
    pub fn stayed_at(&self, opened: &str) -> bool {
        let path = |url: &str| {
            url.split(['?', '#'])
                .next()
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_lowercase()
        };
        path(&self.url).starts_with(&path(opened))
    }

    pub fn needs_login(&self) -> bool {
        let path = self
            .url
            .split('?')
            .next()
            .unwrap_or_default()
            .to_lowercase();
        self.login
            || path.contains("login")
            || path.contains("signin")
            || path.contains("://id.wanted")
    }

    /// 사이트가 자동 접근을 막는 화면. 우회하지 않고 그대로 알린다.
    pub fn blocked(&self) -> bool {
        let title = self.title.to_lowercase();
        [
            "just a moment",
            "access denied",
            "403",
            "request could not be satisfied",
            "attention required",
        ]
        .iter()
        .any(|word| title.contains(word))
    }
}
