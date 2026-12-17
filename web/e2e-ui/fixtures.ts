import { test as base, expect } from '@playwright/test'
import { Backend, NOW, seedDefault } from './mock'

interface Fixtures {
  backend: Backend
}

/**
 * 가짜 백엔드가 붙은 페이지. 다크(Graphite) 테마, 2026-12-14 03:00(KST 기준 정오 전후와 무관한 고정 시각)에서 흐르는 시계로 시작한다.
 * 시험은 `backend`로 데이터를 더 심은 뒤 `page.goto('/')` 한다. `backend`를 직접 쓰지 않아도 항상 붙는다
 * (안 붙으면 `/api` 요청이 진짜 Peter 서버로 새어 나간다).
 */
export const test = base.extend<Fixtures>({
  backend: [
    async ({ page }, use) => {
      const backend = new Backend()
      seedDefault(backend)
      await page.addInitScript(() => {
        localStorage.setItem('peter.theme', 'dark')
        // 첫 화면은 Peter 탭이다. 다른 화면 시험은 작업 화면에서 시작한다.
        sessionStorage.setItem('peter.started', '1')
      })
      await page.clock.install({ time: NOW })
      await backend.install(page)
      await use(backend)
      expect(backend.unhandled, '모의하지 않은 API 요청이 있다').toEqual([])
    },
    { auto: true },
  ],
})

export { expect }
