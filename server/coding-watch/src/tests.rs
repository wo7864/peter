use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, SystemTime},
};

use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::*;
use crate::codex::{STALE, TAIL_BYTES};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "coding-watch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("claude/sessions")).unwrap();
        std::fs::create_dir_all(path.join("codex")).unwrap();
        Self(path)
    }

    fn watch(&self) -> CodingWatch {
        CodingWatch {
            claude_home: self.0.join("claude"),
            codex_home: self.0.join("codex"),
            excluded: vec![
                PathBuf::from(r"C:\Users\me\.agent"),
                PathBuf::from(r"C:\Users\me\AppData\Local\Temp"),
            ],
            alive: |pid| pid != 999,
        }
    }

    fn claude(&self, pid: u32, change: Value) {
        let mut file = json!({
            "pid": pid, "sessionId": format!("s{pid}"), "cwd": r"C:\projects\agent",
            "kind": "interactive", "name": "Fix the UI", "nameSource": "auto",
            "status": "busy", "statusUpdatedAt": 5_000, "updatedAt": 6_000,
        });
        for (key, value) in change.as_object().unwrap() {
            file[key] = value.clone();
        }
        let path = self.0.join(format!("claude/sessions/{pid}.json"));
        std::fs::write(path, file.to_string()).unwrap();
    }

    fn database(&self) -> Connection {
        let db = Connection::open(self.0.join("codex/state_5.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS threads (id TEXT, rollout_path TEXT, updated_at INTEGER,
             updated_at_ms INTEGER, source TEXT, cwd TEXT, title TEXT, name TEXT,
             archived INTEGER, thread_source TEXT)",
        )
        .unwrap();
        db
    }

    fn thread(&self, id: &str, rollout: &Path, source: &str, archived: bool) {
        self.database()
            .execute(
                "INSERT INTO threads VALUES
                 (?1, ?2, 9, NULL, ?3, ?4, 'raw first message', NULL, ?5, 'user')",
                params![
                    id,
                    format!(r"\\?\{}", rollout.display()),
                    source,
                    r"\\?\C:\projects\agent",
                    archived
                ],
            )
            .unwrap();
    }

    fn rollout(&self, name: &str, events: &[(&str, i64)]) -> PathBuf {
        let text: String = events
            .iter()
            .map(|(kind, at)| {
                let key = if *kind == "task_started" {
                    "started_at"
                } else {
                    "completed_at"
                };
                format!(
                    "{}\n",
                    json!({"type": "event_msg", "payload": {"type": kind, key: at}})
                )
            })
            .collect();
        let path = self.0.join(format!("codex/{name}.jsonl"));
        std::fs::write(&path, text + "{\"type\":\"event_msg\",\"payl").unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ids(sessions: &[Session]) -> Vec<&str> {
    sessions.iter().map(|session| session.id.as_str()).collect()
}

#[test]
fn no_folder_is_empty() {
    let dir = Dir::new();
    let mut watch = dir.watch();
    watch.claude_home = dir.0.join("none");
    watch.codex_home = dir.0.join("none");
    assert!(watch.sessions(0).is_empty());
}

#[test]
fn maps_states_and_sorts() {
    let dir = Dir::new();
    dir.claude(1, json!({"status": "idle", "statusUpdatedAt": 9_000}));
    dir.claude(2, json!({"status": "busy", "statusUpdatedAt": 1_000}));
    dir.claude(3, json!({"status": "busy", "statusUpdatedAt": 2_000}));
    dir.claude(4, json!({"status": "waiting", "statusUpdatedAt": null}));
    dir.claude(5, json!({"status": "dreaming"}));
    dir.claude(6, json!({"kind": "background"}));
    let sessions = dir.watch().sessions(0);
    assert_eq!(ids(&sessions), ["s4", "s3", "s2", "s1"]);
    assert_eq!(sessions[0].at, Some(6_000));
    assert_eq!(
        serde_json::to_value(&sessions[3]).unwrap(),
        json!({"id": "s1", "tool": "claude", "title": "Fix the UI", "folder": "agent",
               "state": "answered", "at": 9_000})
    );
}

#[test]
fn hides_derived_names_dead_processes_and_old_duplicates() {
    let dir = Dir::new();
    dir.claude(
        1,
        json!({"name": "agent-87", "nameSource": "derived", "statusUpdatedAt": 9_000}),
    );
    dir.claude(999, json!({}));
    dir.claude(
        2,
        json!({"sessionId": "same", "status": "idle", "updatedAt": 7_000}),
    );
    dir.claude(3, json!({"sessionId": "same", "updatedAt": 8_000}));
    let sessions = dir.watch().sessions(0);
    assert_eq!(ids(&sessions), ["s1", "same"]);
    assert_eq!(sessions[0].title, None);
    assert_eq!(sessions[1].state, State::Running);
}

#[test]
fn cutoff_drops_only_old_answers() {
    let dir = Dir::new();
    dir.claude(1, json!({"status": "idle"}));
    dir.claude(2, json!({"status": "busy"}));
    dir.claude(3, json!({"status": "waiting"}));
    assert_eq!(ids(&dir.watch().sessions(10_000)), ["s3", "s2"]);
}

#[test]
fn excludes_own_and_temporary_folders_by_component() {
    let dir = Dir::new();
    dir.claude(1, json!({"cwd": r"c:\users\ME\.agent"}));
    dir.claude(2, json!({"cwd": "C:/Users/me/.agent/codex-home/x"}));
    dir.claude(
        3,
        json!({"cwd": r"\\?\C:\Users\me\AppData\Local\Temp\claude"}),
    );
    dir.claude(4, json!({"cwd": r"C:\Users\me\.agent-x"}));
    let sessions = dir.watch().sessions(0);
    assert_eq!(ids(&sessions), ["s4"]);
    assert_eq!(sessions[0].folder, ".agent-x");
}

#[test]
fn worktrees_take_the_repository_name() {
    assert_eq!(
        folder_name(r"C:\projects\agent\.claude\worktrees\peter-panel\server"),
        "agent"
    );
    assert_eq!(folder_name(r"\\?\C:\projects\agent\"), "agent");
    assert_eq!(folder_name("C:/projects/한글"), "한글");
}

#[test]
fn skips_broken_files() {
    let dir = Dir::new();
    std::fs::write(dir.0.join("claude/sessions/1.json"), "{\"pid\":1,").unwrap();
    std::fs::write(dir.0.join("claude/sessions/2.json"), "[]").unwrap();
    std::fs::write(dir.0.join("codex/state_5.sqlite"), "not a database").unwrap();
    dir.claude(3, json!({}));
    assert_eq!(ids(&dir.watch().sessions(0)), ["s3"]);
}

#[test]
fn codex_skips_exec_subagents_and_archived() {
    let dir = Dir::new();
    let done = dir.rollout("done", &[("task_started", 7), ("task_complete", 8)]);
    dir.thread("kept", &done, "vscode", false);
    dir.thread("exec", &done, "exec", false);
    dir.thread("sub", &done, r#"{"subagent":{}}"#, false);
    dir.thread("old", &done, "cli", true);
    let sessions = dir.watch().sessions(0);
    assert_eq!(ids(&sessions), ["kept"]);
    assert_eq!(sessions[0].title, None);
    assert_eq!(sessions[0].folder, "agent");
    assert!(dir.watch().sessions(9_001).is_empty());
}

#[test]
fn codex_uses_the_highest_database_and_the_name() {
    let dir = Dir::new();
    let done = dir.rollout("done", &[("task_complete", 8)]);
    dir.thread("kept", &done, "vscode", false);
    dir.database()
        .execute("UPDATE threads SET name = 'Named'", [])
        .unwrap();
    std::fs::write(dir.0.join("codex/state_4.sqlite"), "old").unwrap();
    assert_eq!(dir.watch().sessions(0)[0].title.as_deref(), Some("Named"));
}

#[test]
fn codex_running_complete_missing_and_stale() {
    let dir = Dir::new();
    let running = dir.rollout("running", &[("task_complete", 6), ("task_started", 7)]);
    let aborted = dir.rollout("aborted", &[("task_started", 7), ("turn_aborted", 8)]);
    let stale = dir.rollout("stale", &[("task_started", 7)]);
    let old = SystemTime::now() - STALE - Duration::from_secs(60);
    File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(old)
        .unwrap();
    // 긴 턴: 시작 표시가 읽는 끝부분보다 앞에 있다.
    let long = dir.rollout("long", &[("task_started", 7)]);
    let mut text = std::fs::read_to_string(&long).unwrap();
    text.push_str(&"\n{}".repeat(TAIL_BYTES as usize));
    std::fs::write(&long, text).unwrap();
    for (id, path) in [
        ("running", running),
        ("aborted", aborted),
        ("stale", stale),
        ("long", long),
        ("missing", dir.0.join("codex/missing.jsonl")),
    ] {
        dir.thread(id, &path, "vscode", false);
    }
    let sessions = dir.watch().sessions(0);
    let found = |id: &str| {
        let session = sessions.iter().find(|session| session.id == id).unwrap();
        (session.state, session.at)
    };
    assert_eq!(found("running"), (State::Running, Some(7_000)));
    assert_eq!(found("long"), (State::Running, Some(9_000)));
    assert_eq!(found("aborted"), (State::Answered, Some(8_000)));
    assert_eq!(found("stale"), (State::Answered, Some(9_000)));
    assert_eq!(found("missing"), (State::Answered, Some(9_000)));
}
