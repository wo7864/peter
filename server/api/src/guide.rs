//! 게임존이 읽는 정보: 게임 목록, 켜진 툴셋의 지침과 도구, 플레이북.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{
    game::{GameInfo, GameStatusSource},
    tool::ToolsetInfo,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::AppState;

/// 서버가 켤 때 정해지는 안내 정보.
#[derive(Clone, Default)]
pub struct Guide {
    /// 플레이북 폴더. 목록과 본문은 요청마다 새로 읽는다.
    pub playbooks: PathBuf,
    /// 켜진 툴셋(에이전트가 받는 지침과 도구 그대로).
    pub toolsets: Vec<ToolsetInfo>,
    /// 켜진 툴셋이 플레이하는 게임.
    pub games: Vec<GameInfo>,
    /// 게임 id별 화면 읽기. 화면을 읽을 수 있는 게임만 있다.
    pub statuses: HashMap<String, Arc<dyn GameStatusSource>>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlaybookSummary {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Playbook {
    pub name: String,
    pub description: String,
    /// 마크다운 본문(머리말 제외).
    pub body: String,
}

pub async fn games(State(state): State<AppState>) -> Json<Vec<GameInfo>> {
    Json(state.guide.games.clone())
}

/// 에이전트 없이 게임 화면을 읽은 지금 상태.
pub async fn game_status(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(source) = state.guide.statuses.get(&id) else {
        return (StatusCode::NOT_FOUND, "game not found").into_response();
    };
    match source.status().await {
        Ok(status) => Json(status).into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    }
}

pub async fn toolsets(State(state): State<AppState>) -> Json<Vec<ToolsetInfo>> {
    Json(state.guide.toolsets.clone())
}

pub async fn playbooks(State(state): State<AppState>) -> Response {
    let dir = state.guide.playbooks.clone();
    match tokio::task::spawn_blocking(move || playbooks::load(&dir)).await {
        Ok(Ok(list)) => Json(
            list.into_iter()
                .map(|playbook| PlaybookSummary {
                    name: playbook.name,
                    description: playbook.description,
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Ok(Err(error)) => {
            tracing::error!(%error, "failed to list playbooks");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to list playbooks",
            )
                .into_response()
        }
        Err(error) => {
            tracing::error!(%error, "playbook listing task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub async fn playbook(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    match playbooks::read(&state.guide.playbooks, &name).await {
        Ok((description, body)) => Json(Playbook {
            name,
            description: description.unwrap_or_default(),
            body,
        })
        .into_response(),
        Err(playbooks::ReadError::InvalidName) => {
            (StatusCode::BAD_REQUEST, "invalid playbook name").into_response()
        }
        Err(playbooks::ReadError::NotFound) => {
            (StatusCode::NOT_FOUND, "playbook not found").into_response()
        }
    }
}
