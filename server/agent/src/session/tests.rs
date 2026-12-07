//! 세션 액터와 저장·재개. 저장소는 SQLite 메모리 DB를 두 매니저가 함께 쓴다(서버 재시작 흉내).

use std::time::Duration;

use domain::{
    event::{SessionEvent, TurnEndReason},
    message::Role,
};
use store_sqlite::SqliteStore;

use super::*;
use crate::{
    compaction::CompactionConfig,
    conversation::{AgentRuntime, BackendInfo},
    registry::ToolRegistry,
    testing::{MockProvider, text_response},
    turn::AgentConfig,
};

fn store() -> Arc<dyn SessionStore> {
    Arc::new(SqliteStore::open_in_memory().unwrap())
}

fn manager(provider: MockProvider, store: &Arc<dyn SessionStore>) -> SessionManager {
    manager_with(provider, store, CompactionConfig::default())
}

fn manager_with(
    provider: MockProvider,
    store: &Arc<dyn SessionStore>,
    compaction: CompactionConfig,
) -> SessionManager {
    SessionManager::new(
        AgentRuntime {
            provider: Arc::new(provider),
            tools: ToolRegistry::new(),
            config: AgentConfig {
                system_prompt: "test".into(),
                max_iterations: 5,
                compaction,
            },
            info: BackendInfo {
                backend: "test".into(),
                model: "mock".into(),
            },
        },
        Arc::clone(store),
    )
}

fn finished_turns(events: &[SessionEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e.event, AgentEvent::TurnFinished { .. }))
        .count()
}

/// `turns`번째 턴이 끝나고 대화 상태까지 저장될 때까지 기다린다.
async fn wait_for_turns(session: &Session, turns: usize) -> Vec<SessionEvent> {
    for _ in 0..200 {
        let (events, _) = session.log().subscribe(0);
        if finished_turns(&events) >= turns && !session.is_running() {
            return events;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("turn did not finish");
}

#[tokio::test]
async fn send_runs_a_turn_and_logs_numbered_events() {
    let store = store();
    let manager = manager(MockProvider::new(vec![text_response("hello")]), &store);
    let session = manager.create(ConversationOptions::default()).unwrap();

    session.send("hi".into());
    let events = wait_for_turns(&session, 1).await;

    let seqs: Vec<u64> = events.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, (1..=events.len() as u64).collect::<Vec<_>>());
    assert!(matches!(
        events[0].event,
        AgentEvent::UserMessage { queued: false, .. }
    ));
    assert!(matches!(
        events.last().unwrap().event,
        AgentEvent::TurnFinished {
            reason: TurnEndReason::Completed
        }
    ));
    let list = manager.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].meta.title.as_deref(), Some("hi"));
    assert_eq!(list[0].meta.backend, "test");
}

#[tokio::test]
async fn a_new_manager_restores_events_and_history() {
    let store = store();
    let first = manager(MockProvider::new(vec![text_response("hello")]), &store);
    let session = first.create(ConversationOptions::default()).unwrap();
    let id = session.id().clone();
    session.send("hi".into());
    let before = wait_for_turns(&session, 1).await;
    drop(session);
    drop(first);

    let provider = MockProvider::new(vec![text_response("again")]);
    let second = manager(provider.clone(), &store);
    let restored = second.get(&id).expect("restored session");
    let (events, _) = restored.log().subscribe(0);
    assert_eq!(events, before);

    restored.send("next".into());
    let after = wait_for_turns(&restored, 2).await;
    assert_eq!(after[before.len()].seq, before.len() as u64 + 1);

    let request = &provider.requests.lock().unwrap()[0];
    let roles: Vec<Role> = request.messages.iter().map(|m| m.role).collect();
    assert_eq!(roles, [Role::User, Role::Assistant, Role::User]);
    assert_eq!(store.events(&id).unwrap(), after);
}

#[tokio::test]
async fn compacted_history_is_saved_and_restored() {
    let store = store();
    let compaction = CompactionConfig {
        context_window: 1000,
        keep_recent: 1,
        ..CompactionConfig::default()
    };
    let provider = MockProvider::new(vec![
        text_response("a1"),
        text_response("a2"),
        text_response("SUMMARY"),
        text_response("a3"),
    ]);
    let first = manager_with(provider.clone(), &store, compaction.clone());
    let session = first.create(ConversationOptions::default()).unwrap();
    let id = session.id().clone();
    session.send("hi".into());
    wait_for_turns(&session, 1).await;
    // 임계치를 넘지만 요약할 이전 구간이 아직 없다.
    session.send("x".repeat(3000));
    wait_for_turns(&session, 2).await;
    session.send("third".into());
    let events = wait_for_turns(&session, 3).await;
    assert_eq!(provider.request_count(), 4);
    assert!(events.iter().any(
        |e| matches!(&e.event, AgentEvent::Compacted { replaced, .. } if replaced.len() == 3)
    ));
    drop(session);
    drop(first);

    let provider = MockProvider::new(vec![text_response("again")]);
    let second = manager_with(provider.clone(), &store, compaction);
    let restored = second.get(&id).expect("restored session");
    restored.send("next".into());
    wait_for_turns(&restored, 4).await;

    let request = &provider.requests.lock().unwrap()[0];
    let roles: Vec<Role> = request.messages.iter().map(|m| m.role).collect();
    assert_eq!(
        roles,
        [
            Role::User,
            Role::Assistant,
            Role::User,
            Role::Assistant,
            Role::User
        ]
    );
    assert!(matches!(
        &request.messages[0].content[0],
        domain::message::ContentBlock::Text { text } if text.contains("SUMMARY")
    ));
}

