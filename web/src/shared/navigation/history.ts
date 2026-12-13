/**
 * 해시 주소 기록 관리(휴대폰 화면 단계 이동).
 * - 하위 화면으로 들어갈 때만 기록을 쌓고 표시를 남긴다(`pushHash`). 그 기록 바로 앞은 들어오기 전 화면이다.
 * - 뒤로(`goBack`): 표시가 있으면 `history.back()`, 없으면(알림으로 바로 연 상세, 탭 전환으로 온 화면) 부모로 바꿔 쓴다.
 * - 탭 전환은 표시를 지우고 바꿔 쓴다(`switchHash`). 다른 탭에서 쌓인 기록으로 뒤로 가지 않게 한다.
 * `pushState`/`replaceState`는 `hashchange`를 내지 않으므로 직접 보내 기존 구독자가 그대로 따라오게 한다.
 */

interface EntryState {
  peterPushed?: boolean
}

/** 해시(`#...` 또는 빈 문자열)를 붙인 같은 문서 주소. */
function urlOf(hash: string): string {
  const { pathname, search } = window.location
  return pathname + search + hash
}

function notify(): void {
  window.dispatchEvent(new HashChangeEvent('hashchange'))
}

/** 앱이 스스로 옮긴 이동인지. Safari의 뒤로 제스처는 제 움직임이 있어 앱이 또 움직이지 않게 구분한다. */
let ownAt = 0
/** `history.back()`은 조금 뒤에 주소를 바꾸므로 이만큼은 앱이 옮긴 것으로 본다(ms). */
const OWN_MS = 500

/** 앱 안에서 화면을 옮긴다고 알린다. */
export function markOwnNavigation(): void {
  ownAt = performance.now()
}

/** 앱이 옮긴 이동이면 `true`. 한 번 읽으면 지운다. */
export function takeOwnNavigation(): boolean {
  const value = ownAt > 0 && performance.now() - ownAt < OWN_MS
  ownAt = 0
  return value
}

/** 하위 화면으로 들어간다. */
export function pushHash(hash: string): void {
  if (hash === window.location.hash) return
  const state: EntryState = { peterPushed: true }
  markOwnNavigation()
  window.history.pushState(state, '', urlOf(hash))
  notify()
}

/** 기록을 쌓지 않고 주소만 바꾼다(날짜·보기 이동). 지금 기록의 표시는 그대로 둔다. */
export function replaceHash(hash: string): void {
  if (hash === window.location.hash) return
  window.history.replaceState(window.history.state, '', urlOf(hash))
  notify()
}

/** 다른 탭으로 옮긴다. 기록을 쌓지 않고, 뒤로 가기 표시도 지운다. */
export function switchHash(hash: string): void {
  markOwnNavigation()
  window.history.replaceState(null, '', urlOf(hash))
  notify()
}

/** 부모 화면으로 돌아간다. */
export function goBack(parent: string): void {
  const state = window.history.state as EntryState | null
  markOwnNavigation()
  if (state?.peterPushed) window.history.back()
  else switchHash(parent)
}
