import { test, expect } from './fixtures'

// 겹쳐 뜨는 것(대화상자·메뉴·토스트)은 어느 화면 위에서 열어도 맨 위에 온전히 보여야 한다.

const LONG = 'Gmail API returned 403 Forbidden: ' + '{ "error": { "code": 403, "message": "Quota exceeded for quota metric Total Query Cost and limit Units per minute per user" } } '.repeat(4) + 'x'.repeat(200)

test('Peter 화면 위에서 연 설정 창이 가려지지 않고, 긴 오류 문장도 창 안에 머문다', async ({ page, backend }, info) => {
  test.skip(info.project.name === 'mobile', '설정 대화상자는 데스크톱에 있다')
  backend.mailData = {
    status: { configured: true, connected: true, email: 'me@example.com', synced_at: '2026-12-14 11:55', error: LONG, redirect_uri: null,
      settings: { jobs: true, card: true, peter: true, other: false }, stats: { fetched: 1, ruled: 0, model_calls: 0, tokens: 0, ignored: 0 }, rules: 0 },
  }
  await page.goto('/#peter')
  await page.getByRole('button', { name: '설정', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: '설정' })
  await expect(dialog).toBeVisible()
  await dialog.getByRole('button', { name: '연결' }).click()
  await expect(dialog.getByText('Gmail API returned 403')).toBeVisible()
  const view = page.viewportSize()!
  const box = (await dialog.boundingBox())!
  expect(box.x).toBeGreaterThanOrEqual(0)
  expect(box.y).toBeGreaterThanOrEqual(0)
  expect(box.x + box.width).toBeLessThanOrEqual(view.width)
  expect(box.y + box.height).toBeLessThanOrEqual(view.height)
  // 둥근 네 모서리 바로 안쪽을 누르면 창 자신이 맞아야 한다. 다른 화면의 고정 머리줄이 덮으면 실패한다.
  for (const [dx, dy] of [[16, 16], [box.width - 16, 16], [16, box.height - 16], [box.width - 16, box.height - 16]]) {
    const hit = await page.evaluate(([x, y]) => !!document.elementFromPoint(x, y)?.closest('.settings-dialog'), [box.x + dx, box.y + dy])
    expect(hit).toBe(true)
  }
  expect(await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
  await expect(page.locator('.sidebar .modal-backdrop')).toHaveCount(0)
})
