//! 본문 추출과, 가짜 Gmail 서버를 상대로 한 검색·정리 흐름.

use std::sync::Mutex;

use axum::{
    Form, Json, Router,
    extract::{Path, State},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use domain::event::EventSink;
use google_oauth::Credentials;
use serde_json::{Value, json};

use super::*;
use crate::message::{MAX_BODY_CHARS, Message, strip_html};

fn message(value: Value) -> Message {
    serde_json::from_value(value).unwrap()
}

#[test]
fn body_prefers_plain_text_and_falls_back_to_html() {
    let plain = URL_SAFE_NO_PAD.encode("안녕하세요\n회의는 10시입니다.");
    let html =
        URL_SAFE_NO_PAD.encode("<html><style>p{}</style><p>Hi&nbsp;<b>there</b></p><br>bye</html>");
    let both = message(json!({
        "id": "m",
        "payload": { "mimeType": "multipart/alternative", "headers": [{ "name": "subject", "value": "제목" }], "parts": [
            { "mimeType": "text/html", "body": { "data": html } },
            { "mimeType": "text/plain", "body": { "data": plain } }
        ]}
    }));
    assert_eq!(both.header("Subject"), Some("제목"));
    assert_eq!(
        both.body_text(MAX_BODY_CHARS),
        "안녕하세요\n회의는 10시입니다."
    );

    let html_only = message(json!({
        "id": "m", "snippet": "s",
        "payload": { "mimeType": "text/html", "body": { "data": html } }
    }));
    assert_eq!(html_only.body_text(MAX_BODY_CHARS), "Hi there\nbye");

    let empty = message(json!({ "id": "m", "snippet": "미리보기" }));
    assert_eq!(empty.body_text(MAX_BODY_CHARS), "미리보기");
}

#[test]
fn strip_html_drops_scripts_and_decodes_entities() {
    assert_eq!(
        strip_html("<script>alert(1)</script><div>A &amp; B</div><div>&lt;ok&gt;</div>"),
        "A & B\n<ok>"
    );
}

#[derive(Default)]
struct Fake {
    token_requests: usize,
    created: Vec<String>,
    modified: Vec<Value>,
}

type Shared = Arc<Mutex<Fake>>;

async fn token(
    State(fake): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> Json<Value> {
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "refresh");
    fake.lock().unwrap().token_requests += 1;
    Json(json!({ "access_token": "access", "expires_in": 3600 }))
}

async fn list_messages() -> Json<Value> {
    Json(json!({ "messages": [{ "id": "a" }, { "id": "b" }] }))
}

async fn get_message(Path(id): Path<String>) -> Json<Value> {
    Json(json!({
        "id": id,
        "labelIds": ["INBOX", "Label_1"],
        "snippet": format!("snippet {id}"),
        "payload": { "headers": [
            { "name": "From", "value": "보낸이 <a@example.com>" },
            { "name": "Subject", "value": format!("제목 {id}") }
        ]}
    }))
}

async fn list_labels(State(fake): State<Shared>) -> Json<Value> {
    let mut labels = vec![
        json!({ "id": "INBOX", "name": "INBOX", "type": "system" }),
        json!({ "id": "UNREAD", "name": "UNREAD", "type": "system" }),
        json!({ "id": "Label_1", "name": "비서/중요", "type": "user" }),
    ];
    for (index, name) in fake.lock().unwrap().created.iter().enumerate() {
        labels.push(json!({ "id": format!("New_{index}"), "name": name, "type": "user" }));
    }
    Json(json!({ "labels": labels }))
}

async fn create_label(State(fake): State<Shared>, Json(body): Json<Value>) -> Json<Value> {
    let mut fake = fake.lock().unwrap();
    let name = body["name"].as_str().unwrap().to_owned();
    let id = format!("New_{}", fake.created.len());
    fake.created.push(name.clone());
    Json(json!({ "id": id, "name": name, "type": "user" }))
}

async fn batch_modify(State(fake): State<Shared>, Json(body): Json<Value>) {
    fake.lock().unwrap().modified.push(body);
}

async fn fake_gmail() -> (Arc<GmailClient>, Shared) {
    let fake = Shared::default();
    let app = Router::new()
        .route("/token", post(token))
        .route("/gmail/v1/users/me/messages", get(list_messages))
        .route(
            "/gmail/v1/users/me/messages/batchModify",
            post(batch_modify),
        )
        .route("/gmail/v1/users/me/messages/{id}", get(get_message))
        .route(
            "/gmail/v1/users/me/labels",
            get(list_labels).post(create_label),
        )
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = GmailClient::new(GmailConfig {
        credentials: Credentials {
            token_url: format!("{base}/token"),
            ..Credentials::new("id".into(), "secret".into(), "refresh".into())
        },
        api_base: base.clone(),
    });
    (Arc::new(client), fake)
}

struct NoSink;

impl EventSink for NoSink {
    fn emit(&self, _event: domain::event::AgentEvent) {}
}

async fn call(toolset: &Toolset, name: &str, input: Value) -> ToolOutput {
    let tool = toolset
        .tools
        .iter()
        .find(|tool| tool.spec().name == name)
        .unwrap();
    tool.call(
        input,
        &ToolContext {
            sink: &NoSink,
            session_id: None,
        },
    )
    .await
}

#[tokio::test]
async fn search_lists_messages_with_label_names() {
    let (client, fake) = fake_gmail().await;
    let toolset = toolset(client);
    let output = call(&toolset, "gmail_search", json!({})).await;
    assert!(!output.is_error, "{}", output.summary());
    let text = output.summary();
    assert!(
        text.starts_with("2 messages for `in:inbox newer_than:1d`"),
        "{text}"
    );
    assert!(text.contains(
        "id: a | ? | From: 보낸이 <a@example.com> | Subject: 제목 a | labels: INBOX, 비서/중요"
    ));
    assert!(text.contains("snippet b"));
    assert_eq!(
        fake.lock().unwrap().token_requests,
        1,
        "the access token is cached"
    );
}

#[test]
fn body_limit_shrinks_with_more_messages() {
    assert_eq!(body_limit(1), MAX_BODY_CHARS);
    assert_eq!(body_limit(8), 3_000);
    assert_eq!(body_limit(20), MIN_BODY_CHARS);
}

#[tokio::test]
async fn read_fetches_many_messages_in_one_call() {
    let (client, fake) = fake_gmail().await;
    let toolset = toolset(client);
    let output = call(&toolset, "gmail_read", json!({ "ids": ["a", "b", "a"] })).await;
    assert!(!output.is_error, "{}", output.summary());
    let text = output.summary();
    assert_eq!(text.matches("\n\n---\n\n").count(), 1, "{text}");
    assert!(text.contains("Subject: 제목 a") && text.contains("Subject: 제목 b"));
    assert_eq!(fake.lock().unwrap().token_requests, 1);

    let too_many: Vec<String> = (0..=MAX_READ).map(|index| index.to_string()).collect();
    assert!(
        call(&toolset, "gmail_read", json!({ "ids": too_many }))
            .await
            .is_error
    );
}

#[tokio::test]
async fn modify_creates_missing_labels_and_archives() {
    let (client, fake) = fake_gmail().await;
    let toolset = toolset(client);
    let output = call(
        &toolset,
        "gmail_modify",
        json!({ "ids": ["a", "b"], "add_labels": ["비서/중요", "비서/광고"], "remove_labels": ["inbox", "UNREAD"] }),
    )
    .await;
    assert!(!output.is_error, "{}", output.summary());
    assert!(output.summary().contains("Created labels: 비서/광고."));
    let fake = fake.lock().unwrap();
    assert_eq!(fake.created, ["비서/광고"]);
    assert_eq!(
        fake.modified,
        [
            json!({ "ids": ["a", "b"], "addLabelIds": ["Label_1", "New_0"], "removeLabelIds": ["INBOX", "UNREAD"] })
        ]
    );
}

#[tokio::test]
async fn modify_refuses_trash_and_unknown_labels() {
    let (client, fake) = fake_gmail().await;
    let toolset = toolset(client);
    let trash = call(
        &toolset,
        "gmail_modify",
        json!({ "ids": ["a"], "add_labels": ["trash"] }),
    )
    .await;
    assert!(trash.is_error);
    let unknown = call(
        &toolset,
        "gmail_modify",
        json!({ "ids": ["a"], "remove_labels": ["없음"] }),
    )
    .await;
    assert!(unknown.is_error);
    assert!(fake.lock().unwrap().modified.is_empty());
}
