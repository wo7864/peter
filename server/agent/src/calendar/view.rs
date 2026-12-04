//! 저장된 일정을 펼친 일정(`EventView`)으로 바꾼다. 반복 원본은 기간 안의 회차로 펼치고,
//! 예외 일정은 해당 회차를 대신한다.

use std::collections::{HashMap, HashSet};

use domain::{
    calendar::{Calendar, CalendarSource, Event, EventStatus, EventView},
    ids::{EventId, SessionId},
    session::SessionStore,
};

use super::{
    CalendarError, CalendarService, EventFilter, Result, expand,
    time::{
        Moment, add_length, event_end, event_start, event_zone, instance_id, length,
        parse_original_key, split_instance_id,
    },
};

/// 출처 대화 제목. 한 번 조회에서 같은 세션을 여러 번 읽지 않게 모아 둔다.
pub(super) struct Titles<'a> {
    sessions: &'a dyn SessionStore,
    cache: HashMap<SessionId, Option<String>>,
}

impl<'a> Titles<'a> {
    pub(super) fn new(sessions: &'a dyn SessionStore) -> Self {
        Self {
            sessions,
            cache: HashMap::new(),
        }
    }

    /// 대화가 지워졌으면 `None`.
    fn title(&mut self, id: &SessionId) -> Option<String> {
        self.cache
            .entry(id.clone())
            .or_insert_with(|| match self.sessions.get(id) {
                Ok(Some(meta)) => Some(meta.title.unwrap_or_default()),
                Ok(None) => None,
                Err(error) => {
                    tracing::warn!(%error, session = %id, "cannot read the origin session");
                    Some(String::new())
                }
            })
            .clone()
    }
}

/// 회차 하나의 위치: 저장 일정, 반복 원본, 노출 ID, 시각.
pub(super) struct Placed<'e> {
    pub row: &'e Event,
    pub master: Option<&'e Event>,
    pub id: String,
    pub start: Moment,
    pub end: Moment,
}

