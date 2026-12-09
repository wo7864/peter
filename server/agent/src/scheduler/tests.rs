//! 예약 생성·수정과 주기 실행. 저장소는 SQLite 메모리 DB, 모델은 고정 응답이다.

use domain::{event::AgentEvent, session::SessionStore};
use store_sqlite::SqliteStore;

use super::*;
use crate::testing::ScriptedFactory;

fn scheduler() -> (Scheduler, Arc<SqliteStore>) {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let sessions = SessionManager::new(
        ScriptedFactory::always("done"),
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
        daily_at: None,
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

/// 2026-11-`day` KST의 `hour`:`minute`(Unix 밀리초).
fn kst(day: u32, hour: u32, minute: u32) -> u64 {
    let zone = chrono::FixedOffset::east_opt(9 * 3600).unwrap();
    let at = zone
        .with_ymd_and_hms(2026, 11, day, hour, minute, 0)
        .unwrap();
    u64::try_from(at.timestamp_millis()).unwrap()
}

#[test]
fn next_daily_picks_the_next_occurrence_after_now() {
    let zone = chrono::FixedOffset::east_opt(9 * 3600).unwrap();
    assert_eq!(next_daily(&zone, kst(29, 8, 0), 540), kst(29, 9, 0));
    assert_eq!(next_daily(&zone, kst(29, 9, 0), 540), kst(30, 9, 0));
    assert_eq!(next_daily(&zone, kst(29, 23, 30), 540), kst(30, 9, 0));
    assert_eq!(next_daily(&zone, kst(29, 23, 30), 0), kst(30, 0, 0));
}

#[tokio::test]
async fn daily_schedule_runs_at_the_local_time_and_can_switch_back() {
    let (scheduler, store) = scheduler();
    let created = scheduler
        .create(ScheduleDraft {
            daily_at: Some(540),
            ..draft(true)
        })
        .unwrap()
        .schedule;
    assert_eq!(
        created.next_run_at,
        next_daily(&Local, created.created_at, 540)
    );
    assert!(created.next_run_at <= created.created_at + 24 * 60 * 60_000);

    make_due(&store, &created.id);
    scheduler.tick();
    let ran = store.get_schedule(&created.id).unwrap().unwrap();
    let last = ran.last_run_at.unwrap();
    assert_eq!(ran.next_run_at, next_daily(&Local, last, 540));

    let interval = scheduler
        .update(
            &created.id,
            ScheduleUpdate {
                daily_at: Some(None),
                ..ScheduleUpdate::default()
            },
        )
        .unwrap()
        .schedule;
    assert_eq!(interval.daily_at, None);
    assert_eq!(interval.next_run_at, last + 60 * 60_000);

    let invalid = scheduler.update(
        &created.id,
        ScheduleUpdate {
            daily_at: Some(Some(MINUTES_PER_DAY)),
            ..ScheduleUpdate::default()
        },
    );
    assert!(matches!(invalid, Err(ScheduleError::Invalid(_))));
}

struct AlwaysSkipPreflight;

#[async_trait::async_trait]
impl SchedulePreflight for AlwaysSkipPreflight {
    async fn skip_reason(&self, _schedule: &Schedule) -> Option<String> {
        Some("no android device".into())
    }
}

#[tokio::test]
async fn preflight_skips_due_schedule_without_creating_session() {
    let (scheduler, store) = scheduler();
    let scheduler = scheduler.with_preflight(Arc::new(AlwaysSkipPreflight));
    let created = scheduler.create(draft(true)).unwrap().schedule;
    make_due(&store, &created.id);

    scheduler.tick_async().await;

    let updated = store.get_schedule(&created.id).unwrap().unwrap();
    assert_eq!(updated.last_run_at, None);
    assert_eq!(updated.last_session_id, None);
    assert!(updated.next_run_at > 0);
}

#[tokio::test]
async fn inflation_rpg_schedules_run_only_on_the_game_backend() {
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let router = ScriptedFactory::always("router");
    let game = ScriptedFactory::always("game");
    let sessions = Arc::new(
        SessionManager::new(router.clone(), Arc::clone(&store) as Arc<dyn SessionStore>)
            .with_game_factory(game.clone()),
    );
    let scheduler = Scheduler::new(Arc::clone(&sessions), Arc::clone(&store) as _);
    let mut play = draft(true);
    play.prompt = "irpg_status로 확인하고 이어서 해".into();
    let id = scheduler.create(play).unwrap().schedule.id;

    let ran = scheduler.run_now(&id).unwrap().schedule;
    let session = ran.last_session_id.unwrap();
    assert!(sessions.is_game(&session));
    while sessions.is_running(&session) || game.received.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(router.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn inflation_rpg_schedules_never_fall_back_to_the_default_backend() {
    let (scheduler, store) = scheduler();
    let mut play = draft(true);
    play.name = "인플레이션 RPG 진행".into();
    let id = scheduler.create(play).unwrap().schedule.id;

    assert!(scheduler.run_now(&id).is_err());
    assert!(SessionStore::list(store.as_ref()).unwrap().is_empty());
}

use domain::{
    event::EventSink,
    game::game_only,
    ids::SessionId,
    provider::ToolSpec,
    tool::{Tool, ToolContext, ToolKind, ToolOutput},
};
use serde_json::Value;

struct Quiet;
impl EventSink for Quiet {
    fn emit(&self, _event: AgentEvent) {}
}

struct Play;

#[async_trait::async_trait]
impl Tool for Play {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "irpg_status".into(),
            description: String::new(),
            input_schema: Value::Null,
        }
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Observe
    }

    async fn call(&self, _input: Value, _ctx: &ToolContext<'_>) -> ToolOutput {
        ToolOutput::text("played")
    }
}

#[tokio::test]
async fn game_tools_refuse_calls_from_outside_the_game_zone() {
    let game = SessionId::new("game");
    let allowed = game.clone();
    let tool = game_only(
        Arc::new(Play),
        Arc::new(move |session| session == Some(&allowed)),
    );
    let other = SessionId::new("default-thread");
    for (session, refused) in [(None, true), (Some(&other), true), (Some(&game), false)] {
        let ctx = ToolContext {
            sink: &Quiet,
            session_id: session,
        };
        assert_eq!(tool.call(Value::Null, &ctx).await.is_error, refused);
    }
}
