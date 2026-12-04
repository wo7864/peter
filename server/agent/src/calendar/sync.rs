//! Google 양방향 동기화. 캘린더 목록을 갱신하고, 켠 캘린더마다 변경분을 받아(pull)
//! 로컬에 반영한 뒤 로컬 변경(`dirty`)을 원격에 보낸다(push).
//!
//! 충돌(양쪽에서 같은 일정을 고침)은 수정 시각이 늦은 쪽을 남기고, 덮어쓴 쪽은 일정 기록에 남긴다.

use std::{collections::HashSet, sync::Arc, time::Duration};

use chrono::{SecondsFormat, Utc};
use domain::{
    calendar::{
        Calendar, CalendarRemote, CalendarSource, Event, EventCreator, EventStatus, RemoteCalendar,
        RemoteError, RemoteEvent, SyncState, SyncStatus,
    },
    ids::{CalendarId, EventId},
    session::StoreError,
};

use super::{CalendarNotice, CalendarService, lock, new_id, now_millis};

/// 처음 동기화할 때 받는 과거 기간.
const FULL_SYNC_DAYS: i64 = 365;
/// 로컬 변경 직후 잇따른 변경을 모아 한 번에 보내려고 잠깐 기다린다.
const DEBOUNCE: Duration = Duration::from_millis(500);
/// 새로 받은 동기화 토큰이 이만큼 연속으로 곧바로 만료되면 그 캘린더는 매번 전체를 받는다.
const FULL_ONLY_AFTER: u32 = 2;

type SyncResult<T> = Result<T, RemoteError>;

fn store_failed(error: StoreError) -> RemoteError {
    RemoteError::Api(format!("local store failed: {error}"))
}

impl CalendarService {
    /// 동기화 루프를 깨워 지금 동기화하게 한다.
    pub fn request_sync(&self) {
        self.wake.notify_one();
    }

    /// 설정한 주기마다(그리고 깨울 때마다) 동기화한다. Google을 연결하지 않았으면 바로 끝난다.
    pub async fn run_sync(self: Arc<Self>) {
        if self.remote.is_none() {
            return;
        }
        loop {
            self.sync().await;
            let minutes = self.settings().map_or(5, |settings| settings.sync_minutes);
            let paused = minutes == 0 || self.sync_status().state == SyncState::NeedsReconnect;
            let wait = async {
                if paused {
                    std::future::pending::<()>().await;
                } else {
                    tokio::time::sleep(Duration::from_secs(u64::from(minutes) * 60)).await;
                }
            };
            tokio::select! {
                () = wait => {}
                () = self.wake.notified() => tokio::time::sleep(DEBOUNCE).await,
            }
        }
    }

    /// 한 번 동기화한다. 이미 진행 중이면 끝나기를 기다렸다가 다시 한다.
    pub async fn sync(&self) -> SyncStatus {
        let Some(remote) = self.remote.clone() else {
            return self.sync_status();
        };
        let _running = self.syncing.lock().await;
        let last_synced_at = self.sync_status().last_synced_at;
        self.set_status(SyncStatus {
            state: SyncState::Syncing,
            last_synced_at,
            message: None,
        });
        let status = match self.sync_all(remote.as_ref()).await {
            Ok((changed, problems)) => {
                if changed {
                    let _ = self.notices.send(CalendarNotice::EventsChanged);
                }
                SyncStatus {
                    state: if problems.is_empty() {
                        SyncState::Idle
                    } else {
                        SyncState::Error
                    },
                    last_synced_at: Some(now_millis()),
                    message: (!problems.is_empty()).then(|| problems.join("; ")),
                }
            }
            Err(RemoteError::Unauthorized(message)) => {
                tracing::warn!(%message, "Google calendar authorization failed; sync paused");
                SyncStatus {
                    state: SyncState::NeedsReconnect,
                    last_synced_at,
                    message: Some(message),
                }
            }
            Err(error) => {
                tracing::warn!(%error, "Google calendar sync failed");
                SyncStatus {
                    state: SyncState::Error,
                    last_synced_at,
                    message: Some(error.to_string()),
                }
            }
        };
        self.set_status(status.clone());
        status
    }