impl CalendarService {
    pub(super) fn list_between(
        &self,
        from_ms: i64,
        to_ms: i64,
        filter: &EventFilter,
    ) -> Result<Vec<EventView>> {
        let calendars = self.calendar_map()?;
        let mut titles = Titles::new(self.sessions.as_ref());
        let mut done: HashSet<EventId> = HashSet::new();
        let mut views = Vec::new();
        for row in self.store.events_between(from_ms, to_ms)? {
            let Some(calendar) = calendars.get(&row.calendar_id).filter(|c| c.enabled) else {
                continue;
            };
            if filter
                .calendar
                .as_ref()
                .is_some_and(|wanted| wanted != &calendar.id)
            {
                continue;
            }
            if row.is_recurring() {
                if done.insert(row.id.clone()) {
                    views.extend(self.expand(&row, calendar, from_ms, to_ms, &mut titles)?);
                }
            } else if let Some(master_id) = &row.recurring_event_id {
                if done.insert(master_id.clone())
                    && let Some(master) = self
                        .store
                        .get_event(master_id)?
                        .filter(|master| !master.deleted)
                {
                    views.extend(self.expand(&master, calendar, from_ms, to_ms, &mut titles)?);
                }
            } else if row.status == EventStatus::Confirmed
                && let Some(placed) = self.place_single(&row)
            {
                views.push(self.view(&placed, calendar, &mut titles));
            }
        }
        if let Some(query) = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|query| !query.is_empty())
        {
            let query = query.to_lowercase();
            views.retain(|view| {
                [&view.title, &view.location, &view.notes]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            });
        }
        let zone = self.zone;
        views.sort_by_key(|view| {
            (
                super::time::parse_stored(&view.start, view.all_day, zone)
                    .map_or(0, |start| start.millis(zone)),
                !view.all_day,
                view.title.clone(),
            )
        });
        Ok(views)
    }

    fn place_single<'e>(&self, row: &'e Event) -> Option<Placed<'e>> {
        Some(Placed {
            row,
            master: None,
            id: row.id.to_string(),
            start: event_start(row, self.zone).ok()?,
            end: event_end(row, self.zone).ok()?,
        })
    }

    /// 반복 원본을 기간 안의 회차로 펼친다. 예외 일정이 있는 회차는 예외로 바꾼다.
    fn expand(
        &self,
        master: &Event,
        calendar: &Calendar,
        from_ms: i64,
        to_ms: i64,
        titles: &mut Titles<'_>,
    ) -> Result<Vec<EventView>> {
        let zone = event_zone(master, self.zone);
        let exceptions = self.store.exceptions(&master.id)?;
        let replaced: HashSet<&str> = exceptions
            .iter()
            .filter_map(|exception| exception.original_start.as_deref())
            .collect();
        let (Ok(start), Ok(end)) = (event_start(master, self.zone), event_end(master, self.zone))
        else {
            return Ok(Vec::new());
        };
        let span = length(start, end);
        let starts = expand::occurrences_between(master, self.zone, from_ms, to_ms).unwrap_or_else(
            |error| {
                tracing::warn!(%error, event = %master.id, "cannot expand a repeating event");
                vec![start]
            },
        );
        let mut views = Vec::new();
        for start in starts {
            let key = start.original_key();
            if replaced.contains(key.as_str()) {
                continue;
            }
            let placed = Placed {
                row: master,
                master: Some(master),
                id: instance_id(master.id.as_str(), &key),
                start,
                end: add_length(start, span),
            };
            views.push(self.view(&placed, calendar, titles));
        }
        for exception in &exceptions {
            if exception.status == EventStatus::Cancelled {
                continue;
            }
            let (Ok(start), Ok(end), Some(key)) = (
                event_start(exception, self.zone),
                event_end(exception, self.zone),
                exception.original_start.as_deref(),
            ) else {
                continue;
            };
            if start.millis(zone) >= to_ms
                || end.millis(zone).max(start.millis(zone) + 1) <= from_ms
            {
                continue;
            }
            let placed = Placed {
                row: exception,
                master: Some(master),
                id: instance_id(master.id.as_str(), key),
                start,
                end,
            };
            views.push(self.view(&placed, calendar, titles));
        }
        Ok(views)
    }

    pub(super) fn view(
        &self,
        placed: &Placed<'_>,
        calendar: &Calendar,
        titles: &mut Titles<'_>,
    ) -> EventView {
        let row = placed.row;
        let origin_title = row
            .origin_session_id
            .as_ref()
            .and_then(|id| titles.title(id));
        let dirty = row.dirty || placed.master.is_some_and(|master| master.dirty);
        EventView {
            id: placed.id.clone(),
            event_id: row.id.clone(),
            master_id: placed.master.map(|master| master.id.clone()),
            calendar_id: calendar.id.clone(),
            calendar_name: calendar.name.clone(),
            color: calendar.color.clone(),
            source: calendar.source,
            title: row.title.clone(),
            location: row.location.clone(),
            notes: row.notes.clone(),
            start: placed.start.to_stored(),
            end: placed.end.to_stored(),
            time_zone: row.time_zone.clone(),
            all_day: row.all_day,
            recurrence: placed.master.map_or_else(
                || row.recurrence.clone(),
                |master| master.recurrence.clone(),
            ),
            reminders: row
                .reminders
                .clone()
                .unwrap_or_else(|| calendar.default_reminders.clone()),
            default_reminders: row.reminders.is_none(),
            created_by: row.created_by,
            origin_session_id: row.origin_session_id.clone(),
            origin_note: row.origin_note.clone(),
            origin_deleted: row.origin_session_id.is_some() && origin_title.is_none(),
            origin_title,
            read_only: !calendar.access.writable(),
            synced: calendar.source == CalendarSource::Google && !dirty && row.remote_id.is_some(),
            html_link: row
                .html_link
                .clone()
                .or_else(|| placed.master.and_then(|master| master.html_link.clone())),
            attendees: row.attendees.clone(),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }

    /// 일정 ID 또는 회차 ID로 펼친 일정 하나.
    pub(super) fn view_by_id(&self, id: &str) -> Result<EventView> {
        let not_found = || CalendarError::NotFound(format!("event `{id}` not found"));
        let (row, master, key) = match split_instance_id(id) {
            Some((master_id, key)) => {
                let master = self
                    .store
                    .get_event(&EventId::new(master_id))?
                    .filter(|master| !master.deleted)
                    .ok_or_else(not_found)?;
                let exception = self
                    .store
                    .exceptions(&master.id)?
                    .into_iter()
                    .find(|exception| exception.original_start.as_deref() == Some(key));
                (exception, Some(master), Some(key.to_owned()))
            }
            None => {
                let event = self
                    .store
                    .get_event(&EventId::new(id))?
                    .filter(|event| !event.deleted)
                    .ok_or_else(not_found)?;
                match event.recurring_event_id.clone() {
                    Some(master_id) => {
                        let master = self.store.get_event(&master_id)?.ok_or_else(not_found)?;
                        let key = event.original_start.clone();
                        (Some(event), Some(master), key)
                    }
                    None => (Some(event), None, None),
                }
            }
        };
        let owner = master.as_ref().or(row.as_ref()).ok_or_else(not_found)?;
        let calendar = self.calendar(&owner.calendar_id)?;
        let mut titles = Titles::new(self.sessions.as_ref());
        let placed = match (&row, &master, key) {
            (Some(row), Some(master), Some(key)) => {
                if row.status == EventStatus::Cancelled {
                    return Err(not_found());
                }
                Placed {
                    row,
                    master: Some(master),
                    id: instance_id(master.id.as_str(), &key),
                    start: event_start(row, self.zone).map_err(CalendarError::Invalid)?,
                    end: event_end(row, self.zone).map_err(CalendarError::Invalid)?,
                }
            }
            (None, Some(master), Some(key)) => {
                let zone = event_zone(master, self.zone);
                let start =
                    parse_original_key(&key, master.all_day, zone).map_err(|_| not_found())?;
                let span = length(
                    event_start(master, self.zone).map_err(CalendarError::Invalid)?,
                    event_end(master, self.zone).map_err(CalendarError::Invalid)?,
                );
                Placed {
                    row: master,
                    master: Some(master),
                    id: instance_id(master.id.as_str(), &key),
                    start,
                    end: add_length(start, span),
                }
            }
            (Some(row), _, _) => self.place_single(row).ok_or_else(not_found)?,
            _ => return Err(not_found()),
        };
        Ok(self.view(&placed, &calendar, &mut titles))
    }

    /// 새로 만들거나 고친 일정을 보여 줄 ID. 반복 원본이면 첫 회차.
    pub(super) fn primary_id(&self, event: &Event) -> String {
        if event.is_recurring()
            && let Ok(start) = event_start(event, self.zone)
        {
            return instance_id(event.id.as_str(), &start.original_key());
        }
        match (&event.recurring_event_id, &event.original_start) {
            (Some(master), Some(key)) => instance_id(master.as_str(), key),
            _ => event.id.to_string(),
        }
    }
}
