import { test, expect } from './fixtures'

// 구직 화면: 현황에서 지원 목록·상세로, 겹친 회사 막기, 동기화, 로그인 때만 보이는 브라우저, 대화에 붙는 화면 줄.

async function openJobs(page: import('@playwright/test').Page, narrow: boolean) {
  await page.goto('/')
  if (narrow) {
    await page.getByRole('button', { name: '메뉴 열기' }).click()
    await page.getByRole('navigation').getByRole('button', { name: '구직', exact: true }).click()
  } else {
    await page.getByRole('navigation', { name: '프로젝트' }).getByRole('button', { name: '구직' }).click()
  }
  await expect(page.getByRole('heading', { name: /Peter가 물어봐요/ })).toBeVisible()
}

/** 홈에서 후보 목록으로 간다. */
async function openCandidates(page: import('@playwright/test').Page, narrow: boolean) {
  await openJobs(page, narrow)
  await page.getByRole('button', { name: '후보 3곳' }).click()
}

async function syncNow(page: import('@playwright/test').Page) {
  await page.getByRole('button', { name: '더 보기' }).click()
  await page.getByRole('menuitem', { name: /지금 사이트와 맞추기/ }).click()
}

test('상태 숫자를 누르면 그 상태만 보이고 줄을 누르면 상세가 열린다', async ({ page, backend }, info) => {
  await openCandidates(page, info.project.name === 'mobile')
  await expect(page.getByRole('row', { name: /가나랩/ })).toContainText('D-2')
  await expect(page.getByRole('row', { name: /사아증권/ })).toHaveCount(0)
  await page.getByRole('row', { name: /가나랩/ }).click()
  const side = page.getByRole('complementary', { name: '가나랩 상세' })
  await expect(side.getByText('82')).toBeVisible()
  await side.getByLabel('상태').selectOption('hold')
  await expect.poll(() => backend.jobCalls).toContainEqual({ call: 'PATCH /api/jobs/applications/1', body: { status: 'hold' } })
})

