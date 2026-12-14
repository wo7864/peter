//! Tracer 어댑터: 끝난 구간을 Langfuse의 OpenTelemetry 엔드포인트로 보낸다.
//!
//! `POST <base>/api/public/otel/v1/traces`에 OTLP/HTTP JSON을 보낸다. 인증은 Basic(`공개키:비밀키`).
//! 구간은 큐에 넣고 뒤에서 모아 보내므로 부르는 쪽은 기다리지 않는다. 큐가 넘치거나 전송이 실패하면
//! 그 구간은 버린다(서버 동작에 영향을 주지 않는다). 키는 로그에 남기지 않는다.

use std::time::Duration;

pub mod service;
pub mod stats;
pub mod tool;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use domain::trace::{Span, SpanKind, Tracer};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// 한 번에 보낼 최대 구간 수.
const BATCH: usize = 64;
/// 구간이 모자라도 이만큼 기다리면 보낸다.
const FLUSH_AFTER: Duration = Duration::from_secs(2);
/// 보내지 못하고 쌓아 둘 최대 구간 수. 넘으면 새 구간을 버린다.
const QUEUE: usize = 2048;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct LangfuseConfig {
    /// 예: `https://cloud.langfuse.com`
    pub base_url: String,
    pub public_key: String,
    pub secret_key: String,
}

impl std::fmt::Debug for LangfuseConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LangfuseConfig")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl LangfuseConfig {
    fn endpoint(&self) -> String {
        format!(
            "{}/api/public/otel/v1/traces",
            self.base_url.trim_end_matches('/')
        )
    }

    fn authorization(&self) -> String {
        let pair = format!("{}:{}", self.public_key, self.secret_key);
        format!("Basic {}", STANDARD.encode(pair))
    }
}

pub struct LangfuseTracer {
    queue: mpsc::Sender<Span>,
}

impl LangfuseTracer {
    /// 전송 작업을 띄운다. tokio 런타임 안에서 부른다.
    pub fn spawn(config: LangfuseConfig) -> Self {
        let (queue, spans) = mpsc::channel(QUEUE);
        tokio::spawn(export(config, spans));
        Self { queue }
    }
}

impl Tracer for LangfuseTracer {
    fn record(&self, span: Span) {
        if self.queue.try_send(span).is_err() {
            tracing::debug!("langfuse queue full or closed; span dropped");
        }
    }
}

async fn export(config: LangfuseConfig, mut spans: mpsc::Receiver<Span>) {
    let client = match reqwest::Client::builder().timeout(TIMEOUT).build() {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(%error, "langfuse tracing disabled: http client");
            return;
        }
    };
    let endpoint = config.endpoint();
    let authorization = config.authorization();
    let mut batch = Vec::with_capacity(BATCH);
    while let Some(first) = spans.recv().await {
        batch.push(first);
        let deadline = tokio::time::sleep(FLUSH_AFTER);
        tokio::pin!(deadline);
        while batch.len() < BATCH {
            tokio::select! {
                next = spans.recv() => match next {
                    Some(span) => batch.push(span),
                    None => break,
                },
                () = &mut deadline => break,
            }
        }
        let body = payload(&batch);
        let count = batch.len();
        batch.clear();
        let sent = client
            .post(&endpoint)
            .header("authorization", &authorization)
            .header("content-type", "application/json")
            // 이 헤더가 없으면 OTel로 받은 데이터가 최대 10분 늦게 보인다.
            .header("x-langfuse-ingestion-version", "4")
            .json(&body)
            .send()
            .await;
        match sent {
            Ok(response) if response.status().is_success() => {
                tracing::debug!(spans = count, "langfuse export");
            }
            Ok(response) => {
                tracing::warn!(status = %response.status(), spans = count, "langfuse export rejected");
            }
            Err(error) => {
                tracing::warn!(error = %error.without_url(), spans = count, "langfuse export failed");
            }
        }
    }
}

/// OTLP/HTTP JSON 요청 본문.
pub fn payload(spans: &[Span]) -> Value {
    json!({
        "resourceSpans": [{
            "resource": {"attributes": [string("service.name", "peter")]},
            "scopeSpans": [{
                "scope": {"name": "peter"},
                "spans": spans.iter().map(otlp_span).collect::<Vec<_>>(),
            }],
        }],
    })
}

