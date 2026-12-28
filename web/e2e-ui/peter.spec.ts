import type { Page } from '@playwright/test'
import { test, expect, peterAction, openBrief, closeBrief } from './fixtures'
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

test('앱을 열면 Peter 탭이 먼저 열리고 오늘 보고를 함께 본다', async ({ page }, info) => {
  await openFresh(page)
  await expect(page.getByRole('textbox', { name: 'Peter에게 말하기' })).toBeVisible()
  await expect(page.getByText('Peter에게 시킬 일을 적어 주세요.')).toBeVisible()
  await page.evaluate(() => document.fonts.ready)
  await checkScreen(page, info.project.name === 'mobile' ? 'peter-center-mobile.png' : 'peter-closed-desktop.png')
  const brief = await openBrief(page)
  await expect(brief.getByText('결제 화면을 main에 합칠까요?')).toBeVisible()
  await expect(brief.getByText('4분', { exact: true })).toBeVisible()
  await expect(brief.getByText('어제 42,300원 · Claude 주간 62% 사용')).toBeVisible()
  await checkScreen(page, `peter-${info.project.name}.png`)
})

test('가운데에는 대화와 입력창만 있다', async ({ page }) => {
  await page.goto('/#peter')
  const center = page.locator('.pt-center')
  await expect(center.getByText('Peter에게 시킬 일을 적어 주세요.')).toBeVisible()
  await expect(center.getByRole('button')).toHaveCount(2) // 마이크와 보내기
  await expect(page.getByRole('complementary', { name: '오늘 보고' })).toHaveCount(0)
  for (const text of ['답해 주실 것이', '결제 화면을 main에', '예산 표 정리', '18:00 치과', '어제 42,300원', '기준']) {
    await expect(center.getByText(text)).toHaveCount(0)
  }
})

test('확인을 기다리는 작업이 맨 위에 오고, 코딩 작업은 보기만 한다', async ({ page, backend }) => {
  backend.brief = {
    done: [],
    coding: [
      { id: 'a', tool: 'codex', title: null, folder: 'resume', state: 'running', at: NOW - 60_000 },
      { id: 'b', tool: 'claude', title: '가맹점 이름 보정', folder: 'agent', state: 'waiting', at: NOW - 360_000 },
      { id: 'c', tool: 'claude', title: '끝난 질문', folder: 'agent', state: 'answered', at: NOW - 600_000 },
    ],
  }
  await page.goto('/#peter')
  const brief = await openBrief(page)
  const work = brief.locator('.pt-section').filter({ has: page.getByRole('heading', { name: '작업' }) })
  const rows = work.locator('.pt-row')
  await expect(rows).toHaveCount(3)
  await expect(rows.nth(0)).toContainText('가맹점 이름 보정')
  await expect(rows.nth(0)).toContainText('확인 기다림 · agent')
  await expect(rows.nth(1)).toContainText('제목 없는 작업')
  await expect(rows.nth(1)).toContainText('resume · Codex')
  await expect(work.getByRole('button', { name: /가맹점 이름 보정/ })).toHaveCount(0)
  await expect(work.getByTitle('Claude Code · 가맹점 이름 보정')).toBeVisible()
  await expect(work.getByText('끝난 질문')).toHaveCount(0)
  await work.getByRole('button', { name: '오늘 끝난 일 1개' }).click()
  await expect(work.getByText('끝난 질문')).toBeVisible()
  await expect(work.getByText('답 나옴 · agent')).toBeVisible()
})

test('작업은 여섯 줄까지 보이고, 살펴본 것은 한 줄로 접힌다', async ({ page, backend }) => {
  backend.brief = {
    coding: Array.from({ length: 8 }, (_, i) => ({ id: `c${i}`, tool: 'claude' as const, title: `작업 ${i}`, folder: 'agent', state: 'running' as const, at: NOW - (i + 10) * 60_000 })),
    running: [],
  }
  await page.goto('/#peter')
  const brief = await openBrief(page)
  await expect(brief.getByText('작업 5', { exact: true })).toBeVisible()
  await expect(brief.getByText('작업 6', { exact: true })).toHaveCount(0)
  await brief.getByRole('button', { name: '2개 더 보기' }).click()
  await expect(brief.getByText('작업 7', { exact: true })).toBeVisible()
  await expect(brief.getByText('월요일 09:00에 다시 채워져요')).toHaveCount(0)
  const notes = brief.getByRole('button', { name: '어제 42,300원 · Claude 주간 62% 사용' })
  await expect(notes).toHaveAttribute('aria-expanded', 'false')
  await notes.click()
  await expect(brief.getByText('월요일 09:00에 다시 채워져요')).toBeVisible()
})

