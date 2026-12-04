//! 일정 추가·수정·삭제. 반복 일정은 범위(이 일정만 / 이후 모든 일정 / 전체)에 따라
//! 예외를 만들거나, 원본을 끊고 새 원본을 만들거나, 원본을 고친다.

use chrono::{Duration, TimeZone};
use domain::{
    calendar::{
        AgentEditPolicy, Calendar, CalendarSource, EditScope, Event, EventChange, EventCreator,
        EventDraft, EventPatch, EventStatus, EventView, UndoEntry,
    },
    ids::{CalendarId, EventId},
};

use super::{
    Actor, CalendarError, CalendarService, EventFilter, Result, expand, new_id, now_millis,
    time::{
        Moment, add_length, event_end, event_start, event_zone, length, parse_date,
        parse_date_time, parse_original_key, parse_zone, split_instance_id,
    },
};

/// Google이 받는 최대 알림 시간(4주, 분).
const MAX_REMINDER_MINUTES: u32 = 40_320;
const MAX_REMINDERS: usize = 5;

/// 일정 추가 결과.
#[derive(Debug, Clone)]
pub enum CreateOutcome {
    Created(EventChange),
    /// 같은 캘린더, 겹치는 시간에 제목이 비슷한 일정이 있어 넣지 않음.
    Duplicates(Vec<EventView>),
}

/// 고칠 대상.
enum Target {
    Single(Event),
    /// 반복 일정의 회차. `key`는 원래 시작, `exception`은 이미 있는 예외 일정.
    Instance {
        master: Box<Event>,
        key: String,
        exception: Option<Event>,
    },
}

impl CalendarService {
    pub fn create(
        &self,
        draft: EventDraft,
        actor: Actor<'_>,
        force: bool,
    ) -> Result<CreateOutcome> {
        let calendar = match &draft.calendar_id {
            Some(id) => self.calendar(id)?,
            None => self.default_calendar()?,
        };
        check_writable(&calendar)?;
        let zone = match &draft.time_zone {
            Some(name) => parse_zone(name).map_err(CalendarError::Invalid)?,
            None => self.zone,
        };
        let start = parse_start(&draft.start, draft.all_day, zone)?;
        let end = match &draft.end {
            Some(end) => parse_start(end, draft.all_day, zone)?,
            None => default_end(start),
        };
        check_order(start, end)?;
        let title = non_empty_title(&draft.title)?;
        if let Some(reminders) = &draft.reminders {
            validate_reminders(reminders)?;
        }
        let (created_by, origin_session_id, origin_note) = match actor {
            Actor::User => (EventCreator::User, None, None),
            Actor::Agent { session } => (
                EventCreator::Agent,
                session.cloned(),
                draft
                    .origin_note
                    .map(|note| note.trim().to_owned())
                    .filter(|note| !note.is_empty()),
            ),
        };
        let now = now_millis();
        let event = Event {
            id: EventId::new(new_id()),
            calendar_id: calendar.id.clone(),
            remote_id: None,
            etag: None,
            remote_updated: None,
            title,
            location: draft.location.trim().to_owned(),
            notes: draft.notes.trim().to_owned(),
            start: start.to_stored(),
            end: end.to_stored(),
            time_zone: zone.name().to_owned(),
            all_day: draft.all_day,
            recurrence: normalize_recurrence(&draft.recurrence)?,
            recurring_event_id: None,
            original_start: None,
            status: EventStatus::Confirmed,
            reminders: draft.reminders,
            attendees: Vec::new(),
            html_link: None,
            created_by,
            origin_session_id,
            origin_note,
            created_at: now,
            updated_at: now,
            dirty: calendar.source == CalendarSource::Google,
            deleted: false,
        };
        if event.is_recurring() {
            expand::validate(&event, self.zone).map_err(CalendarError::Invalid)?;
        }
        if matches!(actor, Actor::Agent { .. }) && !force {
            let duplicates = self.duplicates(&event, &calendar.id, start, end)?;
            if !duplicates.is_empty() {
                return Ok(CreateOutcome::Duplicates(duplicates));
            }
        }
        self.save(&event)?;
        let undo_id = self.record_undo(
            actor,
            vec![UndoEntry {
                event_id: event.id.clone(),
                before: None,
            }],
        )?;
        self.changed();
        Ok(CreateOutcome::Created(EventChange {
            events: vec![self.view_by_id(&self.primary_id(&event))?],
            undo_id,
        }))
    }

