import { deleteRequest, getJson, patchJson, postJson, putJson } from '../../shared/api/http'
import type { CalendarSettings } from '../../shared/types/CalendarSettings'
import type { CalendarSettingsView } from '../../shared/types/CalendarSettingsView'
import type { CalendarUpdate } from '../../shared/types/CalendarUpdate'
import type { CalendarView } from '../../shared/types/CalendarView'
import type { EditScope } from '../../shared/types/EditScope'
import type { EventChange } from '../../shared/types/EventChange'
import type { EventDraft } from '../../shared/types/EventDraft'
import type { EventList } from '../../shared/types/EventList'
import type { EventUpdateRequest } from '../../shared/types/EventUpdateRequest'
import type { EventView } from '../../shared/types/EventView'
import type { Reminder } from '../../shared/types/Reminder'
import type { SyncStatus } from '../../shared/types/SyncStatus'

const BASE = '/api/calendar'
const id = (value: string) => encodeURIComponent(value)

export const calendarApi = {
  calendars: () => getJson<CalendarView[]>(`${BASE}/calendars`),
  updateCalendar: (calendar: string, update: CalendarUpdate) =>
    patchJson<CalendarView>(`${BASE}/calendars/${id(calendar)}`, update),
  events: (from: string, to: string, schedules: boolean) =>
    getJson<EventList>(
      `${BASE}/events?${new URLSearchParams({ from, to, schedules: String(schedules) })}`,
    ),
  event: (event: string) => getJson<EventView>(`${BASE}/events/${id(event)}`),
  create: (draft: EventDraft) => postJson<EventChange>(`${BASE}/events`, draft),
  update: (event: string, request: EventUpdateRequest) =>
    patchJson<EventChange>(`${BASE}/events/${id(event)}`, request),
  remove: (event: string, scope: EditScope | null) =>
    deleteRequest(`${BASE}/events/${id(event)}${scope ? `?scope=${scope}` : ''}`),
  undo: (undoId: string) => postJson<EventChange>(`${BASE}/undo/${id(undoId)}`),
  sync: () => postJson<SyncStatus>(`${BASE}/sync`),
  settings: () => getJson<CalendarSettingsView>(`${BASE}/settings`),
  saveSettings: (settings: CalendarSettings) =>
    putJson<CalendarSettingsView>(`${BASE}/settings`, settings),
  missedReminders: () => getJson<Reminder[]>(`${BASE}/reminders/missed`),
  snooze: (reminder: string, minutes: number) =>
    postJson<Reminder>(`${BASE}/reminders/${id(reminder)}/snooze`, { minutes }),
}