test('확인할 것이 있으면 손잡이에 점이 뜨고, 사이드바 위에 오늘 보고가 있다', async ({ page, backend }, info) => {
  test.skip(info.project.name !== 'mobile', '사이드바는 모바일에만 있다')
  backend.projects.forEach((project) => { project.question = null })
  backend.brief = { asks: [], confirms: [], coding: [] }
  await page.goto('/#peter')
  const handle = page.getByRole('button', { name: '메뉴 열기', exact: true })
  await expect(handle).toBeVisible()
  await expect(handle).not.toHaveAttribute('data-waiting')
  backend.brief = { asks: [], confirms: [], coding: [{ id: 'w', tool: 'claude', title: '기다리는 작업', folder: 'agent', state: 'waiting', at: NOW }] }
  await page.clock.fastForward(10_000)
  const marked = page.getByRole('button', { name: '메뉴 열기, 확인할 것 있음' })
  await expect(marked).toHaveAttribute('data-waiting')
  await checkScreen(page, 'peter-handle-mobile.png')
  await marked.click()
  await expect(page.getByRole('region', { name: '오늘 보고' }).getByText('기다리는 작업')).toBeVisible()
  await expect(page.getByRole('navigation', { name: '도구' }).getByRole('button')).toHaveCount(6)
})

test('오늘 보고는 닫힌 채 시작하고, 단추로 여닫은 상태를 새로 고쳐도 기억한다', async ({ page, backend }, info) => {
  test.skip(info.project.name !== 'desktop', '모바일은 사이드바로 연다')
  await page.goto('/#peter')
  const panel = page.getByRole('complementary', { name: '오늘 보고' })
  const composer = page.locator('.pt-composer')
  const closed = page.getByRole('button', { name: '오늘 보고 열기, 확인할 것 있음' })
  await expect(closed).toHaveAttribute('aria-expanded', 'false')
  await expect(closed).toHaveAttribute('data-waiting')
  await expect(panel).toHaveCount(0)
  await expect(page.locator('.pt-aside')).toHaveAttribute('inert')
  const spot = (await closed.boundingBox())!
  const narrow = (await composer.boundingBox())!
  await closed.click()
  const opened = page.getByRole('button', { name: '오늘 보고 닫기' })
  await expect(opened).toHaveAttribute('aria-expanded', 'true')
  await expect(opened).not.toHaveAttribute('data-waiting')
  expect(await opened.boundingBox()).toEqual(spot)
  await expect(panel).toBeVisible()
  await expect.poll(async () => (await composer.boundingBox())!.x).toBeLessThan(narrow.x)
  await page.reload()
  await expect(panel).toBeVisible()
  // 넓은 창에서는 바깥을 눌러도 열린 채다.
  await page.getByRole('textbox', { name: 'Peter에게 말하기' }).click()
  await page.keyboard.press('Escape')
  await expect(panel).toBeVisible()
  await opened.click()
  await expect(panel).toHaveCount(0)
  await expect.poll(async () => (await composer.boundingBox())!.width).toBe(narrow.width)
  await page.reload()
  await expect(closed).toHaveAttribute('aria-expanded', 'false')
  // 확인할 것이 없으면 점도 없다.
  backend.projects.forEach((project) => { project.question = null })
  backend.brief = { asks: [], confirms: [], coding: [] }
  await page.reload()
  await expect(page.getByRole('button', { name: '오늘 보고 열기', exact: true })).not.toHaveAttribute('data-waiting')
})

test('1000px보다 좁으면 오늘 보고가 대화 위에 겹치고 Esc나 바깥을 눌러 닫는다', async ({ page }, info) => {
  test.skip(info.project.name !== 'desktop', '모바일은 사이드바로 연다')
  await page.setViewportSize({ width: 900, height: 700 })
  await page.goto('/#peter')
  const composer = page.locator('.pt-composer')
  await expect(composer).toBeVisible()
  const before = await composer.boundingBox()
  const panel = await openBrief(page)
  await page.evaluate(() => document.fonts.ready)
  await checkScreen(page, 'peter-overlay-desktop.png')
  expect(await composer.boundingBox()).toEqual(before)
  await page.keyboard.press('Escape')
  await expect(panel).toHaveCount(0)
  await openBrief(page)
  await page.mouse.click(400, 300)
  await expect(panel).toHaveCount(0)
})