    pub fn update(
        &self,
        id: &str,
        patch: EventPatch,
        scope: Option<EditScope>,
        actor: Actor<'_>,
    ) -> Result<EventChange> {
        match self.target(id)? {
            Target::Single(event) => {
                let calendar = self.calendar(&event.calendar_id)?;
                self.check_edit(&calendar, &event, actor)?;
                let mut next = event.clone();
                self.apply_patch(&mut next, &patch)?;
                touch(&mut next, &calendar);
                self.save(&next)?;
                let undo_id = self.record_undo(
                    actor,
                    vec![UndoEntry {
                        event_id: event.id.clone(),
                        before: Some(event),
                    }],
                )?;
                self.changed();
                Ok(EventChange {
                    events: vec![self.view_by_id(&self.primary_id(&next))?],
                    undo_id,
                })
            }
            Target::Instance {
                master,
                key,
                exception,
            } => {
                let calendar = self.calendar(&master.calendar_id)?;
                self.check_edit(&calendar, &master, actor)?;
                let scope = self.effective_scope(id, &master, &key, scope)?;
                let (entries, shown) = match scope {
                    EditScope::This => {
                        self.update_this(&calendar, &master, &key, exception, &patch)?
                    }
                    EditScope::All => {
                        self.update_all(&calendar, &master, &key, exception, &patch)?
                    }
                    EditScope::Following => {
                        self.update_following(&calendar, &master, &key, exception, &patch)?
                    }
                };
                let undo_id = self.record_undo(actor, entries)?;
                self.changed();
                Ok(EventChange {
                    events: vec![self.view_by_id(&shown)?],
                    undo_id,
                })
            }
        }
    }

    pub fn delete(
        &self,
        id: &str,
        scope: Option<EditScope>,
        actor: Actor<'_>,
    ) -> Result<EventChange> {
        let shown = self.view_by_id(id)?;
        let entries = match self.target(id)? {
            Target::Single(event) => {
                let calendar = self.calendar(&event.calendar_id)?;
                self.check_edit(&calendar, &event, actor)?;
                self.remove(&event, &calendar)?;
                vec![UndoEntry {
                    event_id: event.id.clone(),
                    before: Some(event),
                }]
            }
            Target::Instance {
                master,
                key,
                exception,
            } => {
                let calendar = self.calendar(&master.calendar_id)?;
                self.check_edit(&calendar, &master, actor)?;
                match self.effective_scope(id, &master, &key, scope)? {
                    EditScope::This => {
                        let mut cancelled = match &exception {
                            Some(exception) => exception.clone(),
                            None => self.new_exception(&master, &key)?,
                        };
                        cancelled.status = EventStatus::Cancelled;
                        touch(&mut cancelled, &calendar);
                        self.save(&cancelled)?;
                        vec![UndoEntry {
                            event_id: cancelled.id.clone(),
                            before: exception,
                        }]
                    }
                    EditScope::Following => {
                        let mut entries = vec![UndoEntry {
                            event_id: master.id.clone(),
                            before: Some((*master).clone()),
                        }];
                        let mut trimmed = master.clone();
                        self.cut_before(&mut trimmed, &key)?;
                        touch(&mut trimmed, &calendar);
                        self.save(&trimmed)?;
                        entries.extend(self.drop_exceptions(&master, Some(&key))?);
                        entries
                    }
                    EditScope::All => {
                        let mut entries = self.drop_exceptions(&master, None)?;
                        self.remove(&master, &calendar)?;
                        entries.push(UndoEntry {
                            event_id: master.id.clone(),
                            before: Some(*master),
                        });
                        entries
                    }
                }
            }
        };
        let undo_id = self.record_undo(actor, entries)?;
        self.changed();
        Ok(EventChange {
            events: vec![shown],
            undo_id,
        })
    }

