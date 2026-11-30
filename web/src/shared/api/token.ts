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
    try {
      sessionStorage.setItem(STORAGE_KEY, token)
    } catch {
      // 저장소를 쓸 수 없으면 이번 페이지 동안만 사용한다.
    }
    return token
  }
  try {
    return sessionStorage.getItem(STORAGE_KEY)
  } catch {
    return null
  }
}

/** 세션 저장소의 토큰을 지운다(서버가 다시 켜져 토큰이 바뀌었을 때). */
export function clearToken(): void {
  try {
    sessionStorage.removeItem(STORAGE_KEY)
  } catch {
    // 저장소를 쓸 수 없으면 지울 것도 없다.
  }
}

/**
 * 주소에 토큰이 없을 때 서버에서 받는다. 서버는 등록된 웹 주소의 `Origin`이 붙은 요청에만 준다
 * (브라우저는 같은 출처 POST에 `Origin`을 붙인다). 받지 못하면 `null`.
 */
export async function requestToken(): Promise<string | null> {
  try {
    const response = await fetch('/api/token', { method: 'POST' })
    if (!response.ok) return null
    const { token } = (await response.json()) as { token?: string }
    if (!token) return null
    try {
      sessionStorage.setItem(STORAGE_KEY, token)
    } catch {
      // 저장소를 쓸 수 없으면 이번 페이지 동안만 사용한다.
    }
    return token
  } catch {
    return null
  }
}
