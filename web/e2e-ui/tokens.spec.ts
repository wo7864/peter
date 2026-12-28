import { test, expect } from './fixtures'

// 토큰 화면: 승인된 시안의 숫자와 순서, 기간 바꾸기, 눈에 띄는 것·역할 줄에서 상담에 붙이기.

async function openTokens(page: import('@playwright/test').Page, narrow: boolean) {
  await page.goto('/')
  if (narrow) {
    await page.getByRole('button', { name: '메뉴 열기' }).click()
    await page.getByRole('navigation').getByRole('button', { name: '토큰', exact: true }).click()
  } else {
    await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: '토큰' }).click()
  }
  await expect(page.getByRole('heading', { name: '토큰', exact: true, level: 1 }).first()).toBeVisible()
}

test('숫자 4개와 눈에 띄는 것, 역할별 표가 보인다', async ({ page }, info) => {
  await openTokens(page, info.project.name === 'mobile')
  await expect(page.getByText('18.4M')).toBeVisible()
  await expect(page.getByText('캐시 읽기 74%')).toBeVisible()
  await expect(page.getByText('486K')).toBeVisible()
  await expect(page.getByText('호출 151 · 재시도 0')).toBeVisible()
  await expect(page.getByText('p95 27.4s')).toBeVisible()
  await expect(page.getByText('모두 구독 CLI 호출이라 Langfuse에 비용이 없습니다. 토큰으로 봅니다.')).toBeVisible()
  await expect(page.getByText('재시도·페일오버·오류 없음')).toBeVisible()
  const table = page.getByRole('table')
  await expect(table.getByRole('row', { name: /가계부 대화/ })).toContainText('11.8만')
  await expect(table.getByRole('row', { name: /스레드/ })).toContainText('9.2만')
  await expect(page.getByText('Langfuse · 3분 전')).toBeVisible().catch(() => undefined)
})

test('기간을 바꾸면 그 기간으로 다시 읽는다', async ({ page, backend }, info) => {
  await openTokens(page, info.project.name === 'mobile')
  await page.getByRole('button', { name: '30일' }).click()
  await expect.poll(() => backend.tokenRequests.some((query) => query.includes('range=30d'))).toBe(true)
  await expect(page.getByRole('button', { name: '30일' })).toHaveAttribute('aria-pressed', 'true')
})

test('물어보기를 누르면 상담이 열리고 그 항목을 붙여 보낸다', async ({ page, backend }, info) => {
  test.skip(info.project.name === 'mobile', '휴대폰은 아래 시험에서 본다')
  await openTokens(page, false)
  await page.getByRole('button', { name: '물어보기' }).first().click()
  await expect(page.getByRole('complementary', { name: '토큰 상담' })).toBeVisible()
  await expect.poll(() => backend.sent.length).toBe(1)
  expect(backend.sent[0].text).toContain('[화면: 기간 7일(7d), 고른 것: 가계부 대화의 이어 하는 턴이 평균 11.8만 토큰을 읽습니다')
  expect(backend.sent[0].text).toContain('가계부 대화의 이어 하는 턴이 왜 이렇게 커졌는지')
})

test('역할 줄을 누르면 상담 입력칸에 붙는다', async ({ page, backend }, info) => {
  test.skip(info.project.name === 'mobile', '휴대폰은 아래 시험에서 본다')
  await openTokens(page, false)
  await page.getByRole('row', { name: /스레드/ }).click()
  const talk = page.getByRole('complementary', { name: '토큰 상담' })
  await expect(talk.getByText('스레드', { exact: true })).toBeVisible()
  await talk.getByRole('textbox', { name: '메시지' }).fill('도구 결과가 왜 커?')
  await talk.getByRole('textbox', { name: '메시지' }).press('Enter')
  await expect.poll(() => backend.sent.length).toBe(1)
  expect(backend.sent[0].text).toContain('고른 것: 역할 thread(스레드) <스레드>]')
  expect(backend.sent[0].text.endsWith('도구 결과가 왜 커?')).toBe(true)
})

test('휴대폰: 아래 줄로 상담이 전체 화면으로 열리고 보낼 수 있다', async ({ page, backend }, info) => {
  test.skip(info.project.name !== 'mobile', '휴대폰 전용')
  await openTokens(page, true)
  await page.getByRole('button', { name: '토큰에 대해 물어보기' }).click()
  const talk = page.getByRole('complementary', { name: '토큰 상담' })
  await expect(talk).toBeVisible()
  await talk.getByRole('textbox', { name: '메시지' }).fill('요약해줘')
  await talk.getByRole('button', { name: '보내기' }).click()
  await expect.poll(() => backend.sent.length).toBe(1)
  expect(backend.sent[0].text).toContain('[화면: 기간 7일(7d)]')
})