    fn target(&self, id: &str) -> Result<Target> {
        let not_found = || CalendarError::NotFound(format!("event `{id}` not found"));
        if let Some((master_id, key)) = split_instance_id(id) {
            let master = self
                .store
                .get_event(&EventId::new(master_id))?
                .filter(|master| !master.deleted)
                .ok_or_else(not_found)?;
            if !master.is_recurring() {
                return Ok(Target::Single(master));
            }
            let exception = self.exception(&master.id, key)?;
            return Ok(Target::Instance {
                master: Box::new(master),
                key: key.to_owned(),
                exception,
            });
        }
        let event = self
            .store
            .get_event(&EventId::new(id))?
            .filter(|event| !event.deleted)
            .ok_or_else(not_found)?;
        if let (Some(master_id), Some(key)) = (&event.recurring_event_id, &event.original_start) {
            let master = self.store.get_event(master_id)?.ok_or_else(not_found)?;
            let key = key.clone();
            return Ok(Target::Instance {
                master: Box::new(master),
                key,
                exception: Some(event),
            });
        }
        if event.is_recurring() {
            let key = event_start(&event, self.zone)
                .map_err(CalendarError::Invalid)?
                .original_key();
            let exception = self.exception(&event.id, &key)?;
            return Ok(Target::Instance {
                master: Box::new(event),
                key,
                exception,
            });
        }
        Ok(Target::Single(event))
    }

    fn exception(&self, master: &EventId, key: &str) -> Result<Option<Event>> {
        Ok(self
            .store
            .exceptions(master)?
            .into_iter()
            .find(|exception| exception.original_start.as_deref() == Some(key)))
    }

    /// 반복 회차에는 범위가 있어야 한다. 첫 회차부터 "이후 모두"는 전체와 같다.
    fn effective_scope(
        &self,
        id: &str,
        master: &Event,
        key: &str,
        scope: Option<EditScope>,
    ) -> Result<EditScope> {
        let scope = scope.ok_or_else(|| {
            CalendarError::Invalid(format!(
                "`{id}` is part of a repeating event; pass scope `this`, `following` or `all`"
            ))
        })?;
        let first = event_start(master, self.zone)
            .map_err(CalendarError::Invalid)?
            .original_key();
        Ok(if scope == EditScope::Following && first == key {
            EditScope::All
        } else {
            scope
        })
    }

    fn update_this(
        &self,
        calendar: &Calendar,
        master: &Event,
        key: &str,
        exception: Option<Event>,
        patch: &EventPatch,
    ) -> Result<(Vec<UndoEntry>, String)> {
        if patch.recurrence.is_some() {
            return Err(CalendarError::Invalid(
                "the repeat rule cannot change for one occurrence; use scope `following` or `all`"
                    .into(),
            ));
        }
        let mut next = match &exception {
            Some(exception) => exception.clone(),
            None => self.new_exception(master, key)?,
        };
        self.apply_patch(&mut next, patch)?;
        next.status = EventStatus::Confirmed;
        touch(&mut next, calendar);
        self.save(&next)?;
        let shown = self.primary_id(&next);
        Ok((
            vec![UndoEntry {
                event_id: next.id.clone(),
                before: exception,
            }],
            shown,
        ))
    }

