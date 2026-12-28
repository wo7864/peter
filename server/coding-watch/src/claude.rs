//! Claude Code: `sessions/<pid>.json` 하나가 살아 있는 프로세스 하나다.

use std::collections::HashMap;

use serde::Deserialize;

use crate::{CodingWatch, Session, State, Tool, folder_name};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Live {
    pid: u32,
    session_id: String,
    cwd: String,
    kind: String,
    name: Option<String>,
    name_source: Option<String>,
    status: Option<String>,
    status_updated_at: Option<i64>,
    updated_at: Option<i64>,
}

impl Live {
    fn updated(&self) -> Option<i64> {
        self.updated_at.max(self.status_updated_at)
    }
}

pub(crate) fn sessions(watch: &CodingWatch) -> Vec<Session> {
    let folder = watch.claude_home.join("sessions");
    let entries = match std::fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::debug!(%error, "no claude session folder");
            return Vec::new();
        }
    };
    let mut latest: HashMap<String, Live> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        // 같은 폴더의 `.key` 파일은 열지 않는다.
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let live = std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                serde_json::from_slice::<Live>(&bytes).map_err(|error| error.to_string())
            });
        let live = match live {
            Ok(live) => live,
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "skipping a claude session file");
                continue;
            }
        };
        // 비정상 종료하면 파일이 남는다.
        if live.kind != "interactive" || watch.is_excluded(&live.cwd) || !(watch.alive)(live.pid) {
            continue;
        }
        if latest
            .get(&live.session_id)
            .is_none_or(|known| known.updated() < live.updated())
        {
            latest.insert(live.session_id.clone(), live);
        }
    }
    latest.into_values().filter_map(session).collect()
}

fn session(live: Live) -> Option<Session> {
    let state = match live.status.as_deref() {
        Some("waiting") => State::Waiting,
        Some("busy") => State::Running,
        Some("idle") => State::Answered,
        status => {
            tracing::debug!(?status, "skipping a claude session with an unknown status");
            return None;
        }
    };
    // derived 이름("agent-87")은 제목이 아니다.
    let derived = live.name_source.as_deref() == Some("derived");
    Some(Session {
        tool: Tool::Claude,
        title: live.name.filter(|name| !derived && !name.trim().is_empty()),
        folder: folder_name(&live.cwd),
        state,
        at: live.status_updated_at.or(live.updated_at),
        id: live.session_id,
    })
}
