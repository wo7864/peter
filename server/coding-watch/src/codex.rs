//! Codex: 스레드 목록은 `state_<n>.sqlite`에, 턴의 시작과 끝은 rollout `.jsonl`에 있다.
//! 답을 기다리는 상태는 파일에 남지 않는다.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::{CodingWatch, Session, State, Tool, folder_name};

/// rollout 파일은 끝의 이만큼만 읽는다.
pub(crate) const TAIL_BYTES: u64 = 256 * 1024;
/// 도는 중인데 이만큼 파일이 그대로면 끝난 것으로 본다.
pub(crate) const STALE: Duration = Duration::from_secs(30 * 60);
const BUSY_WAIT: Duration = Duration::from_millis(200);

pub(crate) fn sessions(watch: &CodingWatch, since_ms: i64) -> Vec<Session> {
    let Some(path) = state_db(&watch.codex_home) else {
        return Vec::new();
    };
    read(watch, &path, since_ms).unwrap_or_else(|error| {
        tracing::debug!(%error, path = %path.display(), "cannot read the codex threads");
        Vec::new()
    })
}

/// 번호가 가장 큰 `state_<n>.sqlite`.
fn state_db(home: &Path) -> Option<PathBuf> {
    std::fs::read_dir(home)
        .inspect_err(|error| tracing::debug!(%error, "no codex folder"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let number: u32 = name
                .to_str()?
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?
                .parse()
                .ok()?;
            Some((number, entry.path()))
        })
        .max()
        .map(|(_, path)| path)
}

fn read(watch: &CodingWatch, path: &Path, since_ms: i64) -> rusqlite::Result<Vec<Session>> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(BUSY_WAIT)?;
    // `title`은 첫 메시지 원문이라 읽지 않는다. 하위 에이전트의 source는 JSON이다.
    let mut statement = db.prepare(
        "SELECT id, rollout_path, COALESCE(updated_at_ms, updated_at * 1000), cwd, name
         FROM threads
         WHERE archived = 0
           AND COALESCE(updated_at_ms, updated_at * 1000) >= ?1
           AND source <> 'exec' AND source NOT LIKE '{%'
           AND COALESCE(thread_source, '') <> 'subagent'",
    )?;
    let rows = statement.query_map([since_ms], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut sessions = Vec::new();
    for row in rows {
        let (id, rollout, updated, cwd, name) = match row {
            Ok(row) => row,
            Err(error) => {
                tracing::debug!(%error, "skipping a codex thread");
                continue;
            }
        };
        if watch.is_excluded(&cwd) {
            continue;
        }
        let rollout = rollout.strip_prefix(r"\\?\").unwrap_or(&rollout);
        let (state, at) = turn(Path::new(rollout));
        sessions.push(Session {
            id,
            tool: Tool::Codex,
            title: name.filter(|name| !name.trim().is_empty()),
            folder: folder_name(&cwd),
            state,
            at: Some(at.unwrap_or(updated)),
        });
    }
    Ok(sessions)
}

/// 마지막 턴의 상태와, 알 수 있으면 그 상태가 시작한 시각.
/// 파일이 없으면 끝나서 `.zst`로 압축된 것이다.
fn turn(path: &Path) -> (State, Option<i64>) {
    if path
        .extension()
        .is_none_or(|extension| extension != "jsonl")
    {
        return (State::Answered, None);
    }
    let (text, cut, modified) = match tail(path) {
        Ok(tail) => tail,
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "cannot read a codex rollout");
            return (State::Answered, None);
        }
    };
    let last = text.lines().rev().find_map(marker);
    // 끝부분만 읽었는데 표시가 없으면, 긴 턴의 시작이 그 앞에 있는 것이다.
    let (running, at) = last.unwrap_or((cut, None));
    let stale = SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age > STALE);
    match (running, stale) {
        (true, false) => (State::Running, at),
        (true, true) => (State::Answered, None),
        (false, _) => (State::Answered, at),
    }
}

/// 파일 끝부분, 앞이 잘렸는지, 마지막으로 바뀐 시각.
fn tail(path: &Path) -> std::io::Result<(String, bool, SystemTime)> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let start = meta.len().saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    Ok((
        String::from_utf8_lossy(&bytes).into_owned(),
        start > 0,
        meta.modified()?,
    ))
}

/// 턴 표시 줄이면 (도는 중인지, 그 시각).
fn marker(line: &str) -> Option<(bool, Option<i64>)> {
    // 대부분의 줄은 파싱하지 않고 넘긴다.
    if !line.contains("task_") && !line.contains("turn_aborted") {
        return None;
    }
    let value: Value = serde_json::from_str(line).ok()?;
    if value["type"] != "event_msg" {
        return None;
    }
    let payload = &value["payload"];
    let (running, key) = match payload["type"].as_str()? {
        "task_started" => (true, "started_at"),
        "task_complete" | "turn_aborted" => (false, "completed_at"),
        _ => return None,
    };
    let at = payload[key].as_i64().map(|seconds| seconds * 1000);
    Some((running, at))
}