    fn update_all(
        &self,
        calendar: &Calendar,
        master: &Event,
        key: &str,
        exception: Option<Event>,
        patch: &EventPatch,
    ) -> Result<(Vec<UndoEntry>, String)> {
        let instance = match &exception {
            Some(exception) => exception.clone(),
            None => self.new_exception(master, key)?,
        };
        let mut probe = instance.clone();
        self.apply_patch(
            &mut probe,
            &EventPatch {
                recurrence: None,
                ..patch.clone()
            },
        )?;
        let mut next = master.clone();
        next.title = probe.title.clone();
        next.location = probe.location.clone();
        next.notes = probe.notes.clone();
        next.reminders = probe.reminders.clone();
        let time_changed = probe.start != instance.start
            || probe.end != instance.end
            || probe.all_day != instance.all_day
            || probe.time_zone != instance.time_zone;
        if time_changed {
            self.move_series(&mut next, &instance, &probe)?;
        }
        if let Some(recurrence) = &patch.recurrence {
            next.recurrence = normalize_recurrence(recurrence)?;
        }
        if next.is_recurring() {
            expand::validate(&next, self.zone).map_err(CalendarError::Invalid)?;
        }
        touch(&mut next, calendar);
        let mut entries = vec![UndoEntry {
            event_id: master.id.clone(),
            before: Some(master.clone()),
        }];
        // 시각이나 반복 규칙이 바뀌면 예외의 원래 회차가 더는 맞지 않는다.
        if time_changed || patch.recurrence.is_some() {
            entries.extend(self.drop_exceptions(master, None)?);
        }
        self.save(&next)?;
        let shown = if time_changed || !next.is_recurring() {
            self.primary_id(&next)
        } else {
            super::time::instance_id(master.id.as_str(), key)
        };
        Ok((entries, shown))
    }

    fn update_following(
        &self,
        calendar: &Calendar,
        master: &Event,
        key: &str,
        exception: Option<Event>,
        patch: &EventPatch,
    ) -> Result<(Vec<UndoEntry>, String)> {
        let instance = match &exception {
            Some(exception) => exception.clone(),
            None => self.new_exception(master, key)?,
        };
        let mut probe = instance.clone();
        self.apply_patch(
            &mut probe,
            &EventPatch {
                recurrence: None,
                ..patch.clone()
            },
        )?;
        let zone = event_zone(master, self.zone);
        let original =
            parse_original_key(key, master.all_day, zone).map_err(CalendarError::Invalid)?;
        let before_count =
            expand::count_before(master, self.zone, original).map_err(CalendarError::Invalid)?;

        let mut trimmed = master.clone();
        self.cut_before(&mut trimmed, key)?;
        touch(&mut trimmed, calendar);

        let now = now_millis();
        let mut series = Event {
            id: EventId::new(new_id()),
            remote_id: None,
            etag: None,
            remote_updated: None,
            html_link: None,
            start: probe.start.clone(),
            end: probe.end.clone(),
            all_day: probe.all_day,
            time_zone: probe.time_zone.clone(),
            title: probe.title.clone(),
            location: probe.location.clone(),
            notes: probe.notes.clone(),
            reminders: probe.reminders.clone(),
            recurrence: master
                .recurrence
                .iter()
                .map(|line| continue_rule(line, before_count))
                .collect(),
            created_at: now,
            ..master.clone()
        };
        if let Some(recurrence) = &patch.recurrence {
            series.recurrence = normalize_recurrence(recurrence)?;
        }
        if series.is_recurring() {
            expand::validate(&series, self.zone).map_err(CalendarError::Invalid)?;
        }
        touch(&mut series, calendar);

        let mut entries = vec![
            UndoEntry {
                event_id: master.id.clone(),
                before: Some(master.clone()),
            },
            UndoEntry {
                event_id: series.id.clone(),
                before: None,
            },
        ];
        entries.extend(self.drop_exceptions(master, Some(key))?);
        self.save(&trimmed)?;
        self.save(&series)?;
        Ok((entries, self.primary_id(&series)))
    }

    /// 반복을 이 회차 바로 전에서 끝낸다.
    fn cut_before(&self, master: &mut Event, key: &str) -> Result<()> {
        let zone = event_zone(master, self.zone);
        let original =
            parse_original_key(key, master.all_day, zone).map_err(CalendarError::Invalid)?;
        let until = expand::until_before(original);
        master.recurrence = master
            .recurrence
            .iter()
            .map(|line| expand::with_end(line, expand::RuleEnd::Until(until.clone())))
            .collect();
        Ok(())
    }

