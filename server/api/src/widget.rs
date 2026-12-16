//! 바탕 화면 위젯(항상 위에 뜨는 작은 창)이 읽는 API.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::ids::{ProjectId, SessionId};
use serde::Serialize;

use crate::{AppState, error::failed};

/// 답을 기다리거나 진행 중인 대화.
#[derive(Serialize)]
struct GlanceItem {
    session: SessionId,
    project: ProjectId,
    title: Option<String>,
    question: Option<String>,
    options: Vec<String>,
    running: bool,
    activity: Option<String>,
    since: Option<u64>,
}

pub async fn glance(State(state): State<AppState>) -> Response {
    match state.projects.glance() {
        Ok(list) => Json(
            list.into_iter()
                .map(|item| {
                    let (question, options) = item.decision.unzip();
                    GlanceItem {
                        session: item.session,
                        project: item.project,
                        title: item.title,
                        question,
                        options: options.unwrap_or_default(),
                        running: item.running,
                        activity: item.activity,
                        since: item.since,
                    }
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(error) => failed(&error),
    }
}

#[derive(Serialize)]
struct Reply {
    running: bool,
    activity: Option<String>,
    /// 마지막 턴에 쓴 글.
    text: String,
}

/// 위젯에서 시킨 일의 답.
pub async fn reply(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(session) = state.sessions.get(&SessionId::new(id)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    Json(Reply {
        running: session.is_running(),
        activity: session.log().activity(),
        text: session.log().last_turn_text(),
    })
    .into_response()
}
