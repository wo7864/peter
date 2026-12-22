import type { Page } from '@playwright/test'
import { test, expect } from './fixtures'

/** 앱을 새로 연 것처럼 시작한다. */
async function openFresh(page: Page) {
  await page.addInitScript(() => {
    if (window.name !== 'opened') sessionStorage.removeItem('peter.started')
    window.name = 'opened'
  })
  await page.goto('/')
}

test('앱을 열면 Peter 탭이 먼저 보고한다', async ({ page }, info) => {
  await openFresh(page)
  await expect(page.getByText('답해 주실 것이 1개 있고, 1개를 진행하고 있어요.')).toBeVisible()
  await expect(page.getByText('결제 화면을 main에 합칠까요?')).toBeVisible()
  await expect(page.getByText('4분째')).toBeVisible()
  await expect(page.getByText('어제 42,300원')).toBeVisible()
  await page.evaluate(() => document.fonts.ready)
  await expect(page).toHaveScreenshot(`peter-${info.project.name}.png`)
})

test('질문에 버튼으로 답하고, 시킨 일은 Peter 대화로 가서 그 아래에 답이 이어진다', async ({ page, backend }) => {
  backend.sessions.set('ask-1', { id: 'ask-1', title: '결제 화면 개편', project: '', role: 'thread', events: [] })
  await page.goto('/#peter')
  await page.getByRole('button', { name: '합치기', exact: true }).click()
  await expect.poll(() => backend.sent).toEqual([{ session: 'ask-1', text: '[결정] 결제 화면을 main에 합칠까요?\n→ 합치기' }])
  await page.getByRole('textbox', { name: 'Peter에게 말하기' }).fill('오늘 할 일 정리해 줘')
  await page.getByRole('button', { name: '보내기' }).click()
  await expect.poll(() => backend.sent.at(-1)).toEqual({ session: 'peter-chief', text: '오늘 할 일 정리해 줘' })
  const talk = page.getByRole('region', { name: 'Peter와 나눈 대화' })
  await expect(talk.getByText('오늘 할 일 정리해 줘', { exact: true })).toBeVisible()
  await expect(talk.getByText('가짜 답변')).toBeVisible()
  await expect(page.getByText('기본 대화')).toHaveCount(0)
})

test('알림 설정을 바꾸면 저장된다', async ({ page, backend }, info) => {
  await page.goto('/#peter')
  await page.getByRole('button', { name: '알림 설정' }).click()
  await page.getByRole('group', { name: '가계부 정산' }).getByRole('button', { name: '바로' }).click()
  await expect.poll(() => (backend.briefSettings.rules as Record<string, string>).ledger).toBe('now')
  await page.evaluate(() => document.fonts.ready)
  await expect(page).toHaveScreenshot(`peter-settings-${info.project.name}.png`)
})

test('지난 보고를 다시 본다', async ({ page }) => {
  await page.goto('/#peter')
  await page.getByRole('button', { name: '지난 보고' }).click()
  await expect(page.getByText('지금은 답하실 것도, 오늘 남은 일정도 없어요.')).toBeVisible()
})
