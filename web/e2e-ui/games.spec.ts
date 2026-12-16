import { test, expect } from './fixtures'

// 게임존: 기기 화면·에이전트·감독관 대화 서랍을 함께 연다.

test('서랍을 함께 열고 Esc로 나중에 연 것부터 닫는다', async ({ page }, info) => {
  test.skip(info.project.name === 'mobile', '휴대폰은 서랍이 전체 화면이라 하나만 연다')
  await page.setViewportSize({ width: 1920, height: 1080 })
  await page.route('**/api/games/**', (route) => route.fulfill({ status: 404, body: 'mock' }))
  await page.route('**/api/games', (route) =>
    route.fulfill({ json: [{ id: 'irpg', name: '시험 게임', platform: '안드로이드', goal: '엔딩', toolset: 'irpg', playbook_prefix: 'irpg-', milestones: [] }] }),
  )
  await page.route('**/api/self-heal/status', (route) => route.fulfill({ json: { enabled: false, state: { history: [] } } }))
  await page.goto('/#games/irpg')
  await page.getByRole('button', { name: '에이전트', exact: true }).click()
  const agent = page.getByRole('complementary', { name: '에이전트' })
  const screen = page.getByRole('complementary', { name: '기기 화면' })
  await expect(agent).toBeVisible()
  await page.getByRole('button', { name: '화면', exact: true }).click()
  await expect(screen).toBeVisible()
  await expect(agent).toBeVisible()
  const [left, right] = [(await screen.boundingBox())!, (await agent.boundingBox())!]
  expect(left.x + left.width).toBeLessThanOrEqual(right.x + 1)
  await page.screenshot({ path: info.outputPath('games.png') })
  await page.keyboard.press('Escape')
  await expect(screen).toHaveCount(0)
  await expect(agent).toBeVisible()
})