fn otlp_span(span: &Span) -> Value {
    let mut attributes = vec![string(
        "langfuse.observation.type",
        observation_type(span.kind),
    )];
    if span.parent.is_none() {
        attributes.push(string("langfuse.trace.name", &span.name));
    }
    if let Some(session) = &span.session {
        attributes.push(string("langfuse.session.id", session));
    }
    if let Some(input) = &span.input {
        attributes.push(string("langfuse.observation.input", input));
    }
    if let Some(output) = &span.output {
        attributes.push(string("langfuse.observation.output", output));
    }
    if let Some(model) = &span.model {
        attributes.push(string("langfuse.observation.model.name", model));
    }
    if let Some(usage) = &span.usage {
        // `input`은 캐시를 거치지 않은 입력이다. 캐시 읽기·쓰기는 따로 두어 `total`로 합친다.
        let details = json!({
            "input": usage.input_tokens,
            "output": usage.output_tokens,
            "cache_read_input_tokens": usage.cache_read_tokens,
            "cache_creation_input_tokens": usage.cache_write_tokens,
            "total": usage.total_tokens(),
        });
        attributes.push(string(
            "langfuse.observation.usage_details",
            &details.to_string(),
        ));
    }
    if let Some(cost) = span.cost_usd {
        attributes.push(string(
            "langfuse.observation.cost_details",
            &json!({"total": cost}).to_string(),
        ));
    }
    if let Some(at) = span.first_token_ms.and_then(iso_time) {
        attributes.push(string("langfuse.observation.completion_start_time", &at));
    }
    for (key, value) in &span.metadata {
        attributes.push(string(
            &format!("langfuse.observation.metadata.{key}"),
            value,
        ));
        // 추적의 뿌리면 같은 값을 추적 메타데이터로도 남겨 추적 단위로 거를 수 있게 한다.
        if span.parent.is_none() {
            attributes.push(string(&format!("langfuse.trace.metadata.{key}"), value));
        }
    }
    if span.parent.is_none() && !span.tags.is_empty() {
        attributes.push(json!({
            "key": "langfuse.trace.tags",
            "value": {"arrayValue": {"values": span.tags.iter()
                .map(|tag| json!({"stringValue": tag}))
                .collect::<Vec<_>>()}},
        }));
    }
    let status = match &span.error {
        Some(message) => {
            attributes.push(string("langfuse.observation.level", "ERROR"));
            attributes.push(string("langfuse.observation.status_message", message));
            json!({"code": 2, "message": message})
        }
        None => json!({"code": 1}),
    };
    let mut out = json!({
        "traceId": span.trace_id,
        "spanId": span.id,
        "name": span.name,
        "kind": 1,
        "startTimeUnixNano": nanos(span.start_ms),
        "endTimeUnixNano": nanos(span.end_ms.max(span.start_ms)),
        "attributes": attributes,
        "status": status,
    });
    if let Some(parent) = &span.parent {
        out["parentSpanId"] = json!(parent);
    }
    out
}

fn observation_type(kind: SpanKind) -> &'static str {
    match kind {
        SpanKind::Turn => "agent",
        SpanKind::Generation => "generation",
        SpanKind::Tool => "tool",
        SpanKind::Retriever => "retriever",
    }
}

