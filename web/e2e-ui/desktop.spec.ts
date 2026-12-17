import { test, expect } from './fixtures'

// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => {
  test.skip(info.project.name !== 'desktop', '데스크톱 화면 시험')
})

const sidebar = (page: import('@playwright/test').Page) => page.getByRole('navigation', { name: '프로젝트' })

test('사이드바에 프로젝트와 답 필요 표시가 보이고, 기본 프로젝트 대화가 열린다', async ({ page }) => {
  await page.goto('/')
  const side = sidebar(page)
  await expect(side.getByTitle('받은 대화')).toBeVisible()
  await expect(side.getByTitle('쇼핑몰 리뉴얼')).toBeVisible()
  // Peter 줄과 그 프로젝트 줄에 함께 뜬다.
  await expect(side.getByLabel('답을 기다리는 알림 1개')).toHaveCount(2)
  // 처음에는 기본 프로젝트가 열리고 심어 둔 대화 기록이 나온다.
  await expect(page.getByText('안녕하세요! 무엇을 도와드릴까요?')).toBeVisible()
})

test('프로젝트를 누르면 칸이 열리고 그 프로젝트의 대화 기록이 보인다', async ({ page }) => {
  await page.goto('/')
  await sidebar(page).getByTitle('쇼핑몰 리뉴얼').click()
  await expect(page.getByPlaceholder('쇼핑몰 리뉴얼에 지시하기')).toBeVisible()
  await expect(page.getByText('단계를 두 개로 줄입니다.')).toBeVisible()
})

test('메시지를 보내면 서버가 받고, 흘러 들어온 답이 화면에 나온다', async ({ page, backend }) => {
  await page.goto('/')
  const box = page.getByPlaceholder('받은 대화에 지시하기')
  await box.fill('리뷰 부탁해요')
  await box.press('Enter')
  await expect(page.getByText('리뷰 부탁해요', { exact: true })).toBeVisible()
  await expect(page.getByText('가짜 답변', { exact: false })).toBeVisible()
  await expect(page.getByText('둘째 항목')).toBeVisible()
  expect(backend.sent.map((item) => item.text)).toEqual(['리뷰 부탁해요'])
})

test('새 프로젝트를 만들면 사이드바에 생기고 대화창이 열린다', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: '새 프로젝트' }).first().click()
  await page.getByPlaceholder('예: 쇼핑몰 리뉴얼').fill('새로 만든 곳')
  await page.getByRole('button', { name: '만들기' }).click()
  await expect(page.getByPlaceholder('새로 만든 곳에 지시하기')).toBeVisible()
  await expect(sidebar(page).getByTitle('새로 만든 곳')).toBeVisible()
})

test('칸을 여러 개 열면 넘치는 칸은 뒤 칸으로 가고, 뒤 칸을 누르면 앞으로 온다', async ({ page, backend }) => {
  backend.addProject({ name: '넷째' })
  backend.addProject({ name: '다섯째' })
  await page.goto('/')
  const side = sidebar(page)
  for (const name of ['쇼핑몰 리뉴얼', '가계부', '넷째', '다섯째']) await side.getByTitle(name).click()
  // 폭에 다 못 담는 칸은 뒤 칸 카드로 쌓인다. 카드를 누르면 그 칸이 앞으로 온다.
  const back = page.getByLabel('뒤 칸')
  await expect(back).toBeVisible()
  await expect(page.getByPlaceholder('다섯째에 지시하기')).toBeVisible()
  await expect(page.getByPlaceholder('받은 대화에 지시하기')).toHaveCount(0)
  await back.getByRole('button', { name: /받은 대화.*앞으로 가져오기/ }).click()
  await expect(page.getByPlaceholder('받은 대화에 지시하기')).toBeVisible()
})

test('스레드를 만들면 프로젝트 옆에 자기 칸이 열리고 대화가 이어진다', async ({ page, backend }) => {
  await page.goto('/')
  await sidebar(page).getByTitle('쇼핑몰 리뉴얼').click()
  await page.getByRole('button', { name: '스레드' }).last().click()
  await page.getByRole('button', { name: '새 스레드' }).click()
  const box = page.getByPlaceholder('이 스레드에 지시하기')
  await box.fill('스레드에서 안녕')
  await box.press('Enter')
  await expect(page.getByText('스레드에서 안녕').first()).toBeVisible()
  await expect(page.getByText('가짜 답변', { exact: false })).toBeVisible()
  expect(backend.sent).toHaveLength(1)
})

test('설정 창이 열리고 닫힌다', async ({ page }) => {
  await page.goto('/')
  await sidebar(page).getByRole('button', { name: '설정' }).click()
  const dialog = page.locator('.settings-dialog')
  await expect(dialog.getByRole('heading', { name: '화면' })).toBeVisible()
  await expect(dialog.getByRole('heading', { name: '모델 선택' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
})

test('사이드바를 접었다 펼친다', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: '사이드바 접기' }).click()
  await expect(sidebar(page)).toHaveCount(0)
  await page.getByRole('button', { name: '사이드바 펼치기' }).click()
  await expect(sidebar(page)).toBeVisible()
})
