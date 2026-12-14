import { test, expect } from './fixtures'

// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => {
  test.skip(info.project.name !== 'mobile', '모바일 화면 시험')
})

test('프로젝트 목록에 답이 필요한 프로젝트가 표시된다', async ({ page }) => {
  await page.goto('/')
  const list = page.getByRole('list', { name: '프로젝트' })
  await expect(list.getByText('쇼핑몰 리뉴얼')).toBeVisible()
  await expect(list.getByText('답 필요')).toBeVisible()
  await expect(list.getByText('이번 달 예산을 정할까요?')).toBeVisible()
  await expect(page.getByRole('navigation', { name: '탭' })).toBeVisible()
})

test('프로젝트를 열어 보내면 답이 오고, 뒤로 가면 목록으로 돌아온다', async ({ page, backend }) => {
  await page.goto('/')
  await page.getByRole('button', { name: /쇼핑몰 리뉴얼/ }).click()
  await expect(page.getByText('단계를 두 개로 줄입니다.')).toBeVisible()

  const box = page.getByPlaceholder('쇼핑몰 리뉴얼에 지시하기')
  await box.fill('모바일에서 안녕')
  // 모바일은 Enter가 줄바꿈이라 보내기 버튼으로 보낸다.
  await page.getByRole('button', { name: '보내기' }).click()
  await expect(page.getByText('모바일에서 안녕', { exact: true })).toBeVisible()
  await expect(page.getByText('가짜 답변', { exact: false })).toBeVisible()
  expect(backend.sent.map((item) => item.text)).toEqual(['모바일에서 안녕'])

  await page.getByRole('button', { name: '프로젝트' }).first().click()
  await expect(page.getByRole('list', { name: '프로젝트' })).toBeVisible()
})

test('스레드 시트에서 스레드를 열면 그 대화가 나온다', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: /쇼핑몰 리뉴얼/ }).click()
  await page.getByRole('button', { name: '스레드', exact: true }).click()
  await page.getByRole('button', { name: /결제 화면 개편/ }).click()
  await expect(page.getByText('초안을 만들었습니다.', { exact: false })).toBeVisible()
  await expect(page.getByPlaceholder('이 스레드에 지시하기')).toBeVisible()
})

test('더보기 화면에서 설정 항목이 보인다', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('navigation', { name: '탭' }).getByRole('button', { name: '더보기' }).click()
  await expect(page.getByRole('heading', { name: '화면' })).toBeVisible()
  await expect(page.getByRole('heading', { name: '모델 선택' })).toBeVisible()
  await expect(page.getByText('캘린더')).toBeVisible()
})

test('새 프로젝트를 만든다', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: '새 프로젝트' }).click()
  await page.getByPlaceholder('예: 쇼핑몰 리뉴얼').fill('폰에서 만든 곳')
  await page.getByRole('button', { name: '만들기' }).click()
  await expect(page.getByPlaceholder('폰에서 만든 곳에 지시하기')).toBeVisible()
})
