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
    game::{GameInfo, GameStatusSource, StrategyMeta, StrategySource},
    ids::{ScheduleId, SessionId},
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

/// 감독관의 지금 방향(전략 메모).
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GameStrategy {
    /// 마크다운 원문. 첫 줄은 목표, 둘째 줄은 이유, 이어서 `- ` 실행 항목. 아직 없으면 빈 문자열.
    pub text: String,
    /// 누가 마지막으로 고쳤는지. 모르면 없음.
    pub source: Option<StrategySource>,
    /// 마지막으로 고친 때(ms). 정보 파일이 없으면 메모 파일의 수정 시각.
    #[ts(type = "number | null")]
    pub updated_at: Option<u64>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct StrategyDraft {
    pub text: String,
}

/// 감독관 대화를 시작한 결과.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GameTalk {
    pub session_id: SessionId,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct GameRestart {
    /// 다시 돌릴 플레이 예약.
    pub schedule_id: String,
}

/// 감독관 대화 세션의 첫 지시. 화면에는 보이지 않는다.
pub const TALK_PROMPT: &str = "\
[게임존 감독관 대화] 너는 인플레이션 RPG를 맡은 감독관이다. 지금은 플레이하지 않고 사용자와 앞으로의 방향을 의논한다.
- 기기를 움직이는 도구(irpg_fight, irpg_goto, irpg_move, irpg_boss, irpg_allocate, irpg_shop, irpg_preset, irpg_bonus, irpg_new_run, irpg_input 등)와 irpg_strategy_update, irpg_journal의 append는 쓰지 않는다. 플레이는 따로 도는 실행이 한다.
- irpg_journal로 기록과 지금 방향을 읽는다. 지금 판 상태가 필요하면 irpg_status만 쓴다.
- 첫 답: 지금 방향과 최근 성과(평균 레벨, 막힌 곳)를 두세 문장으로 말하고 사용자의 생각을 묻는다.
- 방향을 바꾸기로 하면 새 방향 전문을 ```direction 블록 하나로 낸다. 첫 줄은 목표 한 문장, 둘째 줄은 이유 한 문장, 이어서 `- `로 시작하는 실행 항목 몇 줄(능력치 비율, 사냥터, 상점 우선순위 등). 사용자가 화면에서 확정해야 저장된다.
- 답은 짧은 한국어로 한다.";

/// "지금 판 버리고 새로 시작"이 플레이 지시 앞에 붙이는 말.
pub const RESTART_NOTE: &str = "\
[사용자 지시: 지금 판을 버리고 새로 시작] 사용자가 게임존에서 감독관과 방향을 정한 뒤 지금 판을 버리라고 했다. \
irpg_journal로 지금 방향을 먼저 읽고, irpg_new_run을 `abandon: true`로 불러 지금 판을 버리고 새 판을 시작한다. \
그다음 진행 기록에 `판을 버리고 새로 시작(사용자 지시)`이라고 짧게 남기고, 아래 평소 지시대로 지금 방향을 따라 진행한다.";

fn strategy_file(state: &AppState, id: &str) -> Option<std::path::PathBuf> {
    state
        .guide
        .journals
        .get(id)
        .map(|journal| domain::game::strategy_path(journal))
}

pub async fn game_strategy(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(path) = strategy_file(&state, &id) else {
        return (StatusCode::NOT_FOUND, "game not found").into_response();
    };
    let text = match tokio::fs::read_to_string(&path).await {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            tracing::error!(%error, path = %path.display(), "failed to read the strategy");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to read the strategy",
            )
                .into_response();
        }
    };
    let meta: Option<StrategyMeta> =
        tokio::fs::read_to_string(domain::game::strategy_meta_path(&path))
            .await
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok());
    let modified = tokio::fs::metadata(&path)
        .await
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
    Json(GameStrategy {
        text,
        source: meta.map(|meta| meta.source),
        updated_at: meta.map(|meta| meta.updated_at).or(modified),
    })
    .into_response()
}

/// 사용자가 감독관과 대화해서 확정한 방향을 저장한다.
pub async fn set_game_strategy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(draft): Json<StrategyDraft>,
) -> Response {
    let Some(path) = strategy_file(&state, &id) else {
        return (StatusCode::NOT_FOUND, "game not found").into_response();
    };
    let text = draft.text.trim();
    if text.is_empty() || text.chars().count() > 4000 {
        return (StatusCode::BAD_REQUEST, "text must be 1 to 4000 characters").into_response();
    }
    let meta = StrategyMeta {
        source: StrategySource::User,
        updated_at: domain::sys::now_millis(),
    };
    let saved = async {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&path, format!("{text}\n")).await?;
        tokio::fs::write(
            domain::game::strategy_meta_path(&path),
            serde_json::to_string(&meta).map_err(std::io::Error::other)?,
        )
        .await
    }
    .await;
    if let Err(error) = saved {
        tracing::error!(%error, path = %path.display(), "failed to save the strategy");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to save the strategy",
        )
            .into_response();
    }
    Json(GameStrategy {
        text: text.to_owned(),
        source: Some(meta.source),
        updated_at: Some(meta.updated_at),
    })
    .into_response()
}

/// 감독관과 대화할 게임존 세션을 새로 연다.
pub async fn game_talk(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    if !state.guide.journals.contains_key(&id) {
        return (StatusCode::NOT_FOUND, "game not found").into_response();
    }
    match state.sessions.create_game() {
        Ok(session) => {
            session.set_title("감독관과 대화");
            session.send(TALK_PROMPT.to_owned());
            Json(GameTalk {
                session_id: session.id().clone(),
            })
            .into_response()
        }
        Err(error) => {
            tracing::error!(%error, "failed to start the supervisor talk");
            (StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response()
        }
    }
}

/// 진행 중인 플레이를 멈추고 지금 판을 버린 뒤 새 판으로 다시 돌린다.
pub async fn game_restart(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<GameRestart>,
) -> Response {
    if !state.guide.journals.contains_key(&id) {
        return (StatusCode::NOT_FOUND, "game not found").into_response();
    }
    match state
        .schedules
        .restart(&ScheduleId::new(input.schedule_id), RESTART_NOTE)
    {
        Ok(status) => Json(crate::schedules::ScheduleInfo::from(status)).into_response(),
        Err(error) => crate::error::failed(&error),
    }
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
                scheduled: first_prompt.is_some_and(|prompt| prompts.iter().any(|p| prompt.trim().ends_with(p.trim()))),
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
