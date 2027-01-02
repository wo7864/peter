import { test, expect } from './fixtures'

// Gmail에서 온 제안: 구직 현황의 줄, 읽은 것 칸(휴대폰은 시트), 설정의 연결. 자료는 모두 지어낸 것이다.
// `MAIL_SHOTS=1`이면 화면을 docs/mockups/gmail/real-*.png로 남긴다.

const suggestion = (id: number, over: Record<string, unknown>) => ({
  id, state: 'suggested', target: 'jobs', kind: 'interview', title: '', body: '', actions: ['both', 'calendar', 'apply', 'link', 'reject'],
  from: 'no-reply@greetinghr.example', sender: '그리팅', subject: '[사아증권] 1차 면접 일정 안내', received_at: '2026-12-14 10:12',
  url: 'https://mail.google.com/mail/u/0/#all/x', application_id: 4, company: '사아증권', role: 'Backend Engineer', before: 'applied', after: 'interview',
  datetime: '2026-12-22 14:00', place: '온라인(화상)', amount: null, due: null, ledger_total: null, ledger_month: null,
  reasons: ['제목이나 보낸 사람에 "사아증권"가 있어요', '지원한 날(12/4) 뒤에 온 메일이에요'], record_line: '메일: 면접 일정 2026-12-22 14:00 (그리팅)', decided_at: null, ...over,
})

const MAIL = {
  status: {
    configured: true, connected: true, email: 'me@example.com', synced_at: '2026-12-14 11:55', error: null, redirect_uri: null,
    settings: { jobs: true, card: true, peter: true, other: false }, stats: { fetched: 31, ruled: 9, model_calls: 1, tokens: 640, ignored: 21 }, rules: 2,
  },
  suggested: [
    suggestion(1, {}),
    suggestion(2, { kind: 'job_result', subject: '전형 결과 안내', sender: '사람인', application_id: null, company: null, role: null, before: null, after: null, datetime: null, place: null, reasons: [], record_line: null, actions: ['link', 'ignore'] }),
  ],
  applied: [suggestion(3, { state: 'applied', actions: [], kind: 'job_result', company: '자차모빌리티', subject: '[자차모빌리티] 서류 결과', before: 'applied', after: 'passed', datetime: null, decided_at: '2026-12-13 18:00' })],
}

const shot = async (page: import('@playwright/test').Page, name: string) => {
  if (process.env.MAIL_SHOTS) await page.screenshot({ path: `../docs/mockups/gmail/real-${name}.png` })
}

test('제안 줄에서 읽은 것을 열고 일정과 상태를 함께 반영한다', async ({ page, backend }, info) => {
  backend.mailData = MAIL
  const narrow = info.project.name === 'mobile'
  await page.goto('/')
  if (narrow) {
    await page.getByRole('button', { name: '메뉴 열기' }).click()
    await page.getByRole('navigation').getByRole('button', { name: '구직', exact: true }).click()
  } else {
    await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: '구직' }).click()
  }
  const card = page.getByRole('article', { name: 'Peter의 질문' })
  await expect(card).toContainText('사아증권에서 면접 안내가 왔어요. 면접으로 바꾸고 12월 22일 14:00 일정을 넣을까요?')
  await expect(page.getByText('사람인의 메일이 어느 지원 것인지 모르겠어요. 골라 주세요.')).toBeVisible()
  await shot(page, `${info.project.name}-jobs`)
  await card.getByRole('button', { name: '메일 보기' }).click()
  const side = narrow ? page.getByRole('dialog', { name: '메일에서 읽은 것' }) : page.getByRole('complementary', { name: '메일에서 읽은 것' })
  await expect(side.getByText('반영하면')).toBeVisible()
  if (process.env.MAIL_SHOTS) await page.waitForTimeout(600)
  await shot(page, `${info.project.name}-detail`)
  await side.getByRole('button', { name: '둘 다 하기' }).click()
  await expect.poll(() => backend.mailCalls).toContainEqual({ call: 'POST /api/mail/suggestions/1/apply', body: { status: true, calendar: true } })
})

test('설정에서 읽기 전용 연결과 최근 처리 수를 본다', async ({ page, backend }, info) => {
  test.skip(info.project.name === 'mobile', '설정 대화상자는 데스크톱에 있다')
  backend.mailData = MAIL
  await page.goto('/')
  await page.getByRole('button', { name: '설정' }).click()
  const dialog = page.getByRole('dialog', { name: '설정' })
  await dialog.getByRole('button', { name: '연결' }).click()
  await expect(dialog.getByText('읽기 전용', { exact: true })).toBeVisible()
  await dialog.getByText('배운 규칙 2개').scrollIntoViewIfNeeded()
  await shot(page, 'desktop-settings')
})