fn string(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

fn nanos(ms: u64) -> String {
    (u128::from(ms) * 1_000_000).to_string()
}

fn iso_time(ms: u64) -> Option<String> {
    let ms = i64::try_from(ms).ok()?;
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{Router, extract::State, http::HeaderMap, routing::post};
    use domain::{sys::lock, trace::SpanUsage};

    use super::*;

    fn generation() -> Span {
        Span {
            trace_id: "0123456789abcdef0123456789abcdef".into(),
            id: "0123456789abcdef".into(),
            parent: Some("fedcba9876543210".into()),
            name: "claude cli".into(),
            kind: SpanKind::Generation,
            start_ms: 1_000,
            end_ms: 2_500,
            session: Some("s1".into()),
            model: Some("claude-haiku".into()),
            usage: Some(SpanUsage {
                input_tokens: 120,
                output_tokens: 30,
                cache_read_tokens: 5,
                cache_write_tokens: 7,
            }),
            cost_usd: Some(0.01),
            first_token_ms: Some(1_200),
            metadata: vec![("attempt".into(), "1".into())],
            ..Span::default()
        }
    }

    fn attribute<'a>(span: &'a Value, key: &str) -> Option<&'a str> {
        span["attributes"]
            .as_array()?
            .iter()
            .find(|attribute| attribute["key"] == key)?["value"]["stringValue"]
            .as_str()
    }

    #[test]
    fn maps_a_generation_to_langfuse_attributes() {
        let body = payload(&[generation()]);
        let span = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert_eq!(span["parentSpanId"], "fedcba9876543210");
        assert_eq!(span["startTimeUnixNano"], "1000000000");
        assert_eq!(span["endTimeUnixNano"], "2500000000");
        assert_eq!(
            attribute(span, "langfuse.observation.type"),
            Some("generation")
        );
        assert_eq!(
            attribute(span, "langfuse.observation.model.name"),
            Some("claude-haiku")
        );
        let usage: Value = serde_json::from_str(
            attribute(span, "langfuse.observation.usage_details").unwrap_or_default(),
        )
        .unwrap_or_default();
        assert_eq!(usage["input"], 120);
        assert_eq!(usage["output"], 30);
        assert_eq!(usage["cache_read_input_tokens"], 5);
        assert_eq!(usage["cache_creation_input_tokens"], 7);
        assert_eq!(usage["total"], 162);
        let cost: Value = serde_json::from_str(
            attribute(span, "langfuse.observation.cost_details").unwrap_or_default(),
        )
        .unwrap_or_default();
        assert_eq!(cost["total"], 0.01);
        assert_eq!(
            attribute(span, "langfuse.observation.completion_start_time"),
            Some("1970-01-01T00:00:01.200Z")
        );
        assert_eq!(
            attribute(span, "langfuse.observation.metadata.attempt"),
            Some("1")
        );
        assert_eq!(attribute(span, "langfuse.trace.name"), None);
        assert_eq!(attribute(span, "langfuse.observation.input"), None);
    }

    #[test]
    fn the_root_names_the_trace_and_errors_are_marked() {
        let body = payload(&[Span {
            name: "turn".into(),
            error: Some("boom".into()),
            ..Span::default()
        }]);
        let span = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert!(span.get("parentSpanId").is_none());
        assert_eq!(attribute(span, "langfuse.trace.name"), Some("turn"));
        assert_eq!(attribute(span, "langfuse.observation.level"), Some("ERROR"));
        assert_eq!(span["status"]["code"], 2);
    }

    #[test]
    fn the_root_carries_trace_metadata_and_tags() {
        let body = payload(&[Span {
            name: "turn/thread".into(),
            metadata: vec![("role".into(), "thread".into())],
            tags: vec!["role:thread".into(), "cli:claude".into()],
            ..Span::default()
        }]);
        let span = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert_eq!(
            attribute(span, "langfuse.trace.metadata.role"),
            Some("thread")
        );
        let tags = span["attributes"]
            .as_array()
            .and_then(|all| all.iter().find(|a| a["key"] == "langfuse.trace.tags"))
            .map(|tags| tags["value"]["arrayValue"]["values"].clone())
            .unwrap_or_default();
        assert_eq!(tags[1]["stringValue"], "cli:claude");
        // 자식 구간에는 추적 속성을 붙이지 않는다.
        let body = payload(&[generation()]);
        let span = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert_eq!(attribute(span, "langfuse.trace.metadata.attempt"), None);
    }

    #[test]
    fn debug_output_hides_the_keys() {
        let config = LangfuseConfig {
            base_url: "http://x".into(),
            public_key: "pk-lf-visible".into(),
            secret_key: "sk-lf-secret".into(),
        };
        let shown = format!("{config:?}");
        assert!(!shown.contains("pk-lf") && !shown.contains("sk-lf"));
    }

    type Received = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

    #[tokio::test]
    async fn sends_batches_with_basic_auth() {
        let received: Received = Arc::default();
        let app = Router::new()
            .route(
                "/api/public/otel/v1/traces",
                post(
                    |State(received): State<Received>,
                     headers: HeaderMap,
                     axum::Json(body): axum::Json<Value>| async move {
                        lock(&received).push((headers, body));
                        "{}"
                    },
                ),
            )
            .with_state(Arc::clone(&received));
        let Ok(listener) = tokio::net::TcpListener::bind("127.0.0.1:0").await else {
            panic!("bind failed");
        };
        let Ok(address) = listener.local_addr() else {
            panic!("no address");
        };
        tokio::spawn(async move { axum::serve(listener, app).await });

        let tracer = LangfuseTracer::spawn(LangfuseConfig {
            base_url: format!("http://{address}/"),
            public_key: "pk".into(),
            secret_key: "sk".into(),
        });
        tracer.record(generation());
        tracer.record(Span {
            name: "turn".into(),
            ..generation()
        });
        for _ in 0..50 {
            if !lock(&received).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let received = lock(&received);
        assert_eq!(received.len(), 1);
        let (headers, body) = &received[0];
        assert_eq!(headers["authorization"], "Basic cGs6c2s=");
        assert_eq!(headers["x-langfuse-ingestion-version"], "4");
        let spans = &body["resourceSpans"][0]["scopeSpans"][0]["spans"];
        assert_eq!(spans.as_array().map(Vec::len), Some(2));
    }
}