    /// 예외 일정을 로컬에서만 지운다(원격 예외는 원본을 고치면 Google이 정리한다).
    /// `from`이 있으면 그 회차 이후의 예외만.
    fn drop_exceptions(&self, master: &Event, from: Option<&str>) -> Result<Vec<UndoEntry>> {
        let zone = event_zone(master, self.zone);
        let from_ms = from
            .map(|key| parse_original_key(key, master.all_day, zone).map(|m| m.millis(zone)))
            .transpose()
            .map_err(CalendarError::Invalid)?;
        let mut entries = Vec::new();
        for exception in self.store.exceptions(&master.id)? {
            let at = exception
                .original_start
                .as_deref()
                .and_then(|key| parse_original_key(key, master.all_day, zone).ok())
                .map(|moment| moment.millis(zone));
            if let (Some(from_ms), Some(at)) = (from_ms, at)
                && at < from_ms
            {
                continue;
            }
            self.store.remove_event(&exception.id)?;
            entries.push(UndoEntry {
                event_id: exception.id.clone(),
                before: Some(exception),
            });
        }
        Ok(entries)
    }

    /// 반복 원본의 한 회차를 예외 일정으로 만든다(아직 저장하지 않음).
    pub(super) fn new_exception(&self, master: &Event, key: &str) -> Result<Event> {
        let zone = event_zone(master, self.zone);
        let start = parse_original_key(key, master.all_day, zone).map_err(|_| {
            CalendarError::NotFound(format!("`{key}` is not an occurrence of this event"))
        })?;
        let span = length(
            event_start(master, self.zone).map_err(CalendarError::Invalid)?,
            event_end(master, self.zone).map_err(CalendarError::Invalid)?,
        );
        Ok(Event {
            id: EventId::new(new_id()),
            remote_id: None,
            etag: None,
            remote_updated: None,
            start: start.to_stored(),
            end: add_length(start, span).to_stored(),
            recurrence: Vec::new(),
            recurring_event_id: Some(master.id.clone()),
            original_start: Some(key.to_owned()),
            status: EventStatus::Confirmed,
            created_at: now_millis(),
            dirty: false,
            deleted: false,
            ..master.clone()
        })
    }

    /// 회차 하나의 새 시각(`probe`)에 맞춰 반복 원본 전체를 옮긴다.
    /// 날짜는 그 회차가 옮겨 간 날 수만큼, 시각은 새 시각으로 맞춘다.
    fn move_series(&self, master: &mut Event, instance: &Event, probe: &Event) -> Result<()> {
        let invalid = CalendarError::Invalid;
        let old_start = event_start(instance, self.zone).map_err(invalid)?;
        let new_start = event_start(probe, self.zone).map_err(invalid)?;
        let new_end = event_end(probe, self.zone).map_err(invalid)?;
        let master_start = event_start(master, self.zone).map_err(invalid)?;
        let zone = event_zone(probe, self.zone);
        let shift = new_start.date() - old_start.date();
        let date = master_start.date() + shift;
        let start = match new_start {
            Moment::Date(_) => Moment::Date(date),
            Moment::At(at) => Moment::At(
                zone.from_local_datetime(&date.and_time(at.time()))
                    .earliest()
                    .ok_or_else(|| {
                        CalendarError::Invalid("that time does not exist on the first day".into())
                    })?,
            ),
        };
        master.start = start.to_stored();
        master.end = add_length(start, length(new_start, new_end)).to_stored();
        master.all_day = probe.all_day;
        master.time_zone = probe.time_zone.clone();
        Ok(())
    }

