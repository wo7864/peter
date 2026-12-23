//! 새 메일이 오면 Google이 Pub/Sub 토픽으로 알리고, Peter가 그 구독을 길게 기다리다 바로 동기화한다.
//! 바깥에서 들어오는 주소가 필요 없다(Peter가 나가서 기다린다). 알림에는 메일 내용이 없고 "무언가 왔다"만
//! 있어서, 받으면 평소 동기화(`historyId` 이후만 읽기)를 깨우는 것으로 충분하다.

use std::time::Duration;

use gmail::GmailClient;
use serde_json::{Value, json};

const TOPIC: &str = "peter-gmail";
const SUBSCRIPTION: &str = "peter-gmail-pull";
/// Gmail이 알림을 게시하는 Google 계정.
const PUBLISHER: &str = "serviceAccount:gmail-api-push@system.gserviceaccount.com";
/// `watch`는 7일 뒤 끊기므로 하루마다 다시 건다.
pub const RENEW: Duration = Duration::from_secs(24 * 60 * 60);

/// 알림을 켠 설정.
#[derive(Debug, Clone)]
pub struct Push {
    /// Pub/Sub이 켜진 Google Cloud 프로젝트 id.
    pub project: String,
    pub base: String,
}

impl Push {
    pub const DEFAULT_BASE: &'static str = "https://pubsub.googleapis.com";

    fn topic(&self) -> String {
        format!("projects/{}/topics/{TOPIC}", self.project)
    }

    fn subscription(&self) -> String {
        format!("projects/{}/subscriptions/{SUBSCRIPTION}", self.project)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/v1/{path}", self.base.trim_end_matches('/'))
    }
}

/// 토픽·구독을 만들고(이미 있으면 그대로) Gmail `watch`를 건다. 몇 번을 불러도 같다.
pub async fn setup(push: &Push, gmail: &GmailClient, http: &reqwest::Client) -> Result<(), String> {
    let token = gmail.token().await.map_err(|error| error.0)?;
    let call = |request: reqwest::RequestBuilder| {
        let token = token.clone();
        async move {
            let response = request
                .bearer_auth(token)
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(|error| format!("Pub/Sub에 닿지 못했습니다: {error}"))?;
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            // 이미 있으면(409) 괜찮다.
            if status.is_success() || status.as_u16() == 409 {
                return Ok(serde_json::from_str::<Value>(&text).unwrap_or(Value::Null));
            }
            Err(format!("Pub/Sub 오류 {status}: {}", text.chars().take(300).collect::<String>()))
        }
    };
    call(http.put(push.url(&push.topic())).json(&json!({}))).await?;
    let topic = push.topic();
    let mut policy = call(http.get(push.url(&format!("{topic}:getIamPolicy")))).await?;
    let bindings = policy["bindings"].as_array().cloned().unwrap_or_default();
    let granted = bindings.iter().any(|binding| {
        binding["role"] == "roles/pubsub.publisher"
            && binding["members"].as_array().is_some_and(|members| members.iter().any(|m| m == PUBLISHER))
    });
    if !granted {
        let mut bindings = bindings;
        bindings.push(json!({"role": "roles/pubsub.publisher", "members": [PUBLISHER]}));
        policy["bindings"] = Value::Array(bindings);
        call(http.post(push.url(&format!("{topic}:setIamPolicy"))).json(&json!({"policy": policy}))).await?;
    }
    call(
        http.put(push.url(&push.subscription()))
            .json(&json!({"topic": topic, "ackDeadlineSeconds": 30})),
    )
    .await?;
    gmail.watch(&topic).await.map_err(|error| error.0)
}

/// 알림이 올 때까지 기다린다. 받은 개수(0이면 시간이 다 된 것)를 돌려준다.
pub async fn wait(push: &Push, gmail: &GmailClient, http: &reqwest::Client) -> Result<usize, String> {
    let token = gmail.token().await.map_err(|error| error.0)?;
    let subscription = push.subscription();
    let response = http
        .post(push.url(&format!("{subscription}:pull")))
        .bearer_auth(&token)
        .timeout(Duration::from_secs(90))
        .json(&json!({"maxMessages": 20}))
        .send()
        .await
        .map_err(|error| format!("Pub/Sub에 닿지 못했습니다: {error}"))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(format!("Pub/Sub 오류 {status}: {body}"));
    }
    let ids: Vec<Value> = body["receivedMessages"]
        .as_array()
        .map(|messages| messages.iter().map(|m| m["ackId"].clone()).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        return Ok(0);
    }
    let count = ids.len();
    http.post(push.url(&format!("{subscription}:acknowledge")))
        .bearer_auth(&token)
        .timeout(Duration::from_secs(30))
        .json(&json!({"ackIds": ids}))
        .send()
        .await
        .map_err(|error| format!("Pub/Sub에 닿지 못했습니다: {error}"))?;
    Ok(count)
}
