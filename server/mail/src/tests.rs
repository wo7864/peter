//! 지어낸 머리글 표본으로 분류·맞추기·가리기와, 가짜 Gmail로 동기화부터 반영까지를 확인한다. 모델은 가짜다.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::NaiveDate;
use jobs::{NewApplication, Status};
use serde_json::{Value, json};

use crate::{
    ApplyRequest, CalendarEvent, CalendarPort, Judge, Kind, MailAccess, MailService, OAuthClient,
    Stage, Store,
    classify::{classify, company_from, excerpt, is_candidate, matching, redact},
};

fn date(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap_or_default()
}

#[test]
fn rules_read_results_interviews_and_card_bills() {
    let day = date("2026-12-15");
    let pass = classify("greetinghr.com", "[해늘랩] 서류 전형 결과 안내", "서류 전형에 합격하셨습니다.", day);
    assert_eq!((pass.kind, pass.fields.result, pass.ambiguous), (Kind::JobResult, Some(Stage::Pass), false));
    let fail = classify("saramin.co.kr", "전형 결과 안내", "아쉽게도 이번에는 함께하기 어렵습니다.", day);
    assert_eq!((fail.kind, fail.fields.result, fail.ambiguous), (Kind::JobResult, Some(Stage::Fail), false));
    let interview = classify(
        "ninehire.com",
        "1차 면접 일정 안내",
        "일시: 12월 22일(화) 오후 2시\n장소: 온라인(화상)",
        day,
    );
    assert_eq!(interview.kind, Kind::Interview);
    assert_eq!(interview.fields.datetime.as_deref(), Some("2026-12-22 14:00"));
    assert_eq!(interview.fields.place.as_deref(), Some("온라인(화상)"));
    let next_year = classify("ninehire.com", "면접 일정 안내", "일시 1/5 10:30", date("2026-12-28"));
    assert_eq!(next_year.fields.datetime.as_deref(), Some("2027-01-05 10:30"));
    let bill = classify(
        "samsungcard.com",
        "[삼성카드] 12월 이용대금 명세서",
        "결제일 2026.12.25 결제하실 금액 1,234,560원",
        day,
    );
    assert_eq!(bill.kind, Kind::CardBill);
    assert_eq!((bill.fields.amount, bill.fields.due.as_deref()), (Some(1_234_560), Some("2026-12-25")));
    let received = classify("wanted.co.kr", "지원이 완료되었습니다", "서류 합격 시 연락드립니다", day);
    assert_eq!((received.kind, received.ambiguous), (Kind::Other, false));
    let unclear = classify("greetinghr.com", "전형 결과 안내", "자세한 내용은 페이지에서 확인해 주세요", day);
    assert!(unclear.ambiguous);
}

#[test]
fn only_hiring_and_card_mail_is_read() {
    let companies = vec!["(주)해늘랩".to_owned()];
    assert!(is_candidate("원티드 <no-reply@wanted.co.kr>", "새 소식", &companies));
    assert!(is_candidate("해늘랩 <hr@haeneul.example>", "안녕하세요", &companies));
    assert!(is_candidate("a@b.example", "면접 안내", &companies));
    assert!(!is_candidate("친구 <friend@b.example>", "주말에 뭐 해", &companies));
    assert!(!is_candidate("a@notwanted.co.kr.example", "특가", &companies));
}

#[test]
fn personal_values_are_hidden_but_dates_stay() {
    let text = "홍길동님 010-1234-5678 test@example.com 계좌 110-234-567890 서울시 강남구 테헤란로 12, 면접 2026-12-22";
    let hidden = redact(text);
    for secret in ["홍길동", "1234-5678", "test@example.com", "567890", "테헤란로"] {
        assert!(!hidden.contains(secret), "{secret}: {hidden}");
    }
    assert!(hidden.contains("2026-12-22"));
    let long = format!("{}서류 합격 {}", "가".repeat(1_000), "나".repeat(1_000));
    let cut = excerpt(&long);
    assert!(cut.chars().count() <= 400 && cut.contains("합격"));
}

fn application(jobs: &jobs::Store, company: &str, status: Status, title: &str) -> i64 {
    jobs.add(
        NewApplication {
            company: company.into(),
            title: Some(title.into()),
            status: Some(status),
            applied_at: Some("2026-12-01".into()),
            ..NewApplication::default()
        },
        "user",
        true,
    )
    .map_or(0, |item| item.id)
}

