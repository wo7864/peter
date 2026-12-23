//! Peter의 개인 목표. 기상·푸시 상태와 분리하고, 화면을 열 때는 한 가지 행동만 추린다.
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::Path,
};

use axum::{Json, extract::State, http::StatusCode};
use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};

use super::{AppState, day};

#[cfg(test)]
mod tests;

const MAX_GOALS: usize = 100;
const RECENT: usize = 30;
type Failure = (StatusCode, &'static str);
const CONFLICT: Failure = (
    StatusCode::CONFLICT,
    "목록이나 날짜가 바뀌었어요. 최신 내용을 확인해 주세요.",
);
const READ_ERROR: Failure = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "목표 파일을 읽을 수 없어 원본을 그대로 두었어요.",
);
const WRITE_ERROR: Failure = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "목표를 저장하지 못했어요. 잠시 후 다시 시도해 주세요.",
);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    at: i64,
    text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Goal {
    id: u32,
    title: String,
    category: String,
    next: String,
    due: Option<String>,
    target: Option<u32>,
    created_at: i64,
    finished_at: Option<i64>,
    deferred_on: Option<String>,
    steps: u32,
    history: Vec<Step>,
}

/// 직전 한 건만 복원한다. 30건 경계에서 밀려난 기록과 오늘의 고정도 함께 되돌린다.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Undo {
    before: Goal,
    pinned: Option<(String, u32)>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    revision: u32,
    pinned: Option<(String, u32)>,
    goals: Vec<Goal>,
    undo: Option<Undo>,
}

/// 홈에는 최근 기록이나 다른 목표를 내려보내지 않는다.
#[derive(Debug, Serialize)]
pub(super) struct Focus {
    title: String,
    next: String,
    category: String,
    due: Option<String>,
    pinned: bool,
}

#[derive(Serialize)]
pub(crate) struct Page {
    date: String,
    revision: u32,
    focus: Option<u32>,
    pinned: bool,
    goals: Vec<Goal>,
    undo: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Update {
    date: String,
    revision: u32,
    change: Change,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Create {
        title: String,
        category: String,
        next: String,
        due: Option<String>,
        target: Option<u32>,
    },
    Edit {
        id: u32,
        title: String,
        category: String,
        next: String,
        due: Option<String>,
        #[serde(default, deserialize_with = "edited_target")]
        target: Option<Option<u32>>,
    },
    Pin {
        id: u32,
    },
    Unpin {
        id: u32,
    },
    Defer {
        id: u32,
    },
    Advance {
        id: u32,
        next: String,
        defer: bool,
    },
    Finish {
        id: u32,
    },
    Complete {
        id: u32,
    },
    Undo {
        id: u32,
    },
    Reopen {
        id: u32,
        next: String,
    },
    Delete {
        id: u32,
    },
}

// 이전 화면은 target을 생략한다. 명시적으로 null을 보낼 때만 횟수를 지운다.
fn edited_target<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<u32>>, D::Error> {
    Option::<u32>::deserialize(input).map(Some)
}

fn checked(text: &str, limit: usize, required: bool) -> Result<String, Failure> {
    let text = text.trim();
    if (required && text.is_empty())
        || text.chars().count() > limit
        || text.chars().any(char::is_control)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "목표와 행동을 한 줄로 입력해 주세요. 목표는 80자, 분야는 20자, 행동은 160자까지예요.",
        ));
    }
    Ok(text.to_owned())
}

fn validate_options(due: &Option<String>, target: Option<u32>) -> Result<(), Failure> {
    if target.is_some_and(|count| !(1..=9999).contains(&count)) {
        return Err((
            StatusCode::BAD_REQUEST,
            "목표 횟수는 1~9,999 사이로 입력해 주세요.",
        ));
    }
    if let Some(value) = due
        && (value.len() != 10
            || value.starts_with("0000")
            || value.parse::<NaiveDate>().map(day).as_ref() != Ok(value))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "목표일을 YYYY-MM-DD 형식으로 확인해 주세요.",
        ));
    }
    Ok(())
}

