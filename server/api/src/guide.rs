//! 게임존이 읽는 정보: 게임 목록, 켜진 툴셋의 지침과 도구, 플레이북.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use domain::{
    event::AgentEvent,
    game::{GameInfo, GameStatusSource},
    ids::SessionId,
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
    /// 게임 id별 진행 기록 파일.
    pub journals: HashMap<String, PathBuf>,
}

/// 게임의 진행 기록 원문.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GameJournal {
    pub path: String,
    /// 마크다운 원문. 아직 없으면 빈 문자열.
    pub text: String,
}

/// 이 게임 도구를 부른 세션 하나.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlaySession {
    pub id: SessionId,
    pub title: Option<String>,
    #[ts(type = "number")]
    pub created_at: u64,
    pub running: bool,
    /// 첫 지시가 예약의 지시문과 같으면 예약 실행이다.
    pub scheduled: bool,
    /// 모든 도구 호출 수.
    pub tool_calls: u32,
    /// 그중 이 게임 도구 호출 수.
    pub game_calls: u32,
    /// 마지막 답의 첫 줄.
    pub result: Option<String>,
}

/// 최근 세션을 이만큼만 훑는다.
const SESSION_SCAN: usize = 300;
/// 돌려줄 세션 수.
const SESSION_LIMIT: usize = 40;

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

pub async fn game_journal(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(path) = state.guide.journals.get(&id) else {
        return (StatusCode::NOT_FOUND, "game not found").into_response();
    };
    let text = match tokio::fs::read_to_string(path).await {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            tracing::error!(%error, path = %path.display(), "failed to read the game journal");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to read the journal",
            )
                .into_response();
        }
    };
    Json(GameJournal {
        path: path.display().to_string(),
        text,
    })
    .into_response()
}

/// 이 게임 도구를 부른 최근 세션(예약 실행과 직접 지시 모두).
pub async fn game_sessions(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(game) = state.guide.games.iter().find(|game| game.id == id) else {
        return (StatusCode::NOT_FOUND, "game not found").into_response();
    };
    let tools: Vec<String> = state
        .guide
        .toolsets
        .iter()
        .filter(|toolset| toolset.id == game.toolset)
        .flat_map(|toolset| toolset.tools.iter().map(|tool| tool.name.clone()))
        .collect();
    let prompts: Vec<String> = state
        .schedules
        .list()
        .map(|list| {
            list.into_iter()
                .map(|status| status.schedule.prompt)
                .collect()
        })
        .unwrap_or_default();
    let sessions = Arc::clone(&state.sessions);
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<PlaySession>, String> {
        let mut found = Vec::new();
        for summary in sessions
            .list()
            .map_err(|error| error.to_string())?
            .into_iter()
            .take(SESSION_SCAN)
        {
            let events = match sessions.saved_events(&summary.meta.id) {
                Ok(events) => events,
                Err(error) => {
                    tracing::warn!(%error, session = %summary.meta.id, "skipping unreadable session");
                    continue;
                }
            };
            let mut first_prompt = None;
            let (mut tool_calls, mut game_calls) = (0, 0);
            let mut text = String::new();
            for event in events {
                match event.event {
                    AgentEvent::UserMessage { text: prompt, .. } => {
                        first_prompt.get_or_insert(prompt);
                        text.clear();
                    }
                    AgentEvent::ToolCallStarted { name, .. } => {
                        tool_calls += 1;
                        if tools.contains(&name) {
                            game_calls += 1;
                        }
                        text.clear();
                    }
                    AgentEvent::TextDelta { text: delta } => text.push_str(&delta),
                    _ => {}
                }
            }
            if game_calls == 0 {
                continue;
            }
            found.push(PlaySession {
                id: summary.meta.id,
                title: summary.meta.title,
                created_at: summary.meta.created_at,
                running: summary.running,
                scheduled: first_prompt.is_some_and(|prompt| prompts.iter().any(|p| p.trim() == prompt.trim())),
                tool_calls,
                game_calls,
                result: text
                    .lines()
                    .map(|line| line.trim().trim_matches('*').trim())
                    .find(|line| !line.is_empty())
                    .map(str::to_owned),
            });
            if found.len() >= SESSION_LIMIT {
                break;
            }
        }
        Ok(found)
    })
    .await;
    match found {
        Ok(Ok(found)) => Json(found).into_response(),
        Ok(Err(error)) => {
            tracing::error!(%error, "failed to list game sessions");
            (StatusCode::INTERNAL_SERVER_ERROR, "failed to list sessions").into_response()
        }
        Err(error) => {
            tracing::error!(%error, "game session task failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub async fn toolsets(State(state): State<AppState>) -> Json<Vec<ToolsetInfo>> {
    let mut infos = state.guide.toolsets.clone();
    for source in state.mcp_tools.dynamic_sources() {
        infos.push(source.toolset_info());
    }
    Json(infos)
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
