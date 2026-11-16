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