test('오늘 보고를 여닫아도 읽던 곳과 대화 끝이 유지된다', async ({ page, backend }, info) => {
  test.skip(info.project.name !== 'desktop', '모바일은 사이드바로 연다')
  await page.setViewportSize({ width: 1100, height: 700 })
  const id = 'peter-chief'
  backend.sessions.set(id, { id, title: 'Peter', project: id, role: 'coordinator', events: [] })
  for (let i = 1; i <= 16; i++) backend.seedTurn(id, `질문 ${i}`, '답변이에요. 화면이 좁아지면 줄이 바뀌는 긴 문장을 일부러 이어서 적어 둬요. 읽던 곳이 그대로인지 확인해요.')
  await page.goto('/#peter')
  const scroll = page.locator('.pt-scroll')
  const gap = () => scroll.evaluate(el => el.scrollHeight - el.scrollTop - el.clientHeight)
  await expect(page.getByText('질문 16', { exact: true })).toBeInViewport()
  await openBrief(page)
  await expect.poll(gap).toBeLessThan(2)
  await closeBrief(page)
  await expect.poll(gap).toBeLessThan(2)
  const anchor = page.getByText('질문 8', { exact: true })
  await anchor.evaluate(el => el.scrollIntoView({ block: 'center' }))
  await openBrief(page)
  await expect(anchor).toBeInViewport()
  await closeBrief(page)
  await expect(anchor).toBeInViewport()
})

test('질문에 버튼으로 답하고, 시킨 일은 Peter 대화로 가서 그 아래에 답이 이어진다', async ({ page, backend }) => {
  backend.sessions.set('ask-1', { id: 'ask-1', title: '결제 화면 개편', project: '', role: 'thread', events: [] })
  await page.goto('/#peter')
  const brief = await openBrief(page)
  await brief.getByRole('button', { name: '합치기', exact: true }).click()
  await expect.poll(() => backend.sent).toEqual([{ session: 'ask-1', text: '[결정] 결제 화면을 main에 합칠까요?\n→ 합치기' }])
  await closeBrief(page)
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
  await peterAction(page, '알림 설정')
  await page.getByRole('group', { name: '가계부 정산' }).getByRole('button', { name: '바로' }).click()
  await expect.poll(() => (backend.briefSettings.rules as Record<string, string>).ledger).toBe('now')
  await page.evaluate(() => document.fonts.ready)
  await checkScreen(page, `peter-settings-${info.project.name}.png`)
})

test('지난 보고를 다시 본다', async ({ page }) => {
  await page.goto('/#peter')
  await peterAction(page, '지난 보고')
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
  const brief = await openBrief(page)
  await expect(brief.getByRole('button', { name: '준비하기' })).toBeEnabled()
  await expect(brief.getByText('오류로 중단 · 쇼핑몰 리뉴얼')).toBeVisible()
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
  await expect(page.getByText('어떤 문제를 해결했고, 결과를 어떻게 확인했나요?')).toBeInViewport()
  await expect(page.getByRole('button', { name: /최근 대화/ })).toHaveCount(0)
  await page.getByRole('textbox', { name: 'Peter에게 말하기' }).fill('먼저 1분 동안 답해 볼게.\n답변을 듣고 피드백해 줘.')
  await expect(page.getByText('어떤 문제를 해결했고, 결과를 어떻게 확인했나요?')).toBeInViewport()
  await checkScreen(page, `peter-chat-${info.project.name}.png`)
})

test('확인할 메일이 많으면 한 줄로 접는다', async ({ page, backend }, info) => {
  const mail = (count: number) => Array.from({ length: count }, (_, i) => ({ kind: 'mail', title: `회사 ${i + 1} · 서류 결과`, detail: '지원함 → 탈락', href: '#jobs' }))
  backend.brief = { confirms: mail(2) }
  await page.goto('/#peter')
  await page.getByRole('button', { name: info.project.name === 'mobile' ? /^메뉴 열기/ : /^오늘 보고 열기/ }).click()
  await expect(page.getByText('회사 2 · 서류 결과')).toBeVisible()
  backend.brief = { confirms: mail(12) }
  await page.clock.fastForward(10_000)
  const fold = page.getByRole('button', { name: '확인할 메일 12개' })
  await expect(fold).toHaveAttribute('aria-expanded', 'false')
  await expect(page.getByText('회사 2 · 서류 결과')).toHaveCount(0)
  await fold.click()
  await expect(page.getByText('회사 12 · 서류 결과')).toBeVisible()
})