impl Book {
    fn pick(&self, date: &str) -> Option<(&Goal, bool)> {
        let pin = self
            .pinned
            .as_ref()
            .filter(|(when, _)| when == date)
            .map(|(_, id)| *id);
        self.goals
            .iter()
            .filter(|g| g.finished_at.is_none() && g.deferred_on.as_deref() != Some(date))
            .min_by_key(|g| {
                (
                    Some(g.id) != pin,
                    g.due.is_none(),
                    g.due.as_deref(),
                    g.history.first().map_or(g.created_at, |step| step.at),
                    g.id,
                )
            })
            .map(|g| (g, Some(g.id) == pin))
    }

    fn page(self, date: String) -> Page {
        let chosen = self.pick(&date);
        Page {
            undo: self.undo.as_ref().map(|undo| undo.before.id),
            focus: chosen.map(|(goal, _)| goal.id),
            pinned: chosen.is_some_and(|(_, pinned)| pinned),
            goals: self.goals,
            revision: self.revision,
            date,
        }
    }

    fn apply(&mut self, update: Update, today: &str, now: i64) -> Result<(), Failure> {
        if update.revision != self.revision || update.date != today {
            return Err(CONFLICT);
        }
        let revision = self.revision.checked_add(1).ok_or(WRITE_ERROR)?;
        let mut undo = None;
        let active = |id: u32| {
            self.goals
                .iter()
                .position(|g| g.id == id && g.finished_at.is_none())
                .ok_or(CONFLICT)
        };
        match update.change {
            Change::Create {
                title,
                category,
                next,
                due,
                target,
            } => {
                if self.goals.len() >= MAX_GOALS {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        "목표는 완료한 것까지 100개를 보관할 수 있어요.",
                    ));
                }
                validate_options(&due, target)?;
                self.goals.push(Goal {
                    id: revision,
                    title: checked(&title, 80, true)?,
                    category: checked(&category, 20, false)?,
                    next: checked(&next, 160, true)?,
                    due,
                    target,
                    created_at: now,
                    finished_at: None,
                    deferred_on: None,
                    steps: 0,
                    history: vec![],
                });
            }
            Change::Edit {
                id,
                title,
                category,
                next,
                due,
                target,
            } => {
                let index = active(id)?;
                let target = target.unwrap_or(self.goals[index].target);
                validate_options(&due, target)?;
                let goal = &mut self.goals[index];
                (goal.title, goal.category, goal.next, goal.due) = (
                    checked(&title, 80, true)?,
                    checked(&category, 20, false)?,
                    checked(&next, 160, true)?,
                    due,
                );
                goal.target = target;
            }
            Change::Pin { id } => {
                let index = active(id)?;
                self.goals[index].deferred_on = None;
                self.pinned = Some((today.to_owned(), id));
            }
            Change::Unpin { id } => {
                if !self
                    .pinned
                    .as_ref()
                    .is_some_and(|(date, pinned)| date == today && *pinned == id)
                {
                    return Err(CONFLICT);
                }
                self.pinned = None;
            }
            Change::Defer { id } => {
                let index = active(id)?;
                self.goals[index].deferred_on = Some(today.to_owned());
                self.unpin(id);
            }
            Change::Advance { id, next, defer } => {
                let index = active(id)?;
                let goal = &mut self.goals[index];
                undo = Some(Undo {
                    before: goal.clone(),
                    pinned: self.pinned.clone(),
                });
                goal.record(now, checked(&next, 160, true)?)?;
                goal.deferred_on = defer.then(|| today.to_owned());
                if defer {
                    self.unpin(id);
                }
            }
            Change::Finish { id } | Change::Complete { id } => {
                let index = active(id)?;
                let goal = &mut self.goals[index];
                undo = Some(Undo {
                    before: goal.clone(),
                    pinned: self.pinned.clone(),
                });
                if matches!(update.change, Change::Finish { .. }) {
                    goal.record(now, String::new())?;
                } else {
                    goal.next.clear();
                }
                goal.finished_at = Some(now);
                goal.deferred_on = None;
                self.unpin(id);
            }
            Change::Undo { id } => {
                let index = self.goals.iter().position(|g| g.id == id).ok_or(CONFLICT)?;
                let previous = self
                    .undo
                    .take_if(|entry| entry.before.id == id)
                    .ok_or(CONFLICT)?;
                self.goals[index] = previous.before;
                self.pinned = previous.pinned;
            }
            Change::Reopen { id, next } => {
                let goal = self
                    .goals
                    .iter_mut()
                    .find(|g| g.id == id && g.finished_at.is_some())
                    .ok_or(CONFLICT)?;
                goal.next = checked(&next, 160, true)?;
                goal.finished_at = None;
            }
            Change::Delete { id } => {
                let index = self.goals.iter().position(|g| g.id == id).ok_or(CONFLICT)?;
                self.goals.remove(index);
                self.unpin(id);
            }
        }
        self.undo = undo;
        self.revision = revision;
        Ok(())
    }

    fn unpin(&mut self, id: u32) {
        if self
            .pinned
            .as_ref()
            .is_some_and(|(_, current)| *current == id)
        {
            self.pinned = None;
        }
    }
}

