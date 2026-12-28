import { test, expect, openBrief, peterAction } from './fixtures'
import { NOW } from './mock'
import type { Goal, Goals } from '../src/features/brief/goals'

const date = '2026-12-14'
const goal: Goal = {
  id: 1, title: '겨울 걷기', category: '운동', next: '10분 걷기', due: '2026-12-30',
  created_at: NOW, finished_at: null, deferred_on: null, steps: 0, target: null, history: [],
}

function list(revision: number, goals: Goal[], focus: number | null = 1, pinned = false): Goals {
  return { date, revision, goals, focus, pinned, undo: null }
}

test('Peter에서 목표를 추가하고 행동을 기록한 뒤 완료·재개·삭제한다', async ({ page, backend }) => {
  const advanced = { ...goal, next: '15분 걷기', steps: 1, history: [{ at: NOW, text: goal.next }] }
  const done = { ...advanced, finished_at: NOW, next: '', steps: 2, history: [{ at: NOW, text: advanced.next }, ...advanced.history] }
  backend.goalReplies = [list(1, [goal]), list(2, [advanced]), list(3, [done], null),
    list(4, [{ ...done, next: '20분 걷기', finished_at: null }]), list(5, [], null)]
  await page.goto('/#peter')
  await peterAction(page, '목표 관리')
  await expect(page).toHaveURL(/#peter\/goals$/)
  await page.getByRole('button', { name: '목표 추가' }).click()
  const dialog = page.getByRole('dialog')
  const save = dialog.getByRole('button', { name: '저장' })
  await expect(save).toBeDisabled()
  await dialog.getByLabel('목표', { exact: true }).fill(goal.title)
  await dialog.getByLabel('다음 행동', { exact: true }).fill(goal.next)
  await dialog.getByLabel('분야 (선택)').fill(goal.category)
  await dialog.getByLabel('목표일 (선택)').fill(goal.due!)
  await save.click()
  const card = page.getByRole('article', { name: goal.title })
  await expect(card.getByText(goal.next)).toBeVisible()
  expect(backend.goalCalls[0]).toEqual({ date, revision: 0, change: {
    action: 'create', title: goal.title, category: goal.category, next: goal.next, due: goal.due, target: null,
  } })
  await card.getByText('행동 완료').click()
  await dialog.getByLabel('다음 행동', { exact: true }).fill(advanced.next)
  await dialog.getByText('완료 기록').click()
  await card.getByText('행동 기록 1건').click()
  await expect(card.getByText(goal.next)).toBeVisible()
  await card.getByText('행동 완료').click()
  await dialog.getByLabel('목표까지 달성했어요').check()
  await dialog.getByText('목표 완료').click()
  await page.getByText('완료한 목표 1개').click()
  await card.getByText('다시 시작').click()
  await dialog.getByLabel('다음 행동', { exact: true }).fill('20분 걷기')
  await dialog.getByRole('button', { name: '다시 시작' }).click()
  await expect(card.getByText('20분 걷기')).toBeVisible()
  await card.getByText('삭제').click()
  await dialog.getByText('취소').click()
  await expect(card).toBeVisible()
  await card.getByText('삭제').click()
  await dialog.getByText('삭제하기').click()
  await expect(card).toHaveCount(0)
  expect(backend.goalCalls.slice(1).map((value) => value.change)).toEqual([
    { action: 'advance', id: 1, next: advanced.next, defer: false },
    { action: 'finish', id: 1 }, { action: 'reopen', id: 1, next: '20분 걷기' }, { action: 'delete', id: 1 },
  ])
  expect(backend.sent).toEqual([])
})

test('한 가지 행동만 홈에 표시하고 우선순위와 내일 반복을 저장한다', async ({ page, backend }) => {
  const second = { ...goal, id: 2, title: '지원서', next: '공고 고르기' }
  backend.goal = { ...goal, pinned: false }
  backend.goals = list(2, [goal, second])
  backend.goalReplies = [list(3, [goal, second], 2, true),
    list(4, [goal, { ...second, deferred_on: date }]),
    list(5, [{ ...goal, deferred_on: date, steps: 1, history: [{ at: NOW, text: goal.next }] }, { ...second, deferred_on: date }], null)]
  await page.goto('/#peter')
  await expect(page.getByText(second.next)).toHaveCount(0)
  await (await openBrief(page)).getByRole('button', { name: new RegExp(goal.title) }).click()
  const other = page.getByRole('article', { name: second.title })
  await other.getByText('오늘 먼저').click()
  await other.getByText('내일로').click()
  await expect(other.getByText('내일부터')).toBeVisible()
  await page.getByRole('article', { name: goal.title }).getByText('행동 완료').click()
  await page.getByLabel('내일 같은 행동 반복하기').check()
  await page.getByRole('button', { name: '완료 기록' }).click()
  await expect(page.getByText('오늘은 여기까지예요.')).toBeVisible()
  expect(backend.goalCalls.map((value) => value.change)).toEqual([
    { action: 'pin', id: 2 }, { action: 'defer', id: 2 }, { action: 'advance', id: 1, next: goal.next, defer: true },
  ])
})

test('다른 기기의 수정과 충돌하면 초안을 보존하고 확인 전까지 덮어쓰지 않는다', async ({ page, backend }) => {
  backend.goals = list(1, [goal])
  await page.goto('/#peter/goals')
  await page.getByText('수정', { exact: true }).click()
  const dialog = page.getByRole('dialog')
  const next = dialog.getByLabel('다음 행동', { exact: true })
  await next.fill('집 앞에서 걷기')
  const remote = { ...goal, next: '공원에서 걷기', category: '건강', due: null, title: '매일 걷기', target: 20 }
  backend.goals = list(2, [remote])
  const save = dialog.getByRole('button', { name: '저장' })
  await save.click()
  await expect(dialog.getByText(/공원에서 걷기/)).toBeVisible()
  await expect(next).toHaveValue('집 앞에서 걷기')
  await expect(save).toBeDisabled()
  await dialog.getByText('확인했어요. 내 입력으로 계속').click()
  await expect(dialog.getByRole('alert')).toHaveCount(0)
  await expect(dialog.getByLabel('목표', { exact: true })).toHaveValue(remote.title)
  await expect(dialog.getByLabel('분야 (선택)')).toHaveValue(remote.category)
  await expect(dialog.getByLabel('목표일 (선택)')).toHaveValue('')
  await expect(dialog.getByLabel('목표 횟수 (선택)')).toHaveValue('20')
  backend.goalReplies.push(list(3, [{ ...remote, next: '집 앞에서 걷기' }]))
  await save.click()
  await expect(dialog).toHaveCount(0)
  expect(backend.goalCalls.map((item) => item.revision)).toEqual([1, 2])
  expect(backend.goalCalls[1].change).toEqual({
    action: 'edit', id: goal.id, title: remote.title, category: remote.category, due: null, target: 20, next: '집 앞에서 걷기',
  })
})

test('횟수를 검증하고 목표만 완료한 뒤 새로고침해도 취소할 수 있다', async ({ page, backend }) => {
  const counted = { ...goal, target: 2, steps: 2, history: [{ at: NOW, text: '저녁 산책' }, { at: NOW, text: '아침 산책' }] }
  const closed = { ...counted, next: '', finished_at: NOW }
  backend.goals = list(3, [{ ...counted, target: null }])
  backend.goalReplies = [list(4, [counted]), { ...list(5, [closed], null), undo: 1 }, list(6, [counted])]
  await page.goto('/#peter/goals')
  await page.getByText('수정', { exact: true }).click()
  const count = page.getByLabel('목표 횟수 (선택)')
  const save = page.getByRole('button', { name: '저장', exact: true })
  for (const invalid of ['0', '1.2', '10000', '-1', '1e2']) {
    await count.fill(invalid)
    await expect(count).toHaveAttribute('aria-invalid', 'true')
    await expect(save).toBeDisabled()
  }
  await count.fill('2')
  await save.click()
  await expect(page.getByRole('progressbar')).toHaveJSProperty('value', 2)
  await expect(page.getByText('목표 횟수 달성')).toBeVisible()
  await page.getByText('행동 완료', { exact: true }).click()
  await page.getByLabel('행동 기록 없이 목표만 완료').check()
  await expect(page.getByText('완료 횟수는 2회로 유지돼요.')).toBeVisible()
  await page.getByRole('button', { name: '목표 완료', exact: true }).click()
  const undo = page.getByRole('button', { name: '완료 취소' })
  await expect(undo).toBeVisible()
  await page.reload()
  await undo.click()
  await expect(undo).toHaveCount(0)
  await expect(page.getByText(goal.next)).toBeVisible()
  await expect(page.getByText('행동 기록 2건')).toBeVisible()
  expect(backend.goalCalls[0].change).toMatchObject({ action: 'edit', target: 2 })
  expect(backend.goalCalls.slice(1).map((item) => item.change)).toEqual([
    { action: 'complete', id: 1 }, { action: 'undo', id: 1 },
  ])
})

test('초안을 실수로 닫아도 계속 쓸 수 있고 명시적으로 버리면 저장하지 않는다', async ({ page, backend }) => {
  await page.goto('/#peter/goals')
  await page.getByRole('button', { name: '목표 추가' }).click()
  const title = page.getByRole('textbox', { name: '목표', exact: true })
  await title.fill('내일 아침 산책')
  await page.keyboard.press('Escape')
  const resume = page.getByRole('button', { name: '계속 작성' })
  await expect(resume).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(title).toHaveValue('내일 아침 산책')
  await expect(title).toBeFocused()
  await page.mouse.click(4, 4)
  await expect(resume).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(title).toHaveValue('내일 아침 산책')
  await page.getByRole('button', { name: '취소', exact: true }).click()
  await page.getByRole('button', { name: '입력 버리기' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await page.getByRole('button', { name: '목표 추가' }).click()
  await expect(title).toHaveValue('')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
  expect(backend.goalCalls).toHaveLength(0)
})

test('목표 편집 중 탭은 대화상자 안에서 이동하며 한글 조합 취소는 창을 닫지 않는다', async ({ page, backend }) => {
  backend.goals = list(1, [goal])
  await page.goto('/#peter/goals')
  const edit = page.getByRole('button', { name: '수정', exact: true })
  await edit.click()
  const dialog = page.getByRole('dialog')
  const close = dialog.getByRole('button', { name: '닫기' })
  const save = dialog.getByRole('button', { name: '저장' })
  await close.focus()
  await page.keyboard.press('Shift+Tab')
  await expect(save).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(close).toBeFocused()
  await page.keyboard.press('Tab')
  const title = dialog.getByRole('textbox', { name: '목표', exact: true })
  await expect(title).toBeFocused()
  await title.dispatchEvent('keydown', { key: 'Escape', isComposing: true })
  await expect(title).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(edit).toBeFocused()
})

test('저장 중에는 초안을 잠그고 실패하면 입력한 값 그대로 다시 시도한다', async ({ page, backend }) => {
  backend.goals = list(1, [goal])
  let release!: () => void
  const gate = new Promise<void>((resolve) => { release = resolve })
  let pending = true
  await page.route('**/api/brief/goals', async (route) => {
    if (!pending || route.request().method() !== 'POST') return route.fallback()
    pending = false
    await gate
    return route.fulfill({ status: 503, body: '잠시 후 다시 시도해 주세요.' })
  })
  await page.goto('/#peter/goals')
  await page.getByRole('button', { name: '수정', exact: true }).click()
  const dialog = page.getByRole('dialog')
  const field = dialog.getByLabel('다음 행동', { exact: true })
  await field.fill('아침 10분 산책')
  const save = dialog.getByRole('button', { name: '저장', exact: true })
  await save.click()
  try {
    await expect(field).toBeDisabled()
    await page.keyboard.press('Escape')
    await expect(dialog).toBeVisible()
    await expect(dialog.getByText('저장 중…')).toBeDisabled()
  } finally {
    release()
  }
  await expect(dialog.getByRole('alert')).toContainText('잠시 후 다시 시도')
  await expect(field).toHaveValue('아침 10분 산책')
  await expect(field).toBeEnabled()
  backend.goalReplies.push(list(2, [{ ...goal, next: '아침 10분 산책' }]))
  await save.click()
  await expect(dialog).toHaveCount(0)
  await expect(page.getByText('아침 10분 산책')).toBeVisible()
  expect(backend.goalCalls).toHaveLength(1)
})

test('작은 화면에서 저장 충돌 시 바뀐 항목과 지워진 값만 바로 보여 준다', async ({ page, backend }) => {
  await page.setViewportSize({ width: 320, height: 480 })
  backend.goals = list(1, [goal])
  await page.goto('/#peter/goals')
  await page.getByRole('button', { name: '수정', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('목표', { exact: true }).fill('내 목표')
  backend.goals = list(2, [{ ...goal, due: null, category: '생활' }])
  await dialog.getByRole('button', { name: '저장' }).click()
  const notice = dialog.getByRole('alert')
  await expect(notice).toBeInViewport({ ratio: 0.8 })
  await expect(notice).toContainText('분야')
  await expect(notice).toContainText('생활')
  await expect(notice).toContainText('목표일')
  await expect(notice).toContainText('없음')
  await expect(notice).not.toContainText(goal.next)
  await notice.getByRole('button', { name: '확인했어요. 내 입력으로 계속' }).click()
  await expect(dialog.getByLabel('목표', { exact: true })).toHaveValue('내 목표')
  await expect(dialog.getByLabel('목표일 (선택)')).toHaveValue('')
})

test('목표를 검색하면 완료한 목표도 찾을 수 있고 오늘의 우선순위는 바뀌지 않는다', async ({ page, backend }) => {
  const done = { ...goal, id: 2, title: 'API 문서 정리', category: '업무', next: '', finished_at: NOW }
  const later = { ...goal, id: 3, title: '영어 회화', category: '공부', next: '책 읽기', deferred_on: date }
  backend.goals = list(3, [goal, done, later], 1, true)
  await page.goto('/#peter/goals')
  await page.getByRole('button', { name: '목표 검색' }).click()
  const search = page.getByRole('searchbox', { name: '목표 검색' })
  await expect(search).toBeFocused()
  await search.fill('  api  ')
  await expect(page.getByRole('article', { name: done.title })).toBeVisible()
  await expect(page.getByRole('button', { name: '다시 시작' })).toBeVisible()
  await expect(page.getByRole('article')).toHaveCount(1)
  await search.fill('공부')
  await expect(page.getByText('영어 회화')).toBeVisible()
  await search.fill('책 읽기')
  await expect(page.getByText('영어 회화')).toBeVisible()
  await search.fill('없는 제목')
  await expect(page.getByText('검색 결과가 없어요.')).toBeVisible()
  await page.getByRole('button', { name: '검색 닫기' }).click()
  await expect(search).toHaveCount(0)
  await expect(page.getByRole('article', { name: goal.title }).getByText('오늘 먼저')).toBeVisible()
  await expect(page.getByRole('article', { name: done.title })).toBeHidden()
  expect(backend.goalCalls).toHaveLength(0)
  expect(backend.sent).toHaveLength(0)
})

test('검색 중 추가를 취소하면 검색어를 유지하고 저장하면 새 목표를 보여 준다', async ({ page, backend }) => {
  const items = Array.from({ length: 10 }, (_, index) => ({ ...goal, id: index + 1, title: `훈련 ${index + 1}` }))
  backend.goals = list(10, items)
  backend.goalReplies.push(list(11, [...items, { ...goal, id: 11 }]))
  await page.goto('/#peter/goals')
  await page.getByRole('button', { name: '목표 검색' }).click()
  const search = page.getByRole('searchbox')
  await search.fill('훈련 5')
  const add = page.getByRole('button', { name: '목표 추가' })
  await add.click()
  await page.keyboard.press('Escape')
  await expect(search).toHaveValue('훈련 5')
  await add.click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('목표', { exact: true }).fill(goal.title)
  await dialog.getByLabel('다음 행동', { exact: true }).fill(goal.next)
  await dialog.getByRole('button', { name: '저장' }).click()
  await expect(search).toHaveCount(0)
  await expect(page.getByRole('article', { name: goal.title })).toBeInViewport()
})

test('100개 보관 중에는 추가를 막고 검색한 목표를 삭제하면 한도를 해제한다', async ({ page, backend }) => {
  const items = Array.from({ length: 100 }, (_, index) => ({
    ...goal, id: index + 1, title: `걷기 ${index + 1}일 차`, finished_at: index > 49 ? NOW : null,
  }))
  backend.goals = list(100, items)
  backend.goalReplies.push(list(101, items.slice(0, -1)))
  await page.goto('/#peter/goals')
  const add = page.getByRole('button', { name: '목표 추가' })
  await expect(add).toBeDisabled()
  await expect(page.getByText(/목표를 100개 보관/)).toBeVisible()
  await page.getByRole('button', { name: '목표 검색' }).click()
  await page.getByRole('searchbox').fill('100일 차')
  await expect(page.getByRole('article')).toHaveCount(1)
  await page.getByRole('button', { name: '삭제', exact: true }).click()
  await page.getByRole('button', { name: '삭제하기' }).click()
  await expect(add).toBeEnabled()
  await expect(page.getByText(/목표를 100개 보관/)).toHaveCount(0)
  expect(backend.goalCalls[0].change).toEqual({ action: 'delete', id: 100 })
})

test('자정이 지나면 새 날짜를 확인하고 다른 기기에서 완료한 행동을 다시 기록하지 않는다', async ({ page, backend }) => {
  backend.goals = list(1, [goal], 1, true)
  await page.goto('/#peter/goals')
  await page.getByRole('button', { name: '행동 완료' }).click()
  const dialog = page.getByRole('dialog')
  const field = dialog.getByLabel('다음 행동', { exact: true })
  await field.fill('내일 15분 산책')
  backend.goals = { ...list(1, [goal]), date: '2026-12-15' }
  await page.clock.fastForward(31_000)
  await expect(dialog.getByText('날짜가 바뀌었어요.')).toBeVisible()
  await dialog.getByRole('button', { name: '최신 목록으로 계속' }).click()
  await expect(field).toHaveValue('내일 15분 산책')
  const save = dialog.getByRole('button', { name: '완료 기록' })
  await expect(save).toBeEnabled()
  backend.goals = { ...list(2, [{ ...goal, steps: 1, history: [{ at: NOW, text: goal.next }] }]), date: '2026-12-15' }
  await page.clock.fastForward(31_000)
  await expect(save).toBeDisabled()
  await expect(dialog.getByText(/목록에서 다시 확인/)).toBeVisible()
  await expect(field).toHaveValue('내일 15분 산책')
  await field.press('Enter')
  expect(backend.goalCalls).toHaveLength(0)
})

test('좁은 화면에서도 긴 목표와 입력창이 가로로 넘치지 않는다', async ({ page, backend }) => {
  await page.setViewportSize({ width: 320, height: 640 })
  backend.goals = list(1, [{ ...goal, title: 'a'.repeat(80), next: '나'.repeat(160), category: 'B'.repeat(20) }])
  await page.goto('/#peter/goals')
  const card = page.getByRole('article')
  await expect(card).toBeVisible()
  expect(await card.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
  await card.getByText('수정').click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  expect(await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
})
