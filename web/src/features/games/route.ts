import { useEffect, useState } from 'react'

/** 게임 페이지 오른쪽 서랍. `screen`은 기기 화면, `talk`는 감독관과 대화, 나머지는 에이전트 서랍의 구역(가이드·도구·지침). */
export type GamePanel = 'screen' | 'talk' | 'guide' | 'tools' | 'rules'

const PANELS: GamePanel[] = ['screen', 'talk', 'guide', 'tools', 'rules']

/** 같은 서랍에 뜨는 것끼리 묶은 이름. 서랍마다 하나씩, 여러 서랍을 함께 열 수 있다. */
export function drawerOf(panel: GamePanel): 'screen' | 'talk' | 'agent' {
  return panel === 'screen' || panel === 'talk' ? panel : 'agent'
}

/** `panel`을 연 서랍 목록. 같은 서랍에 떠 있던 것은 바뀐다. */
export function withPanel(panels: GamePanel[], panel: GamePanel): GamePanel[] {
  return [...panels.filter((item) => drawerOf(item) !== drawerOf(panel)), panel]
}

export type Route =
  /** Peter 탭(보고 한 장)과 그 안의 목표 관리·지난 보고·알림 설정. */
  | { page: 'peter'; view: PeterView }
  | { page: 'work' }
  | { page: 'games'; game: string | null; panels: GamePanel[]; doc: string | null }
  /** 캘린더 페이지. 보기·날짜는 캘린더 기능이 `#calendar/...` 해시에서 직접 읽는다. */
  | { page: 'calendar' }
  /** 가계부 페이지. */
  | { page: 'ledger' }
  /** 구직 페이지. */
  | { page: 'jobs' }
  /** 토큰 페이지. */
  | { page: 'tokens' }
  /** 휴대폰의 대화 목록 화면. 넓은 화면은 작업 공간으로 보여 준다. */
  | { page: 'sessions' }
  /** 휴대폰의 더보기 화면과 그 하위 화면. 넓은 화면은 작업 공간으로 보여 준다. */
  | { page: 'more'; section: MoreSection | null }

/** Peter 탭의 화면: 보고, 목표 관리, 지난 보고, 알림 설정. */
export type PeterView = 'home' | 'goals' | 'reports' | 'settings'

/** 더보기의 하위 화면: 예약 실행, 화면·브라우저 패널, 알림 설정. */
export type MoreSection = 'schedules' | 'panel' | 'notify'

const MORE_SECTIONS: MoreSection[] = ['schedules', 'panel', 'notify']

const PETER_PREFIX = '#peter'
const GAMES_PREFIX = '#games'
const CALENDAR_PREFIX = '#calendar'
const LEDGER_PREFIX = '#ledger'
const JOBS_PREFIX = '#jobs'
const TOKENS_PREFIX = '#tokens'
const SESSIONS_HASH = '#sessions'
const MORE_PREFIX = '#more'

/** `#games/<게임>/<서랍,서랍>/<문서>` 해시를 읽는다. 다른 해시(`#token=` 등)는 작업 공간이다. */
export function parseRoute(hash: string): Route {
  if (hash.startsWith(PETER_PREFIX)) {
    const view = hash.slice(PETER_PREFIX.length + 1)
    return { page: 'peter', view: view === 'goals' || view === 'reports' || view === 'settings' ? view : 'home' }
  }
  if (hash.startsWith(CALENDAR_PREFIX)) return { page: 'calendar' }
  if (hash.startsWith(LEDGER_PREFIX)) return { page: 'ledger' }
  if (hash.startsWith(JOBS_PREFIX)) return { page: 'jobs' }
  if (hash.startsWith(TOKENS_PREFIX)) return { page: 'tokens' }
  if (hash === SESSIONS_HASH) return { page: 'sessions' }
  if (hash === MORE_PREFIX || hash.startsWith(`${MORE_PREFIX}/`)) {
    const section = hash.slice(MORE_PREFIX.length + 1)
    return { page: 'more', section: MORE_SECTIONS.find((name) => name === section) ?? null }
  }
  if (!hash.startsWith(GAMES_PREFIX)) return { page: 'work' }
  const [game, names, doc] = hash
    .slice(GAMES_PREFIX.length)
    .split('/')
    .filter(Boolean)
    .map(decodeURIComponent)
  const panels = (names ?? '').split(',').reduce<GamePanel[]>((open, name) => {
    const panel = PANELS.find((item) => item === name)
    return panel ? withPanel(open, panel) : open
  }, [])
  return {
    page: 'games',
    game: game ?? null,
    panels,
    doc: panels.length > 0 ? (doc ?? null) : null,
  }
}

export function routeHash(route: Route): string {
  if (route.page === 'work') return ''
  if (route.page === 'peter') return route.view === 'home' ? PETER_PREFIX : `${PETER_PREFIX}/${route.view}`
  if (route.page === 'calendar') return CALENDAR_PREFIX
  if (route.page === 'ledger') return LEDGER_PREFIX
  if (route.page === 'jobs') return JOBS_PREFIX
  if (route.page === 'tokens') return TOKENS_PREFIX
  if (route.page === 'sessions') return SESSIONS_HASH
  if (route.page === 'more') return route.section ? `${MORE_PREFIX}/${route.section}` : MORE_PREFIX
  const panels = route.game ? route.panels.join(',') : ''
  const parts = [route.game && encodeURIComponent(route.game), panels, panels && route.doc && encodeURIComponent(route.doc)]
  const path = parts.filter(Boolean).join('/')
  return path ? `${GAMES_PREFIX}/${path}` : GAMES_PREFIX
}

/** 지금 주소의 화면과 이동 함수. 뒤로 가기로 이전 화면에 돌아간다. */
export function useRoute(): [Route, (next: Route) => void] {
  const [route, setRoute] = useState(() => parseRoute(window.location.hash))

  useEffect(() => {
    const onHashChange = () => setRoute(parseRoute(window.location.hash))
    window.addEventListener('hashchange', onHashChange)
    return () => window.removeEventListener('hashchange', onHashChange)
  }, [])

  const navigate = (next: Route) => {
    const hash = routeHash(next)
    if (hash === window.location.hash) return
    // 캘린더 안에서 보던 기간을 지키려고 이미 캘린더면 해시를 그대로 둔다.
    if (next.page === 'calendar' && window.location.hash.startsWith(CALENDAR_PREFIX)) return
    if (hash) {
      window.location.hash = hash
    } else {
      // 작업 공간은 해시 없이 둔다.
      const { pathname, search } = window.location
      window.history.pushState(null, '', pathname + search)
      setRoute(next)
    }
  }

  return [route, navigate]
}