    /// 바꿀 필드만 반영한다. 시각을 바꾸면서 끝을 주지 않으면 길이를 그대로 둔다.
    fn apply_patch(&self, event: &mut Event, patch: &EventPatch) -> Result<()> {
        if let Some(title) = &patch.title {
            event.title = non_empty_title(title)?;
        }
        if let Some(location) = &patch.location {
            event.location = location.trim().to_owned();
        }
        if let Some(notes) = &patch.notes {
            event.notes = notes.trim().to_owned();
        }
        if patch.use_default_reminders == Some(true) {
            event.reminders = None;
        } else if let Some(reminders) = &patch.reminders {
            validate_reminders(reminders)?;
            event.reminders = Some(reminders.clone());
        }
        let times = patch.start.is_some()
            || patch.end.is_some()
            || patch.all_day.is_some()
            || patch.time_zone.is_some();
        if times {
            let zone = match &patch.time_zone {
                Some(name) => parse_zone(name).map_err(CalendarError::Invalid)?,
                None => event_zone(event, self.zone),
            };
            let all_day = patch.all_day.unwrap_or(event.all_day);
            let current_start = event_start(event, self.zone).map_err(CalendarError::Invalid)?;
            let current_end = event_end(event, self.zone).map_err(CalendarError::Invalid)?;
            let start = match &patch.start {
                Some(start) => parse_start(start, all_day, zone)?,
                None if all_day == event.all_day => match current_start {
                    Moment::At(at) => Moment::At(at.with_timezone(&zone)),
                    date => date,
                },
                None => {
                    return Err(CalendarError::Invalid(
                        "changing all_day needs a new start".into(),
                    ));
                }
            };
            let end = match &patch.end {
                Some(end) => parse_start(end, all_day, zone)?,
                None if all_day == event.all_day => {
                    add_length(start, length(current_start, current_end))
                }
                None => default_end(start),
            };
            check_order(start, end)?;
            event.start = start.to_stored();
            event.end = end.to_stored();
            event.all_day = all_day;
            event.time_zone = zone.name().to_owned();
        }
        if let Some(recurrence) = &patch.recurrence {
            if event.recurring_event_id.is_some() {
                return Err(CalendarError::Invalid(
                    "the repeat rule cannot change for one occurrence".into(),
                ));
            }
            event.recurrence = normalize_recurrence(recurrence)?;
        }
        if event.is_recurring() {
            expand::validate(event, self.zone).map_err(CalendarError::Invalid)?;
        }
        Ok(())
    }

    /// 지운다. 이미 Google에 있는 일정은 지운 표시로 남겨 두고 동기화가 원격에서 지운 뒤 행을 지운다.
    pub(super) fn remove(&self, event: &Event, calendar: &Calendar) -> Result<()> {
        if event.remote_id.is_some() && calendar.source == CalendarSource::Google {
            let mut tombstone = event.clone();
            tombstone.deleted = true;
            touch(&mut tombstone, calendar);
            self.save(&tombstone)?;
        } else {
            self.store.remove_event(&event.id)?;
        }
        Ok(())
    }

    fn check_edit(&self, calendar: &Calendar, owner: &Event, actor: Actor<'_>) -> Result<()> {
        check_writable(calendar)?;
        if matches!(actor, Actor::Agent { .. })
            && owner.created_by != EventCreator::Agent
            && self.settings()?.agent_edit == AgentEditPolicy::OwnOnly
        {
            let who = match owner.created_by {
                EventCreator::Google => "in Google Calendar",
                _ => "by the user",
            };
            return Err(CalendarError::Forbidden(format!(
                "`{}` was created {who}. With the current calendar setting the agent may only change or delete events it created. Ask the user to do it themselves, or to allow all events in the calendar settings.",
                owner.title
            )));
        }
        Ok(())
    }

