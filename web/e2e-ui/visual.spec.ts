import type { Page } from '@playwright/test'
import { test, expect } from './fixtures'

// 화면 비교(다크 Graphite). 데스크톱 1440x900, 모바일 390x844. 기준 사진은 `__screenshots__/<프로젝트>/`에 있다.
// 의도한 디자인 변경이면 `npm run test:visual:update`로 사진을 다시 만든다.

const desktopOnly = (name: string) => name === 'desktop'
const mobileOnly = (name: string) => name === 'mobile'

async function settle(page: Page) {
  await page.evaluate(() => document.fonts.ready)
}

test.describe('데스크톱', () => {
  // eslint-disable-next-line no-empty-pattern
  test.beforeEach(({}, info) => {
    test.skip(!desktopOnly(info.project.name), '데스크톱 전용')
  })

  test('작업 화면: 사이드바와 대화', async ({ page }) => {
    await page.goto('/')
    await expect(page.getByText('안녕하세요! 무엇을 도와드릴까요?')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('workspace.png')
  })

  test('여러 칸과 뒤 칸', async ({ page, backend }) => {
    backend.addProject({ name: '넷째', color: '#c7a6ff' })
    backend.addProject({ name: '다섯째', color: '#d9c27f' })
    await page.goto('/')
    const side = page.getByRole('navigation', { name: '프로젝트' })
    for (const name of ['쇼핑몰 리뉴얼', '가계부', '넷째', '다섯째']) await side.getByTitle(name).click()
    await expect(page.getByLabel('뒤 칸')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('columns-and-back-stack.png')
  })

  test('스레드 칸', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '프로젝트' }).getByTitle('쇼핑몰 리뉴얼').click()
    await page.getByRole('button', { name: '스레드' }).last().click()
    await expect(page.getByRole('button', { name: '새 스레드' })).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('thread-menu.png')
  })

  test('설정 창', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: '설정' }).click()
    await expect(page.locator('.settings-dialog')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('settings.png')
  })

  test('토큰 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: '토큰' }).click()
    await expect(page.getByText('18.4M')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('tokens.png')
  })

  test('구직 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: '구직' }).click()
    await page.getByRole('row', { name: /가나랩/ }).click()
    await expect(page.getByRole('complementary', { name: '가나랩 상세' }).getByText('후보로 추가')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('jobs.png')
  })

  test('토큰 상담을 연 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: '토큰' }).click()
    await page.getByRole('row', { name: /스레드/ }).click()
    await expect(page.getByRole('complementary', { name: '토큰 상담' })).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('tokens-talk.png')
  })

  test('사이드바를 접은 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('button', { name: '사이드바 접기' }).click()
    await expect(page.getByRole('button', { name: '사이드바 펼치기' })).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('sidebar-collapsed.png')
  })
})

test.describe('모바일', () => {
  // eslint-disable-next-line no-empty-pattern
  test.beforeEach(({}, info) => {
    test.skip(!mobileOnly(info.project.name), '모바일 전용')
  })

  test('프로젝트 목록', async ({ page }) => {
    await page.goto('/')
    await expect(page.getByText('이번 달 예산을 정할까요?')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('projects.png')
  })

  test('대화 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('button', { name: /쇼핑몰 리뉴얼/ }).click()
    await expect(page.getByText('단계를 두 개로 줄입니다.')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('chat.png')
  })

  test('스레드 시트', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('button', { name: /쇼핑몰 리뉴얼/ }).click()
    await page.getByRole('button', { name: '스레드', exact: true }).click()
    await expect(page.getByRole('button', { name: /새 스레드/ })).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('threads-sheet.png')
  })

  test('토큰 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '탭' }).getByRole('button', { name: '더보기' }).click()
    await page.getByText('토큰', { exact: true }).click()
    await expect(page.getByText('18.4M')).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('tokens.png')
  })

  test('구직 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '탭' }).getByRole('button', { name: '더보기' }).click()
    await page.getByText('구직', { exact: true }).click()
    await expect(page.getByRole('row', { name: /가나랩/ })).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('jobs.png')
  })

  test('더보기 화면', async ({ page }) => {
    await page.goto('/')
    await page.getByRole('navigation', { name: '탭' }).getByRole('button', { name: '더보기' }).click()
    await expect(page.getByRole('heading', { name: '모델 선택' })).toBeVisible()
    await settle(page)
    await expect(page).toHaveScreenshot('more.png')
  })
})
