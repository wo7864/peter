import type { Page } from '@playwright/test'
import { test, expect, openBrief } from './fixtures'
import { NOW } from './mock'

// eslint-disable-next-line no-empty-pattern
test.beforeEach(({}, info) => {
  test.skip(info.project.name !== 'mobile', '모바일 화면 시험')
})

const openMenu = (page: Page) => page.getByRole('button', { name: '메뉴 열기' }).click()

test('사이드바에 프로젝트가 답이 필요한 표시와 함께 나오고, 하단 탭은 없다', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByRole('navigation', { name: '탭' })).toHaveCount(0)
  await openMenu(page)
  const menu = page.getByRole('navigation', { name: '프로젝트' })
  await expect(menu.getByRole('button', { name: /쇼핑몰 리뉴얼/ })).toBeVisible()
  await expect(menu.getByText('답 필요').first()).toBeVisible()
  const brief = page.getByRole('region', { name: '오늘 보고' })
  await expect(brief.getByRole('button', { name: '알림 설정' })).toBeVisible()
  await expect(brief.getByRole('button', { name: '지난 보고' })).toBeVisible()
})

test('오른쪽 가장자리에서 왼쪽으로 밀면 사이드바가 열리고, 오른쪽으로 밀면 닫힌다', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByRole('button', { name: '메뉴 열기' })).toBeVisible()
  const swipe = (from: number, to: number) =>
    page.evaluate(([a, b]) => {
      const touch = (x: number) => new Touch({ identifier: 1, target: document.body, clientX: x, clientY: 400 })
      const fire = (type: string, x: number) =>
        window.dispatchEvent(new TouchEvent(type, { touches: type === 'touchend' ? [] : [touch(x)], changedTouches: [touch(x)], bubbles: true }))
      fire('touchstart', a)
      fire('touchmove', (a + b) / 2)
      fire('touchmove', b)
      fire('touchend', b)
    }, [from, to])
  const width = page.viewportSize()!.width
  await swipe(width / 2, width / 2 - 120)
  await expect(page.locator('.m-drawer[data-open="true"]')).toHaveCount(0)
  await swipe(width - 6, width - 140)
  await expect(page.locator('.m-drawer[data-open="true"]')).toHaveCount(1)
  await swipe(width / 2, width / 2 + 140)
  await expect(page.locator('.m-drawer[data-open="true"]')).toHaveCount(0)
})

test('프로젝트를 열어 보내면 답이 오고, 사이드바로 Peter에 돌아온다', async ({ page, backend }) => {
  await page.goto('/')
  await openMenu(page)
  await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: /쇼핑몰 리뉴얼/ }).click()
  await expect(page.getByText('단계를 두 개로 줄입니다.')).toBeVisible()

  const box = page.getByPlaceholder('쇼핑몰 리뉴얼에 지시하기')
  await box.fill('모바일에서 안녕')
  // 모바일은 Enter가 줄바꿈이라 보내기 버튼으로 보낸다.
  await page.getByRole('button', { name: '보내기' }).click()
  await expect(page.getByText('모바일에서 안녕', { exact: true })).toBeVisible()
  await expect(page.getByText('가짜 답변', { exact: false })).toBeVisible()
  expect(backend.sent.map((item) => item.text)).toEqual(['모바일에서 안녕'])

  await openMenu(page)
  await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: /^Peter/ }).click()
  await expect(page).toHaveURL(/#peter$/)
  await expect(page.getByRole('textbox', { name: 'Peter에게 말하기' })).toBeVisible()
})

test('스레드 시트에서 스레드를 열면 그 대화가 나온다', async ({ page }) => {
  await page.goto('/')
  await openMenu(page)
  await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: /쇼핑몰 리뉴얼/ }).click()
  await page.getByRole('button', { name: '스레드', exact: true }).click()
  await page.getByRole('button', { name: /결제 화면 개편/ }).click()
  await expect(page.getByText('초안을 만들었습니다.', { exact: false })).toBeVisible()
  await expect(page.getByPlaceholder('이 스레드에 지시하기')).toBeVisible()
})

test('설정 화면에서 설정 항목이 보인다', async ({ page }) => {
  await page.goto('/')
  await openMenu(page)
  await page.getByRole('navigation', { name: '도구' }).getByRole('button', { name: '설정', exact: true }).click()
  await expect(page.getByRole('heading', { name: '화면' })).toBeVisible()
  await expect(page.getByText('예약 실행')).toBeVisible()
  await page.getByRole('button', { name: /^모델/ }).click()
  await expect(page.getByRole('heading', { name: '모델 선택' })).toBeVisible()
})

test('새 프로젝트를 만든다', async ({ page }) => {
  await page.goto('/')
  await openMenu(page)
  await page.getByRole('navigation').getByRole('button', { name: '새 프로젝트' }).click()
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
    await openBrief(page)
    const card = page.getByRole('region', { name: 'Peter의 제안' })
    await card.getByRole('button', { name: action }).click()
    await expect(card).toHaveCount(0)
    // 수락하면 사이드바가 닫히고 대화 끝을 보인다.
    await expect(page.locator('.m-drawer[data-open="true"]')).toHaveCount(action === '좋아요' ? 0 : 1)
    expect(backend.sent.map((item) => item.text)).toEqual(action === '좋아요' ? ['오후 계획을 추천해 주세요.'] : [])
    if (action === '좋아요') await expect(page.getByText('가짜 답변', { exact: false })).toBeInViewport()
  })
}

test('기상 시각 수정과 더 쉬기, 재개를 같은 화면에서 처리한다', async ({ page, backend }) => {
  backend.wake = { date: '2026-12-14', at: null, from: '06:00', fallback: '12:00', days: 4, typical: '09:15' }
  await page.goto('/#peter')
  await openBrief(page)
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
  await openBrief(page)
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
  await openBrief(page)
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
