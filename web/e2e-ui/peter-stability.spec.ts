import { test, expect, peterAction, openBrief, closeBrief } from './fixtures'
import type { Backend } from './mock'

const id = 'peter-chief'
const messages = '**/api/sessions/peter-chief/messages'
function seedChat(backend: Backend, count: number) {
  backend.sessions.set(id, { id, title: 'Peter', project: id, role: 'coordinator', events: [] })
  for (let i = 1; i <= count; i++) backend.seedTurn(id, `질문 ${i}`, `답변 ${i}입니다.\n\n다음으로 넘어갈까요?`)
}

test('기록이 없으면 낮은 창에서도 안내 한 줄과 입력창을 함께 본다', async ({ page }, info) => {
  await page.setViewportSize({ width: info.project.name === 'desktop' ? 920 : 320, height: 510 })
  await page.goto('/#peter')
  const empty = page.getByText('Peter에게 시킬 일을 적어 주세요.')
  await expect(empty).toBeInViewport()
  await page.clock.fastForward(1000)
  await expect(empty).toBeInViewport()
  await expect(page.getByRole('textbox', { name: 'Peter에게 말하기' })).toBeInViewport({ ratio: 1 })
  await expect(page.locator('.pt-scroll')).toHaveJSProperty('scrollTop', 0)
})

test('전송 중에 새로 쓴 내용이 응답 후에도 남는다', async ({ page }) => {
  let release!: () => void
  const wait = new Promise<void>((resolve) => { release = resolve })
  await page.route(messages, async route => {
    await wait
    await route.fallback()
  })
  await page.goto('/#peter')
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  await input.fill('첫 요청')
  await page.getByRole('button', { name: '보내기' }).click()
  await input.fill('다음 요청')
  release()
  await expect(page.getByText('가짜 답변')).toBeVisible()
  await expect(input).toHaveValue('다음 요청')
})

test('여러 줄 작성과 한글 조합 중 Enter를 구별하고 화면을 오가도 초안을 유지한다', async ({ page, backend }, info) => {
  await page.goto('/#peter')
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  await input.fill('첫 문장')
  await input.dispatchEvent('keydown', { key: 'Enter', isComposing: true })
  await input.press(info.project.name === 'mobile' ? 'Enter' : 'Shift+Enter')
  await input.pressSequentially('abc')
  await expect(input).toHaveValue('첫 문장\nabc')
  await peterAction(page, '지난 보고')
  await expect(page.locator('.pt-report').first()).toBeVisible()
  await page.goBack()
  await expect(input).toHaveValue('첫 문장\nabc')
  expect(backend.sent).toHaveLength(0)
  if (info.project.name === 'desktop') await input.press('Enter')
  else await page.getByRole('button', { name: '보내기' }).click()
  await expect.poll(() => backend.sent).toEqual([{ session: id, text: '첫 문장\nabc' }])
  await expect(input).toHaveValue('')
})

test('위에서 읽는 동안 새 답이 와도 위치를 유지하고 최근 대화로 이동할 수 있다', async ({ page, backend }) => {
  seedChat(backend, 26)
  await page.goto('/#peter')
  const scroll = page.locator('.pt-scroll')
  await expect(page.getByText('질문 26', { exact: true })).toBeInViewport()
  const jump = page.getByRole('button', { name: /최근 대화|새 메시지/ })
  await expect(jump).toHaveCount(0)
  await scroll.evaluate(e => e.scrollTop = 0)
  await expect(jump).toHaveText('최근 대화')
  await page.evaluate(async () => {
    await fetch('/api/sessions/peter-chief/messages', { method: 'POST', body: JSON.stringify({ text: '다른 기기의 메시지' }) })
  })
  await expect(page.getByText('가짜 답변')).toBeVisible()
  await expect(scroll).toHaveJSProperty('scrollTop', 0)
  await expect(jump).toHaveText('새 메시지')
  await jump.click()
  await expect(page.getByText('가짜 답변')).toBeInViewport()
  await expect(jump).toHaveCount(0)
})

test('지난 대화는 40개씩 불러오며 읽던 말풍선의 위치가 바뀌지 않는다', async ({ page, backend }) => {
  seedChat(backend, 55)
  await page.goto('/#peter')
  const anchor = page.getByText('질문 36', { exact: true })
  await expect(anchor).toBeVisible()
  const more = page.getByRole('button', { name: /지난 대화/ })
  await more.evaluate(e => e.scrollIntoView({ block: 'center' }))
  const before = await anchor.boundingBox()
  await more.click()
  await expect(page.getByText('질문 16', { exact: true })).toBeVisible()
  await expect(page.getByText('질문 15', { exact: true })).toHaveCount(0)
  expect(Math.abs((await anchor.boundingBox())!.y - before!.y)).toBeLessThan(2)
})

