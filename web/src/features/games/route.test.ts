import { describe, expect, it } from 'vitest'
import { parseRoute, routeHash } from './route'

describe('app route', () => {
  it('reads the phone-only sessions and more screens', () => {
    expect(parseRoute('#sessions')).toEqual({ page: 'sessions' })
    expect(parseRoute('#more')).toEqual({ page: 'more', section: null })
    expect(parseRoute('#more/schedules')).toEqual({ page: 'more', section: 'schedules' })
    expect(parseRoute('#more/unknown')).toEqual({ page: 'more', section: null })
    // `#more`로 시작하는 다른 주소를 더보기로 오해하지 않는다.
    expect(parseRoute('#moreover')).toEqual({ page: 'work' })
  })

  it('round-trips hashes and keeps the workspace hash empty', () => {
    for (const hash of ['#sessions', '#more', '#more/panel', '#more/notify', '#games/irpg/guide/intro']) {
      expect(routeHash(parseRoute(hash))).toBe(hash)
    }
    expect(routeHash({ page: 'work' })).toBe('')
    expect(parseRoute('#games/irpg')).toEqual({ page: 'games', game: 'irpg', panels: [], doc: null })
    expect(parseRoute('#games/irpg/journal')).toEqual({ page: 'games', game: 'irpg', panels: [], doc: null })
    expect(parseRoute('#games/irpg/guide/intro')).toEqual({ page: 'games', game: 'irpg', panels: ['guide'], doc: 'intro' })
    expect(parseRoute('#games/irpg/screen,guide,rules,talk')).toEqual({ page: 'games', game: 'irpg', panels: ['screen', 'rules', 'talk'], doc: null })
    expect(parseRoute('#token=abc')).toEqual({ page: 'work' })
  })
})