    /// (일정이 바뀌었는지, 일정 하나를 보내지 못한 문제들).
    async fn sync_all(&self, remote: &dyn CalendarRemote) -> SyncResult<(bool, Vec<String>)> {
        let mut changed = self.refresh_calendars(remote).await?;
        let mut problems = Vec::new();
        let calendars = self.store.list_calendars().map_err(store_failed)?;
        for calendar in calendars {
            if calendar.source != CalendarSource::Google || !calendar.enabled {
                continue;
            }
            let Some(remote_id) = calendar.remote_id.clone() else {
                continue;
            };
            changed |= self.pull(remote, &calendar, &remote_id).await?;
            changed |= self
                .push(remote, &calendar.id, &remote_id, &mut problems)
                .await?;
        }
        Ok((changed, problems))
    }

    async fn refresh_calendars(&self, remote: &dyn CalendarRemote) -> SyncResult<bool> {
        let listed = remote.calendars().await?;
        let locals = self.store.list_calendars().map_err(store_failed)?;
        let mut changed = false;
        for item in &listed {
            let existing = locals.iter().find(|calendar| {
                calendar.source == CalendarSource::Google
                    && calendar.remote_id.as_deref() == Some(item.remote_id.as_str())
            });
            let next = match existing {
                Some(calendar) => Calendar {
                    name: item.name.clone(),
                    access: item.access,
                    primary: item.primary,
                    default_reminders: item.default_reminders.clone(),
                    ..calendar.clone()
                },
                None => new_calendar(item),
            };
            if existing != Some(&next) {
                self.store.save_calendar(&next).map_err(store_failed)?;
                changed = true;
            }
        }
        for calendar in &locals {
            let gone = calendar.source == CalendarSource::Google
                && !listed
                    .iter()
                    .any(|item| calendar.remote_id.as_deref() == Some(item.remote_id.as_str()));
            if gone {
                self.store
                    .delete_calendar(&calendar.id)
                    .map_err(store_failed)?;
                changed = true;
            }
        }
        Ok(changed)
    }

    async fn pull(
        &self,
        remote: &dyn CalendarRemote,
        calendar: &Calendar,
        remote_id: &str,
    ) -> SyncResult<bool> {
        let time_min = (Utc::now() - chrono::Duration::days(FULL_SYNC_DAYS))
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        let token = if lock(&self.tokens).full_only.contains(&calendar.id) {
            None
        } else {
            calendar.sync_token.as_deref()
        };
        let mut full = token.is_none();
        let changes = match remote.changes(remote_id, token, &time_min).await {
            Err(RemoteError::SyncTokenExpired) => {
                full = true;
                self.note_expired_token(calendar);
                remote.changes(remote_id, None, &time_min).await?
            }
            result => result?,
        };
        {
            let mut tokens = lock(&self.tokens);
            if full {
                tokens.fresh.insert(calendar.id.clone());
            } else {
                tokens.fresh.remove(&calendar.id);
                tokens.strikes.remove(&calendar.id);
            }
        }
        let mut events = changes.events;
        // 예외가 원본을 찾을 수 있게 원본·단일 일정을 먼저 반영한다.
        events.sort_by_key(|event| event.recurring_remote_id.is_some());
        let mut seen = HashSet::new();
        let mut changed = false;
        for event in events {
            seen.insert(event.remote_id.clone());
            changed |= self.apply_remote(calendar, event).map_err(store_failed)?;
        }
        if full {
            // 전체를 다시 받았으면 원격에 없는 일정(보내지 않은 로컬 변경 제외)을 지운다.
            for event in self
                .store
                .calendar_events(&calendar.id)
                .map_err(store_failed)?
            {
                let missing = event
                    .remote_id
                    .as_ref()
                    .is_some_and(|id| !seen.contains(id));
                if missing && !event.dirty {
                    self.store.remove_event(&event.id).map_err(store_failed)?;
                    changed = true;
                }
            }
        }
        // 그새 바뀐 설정(가져오기 끔 등)을 덮지 않도록 다시 읽어 토큰만 바꾼다.
        if let Ok(mut current) = self.calendar(&calendar.id)
            && current.enabled
        {
            current.sync_token = changes.sync_token;
            self.store.save_calendar(&current).map_err(store_failed)?;
        }
        Ok(changed)
    }

