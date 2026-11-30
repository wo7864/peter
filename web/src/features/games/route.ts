import { useEffect, useState } from 'react'

/** 게임존 탭. */
export type GameTab = 'overview' | 'journal' | 'sessions' | 'guide' | 'tools'

const TABS: GameTab[] = ['overview', 'journal', 'sessions', 'guide', 'tools']

export type Route =
  | { page: 'work' }
  | { page: 'games'; game: string | null; tab: GameTab; doc: string | null }

const GAMES_PREFIX = '#games'

/** `#games/<게임>/<탭>/<문서>` 해시를 읽는다. 다른 해시(`#token=` 등)는 작업 공간이다. */
export function parseRoute(hash: string): Route {
  if (!hash.startsWith(GAMES_PREFIX)) return { page: 'work' }
  const [game, tab, doc] = hash
    .slice(GAMES_PREFIX.length)
    .split('/')
    .filter(Boolean)
    .map(decodeURIComponent)
  return {
    page: 'games',
    game: game ?? null,
    tab: TABS.find((name) => name === tab) ?? 'overview',
    doc: doc ?? null,
  }
}

export function routeHash(route: Route): string {
  if (route.page === 'work') return ''
  const parts = [route.game, route.game ? route.tab : null, route.game ? route.doc : null]
  const path = parts
    .filter((part): part is string => Boolean(part))
    .map(encodeURIComponent)
    .join('/')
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
