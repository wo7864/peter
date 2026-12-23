import { test, expect } from './fixtures'
import { NOW } from './mock'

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

test('PC 기상 추정과 고정 시각 보고를 전환한다', async ({ page, backend }) => {
  await page.goto('/#peter/settings')
  const toggle = page.getByRole('checkbox', { name: 'PC 활동으로 기상 시각 추정' })
  await expect(toggle).toBeChecked()
  await expect(page.getByLabel('예비 보고 시각')).toHaveValue('12:00')
  await toggle.uncheck()
  await expect.poll(() => backend.briefSettings.pc_wake).toBe(false)
  await expect(page.getByLabel('아침 보고 시각')).toHaveValue('07:30')
  await toggle.check()
  await expect.poll(() => backend.briefSettings.pc_wake).toBe(true)
})

for (const action of ['좋아요', '건너뛰기']) {
  test(`Peter의 제안 · ${action}`, async ({ page, backend }) => {
    backend.suggestion = { id: 'lunch', question: '오후 계획을 세울까요?', prompt: '오후 계획을 추천해 주세요.', at: NOW, until: NOW + 60000 }
    await page.goto('/#peter')
    const card = page.getByRole('region', { name: 'Peter의 제안' })
    await card.getByRole('button', { name: action }).click()
    await expect(card).toHaveCount(0)
    expect(backend.sent.map((item) => item.text)).toEqual(action === '좋아요' ? ['[Peter 탭] 오후 계획을 추천해 주세요.'] : [])
    if (action === '좋아요') await expect(page.getByText('가짜 답변', { exact: false })).toBeVisible()
  })
}

test('기상 시각 수정과 더 쉬기, 재개를 같은 화면에서 처리한다', async ({ page, backend }) => {
  backend.wake = { date: '2026-12-14', at: null, from: '06:00', fallback: '12:00', days: 4, typical: '09:15' }
  await page.goto('/#peter')
  const card = page.getByRole('region', { name: '기상과 아침 보고' })
  await card.getByText('시각 수정').click()
  await expect(card.getByText('09:15')).toBeVisible()
  await card.getByLabel('오늘 기상').fill('09:42')
  await card.getByRole('button', { name: '저장' }).click()
  await expect(card.getByText('09:42 기상 기록')).toBeVisible()
  await card.getByText('시각 수정').click()
  await card.getByText('기록 취소 · 2시간 더 쉬기').click()
  await expect(card.getByText('14:00까지 쉬는 중')).toBeVisible()
  await card.getByText('다시 켜기').click()
  await expect(card.getByText('시각 수정')).toBeVisible()
  expect(backend.wakeCalls.map((v) => v.action)).toEqual(['awake', 'rest', 'resume'])
})

test('진행 확인 제안을 미루면 대화 없이 닫힌다', async ({ page, backend }) => {
  backend.suggestion = { id: 'running', topic: 'running', label: '진행 확인', detail: '작업 상태', question: '진행 상황을 살펴볼까요?', until: NOW + 3600000, at: NOW }
  await page.goto('/#peter')
  const card = page.getByRole('region', { name: 'Peter의 제안' })
  await expect(card.getByText('진행 확인')).toBeVisible()
  await card.getByRole('button', { name: '30분 뒤' }).click()
  await expect(card).toHaveCount(0)
  expect(backend.suggestionReplies).toEqual([{ id: 'running', action: 'snooze' }])
  expect(backend.sent).toEqual([])
})

test('짧게 남은 한도 제안은 토큰 화면으로 연결하고 미루지 않는다', async ({ page, backend }) => {
  backend.suggestion = { id: 'quota', topic: 'quota', label: '작업 점검', detail: '계정 전체 기준', question: '한도가 얼마 남지 않았어요.', until: NOW + 600000, at: NOW }
  await page.goto('/#peter')
  const card = page.getByRole('region', { name: 'Peter의 제안' })
  await expect(card.getByText('30분 뒤')).toHaveCount(0)
  await card.getByText('토큰 보기').click()
  await expect(page).toHaveURL(/#tokens$/)
  expect(backend.sent).toEqual([])
})

test('최근 푸시 상태와 제안 종류 설정을 구분한다', async ({ page, backend }) => {
  backend.deliveries = [{ kind: 'report', at: NOW, accepted: 0, retry: false }]
  await page.goto('/#peter/settings')
  await page.getByText('최근 푸시 기록').click()
  await expect(page.getByText(/접수된 기기가 없으면/)).toBeVisible()
  await page.getByRole('checkbox', { name: /AI 계정 한도/ }).uncheck()
  await expect.poll(() => backend.briefSettings.suggestions).toMatchObject({ projects: true, quota: false, hiring: true })
  await page.reload()
  await expect(page.getByRole('checkbox', { name: /AI 계정 한도/ })).not.toBeChecked()
})
