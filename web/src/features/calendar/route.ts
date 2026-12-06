import { useEffect, useState } from 'react'
import { pushHash, replaceHash } from '../../shared/navigation/history'
import { isNarrowScreen } from '../../shared/platform/viewport'
import { isDateKey, todayKey, type ViewMode } from './dates'

/** 캘린더 페이지 주소: `#calendar/<보기>/<날짜>/<일정 id>`. */
export interface CalendarRoute {
  view: ViewMode
  /** 보고 있는 날짜(`YYYY-MM-DD`). 월 보기는 그 달, 주 보기는 그 주. */
  date: string
  /** 선택한 일정(상세 패널). */
  event: string | null
}

export const CALENDAR_PREFIX = '#calendar'
const VIEWS: ViewMode[] = ['month', 'week', 'list', 'day']

export function parseCalendarHash(
  hash: string,
  today: string = todayKey(),
  /** 보기를 고르지 않았을 때: 월(휴대폰은 월 + 선택한 날의 일정). */
  fallback: ViewMode = 'month',
): CalendarRoute {
  const [view, date, event] = hash
    .slice(CALENDAR_PREFIX.length)
    .split('/')
    .filter(Boolean)
    .map(decodeURIComponent)
  return {
    view: VIEWS.find((name) => name === view) ?? fallback,
    date: date && isDateKey(date) ? date : today,
    event: event ?? null,
  }
}

export function calendarHash(route: CalendarRoute): string {
  const parts = [route.view, route.date, route.event].filter((part): part is string => Boolean(part))
  return `${CALENDAR_PREFIX}/${parts.map(encodeURIComponent).join('/')}`
}

/** 캘린더 주소와 이동 함수. 뒤로 가기로 이전 기간·선택으로 돌아간다. */
export function useCalendarRoute(): [CalendarRoute, (next: CalendarRoute) => void] {
  const [route, setRoute] = useState(() => parseCalendarHash(window.location.hash))

  useEffect(() => {
    const onHashChange = () => {
      if (window.location.hash.startsWith(CALENDAR_PREFIX)) setRoute(parseCalendarHash(window.location.hash))
    }
    window.addEventListener('hashchange', onHashChange)
    return () => window.removeEventListener('hashchange', onHashChange)
  }, [])

  const navigate = (next: CalendarRoute) => {
    const hash = calendarHash(next)
    if (hash === window.location.hash) return
    if (!isNarrowScreen()) window.location.hash = hash
    // 휴대폰: 일정 상세만 하위 화면으로 쌓고, 날짜·보기 이동은 기록을 쌓지 않는다.
    else if (next.event && next.event !== route.event) pushHash(hash)
    else replaceHash(hash)
  }
  return [route, navigate]
}