test('같은 프로젝트에서 진행 중인 작업과 중단된 작업을 각각 열 수 있다', async ({ page, backend }) => {
  const thread = backend.projects.find(p => p.name === '쇼핑몰 리뉴얼')!
  backend.brief = {
    coding: [],
    running: [{ session: 'active', project_name: thread.name, title: '화면 작업', activity: null, at: null }],
    done: [{ session: thread.coordinator, project_name: thread.name, title: '주문 동기화', outcome: 'error', activity: null, at: null }],
  }
  await page.goto('/#peter')
  const brief = await openBrief(page)
  await expect(brief.getByRole('button', { name: /화면 작업.*쇼핑몰 리뉴얼/ })).toBeVisible()
  await brief.getByRole('button', { name: /주문 동기화.*오류로 중단/ }).click()
  await expect(page.getByText('결제 화면을 어떻게 바꿀까?', { exact: true })).toBeVisible()
})

test('보고만 실패한 경우에도 대화가 가능하며 다시 시도하면 보고가 돌아온다', async ({ page, backend }) => {
  seedChat(backend, 1)
  let fail = true
  await page.route('**/api/brief', route => fail ? route.fulfill({ status: 503 }) : route.fallback())
  await page.goto('/#peter')
  await expect(page.getByText('질문 1', { exact: true })).toBeVisible()
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  await input.fill('작성 중')
  const brief = await openBrief(page)
  fail = false
  await brief.getByRole('button', { name: '다시 시도' }).click()
  await expect(brief.getByText('결제 화면을 main에 합칠까요?')).toBeVisible()
  await closeBrief(page)
  await expect(input).toHaveValue('작성 중')
})

test('대화 초기 연결 실패 후 보고를 유지한 채 다시 연결한다', async ({ page }) => {
  let fail = true
  await page.route('**/api/peter', route => fail ? route.fulfill({ status: 503 }) : route.fallback())
  await page.goto('/#peter')
  await expect(page.locator('.pt-section').first()).toBeAttached()
  await expect(page.getByRole('button', { name: '다시 연결' })).toBeVisible()
  fail = false
  await page.getByRole('button', { name: '다시 연결' }).click()
  await expect(page.getByRole('textbox', { name: 'Peter에게 말하기' })).toBeVisible()
})

test('질문에 답한 뒤 서버가 이전 질문을 다시 보내도 중복으로 답하지 않는다', async ({ page, backend }) => {
  backend.sessions.set('ask-1', { id: 'ask-1', title: '결제 화면 개편', project: '', role: 'thread', events: [] })
  await page.goto('/#peter')
  await openBrief(page)
  const button = page.getByRole('button', { name: '합치기', exact: true })
  await button.click()
  await expect.poll(() => backend.sent.length).toBe(1)
  await expect(page.getByText(/합치기.*전송 완료/)).toBeVisible()
  await expect(button).toHaveCount(0)
  backend.brief = { asks: [] }
  const polled = page.waitForResponse('**/api/brief')
  await page.clock.fastForward(11_000)
  await polled
  await expect(page.getByText(/합치기.*전송 완료/)).toHaveCount(0)
})

test('다음 초안을 작성 중에 전송이 실패하면 사용자가 원문 복원을 선택한다', async ({ page }) => {
  let release!: () => void
  const wait = new Promise<void>((resolve) => { release = resolve })
  await page.route(messages, async route => {
    await wait
    await route.fulfill({ status: 503 })
  })
  await page.goto('/#peter')
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  await input.fill('기존 요청')
  await page.getByRole('button', { name: '보내기' }).click()
  await input.fill('추가 메모')
  release()
  await expect(page.getByRole('button', { name: '앞에 복원' })).toBeVisible()
  await expect(input).toHaveValue('추가 메모')
  await page.getByRole('button', { name: '앞에 복원' }).click()
  await expect(input).toHaveValue('기존 요청\n추가 메모')
})

test('오래 걸린 이전 요청이 재연결 후 받은 보고를 덮어쓰지 않는다', async ({page}) => {
  let release!: () => void
  const wait = new Promise<void>((resolve) => { release = resolve })
  let delay = false
  const base = { now: 1797200000000, asks: [], running: [], done: [], today: [], notes: [] }
  await page.route('**/api/brief', async route => {
    const old = delay
    if (old) await wait
    await route.fulfill({ json: { ...base, problems: [old ? '이전 보고' : '최신 보고'] } })
  })
  await page.goto('/#peter')
  const title = page.locator('.pt-problem')
  await expect(title).toHaveText('최신 보고')
  delay = true
  const slow = page.waitForRequest('**/api/brief')
  await page.clock.fastForward(11000)
  await slow
  delay = false
  const fresh = page.waitForResponse('**/api/brief')
  await page.evaluate(() => window.dispatchEvent(new Event('online')))
  await fresh
  const stale = page.waitForResponse('**/api/brief')
  release()
  await stale
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))))
  await expect(title).toHaveText('최신 보고')
})