    /// 같은 캘린더에서 시간이 겹치고 제목이 비슷한 일정.
    fn duplicates(
        &self,
        event: &Event,
        calendar: &CalendarId,
        start: Moment,
        end: Moment,
    ) -> Result<Vec<EventView>> {
        let zone = event_zone(event, self.zone);
        let start_ms = start.millis(zone);
        let end_ms = end.millis(zone).max(start_ms + 1);
        let filter = EventFilter {
            calendar: Some(calendar.clone()),
            query: None,
        };
        let title = normalize_title(&event.title);
        Ok(self
            .list_between(start_ms, end_ms, &filter)?
            .into_iter()
            .filter(|view| {
                let other = normalize_title(&view.title);
                !title.is_empty()
                    && !other.is_empty()
                    && (title.contains(&other) || other.contains(&title))
            })
            .collect())
    }
}

fn check_writable(calendar: &Calendar) -> Result<()> {
    if calendar.access.writable() {
        Ok(())
    } else {
        Err(CalendarError::Forbidden(format!(
            "calendar `{}` is read-only (holidays, subscriptions and calendars shared with view access cannot be changed)",
            calendar.name
        )))
    }
}

/// 바뀐 시각을 기록하고, Google 캘린더면 원격에 반영할 대상으로 표시한다.
pub(super) fn touch(event: &mut Event, calendar: &Calendar) {
    event.updated_at = now_millis();
    event.dirty = calendar.source == CalendarSource::Google;
}

fn parse_start(text: &str, all_day: bool, zone: chrono_tz::Tz) -> Result<Moment> {
    if all_day {
        parse_date(text).map(Moment::Date)
    } else {
        parse_date_time(text).map(|at| Moment::At(at.with_timezone(&zone)))
    }
    .map_err(CalendarError::Invalid)
}

fn default_end(start: Moment) -> Moment {
    match start {
        Moment::Date(date) => Moment::Date(date + Duration::days(1)),
        Moment::At(at) => Moment::At(at + Duration::hours(1)),
    }
}

fn check_order(start: Moment, end: Moment) -> Result<()> {
    let utc = chrono_tz::UTC;
    if end.millis(utc) > start.millis(utc) {
        Ok(())
    } else {
        Err(CalendarError::Invalid("end must be after start".into()))
    }
}

fn non_empty_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        Err(CalendarError::Invalid("title must not be empty".into()))
    } else {
        Ok(title.to_owned())
    }
}

fn validate_reminders(reminders: &[u32]) -> Result<()> {
    if reminders.len() > MAX_REMINDERS {
        return Err(CalendarError::Invalid(format!(
            "at most {MAX_REMINDERS} reminders"
        )));
    }
    if let Some(minutes) = reminders.iter().find(|&&m| m > MAX_REMINDER_MINUTES) {
        return Err(CalendarError::Invalid(format!(
            "a reminder of {minutes} minutes is too early; the limit is {MAX_REMINDER_MINUTES} (4 weeks)"
        )));
    }
    Ok(())
}

/// 반복 줄을 다듬는다. `FREQ=`로 시작하면 `RRULE:`을 붙인다.
fn normalize_recurrence(lines: &[String]) -> Result<Vec<String>> {
    lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(|line| {
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("FREQ=") {
                Ok(format!("RRULE:{line}"))
            } else if ["RRULE:", "EXDATE", "RDATE"]
                .iter()
                .any(|prefix| upper.starts_with(prefix))
            {
                Ok(line.to_owned())
            } else {
                Err(CalendarError::Invalid(format!(
                    "`{line}` is not a recurrence line; use e.g. RRULE:FREQ=WEEKLY;BYDAY=TU"
                )))
            }
        })
        .collect()
}

/// 새 원본이 이어 갈 규칙. COUNT가 있으면 앞에서 쓴 만큼 줄인다.
fn continue_rule(line: &str, used: u32) -> String {
    match expand::rule_end(line) {
        (Some(count), until) if line.to_ascii_uppercase().starts_with("RRULE:") => {
            expand::with_end(
                line,
                expand::RuleEnd::Keep {
                    count: Some(count.saturating_sub(used).max(1)),
                    until,
                },
            )
        }
        _ => line.to_owned(),
    }
}

/// 제목 비교용: 소문자로 바꾸고 글자·숫자만 남긴다.
fn normalize_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
