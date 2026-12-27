import { test, expect } from './fixtures'
import { NOW } from './mock'

// 항상 위에 뜨는 위젯 창의 화면. 창 크기·끌기는 앱(`tauri/src/widget.rs`)이 맡아 여기서 시험하지 않는다.

const json = (body: unknown) => ({ status: 200, contentType: 'application/json', body: JSON.stringify(body) })

test.beforeEach(({}, info) => {
  test.skip(info.project.name === 'mobile', '위젯은 데스크톱 앱에만 있다')
})

test('Peter 위젯에서 답하고, 일을 시키고, 줄을 숨긴다', async ({ page, backend }) => {
  const [, shop] = backend.projects
  const ask = { session: shop.threads[0], project: shop.id, title: '결제 화면 개편', question: '초안대로 병합할까요?', options: ['병합', '더 고치기'], running: false, activity: null, since: NOW }
  const run = { session: shop.coordinator, project: shop.id, title: '첫 화면 문구 정리', question: null, options: [], running: true, activity: '빌드 확인 중', since: NOW - 12 * 60_000 }
  await page.route('**/api/widget', (route) => route.fulfill(json(backend.sent.length === 0 ? [ask, run] : [run])))
  await page.route('**/api/widget/replies/*', (route) => route.fulfill(json({ running: false, activity: null, text: '**다 했어요.**' })))
  await page.route('**/api/ledger?*', (route) =>
    route.fulfill(json({ month: '2026-12', spent: 412_300, count: 9, suspect_count: 0, days: [{ date: '2026-12-14', spent: 12_400, items: [] }] })),
  )
  await page.setViewportSize({ width: 320, height: 520 })
  await page.goto('/?widget=peter')

  await expect(page.getByText('이번 달 412,300원')).toBeVisible()
  await expect(page.getByText('오늘 12,400원')).toBeVisible()
  await expect(page.getByRole('button', { name: /첫 화면 문구 정리/ })).toContainText('12분')
  if (process.env.WIDGET_SHOT) await page.screenshot({ path: `${process.env.WIDGET_SHOT}/peter.png` })

  await page.getByRole('button', { name: '병합', exact: true }).click()
  await expect(page.getByText('초안대로 병합할까요?')).toHaveCount(0)
  expect(backend.sent[0]).toEqual({ session: shop.threads[0], text: '[결정] 초안대로 병합할까요?\n→ 병합' })

  await page.getByRole('textbox', { name: '할 일' }).fill('메일 정리해 줘')
  await page.getByRole('button', { name: '보내기' }).click()
  await expect(page.getByText('다 했어요.')).toBeVisible()
  expect(backend.sent[1]).toEqual({ session: 'peter-chief', text: '메일 정리해 줘' })

  await page.getByLabel('받는 곳').selectOption('jobs')
  await page.getByRole('textbox', { name: '할 일' }).fill('후보 정리해 줘')
  await page.getByRole('button', { name: '보내기' }).click()
  await expect.poll(() => backend.sent[2]?.text).toBe('[화면: 구직 현황]\n후보 정리해 줘')
  if (process.env.WIDGET_SHOT) await page.screenshot({ path: `${process.env.WIDGET_SHOT}/peter-reply.png` })

  await page.getByRole('button', { name: '보이는 것 고르기' }).click()
  await page.getByLabel('가계부 줄').uncheck()
  await expect(page.getByText('이번 달 412,300원')).toHaveCount(0)
  await page.getByRole('button', { name: '접기' }).click()
  await expect(page.getByText('진행 1')).toBeVisible()
  if (process.env.WIDGET_SHOT) await page.screenshot({ path: `${process.env.WIDGET_SHOT}/peter-folded.png` })
})