    /// 원격 일정 하나를 로컬에 반영한다. 바뀐 게 있으면 `true`.
    fn apply_remote(&self, calendar: &Calendar, remote: RemoteEvent) -> Result<bool, StoreError> {
        let master = match &remote.recurring_remote_id {
            Some(master_remote) => {
                match self.store.find_remote_event(&calendar.id, master_remote)? {
                    Some(master) => Some(master),
                    // 받은 기간 밖의 원본이면 예외도 쓸 데가 없다.
                    None => return Ok(false),
                }
            }
            None => None,
        };
        let local = match self
            .store
            .find_remote_event(&calendar.id, &remote.remote_id)?
        {
            Some(local) => Some(local),
            None => match (&master, &remote.original_start) {
                (Some(master), Some(key)) => self
                    .store
                    .exceptions(&master.id)?
                    .into_iter()
                    .find(|exception| exception.original_start.as_deref() == Some(key.as_str())),
                _ => None,
            },
        };

        if remote.cancelled && master.is_none() {
            let Some(local) = local else {
                return Ok(false);
            };
            if local.dirty && local.updated_at > remote.updated {
                // 로컬 변경이 더 늦다: 원격 삭제를 버리고 다시 넣는다.
                let mut kept = local;
                kept.remote_id = None;
                kept.etag = None;
                kept.deleted = false;
                self.save(&kept)?;
                return Ok(false);
            }
            if local.dirty {
                self.store
                    .log_overwritten(&local, "deleted in Google after a local change")?;
            }
            for exception in self.store.exceptions(&local.id)? {
                self.store.remove_event(&exception.id)?;
            }
            self.store.remove_event(&local.id)?;
            return Ok(true);
        }

        match local {
            Some(local) => {
                if !local.dirty && local.etag.is_some() && local.etag == remote.etag {
                    return Ok(false);
                }
                if local.dirty {
                    if local.updated_at > remote.updated {
                        let overwritten = merge_remote(&local, &remote, master.as_ref(), self.zone);
                        self.store.log_overwritten(
                            &overwritten,
                            "conflict: Google change older than the local change",
                        )?;
                        let mut kept = local;
                        kept.etag = remote.etag.clone();
                        kept.remote_updated = Some(remote.updated);
                        kept.remote_id = Some(remote.remote_id.clone());
                        self.save(&kept)?;
                        return Ok(false);
                    }
                    self.store.log_overwritten(
                        &local,
                        "conflict: local change older than the Google change",
                    )?;
                }
                let next = merge_remote(&local, &remote, master.as_ref(), self.zone);
                self.save(&next)?;
                Ok(true)
            }
            None => {
                let event = match (&master, &remote.original_start) {
                    // 취소된 회차는 시각 없이 올 수 있어 원본의 회차에서 시작한다.
                    (Some(master), Some(key)) => match self.new_exception(master, key) {
                        Ok(base) => merge_remote(&base, &remote, Some(master), self.zone),
                        Err(error) => {
                            tracing::warn!(%error, "ignoring a Google exception for an unknown occurrence");
                            return Ok(false);
                        }
                    },
                    _ => event_from_remote(calendar, &remote, master.as_ref(), self.zone),
                };
                self.save(&event)?;
                Ok(true)
            }
        }
    }

    async fn push(
        &self,
        remote: &dyn CalendarRemote,
        calendar_id: &CalendarId,
        remote_calendar: &str,
        problems: &mut Vec<String>,
    ) -> SyncResult<bool> {
        let mut dirty = self.store.dirty_events(calendar_id).map_err(store_failed)?;
        // 예외는 원본의 원격 ID가 있어야 보낼 수 있으므로 원본을 먼저 보낸다.
        dirty.sort_by_key(|event| event.recurring_event_id.is_some());
        let mut changed = false;
        for event in dirty {
            match self.push_one(remote, remote_calendar, event.clone()).await {
                Ok(result) => changed |= result,
                Err(error @ (RemoteError::Network(_) | RemoteError::Unauthorized(_))) => {
                    return Err(error);
                }
                Err(error) => {
                    tracing::warn!(%error, event = %event.id, "cannot send a calendar change to Google");
                    problems.push(format!("「{}」: {error}", event.title));
                }
            }
        }
        Ok(changed)
    }

