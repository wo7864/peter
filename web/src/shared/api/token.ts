import { apiUrl } from '../platform/server'
import { getSessionItem, removeSessionItem, setSessionItem } from '../platform/storage'

const STORAGE_KEY = 'agent.token'
const HASH_PREFIX = '#token='

/**
 * 서버가 콘솔에 출력한 `/#token=...` URL에서 토큰을 읽어 세션 저장소에 보관하고,
 * 주소창에서는 지운다. 새로고침하면 세션 저장소의 값을 쓴다.
 */
export function loadToken(): string | null {
  const { hash, pathname, search } = window.location
  if (hash.startsWith(HASH_PREFIX)) {
    const token = decodeURIComponent(hash.slice(HASH_PREFIX.length))
    window.history.replaceState(null, '', pathname + search)
    setSessionItem(STORAGE_KEY, token)
    return token
  }
  return getSessionItem(STORAGE_KEY)
}

/** 세션 저장소에 토큰을 보관한다(Tauri 내장 서버에서 직접 받은 경우 등). */
export function saveToken(token: string): void {
  setSessionItem(STORAGE_KEY, token)
}

/** 세션 저장소의 토큰을 지운다(서버가 다시 켜져 토큰이 바뀌었을 때). */
export function clearToken(): void {
  removeSessionItem(STORAGE_KEY)
}

/**
 * 주소에 토큰이 없을 때 서버에서 받는다. 서버는 등록된 웹/Tauri 주소의 `Origin`이 붙은 요청에만 준다
 * (브라우저는 같은 출처 POST에 `Origin`을 붙인다). 받지 못하면 `null`.
 */
export async function requestToken(): Promise<string | null> {
  try {
    const response = await fetch(apiUrl('/api/token'), { method: 'POST' })
    if (!response.ok) return null
    const { token } = (await response.json()) as { token?: string }
    if (!token) return null
    setSessionItem(STORAGE_KEY, token)
    return token
  } catch {
    return null
  }
}
