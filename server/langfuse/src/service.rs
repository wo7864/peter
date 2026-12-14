//! 토큰 대시보드가 읽는 Langfuse 조회. Langfuse에서 관찰을 받아 집계하고 기간별로 잠시 간직한다.
//! 키와 응답 본문은 밖으로 내보내지 않는다. 실패하면 상태 코드만 알린다.

use std::{collections::HashMap, sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Duration as Span, TimeZone, Utc};
use serde::Serialize;
use serde_json::Value;
use tokio::{sync::Mutex, time::Instant};

use crate::{
    LangfuseConfig,
    stats::{Bucket, Dataset, Filter, Summary, seoul, summarize},
};

/// 한 번에 받는 관찰 수와 한 종류당 받을 최대 쪽 수(그 이상은 잘라 낸다).
const PAGE: u32 = 1000;
const FIELDS: &str = "core,basic,time,metadata,model,usage,metrics";
const MAX_PAGES: u32 = 100;
/// 같은 기간을 다시 받지 않고 쓰는 시간.
const FRESH_FOR: Duration = Duration::from_secs(5 * 60);
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Range {
    #[serde(rename = "today")]
    Today,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
}

impl Range {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "today" => Some(Self::Today),
            "7d" => Some(Self::Week),
            "30d" => Some(Self::Month),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Week => "7d",
            Self::Month => "30d",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "오늘",
            Self::Week => "최근 7일",
            Self::Month => "최근 30일",
        }
    }
}

/// 기간의 `[시작, 끝)`과 바로 앞 같은 길이 기간의 시작. 시작은 서울 자정이다.
pub fn window(range: Range, now: DateTime<Utc>) -> (DateTime<Utc>, DateTime<Utc>, DateTime<Utc>, Bucket) {
    let tz = seoul();
    let (days, bucket) = match range {
        Range::Today => (1, Bucket::Hour),
        Range::Week => (7, Bucket::Day),
        Range::Month => (30, Bucket::Day),
    };
    let today = now.with_timezone(&tz).date_naive();
    let first = today - chrono::Days::new(days - 1);
    let from = first
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| tz.from_local_datetime(&midnight).single())
        .map_or(now - Span::days(i64::from(days as u32)), |at| at.with_timezone(&Utc));
    let previous = from - Span::days(i64::from(days as u32));
    (from, now, previous, bucket)
}

/// Langfuse에서 관찰을 받아 오는 곳. 시험에서는 가짜로 바꾼다.
#[async_trait]
pub trait Source: Send + Sync {
    /// `kind`는 `GENERATION` 또는 `AGENT`.
    async fn observations(&self, kind: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<Value>, String>;
}

pub struct HttpSource {
    config: LangfuseConfig,
    client: reqwest::Client,
}

impl HttpSource {
    pub fn new(config: LangfuseConfig) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|error| error.without_url().to_string())?;
        Ok(Self { config, client })
    }
}

fn iso(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S.000Z").to_string()
}

#[async_trait]
impl Source for HttpSource {
    async fn observations(&self, kind: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<Value>, String> {
        // v1(`/api/public/observations`)은 Langfuse Cloud에서 410으로 없어졌다. v2를 커서로 넘겨 받는다.
        let endpoint = format!("{}/api/public/v2/observations", self.config.base_url.trim_end_matches('/'));
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for page in 1..=MAX_PAGES {
            let mut query = vec![
                ("type", kind.to_owned()),
                ("fromStartTime", iso(from)),
                ("toStartTime", iso(to)),
                ("limit", PAGE.to_string()),
                ("fields", FIELDS.to_owned()),
            ];
            if let Some(cursor) = &cursor {
                query.push(("cursor", cursor.clone()));
            }
            let response = self
                .client
                .get(&endpoint)
                .header("authorization", self.config.authorization())
                .query(&query)
                .send()
                .await
                .map_err(|error| format!("Langfuse에 연결하지 못했습니다: {}", error.without_url()))?;
            if !response.status().is_success() {
                return Err(format!("Langfuse API 오류 {} ({kind}, {page}쪽)", response.status().as_u16()));
            }
            let body: Value = response
                .json()
                .await
                .map_err(|error| format!("Langfuse 응답을 읽지 못했습니다: {}", error.without_url()))?;
            if let Some(items) = body.get("data").and_then(Value::as_array) {
                out.extend(items.iter().cloned());
            }
            cursor = body.pointer("/meta/cursor").and_then(Value::as_str).filter(|c| !c.is_empty()).map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }
}

/// 대시보드 응답. 집계에 기간과 만든 시각을 붙인다.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub range: &'static str,
    pub generated_at_ms: i64,
    /// Langfuse 화면 주소(키는 들어 있지 않다).
    pub link: Option<String>,
    #[serde(flatten)]
    pub summary: Summary,
}

/// 받은 시각(단조 시계), 받은 시각(Unix 밀리초), 자료.
type Cached = (Instant, i64, Arc<Dataset>);

pub struct TokenStats {
    source: Arc<dyn Source>,
    link: Option<String>,
    cache: Mutex<HashMap<Range, Cached>>,
}

impl TokenStats {
    pub fn new(config: LangfuseConfig) -> Result<Self, String> {
        let link = Some(config.base_url.trim_end_matches('/').to_owned());
        Ok(Self { link, ..Self::with_source(Arc::new(HttpSource::new(config)?)) })
    }

