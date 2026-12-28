//! 사용자가 이 PC에서 직접 돌리는 Claude Code·Codex 세션의 현황. 두 도구가 남긴 파일만 읽고,
//! 읽지 못했거나 쓰다 만 것, 모양을 모르는 것은 조용히 건너뛴다.

mod claude;
mod codex;
#[cfg(test)]
mod tests;

use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Claude,
    Codex,
}

/// 선언 순서가 보여 주는 순서다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Waiting,
    Running,
    Answered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    pub id: String,
    pub tool: Tool,
    pub title: Option<String>,
    /// 저장소(작업 폴더) 이름.
    pub folder: String,
    pub state: State,
    /// 이 상태가 시작한 시각(Unix 밀리초).
    pub at: Option<i64>,
}

pub struct CodingWatch {
    /// `~/.claude`
    pub claude_home: PathBuf,
    /// `~/.codex`
    pub codex_home: PathBuf,
    /// 이 안에서 돈 세션은 뺀다(Peter의 데이터 폴더, 임시 폴더).
    pub excluded: Vec<PathBuf>,
    /// 프로세스가 살아 있는지.
    pub alive: fn(u32) -> bool,
}

impl CodingWatch {
    /// 기다리는 것, 도는 것, 답한 것 순서이고 그 안에서는 새것이 먼저다.
    /// 답한 세션은 `since_ms` 뒤의 것만 준다.
    pub fn sessions(&self, since_ms: i64) -> Vec<Session> {
        let mut sessions = claude::sessions(self);
        sessions.extend(codex::sessions(self, since_ms));
        sessions.retain(|session| {
            session.state != State::Answered || session.at.is_none_or(|at| at >= since_ms)
        });
        sessions
            .sort_by(|a, b| (a.state, Reverse(a.at), &a.id).cmp(&(b.state, Reverse(b.at), &b.id)));
        sessions
    }

    fn is_excluded(&self, cwd: &str) -> bool {
        let cwd = normalized(cwd).to_lowercase();
        self.excluded.iter().any(|root| {
            let root = normalized(&root.to_string_lossy()).to_lowercase();
            !root.is_empty()
                && cwd
                    .strip_prefix(&root)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    }
}

/// `\\?\`를 떼고 구분자를 `/`로 맞춘다.
fn normalized(path: &str) -> String {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    path.replace('\\', "/").trim_end_matches('/').to_owned()
}

/// 화면에 보일 저장소 이름. Claude Code 워크트리는 원래 저장소 이름을 쓴다.
fn folder_name(cwd: &str) -> String {
    let path = normalized(cwd);
    // ASCII만 바꾸므로 바이트 위치가 그대로다.
    let end = path
        .to_ascii_lowercase()
        .find("/.claude/worktrees/")
        .unwrap_or(path.len());
    Path::new(&path[..end]).file_name().map_or_else(
        || path[..end].to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}
