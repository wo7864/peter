import { sessionFromUrl } from '../workspace/openSession'

const STARTED_KEY = 'peter.started'

/** 앱을 새로 열면 Peter 탭에서 시작한다. 주소가 다른 화면을 가리키거나 새로 고침이면 그대로 둔다. */
export function startAtPeter(): void {
  try {
    if (sessionStorage.getItem(STARTED_KEY)) return
    sessionStorage.setItem(STARTED_KEY, '1')
  } catch {
    return
  }
  const { hash, href, pathname, search } = window.location
  if (hash || sessionFromUrl(href)) return
  window.history.replaceState(null, '', `${pathname}${search}#peter`)
}
