import { test, expect } from './fixtures'
import { NOW } from './mock'

const realtime = process.env.PETER_SOAK === '1'

test(`Peter 홈 90회 갱신 중 초안과 읽기 위치 유지 (${realtime ? '실시간' : '가상 시계'})`, async ({ page, backend }, info) => {
  test.setTimeout(realtime ? 1_020_000 : 60_000)
  const id = 'peter-chief'
  backend.sessions.set(id, { id, title: 'Peter', project: id, role: 'coordinator', events: [] })
  for (let i = 0; i < 45; i++) backend.seedTurn(id, '연습 ' + i, '내용을 확인했어요.\n\n다음으로 넘어갈까요?')
  const errors: string[] = []
  page.on('pageerror', error => errors.push(error.message))
  await page.goto('/#peter')
  const input = page.getByRole('textbox', { name: 'Peter에게 말하기' })
  const draft = '저녁 회고\n' + info.project.name
  const anchor = page.getByText('연습 33', { exact: true })
  await expect(page.getByRole('navigation', { name: 'Peter 바로가기' })).toBeVisible()
  await input.fill(draft)
  await anchor.evaluate(el => el.scrollIntoView({ block: 'center' }))
  const y = await anchor.evaluate(el => el.getBoundingClientRect().top)
  for (let i = 1; i <= 90; i++) {
    backend.brief = { now: NOW + i * 10_000 }
    if (i % 5 === 0) {
      await page.evaluate(async text => {
        await fetch('/api/sessions/peter-chief/messages', { method: 'POST', body: JSON.stringify({ text }) })
      }, '새 대화 ' + i)
    }
    const poll = page.waitForResponse('**/api/brief', { timeout: 20_000 })
    if (!realtime) await page.clock.fastForward(10_000)
    await poll
    await expect(input).toHaveValue(draft)
    await expect(anchor).toBeInViewport()
    expect(Math.abs(await anchor.evaluate(el => el.getBoundingClientRect().top) - y)).toBeLessThan(2)
    expect(await page.locator('.pt-scroll').evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThan(2)
    expect(errors).toEqual([])
  }
  await page.getByRole('button', { name: /최근 대화/ }).click()
  await expect(page.getByText('새 대화 90', { exact: true })).toBeInViewport()
  await page.getByRole('button', { name: '보내기' }).click()
  await expect(input).toHaveValue('')
  await expect.poll(() => backend.sent.length).toBe(19)
})