impl Goal {
    fn record(&mut self, at: i64, next: String) -> Result<(), Failure> {
        self.steps = self.steps.checked_add(1).ok_or(WRITE_ERROR)?;
        self.history.insert(
            0,
            Step {
                at,
                text: std::mem::replace(&mut self.next, next),
            },
        );
        self.history.truncate(RECENT);
        Ok(())
    }
}

fn read(path: &Path) -> Result<Book, Failure> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| READ_ERROR),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Book::default()),
        Err(_) => Err(READ_ERROR),
    }
}

fn save(path: &Path, book: &Book) -> Result<(), Failure> {
    let temporary = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(book).map_err(|_| WRITE_ERROR)?;
    let mut file = File::create(&temporary).map_err(|_| WRITE_ERROR)?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| WRITE_ERROR)?;
    drop(file);
    fs::rename(temporary, path).map_err(|_| WRITE_ERROR)
}

pub(super) fn focus(brief: &Path, date: NaiveDate) -> Result<Option<Focus>, Failure> {
    let book = read(&brief.with_extension("goals.json"))?;
    Ok(book.pick(&day(date)).map(|(goal, pinned)| Focus {
        title: goal.title.clone(),
        category: goal.category.clone(),
        next: goal.next.clone(),
        due: goal.due.clone(),
        pinned,
    }))
}

pub(crate) async fn list(State(state): State<AppState>) -> Result<Json<Page>, Failure> {
    let book = read(&state.brief.path.with_extension("goals.json"))?;
    Ok(Json(book.page(day(Local::now().date_naive()))))
}

fn commit(path: &Path, update: Update) -> Result<Page, Failure> {
    // 교체 배포 중 두 서버가 동시에 떠 있어도 같은 버전을 두 번 처리하지 않는다.
    let guard = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))
        .map_err(|_| WRITE_ERROR)?;
    guard.lock().map_err(|_| WRITE_ERROR)?;
    let mut book = read(path)?;
    let now = Local::now();
    let date = day(now.date_naive());
    book.apply(update, &date, now.timestamp_millis())?;
    save(path, &book)?;
    Ok(book.page(date))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    Json(update): Json<Update>,
) -> Result<Json<Page>, Failure> {
    let path = state.brief.path.with_extension("goals.json");
    tokio::task::spawn_blocking(move || commit(&path, update))
        .await
        .map_err(|_| WRITE_ERROR)?
        .map(Json)
}