test('같은 회사가 있으면 막고, 그래도 추가를 눌러야 넣는다', async ({ page, backend }, info) => {
  await openJobs(page, info.project.name === 'mobile')
  await page.getByRole('button', { name: '공고 추가' }).click()
  const dialog = page.getByRole('dialog', { name: '공고 추가' })
  await dialog.getByLabel('공고 주소').fill('https://www.wanted.co.kr/wd/1')
  await dialog.getByRole('button', { name: '추가', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('이미 있는 회사입니다: 카타연구원 · 리멤버 · 지원함')
  await dialog.getByRole('button', { name: '그래도 추가' }).click()
  await expect(dialog).toHaveCount(0)
  expect(backend.jobCalls.at(-1)?.body.force).toBe(true)
})

test('동기화하면 결과를 알리고, 로그인이 필요한 사이트만 브라우저를 연다', async ({ page, backend }, info) => {
  await openJobs(page, info.project.name === 'mobile')
  await syncNow(page)
  await expect(page.getByText('1곳에서 새 지원 1건, 바뀐 것 0건')).toBeVisible()
  await page.getByRole('button', { name: '로그인 열기' }).click()
  await expect(page.getByRole('complementary', { name: '원티드 로그인' })).toContainText('비밀번호를 저장하지 않고')
  expect(backend.jobCalls.map((item) => item.call)).toContain('POST /api/jobs/sites/wanted/login')
})

test('데스크톱 앱에서는 너비를 바꿔도 브라우저가 칸 안에 보인다', async ({ page }, info) => {
  test.skip(info.project.name === 'mobile', '앱 안의 브라우저는 데스크톱에만 있다')
  await page.route('**/api/devices', (route) => route.fulfill({ json: [{ id: 'browser', platform: 'browser', name: 'Browser' }] }))
  await page.route('**/api/browser', (route) => route.fulfill({ json: { running: true, windowed: false, embedded: true, url: 'https://example.com/', title: '' } }))
  await openJobs(page, false)
  await syncNow(page)
  // 앱이 받은 브라우저 자리를 적어 둔다. 치우라는 말은 null이다.
  await page.evaluate(() => {
    const app = window as unknown as { seat: unknown; __TAURI_INTERNALS__: unknown }
    app.__TAURI_INTERNALS__ = { invoke: async (_: string, args: { bounds: unknown }) => void (app.seat = args.bounds) }
  })
  await page.getByRole('button', { name: '로그인 열기' }).click()
  const seat = () => page.evaluate(() => (window as unknown as { seat: { width: number } | null }).seat?.width ?? 0)
  await expect.poll(seat).toBeGreaterThan(500)
  const before = await seat()
  const box = (await page.getByRole('separator', { name: '브라우저 너비 조절' }).boundingBox())!
  await page.mouse.move(box.x + 4, box.y + 300)
  await page.mouse.down()
  await page.mouse.move(box.x - 46, box.y + 300, { steps: 4 })
  await page.mouse.up()
  await expect.poll(seat).toBe(before + 50)
  // 대화를 열어도 브라우저가 그대로 보이고, 하나를 닫아도 다른 하나는 남는다.
  await page.getByRole('button', { name: '구직 대화' }).click()
  const talk = page.getByRole('complementary', { name: '구직 대화' })
  const browser = page.getByRole('complementary', { name: '원티드 로그인' })
  await expect(talk).toBeVisible()
  await expect.poll(seat).toBeGreaterThan(500)
  const [left, right] = [(await browser.boundingBox())!, (await talk.boundingBox())!]
  expect(left.x + left.width).toBeLessThanOrEqual(right.x + 1)
  await page.screenshot({ path: test.info().outputPath('both.png') })
  await page.setViewportSize({ width: 2560, height: 1390 })
  await expect(page.getByRole('heading', { name: /Peter가 물어봐요/ })).toBeVisible()
  await expect.poll(seat).toBeGreaterThan(700)
  await page.screenshot({ path: test.info().outputPath('wide.png') })
  await talk.getByRole('button', { name: '닫기' }).click()
  await expect(talk).toHaveCount(0)
  await expect(browser).toBeVisible()
})

test('상세·브라우저·대화를 함께 열고 저마다 닫는다', async ({ page }, info) => {
  const narrow = info.project.name === 'mobile'
  if (!narrow) await page.setViewportSize({ width: 2560, height: 1390 })
  await openCandidates(page, narrow)
  await page.getByRole('row', { name: /가나랩/ }).click()
  const detail = page.getByRole('complementary', { name: '가나랩 상세' })
  const browser = page.getByRole('complementary', { name: '가나랩 지원 화면' })
  const talk = page.getByRole('complementary', { name: '구직 대화' })
  await detail.getByRole('button', { name: '지원 화면 열기' }).click()
  await expect(browser).toBeVisible()
  if (narrow) {
    // 휴대폰은 한 번에 하나만 열고 뒤로 가기로 닫는다.
    await expect(detail).toHaveCount(0)
    await page.goBack()
    await expect(browser).toHaveCount(0)
    return
  }
  await page.getByRole('button', { name: '구직 대화' }).click()
  const list = page.getByRole('group', { name: '상태' })
  await expect(list).toBeVisible()
  const inOrder = async () => {
    const boxes = await Promise.all([browser, detail, talk].map(async (pane) => (await pane.boundingBox())!))
    const width = page.viewportSize()!.width
    expect(boxes[0].x + boxes[0].width).toBeLessThanOrEqual(boxes[1].x + 1)
    expect(boxes[1].x + boxes[1].width).toBeLessThanOrEqual(boxes[2].x + 1)
    expect(boxes[2].x + boxes[2].width).toBeLessThanOrEqual(width + 1)
  }
  await inOrder()
  await page.screenshot({ path: info.outputPath('three-wide.png') })
  // 창이 좁아지면 목록만 감추고, 칸을 닫으면 돌아온다.
  await page.setViewportSize({ width: 1440, height: 900 })
  await expect(list).toBeHidden()
  await inOrder()
  await page.screenshot({ path: info.outputPath('three-narrow.png') })
  await browser.getByRole('button', { name: '닫기' }).click()
  await talk.getByRole('button', { name: '닫기' }).click()
  await expect(detail).toBeVisible()
  await expect(list).toBeVisible()
})

test('지원 화면은 빈 칸만 채우고 제출은 사람에게 맡긴다', async ({ page }, info) => {
  await openCandidates(page, info.project.name === 'mobile')
  await page.getByRole('row', { name: /가나랩/ }).click()
  await page.getByRole('complementary', { name: '가나랩 상세' }).getByRole('button', { name: '지원 화면 열기' }).click()
  const side = page.getByRole('complementary', { name: '가나랩 지원 화면' })
  await side.getByRole('button', { name: '빈 칸 채우기' }).click()
  await expect(side.getByRole('status')).toHaveText('이름, 이메일 채움 · 직접 쓸 칸: 지원 동기 · 확인할 체크박스 2개')
})

test('고른 공고를 대화에 붙여 보낸다', async ({ page, backend }, info) => {
  await openCandidates(page, info.project.name === 'mobile')
  await page.getByRole('row', { name: /다라소프트/ }).click()
  await page.getByRole('button', { name: '이력서와 견주기' }).click()
  await expect.poll(() => backend.sent.length).toBe(1)
  expect(backend.sent[0].text).toMatch(/^\[화면: 구직 전체 지원, 고른 것: #2 후보 <다라소프트>\]\n/)
  await expect(page.getByRole('complementary', { name: '구직 대화' })).not.toContainText('[화면:')
})

test('오른쪽 칸 너비를 끌어 바꾸면 기억하고, 두 번 누르면 원래대로 돌아간다', async ({ page }, info) => {
  test.skip(info.project.name === 'mobile', '휴대폰은 전체 화면이다')
  await openCandidates(page, false)
  await page.getByRole('row', { name: /가나랩/ }).click()
  const side = page.getByRole('complementary', { name: '가나랩 상세' })
  const width = async () => Math.round((await side.boundingBox())!.width)
  const grip = page.getByRole('separator', { name: '상세 너비 조절' })
  expect(await width()).toBe(430)
  const box = (await grip.boundingBox())!
  await page.mouse.move(box.x + 4, 400)
  await page.mouse.down()
  await page.mouse.move(box.x - 96, 400)
  await page.mouse.up()
  expect(await width()).toBe(530)
  await side.getByRole('button', { name: '닫기' }).click()
  await page.getByRole('button', { name: '구직 대화' }).click()
  expect(Math.round((await page.getByRole('complementary', { name: '구직 대화' }).boundingBox())!.width)).toBe(530)
  await page.getByRole('separator', { name: '구직 대화 너비 조절' }).dblclick()
  expect(Math.round((await page.getByRole('complementary', { name: '구직 대화' }).boundingBox())!.width)).toBe(430)
})

test('이력서 탭에서 사이트에 올린 버전을 적는다', async ({ page, backend }, info) => {
  await openJobs(page, info.project.name === 'mobile')
  await page.getByRole('button', { name: '더 보기' }).click()
  await page.getByRole('menuitem', { name: '이력서' }).click()
  await expect(page.getByText('결과가 0건이라 아직 비교하지 않습니다.')).toBeVisible()
  await page.getByLabel('잡코리아에 올린 버전').selectOption({ label: 'Fullstack 12/10' })
  await expect.poll(() => backend.jobCalls).toContainEqual({ call: 'PUT /api/jobs/sites/jobkorea/resume', body: { resume: 1 } })
})

test('홈에서 Peter가 묻는 것에 버튼으로 답하고, Peter가 한 일을 되돌린다', async ({ page, backend }, info) => {
  await openJobs(page, info.project.name === 'mobile')
  const card = page.getByRole('article', { name: 'Peter의 질문' })
  await expect(card).toContainText('원티드 로그인이 풀렸어요')
  await expect(page.getByRole('heading', { name: /Peter가 물어봐요/ })).toContainText('3개 남음')
  await card.getByRole('button', { name: '나중에' }).click()
  await expect.poll(() => backend.jobCalls).toContainEqual({ call: 'POST /api/jobs/asks/login%3Awanted', body: { choice: 'later' } })
  await expect(page.getByText('확인 전')).toHaveCount(0)
  await expect(page.getByText('자차모빌리티가 11일째 답이 없어요')).toBeVisible()
  const done = page.getByRole('listitem').filter({ hasText: '지원함 → 탈락' })
  await expect(done).toContainText('지원함 → 탈락')
  await done.getByRole('button', { name: '되돌리기' }).click()
  await expect.poll(() => backend.jobCalls.map((item) => item.call)).toContain('POST /api/jobs/applications/6/undo')
  await expect(page.getByRole('button', { name: /곧 사이트와 맞춰요|에 맞춤|못 맞췄어요/ }).or(page.getByText(/에 맞춤|못 맞췄어요/))).toBeVisible()
})

test('구직 첫 화면을 캡처한다', async ({ page }, info) => {
  await page.goto('/#jobs')
  await expect(page.getByRole('heading', { name: '구직', level: 1 })).toBeVisible()
  await page.evaluate(() => document.fonts.ready)
  const dir = process.env.PETER_CAPTURE_DIR
  if (dir) await page.screenshot({ path: `${dir}/peter-jobs-${info.project.name}.png`, animations: 'disabled', caret: 'hide', scale: 'css' })
})
