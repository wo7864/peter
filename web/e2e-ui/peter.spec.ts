import type { Page } from '@playwright/test'
import { test, expect } from './fixtures'
import { NOW } from './mock'
import { join } from 'node:path'

async function checkScreen(page: Page, name: string) {
  const dir = process.env.PETER_CAPTURE_DIR
  if (dir) await page.screenshot({ path: join(dir, name), animations: 'disabled', caret: 'hide', scale: 'css' })
  await expect(page).toHaveScreenshot(name)
}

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
  await checkScreen(page, `peter-${info.project.name}.png`)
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
  await checkScreen(page, `peter-settings-${info.project.name}.png`)
})

test('지난 보고를 다시 본다', async ({ page }) => {
  await page.goto('/#peter')
  await page.getByRole('button', { name: '지난 보고' }).click()
  await expect(page.getByText('지금은 답하실 것도, 오늘 남은 일정도 없어요.')).toBeVisible()
})

test('답할 질문과 제안, 목표, 여러 팀 작업을 한 화면에서 확인한다', async ({ page, backend }, info) => {
  backend.wake = { date: '2026-12-14', at: NOW - 4 * 3600000, manual: false }
  backend.goal = { title: 'AI 엔지니어 면접 준비', category: '커리어', next: '프로젝트 소개를 60초 안에 말해 보기', due: '2026-12-22', pinned: true }
  backend.suggestion = {
    id: 'interview', topic: 'interview', question: '내일 면접이 있어요. 예상 질문을 같이 정리할까요?',
    label: '준비하기', detail: '내일 16:00 · 기술 면접', at: NOW, until: NOW + 3600000,
  }
  backend.brief = {
    running: [{ session: 'running', project_name: '쇼핑몰 리뉴얼', title: '결제 내역 정리', activity: null, at: NOW - 240000 }],
    done: [{ session: 'failed', project_name: '쇼핑몰 리뉴얼', title: '주문 동기화', outcome: 'error', activity: null, at: NOW - 360000 }],
  }
  await page.goto('/#peter')
  await expect(page.getByRole('button', { name: '준비하기' })).toBeEnabled()
  if (info.project.name === 'desktop') await page.getByRole('button', { name: /중단 1/ }).click()
  await page.evaluate(() => document.fonts.ready)
  await checkScreen(page, `peter-overview-${info.project.name}.png`)
})

test('긴 대화에서 최근 답변과 여러 줄 입력창을 함께 본다', async ({ page, backend }, info) => {
  const id = 'peter-chief'
  backend.sessions.set(id, { id, title: 'Peter', project: id, role: 'coordinator', events: [] })
  for (let i = 1; i <= 12; i++) backend.seedTurn(id, `오늘 할 일 ${i}`, '먼저 일정을 확인해 볼게요.')
  backend.seedTurn(id, '오늘 면접 준비를 어디서부터 시작할까?', '**프로젝트 소개**부터 연습해 봐요.\n\n어떤 문제를 해결했고, 결과를 어떻게 확인했나요?')
  await page.goto('/#peter')
  await page.evaluate(() => document.fonts.ready)
  await expect(page.getByRole('navigation', { name: 'Peter 바로가기' })).toBeVisible()
  if (info.project.name === 'mobile') await page.getByRole('button', { name: /최근 대화/ }).click()
  await page.getByRole('textbox', { name: 'Peter에게 말하기' }).fill('먼저 1분 동안 답해 볼게.\n답변을 듣고 피드백해 줘.')
  await expect(page.getByText('어떤 문제를 해결했고, 결과를 어떻게 확인했나요?')).toBeInViewport()
  await checkScreen(page, `peter-chat-${info.project.name}.png`)
})