test('지난 보고 갱신에 실패해도 이미 받은 보고를 읽고 재시도할 수 있다', async ({page}) => {
  await page.goto('/#peter/reports')
  const report = page.locator('.pt-report').first()
  await expect(report).toBeVisible()
  await page.route('**/api/brief/reports', route => route.fulfill({ status: 503 }), { times: 1 })
  await page.clock.fastForward(61000)
  await expect(page.getByRole('alert')).toContainText('마지막')
  await expect(report).toBeVisible()
  await page.getByRole('button', { name: '다시 시도' }).click()
  await expect(page.locator('.pt-retry')).toHaveCount(0)
  await expect(report).toBeVisible()
})

test('알림 저장 실패는 직전 상태로 돌아가며 같은 항목을 다시 저장할 수 있다', async ({page,backend}) => {
  await page.goto('/#peter/settings')
  const check = page.getByRole('checkbox', { name: 'Peter가 먼저 말 걸기' })
  await expect(check).toBeChecked()
  await page.route('**/api/brief/settings', route => route.fulfill({ status: 503 }), { times: 1 })
  await check.click()
  await expect(check).toBeChecked()
  await expect(check).toBeEnabled()
  await check.uncheck()
  await expect.poll(() => backend.briefSettings.proactive).toBe(false)
  await expect(page.getByRole('checkbox', { name: /AI 계정 한도/ })).toHaveCount(0)
})

test('푸시 내역만 실패한 경우 설정을 바꿀 수 있고 내역을 다시 불러온다', async ({page, backend}) => {
  backend.deliveries = [{ kind: 'report', at: 1797200000000, accepted: 1, retry: false }]
  let unavailable = true
  await page.route('**/api/brief/deliveries', route => unavailable ? route.fulfill({ status: 503 }) : route.fallback())
  await page.goto('/#peter/settings')
  await expect(page.getByRole('checkbox', { name: '아침 보고', exact: true })).toBeEnabled()
  await expect(page.locator('.pt-retry')).toBeVisible()
  unavailable = false
  await page.getByRole('button', { name: '다시 시도' }).click()
  // 보낸 지 오래된 기록이라 표시 기록이 없다는 문구가 붙는다.
  await expect(page.locator('.pt-history summary')).toContainText('접수 1건 · 표시 기록 없음')
})

test('이미 사라진 대화를 선택해도 다른 프로젝트로 넘어가지 않는다', async ({ page }) => {
  await page.goto('/#peter')
  await (await openBrief(page)).getByRole('button', { name: /결제 화면을 main에 합칠까요/ }).click()
  await expect(page.getByText(/대화를 아직 찾을 수 없습니다/)).toBeVisible()
  await expect(page.getByRole('textbox', { name: 'Peter에게 말하기' })).toBeVisible()
  await expect(page).toHaveURL(/#peter$/)
})

test('대화 찾기가 늦어도 사용자가 새로 연 지난 보고를 덮지 않는다', async ({ page, backend }) => {
  const shop = backend.projects.find(p => p.name === '쇼핑몰 리뉴얼')!
  backend.brief = { done: [], running: [{session: shop.coordinator, project_name: shop.name, title:'테스트 작업', activity: null, at: null}] }
  let release!: () => void
  const wait = new Promise<void>(resolve => { release = resolve })
  await page.goto('/#peter')
  await page.route('**/api/sessions', async route => {
    await wait
    await route.fallback()
  })
  const request = page.waitForRequest('**/api/sessions')
  await (await openBrief(page)).getByRole('button', { name: /테스트 작업/ }).click()
  await request
  await peterAction(page, '지난 보고')
  await expect(page.locator('.pt-report').first()).toBeVisible()
  const response = page.waitForResponse('**/api/sessions')
  release()
  await response
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))))
  await expect(page).toHaveURL(/#peter\/reports$/)
  await expect(page.locator('.pt-report').first()).toBeVisible()
})

test('창 크기를 바꾸고 긴 초안을 입력해도 마지막 답변과 전송 버튼을 볼 수 있다', async ({page, backend}, info) => {
  seedChat(backend, 28)
  await page.goto('/#peter')
  const mobile = info.project.name === 'mobile'
  const last = page.getByText('답변 28입니다.', { exact: true })
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  await expect(last).toBeVisible()
  await expect(last).toBeInViewport()
  const text = '새 문장을 작성하고 있습니다.\n'.repeat(12)
  await input.fill(text)
  for (const [width, height] of mobile ? [[390, 460], [844, 390], [320, 568], [390, 844]] : [[920, 510], [1440, 900]]) {
    await page.setViewportSize({ width, height })
    await expect(input).toHaveValue(text)
    await expect(input).toBeInViewport({ ratio: 1 })
    await expect(page.getByRole('button', { name: '보내기' })).toBeInViewport({ ratio: 1 })
    await expect(last).toBeInViewport()
    await expect.poll(() => page.locator('.pt-scroll').evaluate(el => el.scrollHeight - el.scrollTop - el.clientHeight)).toBeLessThan(2)
  }
})