    async fn push_one(
        &self,
        remote: &dyn CalendarRemote,
        calendar: &str,
        event: Event,
    ) -> SyncResult<bool> {
        if event.deleted {
            if let Some(remote_id) = &event.remote_id {
                match remote
                    .delete_event(calendar, remote_id, event.etag.as_deref())
                    .await
                {
                    Ok(()) | Err(RemoteError::NotFound) => {}
                    Err(RemoteError::Conflict) => {
                        let current = remote.get_event(calendar, remote_id).await?;
                        if current.updated > event.updated_at {
                            // Google 쪽 수정이 더 늦다: 삭제를 버리고 원격 내용으로 되살린다.
                            self.store
                                .log_overwritten(
                                    &event,
                                    "conflict: local delete older than the Google change",
                                )
                                .map_err(store_failed)?;
                            let master = self.master_of(&event).map_err(store_failed)?;
                            let restored =
                                merge_remote(&event, &current, master.as_ref(), self.zone);
                            self.save(&restored).map_err(store_failed)?;
                            return Ok(true);
                        }
                        match remote.delete_event(calendar, remote_id, None).await {
                            Ok(()) | Err(RemoteError::NotFound) => {}
                            Err(error) => return Err(error),
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
            self.store.remove_event(&event.id).map_err(store_failed)?;
            return Ok(false);
        }

        if let Some(master_id) = &event.recurring_event_id {
            let master = self.store.get_event(master_id).map_err(store_failed)?;
            let (Some(master_remote), Some(key)) = (
                master.and_then(|master| master.remote_id),
                event.original_start.clone(),
            ) else {
                // 원본이 아직 원격에 없다. 다음 주기에 보낸다.
                return Ok(false);
            };
            let target = event
                .remote_id
                .clone()
                .unwrap_or_else(|| remote.instance_id(&master_remote, &key));
            if event.status == EventStatus::Cancelled {
                match remote.delete_event(calendar, &target, None).await {
                    Ok(()) | Err(RemoteError::NotFound) => {}
                    Err(error) => return Err(error),
                }
                let mut done = event.clone();
                done.remote_id = Some(target);
                self.finish_push(&event, done).map_err(store_failed)?;
                return Ok(false);
            }
            return self.update_remote(remote, calendar, &target, event).await;
        }

        match event.remote_id.clone() {
            None => {
                let created = remote.insert_event(calendar, &to_remote(&event)).await?;
                self.finish_remote(&event, &created).map_err(store_failed)?;
                Ok(false)
            }
            Some(remote_id) => {
                self.update_remote(remote, calendar, &remote_id, event)
                    .await
            }
        }
    }

    /// 원격 일정을 덮어쓴다. 원격이 그새 바뀌었으면(412) 수정 시각이 늦은 쪽을 남긴다.
    async fn update_remote(
        &self,
        remote: &dyn CalendarRemote,
        calendar: &str,
        remote_id: &str,
        event: Event,
    ) -> SyncResult<bool> {
        let body = to_remote(&event);
        match remote
            .update_event(calendar, remote_id, &body, event.etag.as_deref())
            .await
        {
            Ok(updated) => {
                self.finish_remote(&event, &updated).map_err(store_failed)?;
                Ok(false)
            }
            Err(RemoteError::Conflict) => {
                let current = remote.get_event(calendar, remote_id).await?;
                if current.updated > event.updated_at {
                    self.store
                        .log_overwritten(
                            &event,
                            "conflict: local change older than the Google change",
                        )
                        .map_err(store_failed)?;
                    let master = self.master_of(&event).map_err(store_failed)?;
                    let next = merge_remote(&event, &current, master.as_ref(), self.zone);
                    self.save(&next).map_err(store_failed)?;
                    return Ok(true);
                }
                let master = self.master_of(&event).map_err(store_failed)?;
                self.store
                    .log_overwritten(
                        &merge_remote(&event, &current, master.as_ref(), self.zone),
                        "conflict: Google change older than the local change",
                    )
                    .map_err(store_failed)?;
                let updated = remote
                    .update_event(calendar, remote_id, &body, None)
                    .await?;
                self.finish_remote(&event, &updated).map_err(store_failed)?;
                Ok(false)
            }
            Err(RemoteError::NotFound) if event.recurring_event_id.is_none() => {
                // 원격에서 지워졌지만 로컬에서 고쳤다: 다시 넣는다.
                let created = remote.insert_event(calendar, &to_remote(&event)).await?;
                self.finish_remote(&event, &created).map_err(store_failed)?;
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// 동기화 토큰이 만료되었음을 기록한다. 전체를 받아 얻은 토큰이 바로 다음 동기화에서 만료되기를
    /// 거듭하면 증분을 받지 않는 캘린더(공휴일 캘린더 등)로 보고, 이후로는 처음부터 전체를 받는다.
    fn note_expired_token(&self, calendar: &Calendar) {
        let mut tokens = lock(&self.tokens);
        let strikes = if tokens.fresh.contains(&calendar.id) {
            let strikes = tokens.strikes.entry(calendar.id.clone()).or_default();
            *strikes += 1;
            *strikes
        } else {
            0
        };
        if strikes >= FULL_ONLY_AFTER {
            tokens.full_only.insert(calendar.id.clone());
            tracing::info!(calendar = %calendar.name, "incremental sync is not available; fetching the whole calendar each time");
        } else {
            tracing::info!(calendar = %calendar.name, "sync token expired; fetching everything again");
        }
    }

    fn master_of(&self, event: &Event) -> Result<Option<Event>, StoreError> {
        match &event.recurring_event_id {
            Some(id) => self.store.get_event(id),
            None => Ok(None),
        }
    }

    fn finish_remote(&self, pushed: &Event, result: &RemoteEvent) -> Result<(), StoreError> {
        let mut done = pushed.clone();
        done.remote_id = Some(result.remote_id.clone());
        done.etag = result.etag.clone();
        done.remote_updated = Some(result.updated);
        if result.html_link.is_some() {
            done.html_link = result.html_link.clone();
        }
        self.finish_push(pushed, done)
    }

    /// 보낸 뒤 원격 정보를 기록한다. 보내는 사이 로컬에서 또 고쳤으면 `dirty`를 남긴다.
    fn finish_push(&self, pushed: &Event, done: Event) -> Result<(), StoreError> {
        let Some(mut current) = self.store.get_event(&pushed.id)? else {
            return Ok(());
        };
        current.remote_id = done.remote_id;
        current.etag = done.etag;
        current.remote_updated = done.remote_updated;
        current.html_link = done.html_link;
        if current.updated_at == pushed.updated_at {
            current.dirty = false;
        }
        self.save(&current)
    }
}

/// 캘린더별 증분 동기화 토큰 상태(메모리에만 둔다).
#[derive(Debug, Default)]
pub(super) struct TokenHealth {
    /// 지난 동기화에서 전체를 받아 토큰을 새로 얻은 캘린더.
    fresh: HashSet<CalendarId>,
    /// 새 토큰이 곧바로 만료된 횟수(연속).
    strikes: std::collections::HashMap<CalendarId, u32>,
    /// 새 토큰도 곧바로 만료되어 매번 전체를 받는 캘린더.
    full_only: HashSet<CalendarId>,
}

fn new_calendar(item: &RemoteCalendar) -> Calendar {
    Calendar {
        id: CalendarId::new(new_id()),
        source: CalendarSource::Google,
        remote_id: Some(item.remote_id.clone()),
        name: item.name.clone(),
        color: item.color.clone(),
        access: item.access,
        // 처음에는 Google에서 켜 둔 캘린더만 가져온다(공유받은 캘린더는 꺼 둔 채 시작하기 쉽다).
        enabled: item.selected || item.primary,
        visible: true,
        primary: item.primary,
        default_reminders: item.default_reminders.clone(),
        sync_token: None,
    }
}

fn event_from_remote(
    calendar: &Calendar,
    remote: &RemoteEvent,
    master: Option<&Event>,
    zone: chrono_tz::Tz,
) -> Event {
    let now = now_millis();
    let base = Event {
        id: EventId::new(new_id()),
        calendar_id: calendar.id.clone(),
        remote_id: None,
        etag: None,
        remote_updated: None,
        title: String::new(),
        location: String::new(),
        notes: String::new(),
        start: String::new(),
        end: String::new(),
        time_zone: String::new(),
        all_day: false,
        recurrence: Vec::new(),
        recurring_event_id: None,
        original_start: None,
        status: EventStatus::Confirmed,
        reminders: None,
        attendees: Vec::new(),
        html_link: None,
        created_by: master.map_or(EventCreator::Google, |master| master.created_by),
        origin_session_id: master.and_then(|master| master.origin_session_id.clone()),
        origin_note: master.and_then(|master| master.origin_note.clone()),
        created_at: now,
        updated_at: now,
        dirty: false,
        deleted: false,
    };
    merge_remote(&base, remote, master, zone)
}

/// 원격 내용으로 덮어쓴다. 만든 쪽·출처는 로컬 값을 지킨다.
fn merge_remote(
    local: &Event,
    remote: &RemoteEvent,
    master: Option<&Event>,
    zone: chrono_tz::Tz,
) -> Event {
    let time_zone = if remote.time_zone.is_empty() {
        master.map_or_else(|| zone.name().to_owned(), |master| master.time_zone.clone())
    } else {
        remote.time_zone.clone()
    };
    Event {
        remote_id: Some(remote.remote_id.clone()),
        etag: remote.etag.clone(),
        remote_updated: Some(remote.updated),
        title: remote.title.clone(),
        location: remote.location.clone(),
        notes: remote.notes.clone(),
        start: if remote.start.is_empty() {
            local.start.clone()
        } else {
            remote.start.clone()
        },
        end: if remote.end.is_empty() {
            local.end.clone()
        } else {
            remote.end.clone()
        },
        time_zone,
        all_day: remote.all_day,
        recurrence: if master.is_some() {
            Vec::new()
        } else {
            remote.recurrence.clone()
        },
        recurring_event_id: master.map(|master| master.id.clone()),
        original_start: remote.original_start.clone(),
        status: if remote.cancelled {
            EventStatus::Cancelled
        } else {
            EventStatus::Confirmed
        },
        reminders: remote.reminders.clone(),
        attendees: remote.attendees.clone(),
        html_link: remote.html_link.clone().or_else(|| local.html_link.clone()),
        dirty: false,
        deleted: false,
        ..local.clone()
    }
}

fn to_remote(event: &Event) -> RemoteEvent {
    RemoteEvent {
        remote_id: event.remote_id.clone().unwrap_or_default(),
        etag: event.etag.clone(),
        updated: event.updated_at,
        cancelled: event.status == EventStatus::Cancelled,
        title: event.title.clone(),
        location: event.location.clone(),
        notes: event.notes.clone(),
        start: event.start.clone(),
        end: event.end.clone(),
        time_zone: event.time_zone.clone(),
        all_day: event.all_day,
        recurrence: event.recurrence.clone(),
        recurring_remote_id: None,
        original_start: event.original_start.clone(),
        reminders: event.reminders.clone(),
        attendees: Vec::new(),
        html_link: None,
    }
}

/// 테스트에서 원격 캘린더 권한을 짧게 쓰기 위한 것.
#[cfg(test)]
pub(super) fn remote_calendar(
    id: &str,
    access: domain::calendar::CalendarAccess,
    primary: bool,
) -> RemoteCalendar {
    RemoteCalendar {
        remote_id: id.into(),
        name: id.into(),
        color: "#0b8043".into(),
        access,
        primary,
        selected: true,
        default_reminders: vec![30],
    }
}