#[tokio::test]
async fn restoring_closes_a_turn_cut_off_by_a_restart() {
    let store = store();
    let id = SessionId::new("s");
    store
        .create(&SessionMeta {
            id: id.clone(),
            created_at: 1,
            title: Some("hi".into()),
            backend: "test".into(),
            model: "mock".into(),
            work_dir: None,
            repo: None,
            branch: None,
        })
        .unwrap();
    for (seq, event) in [
        AgentEvent::UserMessage {
            text: "hi".into(),
            queued: false,
        },
        AgentEvent::TurnStarted,
        AgentEvent::TextDelta { text: "he".into() },
    ]
    .into_iter()
    .enumerate()
    {
        store.append_event(
            &id,
            &SessionEvent {
                seq: seq as u64 + 1,
                at_ms: None,
                event,
            },
        );
    }

    let manager = manager(MockProvider::default(), &store);
    let session = manager.get(&id).unwrap();
    let (events, _) = session.log().subscribe(0);
    let tail: Vec<&AgentEvent> = events[3..].iter().map(|e| &e.event).collect();
    assert!(matches!(tail[0], AgentEvent::Error { .. }));
    assert_eq!(
        tail[1],
        &AgentEvent::TurnFinished {
            reason: TurnEndReason::Cancelled
        }
    );
    assert_eq!(store.events(&id).unwrap().len(), 5);

    // 한 번 닫은 턴은 다시 열어도 또 닫지 않는다.
    drop(session);
    drop(manager);
    let again = self::manager(MockProvider::default(), &store);
    let (events, _) = again.get(&id).unwrap().log().subscribe(0);
    assert_eq!(events.len(), 5);
}

#[tokio::test]
async fn delete_removes_the_session() {
    let store = store();
    let manager = manager(MockProvider::default(), &store);
    let id = manager
        .create(ConversationOptions::default())
        .unwrap()
        .id()
        .clone();

    assert_eq!(manager.delete(&id, false).unwrap(), DeleteOutcome::Deleted);
    assert!(manager.get(&id).is_none());
    assert!(manager.list().unwrap().is_empty());
    assert_eq!(manager.delete(&id, false).unwrap(), DeleteOutcome::NotFound);
}

#[tokio::test]
async fn a_repo_folder_gets_its_own_worktree() {
    let repo = crate::git::tests::TempRepo::new();
    let root = repo.0.with_extension("worktrees");
    let store = store();
    let manager = manager(MockProvider::new(vec![text_response("done")]), &store)
        .with_worktrees(root.clone());

    let meta = manager.create_in(&repo.0, true).unwrap().meta();
    let work_dir = PathBuf::from(meta.work_dir.clone().unwrap());
    assert!(work_dir.starts_with(&root));
    assert!(work_dir.join("a.txt").is_file());
    assert!(meta.branch.as_deref().unwrap().starts_with("peter/"));
    assert!(meta.repo.is_some());

    // 턴마다 체크포인트를 남기고, 턴이 끝나면 알림을 보낸다.
    let mut turns = manager.subscribe_turns();
    let session = manager.get(&meta.id).unwrap();
    session.send("hi".into());
    let events = wait_for_turns(&session, 1).await;
    assert!(
        events
            .iter()
            .any(|entry| matches!(entry.event, AgentEvent::Checkpoint { .. }))
    );
    let notice = turns.recv().await.unwrap();
    assert!(notice.coding);
    assert_eq!(notice.reason, TurnEndReason::Completed);
    assert!(!notice.watched);

    // 변경이 있으면 묻지 않고는 지우지 않는다.
    std::fs::write(work_dir.join("a.txt"), "changed").unwrap();
    assert_eq!(
        manager.delete(&meta.id, false).unwrap(),
        DeleteOutcome::Dirty
    );
    assert!(work_dir.is_dir());
    assert_eq!(
        manager.delete(&meta.id, true).unwrap(),
        DeleteOutcome::Deleted
    );
    assert!(!work_dir.exists());

    // 워크트리를 끄면 폴더를 그대로 쓴다.
    let plain = manager.create_in(&repo.0, false).unwrap().meta();
    assert_eq!(plain.work_dir, Some(repo.0.to_string_lossy().into_owned()));
    assert_eq!(plain.branch, None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn title_collapses_whitespace_and_truncates() {
    assert_eq!(make_title("  hello\n  world "), "hello world");
    let long = "가".repeat(50);
    assert_eq!(make_title(&long), format!("{}…", "가".repeat(40)));
}