test('캘린더 위젯에서 날짜를 고르고 일정을 추가한다', async ({ page }) => {
  const event = (id: string, title: string, start: string, end: string, color: string) => ({ id, calendar_id: 'local', title, start, end, all_day: false, color })
  const created: unknown[] = []
  await page.route('**/api/calendar/**', (route) => {
    const path = new URL(route.request().url()).pathname
    if (path.endsWith('/events') && route.request().method() === 'POST') {
      created.push(route.request().postDataJSON())
      return route.fulfill(json({}))
    }
    if (path.endsWith('/events'))
      return route.fulfill(
        json({
          events: [
            event('1', '1차 면접', '2026-12-14T15:00:00+09:00', '2026-12-14T16:00:00+09:00', '#4c8dff'),
            event('2', '저녁 약속', '2026-12-14T19:30:00+09:00', '2026-12-14T21:00:00+09:00', '#f5a524'),
            event('3', '치과', '2026-12-15T10:00:00+09:00', '2026-12-15T11:00:00+09:00', '#12b5a6'),
            event('4', '여행', '2026-12-24T09:00:00+09:00', '2026-12-24T10:00:00+09:00', '#e5484d'),
          ],
          schedule_runs: [],
        }),
      )
    return route.fulfill(json(path.endsWith('/calendars') ? [{ id: 'local', visible: true }] : {}))
  })
  await page.setViewportSize({ width: 280, height: 480 })
  await page.goto('/?widget=calendar')

  await expect(page.getByRole('button', { name: /1차 면접/ })).toContainText('15:00')
  await expect(page.getByRole('button', { name: /치과/ })).toBeVisible()
  if (process.env.WIDGET_SHOT) await page.screenshot({ path: `${process.env.WIDGET_SHOT}/calendar.png` })

  await page.getByRole('button', { name: '12월 24일 (목)' }).click()
  await expect(page.getByRole('button', { name: /여행/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /1차 면접/ })).toHaveCount(0)

  await page.getByRole('button', { name: '일정 추가' }).click()
  await page.getByLabel('일정 제목').fill('선물 사기')
  await page.getByLabel('시각(비우면 종일)').fill('18:00')
  if (process.env.WIDGET_SHOT) await page.screenshot({ path: `${process.env.WIDGET_SHOT}/calendar-add.png` })
  await page.getByRole('button', { name: '추가', exact: true }).click()
  await expect(page.getByLabel('일정 제목')).toHaveCount(0)
  expect(created).toEqual([{ title: '선물 사기', start: '2026-12-24T18:00:00+09:00', all_day: false, location: '', notes: '', recurrence: [] }])

  await page.getByRole('button', { name: '접기' }).click()
  await expect(page.getByText('1차 면접')).toBeVisible()
  if (process.env.WIDGET_SHOT) await page.screenshot({ path: `${process.env.WIDGET_SHOT}/calendar-folded.png` })
})

test('Peter 위젯 첫 연결 실패 후 전송 시 재연결하고 새 초안을 유지한다', async ({ page, backend }) => {
  let offline = true
  let release!: () => void
  const wait = new Promise<void>(resolve => { release = resolve })
  await page.route('**/api/widget', route => route.fulfill(json([])))
  await page.route('**/api/ledger?*', route => route.fulfill(json({ month: '2026-12', spent: 0, days: [] })))
  await page.route('**/api/widget/replies/*', route => route.fulfill(json({ running: false, activity: null, text: '완료했어요.' })))
  await page.route('**/api/peter', route => offline ? route.fulfill({status:503}) : route.fallback())
  await page.route('**/api/sessions/peter-chief/messages', async route => {
    await wait
    await route.fallback()
  })
  const first = page.waitForResponse('**/api/peter')
  await page.goto('/?widget=peter')
  expect((await first).status()).toBe(503)
  const input = page.getByRole('textbox', { name: '할 일' })
  await input.fill('첫 요청')
  offline = false
  const request = page.waitForRequest('**/api/sessions/peter-chief/messages')
  await page.getByRole('button', { name: '보내기' }).click()
  await request
  await input.fill('다음 요청')
  release()
  await expect(page.getByText('완료했어요.')).toBeVisible()
  await expect(input).toHaveValue('다음 요청')
  expect(backend.sent).toEqual([{session:'peter-chief',text:'첫 요청'}])
})
