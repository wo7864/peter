import { expect, test, type Page } from '@playwright/test'

// 가짜 CLI는 "model=… session=… edits=…"로 답한다. `FAKE:` 줄은 e2e 크레이트의 fake-claude가 읽는 명령이다.
const REPLY = /model=\S* session=\S+ edits=\d+/

async function createProject(page: Page, name: string) {
  await page.getByRole('button', { name: '새 프로젝트' }).first().click()
  await page.getByPlaceholder('예: 쇼핑몰 리뉴얼').fill(name)
  await page.getByRole('button', { name: '만들기' }).click()
  await expect(page.getByPlaceholder(`${name}에 지시하기`)).toBeVisible()
}

async function say(page: Page, placeholder: string, text: string) {
  const box = page.getByPlaceholder(placeholder)
  await box.fill(text)
  await box.press('Enter')
}

test('프로젝트를 만들면 사이드바와 칸이 생기고, 설정에서 이름을 바꾼다', async ({ page }) => {
  await page.goto('/')
  await createProject(page, '시험 프로젝트')
  await expect(page.getByRole('navigation', { name: '프로젝트' }).getByTitle('시험 프로젝트')).toBeVisible()

  await page.getByRole('button', { name: '프로젝트 설정' }).last().click()
  const name = page.locator('.pd-input').first()
  await name.fill('이름 바꿈')
  await page.getByRole('button', { name: '저장' }).click()
  await expect(page.getByRole('navigation', { name: '프로젝트' }).getByTitle('이름 바꿈')).toBeVisible()
})

test('프로젝트 대화에 보내면 CLI의 답이 화면에 나온다', async ({ page }) => {
  await page.goto('/')
  await createProject(page, '대화 시험')
  await say(page, '대화 시험에 지시하기', '안녕하세요')
  await expect(page.getByText('안녕하세요').first()).toBeVisible()
  await expect(page.getByText(REPLY).first()).toBeVisible()
})

test('스레드를 만들어 대화하고 옆 칸으로 나눠 띄운다', async ({ page }) => {
  await page.goto('/')
  await createProject(page, '스레드 시험')
  await page.getByRole('button', { name: '스레드' }).last().click()
  await page.getByRole('button', { name: '새 스레드' }).click()

  // 새 스레드는 프로젝트 옆에 자기 칸과 대화창을 가지고 열린다.
  const thread = page.getByPlaceholder('이 스레드에 지시하기')
  await thread.fill('스레드에서 안녕')
  await thread.press('Enter')
  await expect(page.getByText(REPLY).first()).toBeVisible()

  // 스레드 칸의 탭을 옆 칸으로 나눠 띄워도 대화는 그대로 이어진다.
  await page.getByRole('button', { name: '옆 칸에 나란히 띄우기' }).first().click()
  await expect(thread).toBeVisible()
  await expect(page.getByText('스레드에서 안녕').first()).toBeVisible()
  await expect(page.getByPlaceholder('스레드 시험에 지시하기')).toBeVisible()
})

test('저장된 CLI 세션이 사라져도 새 세션으로 이어서 답한다', async ({ page }) => {
  await page.goto('/')
  await createProject(page, '세션 시험')
  await say(page, '세션 시험에 지시하기', '처음 대화')
  await expect(page.getByText(REPLY)).toHaveCount(1)
  // 이어 하려던 CLI 세션을 못 찾는 오류가 나도 사용자에게 오류를 보이지 않고 새 세션으로 답한다.
  await say(page, '세션 시험에 지시하기', 'FAKE:missing-session')
  await expect(page.getByText(REPLY)).toHaveCount(2)
  await expect(page.getByText(/No conversation found/)).toHaveCount(0)
})