#[test]
fn a_mail_matches_one_application_or_none() {
    let jobs = jobs::Store::in_memory().unwrap_or_else(|error| panic!("{error}"));
    let first = application(&jobs, "해늘랩", Status::Applied, "Backend Engineer");
    application(&jobs, "모래소프트", Status::Applied, "Frontend");
    let list = jobs.applications().unwrap_or_default();
    let found = matching(&list, "그리팅 <no-reply@greetinghr.com>", "[해늘랩] 서류 결과", "", date("2026-12-10"));
    assert_eq!(found.map(|(item, _)| item.id), Some(first));
    assert!(matching(&list, "no-reply@greetinghr.com", "서류 결과", "", date("2026-12-10")).is_none());
    // 지원하기 전에 온 메일은 그 지원의 것이 아니다.
    assert!(matching(&list, "no-reply@greetinghr.com", "[해늘랩] 서류 결과", "", date("2026-11-01")).is_none());
}

// ── 동기화 ──

#[derive(Default)]
struct Calendar(Mutex<Vec<CalendarEvent>>);

impl CalendarPort for Calendar {
    fn add(&self, event: CalendarEvent) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?.push(event);
        Ok(())
    }
}

#[derive(Default)]
struct Model(Mutex<Vec<String>>);

#[async_trait]
impl Judge for Model {
    async fn judge(&self, prompt: String) -> Result<String, String> {
        self.0.lock().map_err(|e| e.to_string())?.push(prompt);
        Ok(r#"{"kind":"other","result":null,"confidence":0.9}"#.into())
    }
}

type Mails = Arc<HashMap<String, Value>>;

fn mail(id: &str, from: &str, subject: &str, body: &str) -> (String, Value) {
    let value = json!({
        "id": id,
        "internalDate": "1797300000000",
        "labelIds": ["INBOX"],
        "payload": {
            "mimeType": "text/plain",
            "headers": [{"name": "From", "value": from}, {"name": "Subject", "value": subject}],
            "body": {"data": URL_SAFE_NO_PAD.encode(body)},
        },
    });
    (id.to_owned(), value)
}

async fn fake_google(mails: Vec<(String, Value)>) -> String {
    let ids: Vec<Value> = mails.iter().map(|(id, _)| json!({ "id": id })).collect();
    let state: Mails = Arc::new(mails.into_iter().collect());
    let app = Router::new()
        .route(
            "/token",
            post(|| async {
                Json(json!({ "access_token": "a", "refresh_token": "r", "scope": crate::SCOPE, "expires_in": 3600 }))
            }),
        )
        .route(
            "/gmail/v1/users/me/profile",
            get(|| async { Json(json!({ "emailAddress": "me@example.com", "historyId": "1" })) }),
        )
        .route(
            "/gmail/v1/users/me/messages",
            get(move || {
                let ids = ids.clone();
                async move { Json(json!({ "messages": ids })) }
            }),
        )
        .route(
            "/gmail/v1/users/me/history",
            get(|| async { Json(json!({ "historyId": "2" })) }),
        )
        .route(
            "/gmail/v1/users/me/messages/{id}",
            get(
                |State(mails): State<Mails>, Path(id): Path<String>, Query(_): Query<Vec<(String, String)>>| async move {
                    Json(mails.get(&id).cloned().unwrap_or_default())
                },
            ),
        )
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap_or_else(|e| panic!("{e}"));
    let address = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

#[tokio::test]
async fn from_consent_to_applying_a_suggestion() {
    let base = fake_google(vec![
        mail("m1", "그리팅 <no-reply@greetinghr.com>", "[해늘랩] 1차 면접 일정 안내", "면접 일시: 12월 22일 오후 2시"),
        mail("m2", "no-reply@saramin.co.kr", "전형 결과 안내", "아쉽게도 모시지 못하게 되었습니다"),
        mail("m3", "친구 <f@b.example>", "주말에 뭐 해", "놀자"),
        mail("m4", "no-reply@greetinghr.com", "전형 결과 안내", "페이지에서 확인해 주세요"),
        mail("m5", "그리팅 <no-reply@greetinghr.com>", "[모래소프트] 서류 전형 결과 안내", "서류 전형에 합격하셨습니다."),
    ])
    .await;
    let jobs = Arc::new(
        jobs::JobService::new(Arc::new(jobs::Store::in_memory().unwrap_or_else(|e| panic!("{e}"))), None)
            .unwrap_or_else(|e| panic!("{e}")),
    );
    let id = application(jobs.store(), "해늘랩", Status::Passed, "Backend");
    let sure = application(jobs.store(), "모래소프트", Status::Applied, "Frontend");
    let calendar = Arc::new(Calendar::default());
    let model = Arc::new(Model::default());
    let store = Arc::new(Store::in_memory().unwrap_or_else(|e| panic!("{e}")));
    let service = MailService::new(
        Arc::clone(&store),
        Arc::clone(&jobs),
        Arc::new(ledger::Ledger::in_memory(ledger::Config::default()).unwrap_or_else(|e| panic!("{e}"))),
        Some(MailAccess {
            client: OAuthClient {
                client_id: "id".into(),
                client_secret: "secret".into(),
                token_url: format!("{base}/token"),
                redirect_uri: "http://127.0.0.1:7878/api/mail/oauth/callback".into(),
                pubsub: false,
            },
            api_base: base,
            push: None,
        }),
        Arc::clone(&calendar) as _,
        Arc::default(),
    );
    service.set_judge(Arc::clone(&model) as _);

    // 동의 주소는 읽기 범위만 요청하고, state가 다르면 받지 않는다.
    let url = service.connect_url().unwrap_or_else(|e| panic!("{e}"));
    assert!(url.contains("gmail.readonly") && !url.contains("include_granted_scopes"));
    assert!(service.connected("wrong", "code").await.is_err());
    let state = url.split("state=").nth(1).and_then(|rest| rest.split('&').next()).unwrap_or_default();
    assert_eq!(service.connected(state, "code").await.ok().as_deref(), Some("me@example.com"));

    let stats = service.sync().await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((stats.fetched, stats.model_calls), (5, 1));
    // 규칙으로 확실한 서류 결과는 묻지 않고 반영하고, 되돌릴 수 있게 남긴다.
    assert_eq!(jobs.store().application(sure).map(|item| item.status).ok(), Some(Status::Passed));
    let done = jobs.store().done_recent().unwrap_or_default();
    assert!(done.iter().any(|item| item.application_id == Some(sure) && item.actor == "gmail" && item.undo));
    assert!(jobs.store().meta(jobs::SYNC_SOON).is_some());
    let prompts = model.0.lock().map(|list| list.clone()).unwrap_or_default();
    assert!(prompts[0].contains("해늘랩"));

    let found = service.suggestions("suggested").unwrap_or_default();
    assert_eq!(found.len(), 2);
    let interview = found.iter().find(|item| item.kind == Kind::Interview).unwrap_or_else(|| panic!("no interview"));
    assert_eq!(interview.application_id, Some(id));
    assert_eq!((interview.before.as_deref(), interview.after.as_deref()), (Some("passed"), Some("interview")));
    assert!(interview.actions.contains(&"both"));
    let unknown = found.iter().find(|item| item.application_id.is_none()).unwrap_or_else(|| panic!("no unmatched"));
    assert_eq!(unknown.actions, ["link", "ignore"]);
    assert!(service.apply(unknown.id, ApplyRequest::default()).is_err());

    service
        .apply(interview.id, ApplyRequest { status: true, calendar: true })
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(service.apply(interview.id, ApplyRequest::default()).is_err());
    assert_eq!(jobs.store().application(id).map(|item| item.status).ok(), Some(Status::Interview));
    assert!(jobs.store().events(id).unwrap_or_default().iter().any(|event| event.actor == "gmail"));
    assert_eq!(calendar.0.lock().map(|list| list.len()).unwrap_or_default(), 1);
    assert_eq!(jobs.store().undo(id).map(|item| item.status).ok(), Some(Status::Passed));

    // "아니에요"는 같은 메일을 다시 묻지 않는 규칙을 남긴다.
    service.dismiss(unknown.id, true).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(service.rules().unwrap_or_default().len(), 1);
    assert!(service.suggestions("suggested").unwrap_or_default().is_empty());

    service.disconnect().await.unwrap_or_else(|e| panic!("{e}"));
    let status = service.status().unwrap_or_else(|e| panic!("{e}"));
    assert!(!status.connected && status.email.is_none() && status.rules == 0);
    assert!(store.meta("refresh_token").is_none());
}

#[tokio::test]
async fn a_push_notice_sets_up_the_topic_and_wakes_the_sync() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let pulls = Arc::new(AtomicUsize::new(0));
    let calls: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = Arc::clone(&calls);
    let counter = Arc::clone(&pulls);
    let app = Router::new()
        .route("/token", post(|| async { Json(json!({ "access_token": "a", "expires_in": 3600 })) }))
        .route(
            "/gmail/v1/users/me/watch",
            post({
                let log = Arc::clone(&log);
                move |Json(body): Json<Value>| async move {
                    log.lock().map(|mut l| l.push(format!("watch {}", body["topicName"]))).ok();
                    Json(json!({ "historyId": "9" }))
                }
            }),
        )
        .route(
            "/v1/{*path}",
            axum::routing::any({
                let log = Arc::clone(&log);
                move |Path(path): Path<String>, _body: axum::body::Bytes| {
                    let (log, counter) = (Arc::clone(&log), Arc::clone(&counter));
                    async move {
                        log.lock().map(|mut l| l.push(path.clone())).ok();
                        if path.ends_with(":pull") {
                            let first = counter.fetch_add(1, Ordering::SeqCst) == 0;
                            let messages = if first { json!([{ "ackId": "x" }]) } else { json!([]) };
                            return Json(json!({ "receivedMessages": messages }));
                        }
                        Json(json!({}))
                    }
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap_or_else(|e| panic!("{e}"));
    let base = format!("http://{}", listener.local_addr().unwrap_or_else(|e| panic!("{e}")));
    tokio::spawn(async move { axum::serve(listener, app).await });

    let mut credentials = google_oauth::Credentials::new("id".into(), "secret".into(), "r".into());
    credentials.token_url = format!("{base}/token");
    let client = gmail::GmailClient::new(gmail::GmailConfig { credentials, api_base: base.clone() });
    let push = crate::Push { project: "demo".into(), base };
    let http = reqwest::Client::new();
    crate::push::setup(&push, &client, &http).await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(crate::push::wait(&push, &client, &http).await, Ok(1));
    assert_eq!(crate::push::wait(&push, &client, &http).await, Ok(0));
    let seen = calls.lock().map(|l| l.clone()).unwrap_or_default();
    assert!(seen.iter().any(|c| c == "projects/demo/topics/peter-gmail"));
    assert!(seen.iter().any(|c| c.ends_with(":setIamPolicy")));
    assert!(seen.iter().any(|c| c.contains("subscriptions/peter-gmail-pull:acknowledge")));
    assert!(seen.iter().any(|c| c == "watch \"projects/demo/topics/peter-gmail\""));
}

#[test]
fn a_platform_mail_names_the_company_from_its_subject() {
    let name = |domain: &str, sender: &str, subject: &str| company_from(domain, sender, subject);
    assert_eq!(name("rememberapp.co.kr", "리멤버", "(주)가나다랩에서 전형 결과 안내드립니다").as_deref(), Some("가나다랩"));
    assert_eq!(name("saramin.co.kr", "사람인", "[사람인] 에이전트핏- (주)라마소프트에 입사지원을 제안합니다.").as_deref(), Some("라마소프트"));
    assert_eq!(name("example.ai", "Acme", "[아크미 채용] ○○ 님, 지원해 주셔서 감사합니다.").as_deref(), Some("아크미"));
    assert_eq!(name("greetinghr.com", "주식회사 바사", "서류 전형 결과 안내").as_deref(), Some("바사"));
    // 플랫폼 이름이나 개인 이름은 회사가 아니다.
    assert_eq!(name("rememberapp.co.kr", "리멤버", "전형 결과 안내"), None);
    assert_eq!(name("corp.example.com", "홍길동", "서류전형 결과 안내"), None);
}

#[test]
fn an_application_is_found_by_the_name_in_its_parentheses_too() {
    let jobs = jobs::Store::in_memory().unwrap_or_else(|error| panic!("{error}"));
    let id = application(&jobs, "라이너(Liner)", Status::Applied, "PM");
    let list = jobs.applications().unwrap_or_default();
    let found = matching(&list, "Liner <hr@greetinghr.com>", "[Liner] 소중한 지원에 감사드립니다.", "", date("2026-12-10"));
    assert_eq!(found.map(|(item, _)| item.id), Some(id));
}

#[test]
fn a_thank_you_for_applying_mail_is_not_taken_as_a_rejection_by_rule() {
    let sure = classify("example.ai", "[아크미 채용] 지원해 주셔서 감사합니다", "제한된 인원으로 운영되어 아쉽게도", date("2026-12-10"));
    assert!(sure.ambiguous);
    let plain = classify("example.ai", "[아크미] 서류 전형 결과 안내", "아쉽게도 함께하지 못하게 되었습니다", date("2026-12-10"));
    assert!(!plain.ambiguous);
}