    pub fn with_source(source: Arc<dyn Source>) -> Self {
        Self { source, link: None, cache: Mutex::default() }
    }

    /// 기간의 자료와 받은 시각. `refresh`면 간직한 것을 쓰지 않는다.
    pub async fn dataset(&self, range: Range, refresh: bool) -> Result<(Arc<Dataset>, i64), String> {
        // 같은 기간을 동시에 두 번 받지 않도록 받는 동안 잠가 둔다.
        let mut cache = self.cache.lock().await;
        if !refresh
            && let Some((at, generated, data)) = cache.get(&range)
            && at.elapsed() < FRESH_FOR
        {
            return Ok((Arc::clone(data), *generated));
        }
        let now = Utc::now();
        let (from, to, previous, bucket) = window(range, now);
        // 앞 기간까지 한 번에 받는다. 끝은 지금보다 조금 뒤로 잡아 막 끝난 호출을 놓치지 않는다.
        let fetch_to = now + Span::minutes(1);
        let (generations, turns) = tokio::try_join!(
            self.source.observations("GENERATION", previous, fetch_to),
            self.source.observations("AGENT", previous, fetch_to),
        )?;
        let data = Arc::new(Dataset::build(&generations, &turns, from.timestamp_millis(), to.timestamp_millis(), previous.timestamp_millis(), bucket));
        let generated = now.timestamp_millis();
        cache.insert(range, (Instant::now(), generated, Arc::clone(&data)));
        Ok((data, generated))
    }

    pub async fn summary(&self, range: Range, refresh: bool) -> Result<Report, String> {
        let (data, generated_at_ms) = self.dataset(range, refresh).await?;
        Ok(Report { range: range.id(), generated_at_ms, link: self.link.clone(), summary: summarize(&data, &Filter::default()) })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    struct Fake {
        calls: AtomicUsize,
        generations: Vec<Value>,
    }

    #[async_trait]
    impl Source for Fake {
        async fn observations(&self, kind: &str, _: DateTime<Utc>, _: DateTime<Utc>) -> Result<Vec<Value>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(if kind == "GENERATION" { self.generations.clone() } else { Vec::new() })
        }
    }

    #[test]
    fn windows_start_at_seoul_midnight() {
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 20, 0, 0).single().unwrap_or_default(); // 서울 12-15 05:00
        let (from, to, previous, bucket) = window(Range::Week, now);
        assert_eq!(from, Utc.with_ymd_and_hms(2026, 12, 8, 15, 0, 0).single().unwrap_or_default()); // 서울 12-09 00:00
        assert_eq!(to, now);
        assert_eq!(previous, from - Span::days(7));
        assert_eq!(bucket, Bucket::Day);
        let (from, _, previous, bucket) = window(Range::Today, now);
        assert_eq!(from, Utc.with_ymd_and_hms(2026, 12, 14, 15, 0, 0).single().unwrap_or_default());
        assert_eq!(previous, from - Span::days(1));
        assert_eq!(bucket, Bucket::Hour);
    }

    #[tokio::test]
    async fn caches_each_range_for_a_while_and_refresh_skips_the_cache() {
        let at = (Utc::now() - Span::hours(1)).format("%Y-%m-%dT%H:%M:%S.000Z").to_string();
        let fake = Arc::new(Fake {
            calls: AtomicUsize::new(0),
            generations: vec![json!({"traceId": "t", "startTime": at, "model": "m", "usageDetails": {"input": 5, "output": 1}, "metadata": {"role": "chat", "provider": "claude"}})],
        });
        let stats = TokenStats::with_source(fake.clone());
        let first = stats.summary(Range::Week, false).await.unwrap();
        assert_eq!(first.summary.totals.calls, 1);
        assert_eq!(first.range, "7d");
        stats.summary(Range::Week, false).await.unwrap();
        assert_eq!(fake.calls.load(Ordering::SeqCst), 2, "GENERATION·AGENT 한 번씩");
        stats.summary(Range::Week, true).await.unwrap();
        assert_eq!(fake.calls.load(Ordering::SeqCst), 4);
        stats.summary(Range::Month, false).await.unwrap();
        assert_eq!(fake.calls.load(Ordering::SeqCst), 6);
    }

    #[tokio::test]
    async fn http_source_follows_v2_cursor() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap();
                let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_owned();
                let body = if line.contains("cursor=c2") {
                    json!({"data": [{"id": "b", "usageDetails": {"input": 2}}], "meta": {}})
                } else {
                    json!({"data": [{"id": "a", "usageDetails": {"input": 1}}], "meta": {"cursor": "c2"}})
                }
                .to_string();
                log.lock().unwrap().push(line);
                let reply = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                sock.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let config = LangfuseConfig { base_url: format!("http://127.0.0.1:{port}"), public_key: "pk".into(), secret_key: "sk".into() };
        let source = HttpSource::new(config).unwrap();
        let rows = source.observations("GENERATION", Utc::now() - Span::days(1), Utc::now()).await.unwrap();
        assert_eq!(rows.len(), 2);
        let lines = seen.lock().unwrap().clone();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("GET /api/public/v2/observations?"), "{}", lines[0]);
        assert!(lines[0].contains("type=GENERATION") && lines[0].contains("fields="));
        assert!(!lines[0].contains("cursor=") && lines[1].contains("cursor=c2"));
    }
}
