//! 예약 생성·수정과 주기 실행. 저장소는 SQLite 메모리 DB, 모델은 고정 응답이다.

use domain::{event::AgentEvent, session::SessionStore};
use store_sqlite::SqliteStore;

use super::*;
use crate::{
    conversation::{AgentRuntime, BackendInfo},
    registry::ToolRegistry,
    testing::{MockProvider, text_response},
    turn::AgentConfig,
};

fn scheduler() -> (Scheduler, Arc<SqliteStore>) {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let sessions = SessionManager::new(
        AgentRuntime {
            provider: Arc::new(MockProvider::new(vec![text_response("done"); 4])),
            tools: ToolRegistry::new(),
            config: AgentConfig {
                system_prompt: "test".into(),
                max_iterations: 5,
                compaction: crate::CompactionConfig::default(),
            },
            info: BackendInfo {
                backend: "test".into(),
                model: "mock".into(),
            },
        },
        Arc::clone(&store) as Arc<dyn SessionStore>,
    );
    let scheduler = Scheduler::new(Arc::new(sessions), Arc::clone(&store) as _);
    (scheduler, store)
}

fn draft(enabled: bool) -> ScheduleDraft {
    ScheduleDraft {
        name: " 보상 수령 ".into(),
        prompt: "게임 열고 보상 받기".into(),
        interval_minutes: 60,
        enabled,
    }
}

/// 다음 실행 시각을 과거로 돌려 바로 실행 대상이 되게 한다.
fn make_due(store: &SqliteStore, id: &ScheduleId) {
    let mut schedule = store.get_schedule(id).unwrap().unwrap();
    schedule.next_run_at = 0;
    store.save_schedule(&schedule).unwrap();
}

#[tokio::test]
async fn create_trims_and_waits_one_interval() {
    let (scheduler, _) = scheduler();
    let created = scheduler.create(draft(true)).unwrap().schedule;
    assert_eq!(created.name, "보상 수령");
    assert_eq!(created.next_run_at, created.created_at + 60 * 60_000);

    scheduler.tick();
    let listed = scheduler.list().unwrap();
    assert_eq!(listed[0].schedule.last_run_at, None);
}

#[tokio::test]
async fn rejects_empty_prompt_and_zero_interval() {
    let (scheduler, _) = scheduler();
    let mut bad = draft(true);
    bad.prompt = "  ".into();
    assert!(matches!(
        scheduler.create(bad),
        Err(ScheduleError::Invalid(_))
    ));
    let mut bad = draft(true);
    bad.interval_minutes = 0;
    assert!(matches!(
        scheduler.create(bad),
        Err(ScheduleError::Invalid(_))
    ));
}

#[tokio::test]
async fn tick_runs_due_enabled_schedules_in_a_new_session() {
    let (scheduler, store) = scheduler();
    let on = scheduler.create(draft(true)).unwrap().schedule;
    let off = scheduler.create(draft(false)).unwrap().schedule;
    make_due(&store, &on.id);
    make_due(&store, &off.id);

    scheduler.tick();

    let on = store.get_schedule(&on.id).unwrap().unwrap();
    let ran_at = on.last_run_at.unwrap();
    assert_eq!(on.next_run_at, ran_at + 60 * 60_000);
    let session = on.last_session_id.unwrap();
    let events = store.events(&session).unwrap();
    assert!(events.iter().any(|e| matches!(
        &e.event,
        AgentEvent::UserMessage { text, .. } if text == "게임 열고 보상 받기"
    )));
    assert_eq!(
        store.get_schedule(&off.id).unwrap().unwrap().last_run_at,
        None
    );
}

#[tokio::test]
async fn run_now_ignores_enabled_and_refuses_while_running() {
    let (scheduler, _) = scheduler();
    let off = scheduler.create(draft(false)).unwrap().schedule;
    let ran = scheduler.run_now(&off.id).unwrap();
    assert!(ran.schedule.last_session_id.is_some());

    // 세션 액터가 턴을 잡을 때까지 기다렸다가, 진행 중이면 다시 실행하지 않는지 본다.
    for _ in 0..100 {
        if scheduler.list().unwrap()[0].running {
            assert!(matches!(
                scheduler.run_now(&off.id),
                Err(ScheduleError::Busy)
            ));
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test]
async fn changing_the_interval_reschedules_from_the_last_run() {
    let (scheduler, _) = scheduler();
    let created = scheduler.create(draft(true)).unwrap().schedule;
    let ran = scheduler.run_now(&created.id).unwrap().schedule;
    let updated = scheduler
        .update(
            &created.id,
            ScheduleUpdate {
                interval_minutes: Some(10),
                enabled: Some(false),
                ..ScheduleUpdate::default()
            },
        )
        .unwrap()
        .schedule;
    assert!(!updated.enabled);
    assert_eq!(updated.next_run_at, ran.last_run_at.unwrap() + 10 * 60_000);

    scheduler.delete(&created.id).unwrap();
    assert!(matches!(
        scheduler.delete(&created.id),
        Err(ScheduleError::NotFound)
    ));
}