test('모바일과 데스크톱 경계를 넘어도 초안을 보존하고 같은 메시지를 두 번 보내지 않는다', async ({ page, backend }, info) => {
  await page.goto('/#peter')
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  await input.fill('화면 전환 전 초안')
  await page.setViewportSize(info.project.name === 'desktop' ? {width:390,height:844} : {width:1280,height:720})
  await expect(page.locator(info.project.name === 'desktop' ? '.pt[data-mobile]' : '.pt:not([data-mobile])')).toBeVisible()
  await expect(input).toHaveValue('화면 전환 전 초안')
  await page.locator('.pt-composer').evaluate((form: HTMLFormElement) => {
    form.requestSubmit()
    form.requestSubmit()
  })
  await expect(page.getByText('가짜 답변')).toBeVisible()
  expect(backend.sent).toEqual([{ session:id, text:'화면 전환 전 초안' }])
})

test('작은 화면에서도 선택 전 질문 전체를 읽을 수 있고 긴 선택지가 옆으로 넘치지 않는다', async ({page,backend}, info) => {
  await page.setViewportSize({ width:info.project.name === 'desktop' ? 910 : 320, height:640 })
  const long = 'ProjectNameWithoutSpaces'.repeat(6)
  backend.brief = { asks: [{session:'ask-1',project_name:long,title:null,question:'중요한 결정에 필요한 정보입니다. '.repeat(10)+'진행할까요?',options:[long,'보류']}] }
  await page.goto('/#peter')
  await openBrief(page)
  const prompt = page.locator('.pt-open strong')
  await expect(prompt).toBeVisible()
  expect(await prompt.evaluate(e=>e.scrollHeight-e.clientHeight)).toBeLessThan(2)
  for(const selector of [info.project.name === 'desktop' ? '.pt-aside' : '.m-drawer-body','.pt-scroll','.pt-ask','.pt-options','.pt-options button:first-child']){
    expect(await page.locator(selector).evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThan(2)
  }
})

test('긴 코드는 코드 영역 안에서만 스크롤하고 복사 버튼이 첫 줄을 가리지 않는다', async ({ page, backend }) => {
  seedChat(backend, 0)
  backend.seedTurn(id, '코드 예시', ['```text', 'very-long-value-'.repeat(40), '```'].join('\n'))
  await page.goto('/#peter')
  const block = page.locator('.pt-talk .md-code')
  await expect(block).toBeVisible()
  const code = block.locator('pre')
  const copy = block.getByRole('button', { name: '복사' })
  const rect = (await code.boundingBox())!
  expect(rect.x + rect.width).toBeLessThanOrEqual((await copy.boundingBox())!.x)
  expect(await code.evaluate(el => el.scrollWidth > el.clientWidth)).toBe(true)
  expect(await page.locator('.pt-scroll').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThan(2)
})

test('보고를 기다리지 않고 대화를 열며, 받은 뒤에도 입력 칸은 그대로이고 긴 설명은 두 줄로 잘린다', async ({ page, backend }) => {
  backend.brief = { notes: [{ kind: 'ledger', title: '어제 결제는 확인 필요해요', detail: '삼성카드 채팅방을 읽지 못한 시간이 있어 결제가 빠졌을 수 있어요 · 평소보다 54,354원 적어요 · 확인해 주세요 · 한 번 더 길게 이어지는 설명', href: '#ledger' }] }
  let release!: () => void
  const wait = new Promise<void>(resolve => { release = resolve })
  await page.route('**/api/brief', async route => {
    await wait
    await route.fallback()
  })
  await page.goto('/#peter')
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  await expect(input).toBeVisible()
  const before = (await input.boundingBox())!
  const brief = await openBrief(page)
  await expect(brief.getByRole('status')).toContainText('불러오는 중')
  release()
  await brief.getByRole('button', { name: '어제 결제는 확인 필요해요' }).click()
  const small = brief.locator('.pt-main > small').filter({ hasText: '삼성카드' })
  expect(await small.evaluate(el => getComputedStyle(el).overflow)).toBe('hidden')
  expect(await small.evaluate(el => el.clientHeight / parseFloat(getComputedStyle(el).lineHeight))).toBeLessThan(2.1)
  await closeBrief(page)
  expect((await input.boundingBox())!).toEqual(before)
})
