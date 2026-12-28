import { test, expect } from './fixtures'
import type { Page } from '@playwright/test'

test.use({
  permissions: ['microphone'],
  launchOptions: { args: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream'] },
})

async function open(page: Page, project: string) {
  if (project === 'mobile') {
    await page.goto('/')
    await page.getByRole('button', { name: '메뉴 열기' }).click()
    await page.getByRole('navigation').getByRole('button', { name: /받은 대화/ }).click()
  } else await page.goto('/')
}

test('말한 것을 확인해 고친 뒤 보내고, 잠깐은 되돌릴 수 있다', async ({ page, backend }, info) => {
  await open(page, info.project.name)
  const mic = page.getByRole('button', { name: '음성으로 말하기' })
  await mic.click()
  await expect(page.getByRole('timer')).not.toHaveText(/^0:00/)
  await page.getByRole('button', { name: '녹음 끝내기' }).last().click()
  const box = page.getByRole('textbox', { name: '받아 적은 글' })
  await expect(box).toHaveValue('받아 적은 말입니다')

  await box.fill('고친 말')
  await page.locator('.voice-send').last().click()
  await page.getByRole('button', { name: /실행 취소/ }).click()
  await expect(box).toHaveValue('고친 말')
  expect(backend.sent).toEqual([])

  await page.locator('.voice-send').last().click()
  await page.clock.runFor(5_500)
  await expect.poll(() => backend.sent.map((item) => item.text)).toEqual(['고친 말'])
})

test('녹음을 버리면 아무것도 보내지 않는다', async ({ page, backend }, info) => {
  await open(page, info.project.name)
  await page.getByRole('button', { name: '음성으로 말하기' }).click()
  await expect(page.getByRole('timer')).not.toHaveText(/^0:00/)
  await page.keyboard.press('Escape')
  await expect(page.getByRole('timer')).toHaveCount(0)
  expect(backend.sent).toEqual([])
})
