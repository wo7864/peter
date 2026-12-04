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
  calendars: (token: string) => getJson<CalendarView[]>(`${BASE}/calendars`, token),
  updateCalendar: (token: string, calendar: string, update: CalendarUpdate) =>
    patchJson<CalendarView>(`${BASE}/calendars/${id(calendar)}`, token, update),
  events: (token: string, from: string, to: string, schedules: boolean) =>
    getJson<EventList>(
      `${BASE}/events?${new URLSearchParams({ from, to, schedules: String(schedules) })}`,
      token,
    ),
  event: (token: string, event: string) => getJson<EventView>(`${BASE}/events/${id(event)}`, token),
  create: (token: string, draft: EventDraft) => postJson<EventChange>(`${BASE}/events`, token, draft),
  update: (token: string, event: string, request: EventUpdateRequest) =>
    patchJson<EventChange>(`${BASE}/events/${id(event)}`, token, request),
  remove: (token: string, event: string, scope: EditScope | null) =>
    deleteRequest(`${BASE}/events/${id(event)}${scope ? `?scope=${scope}` : ''}`, token),
  undo: (token: string, undoId: string) => postJson<EventChange>(`${BASE}/undo/${id(undoId)}`, token),
  sync: (token: string) => postJson<SyncStatus>(`${BASE}/sync`, token),
  settings: (token: string) => getJson<CalendarSettingsView>(`${BASE}/settings`, token),
  saveSettings: (token: string, settings: CalendarSettings) =>
    putJson<CalendarSettingsView>(`${BASE}/settings`, token, settings),
  missedReminders: (token: string) => getJson<Reminder[]>(`${BASE}/reminders/missed`, token),
  snooze: (token: string, reminder: string, minutes: number) =>
    postJson<Reminder>(`${BASE}/reminders/${id(reminder)}/snooze`, token, { minutes }),
}
