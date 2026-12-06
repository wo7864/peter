/**
 * 클라이언트 저장소 어댑터 경계.
 * 현재는 브라우저 Web Storage를 쓰고, 향후 모바일·보안 저장소(`tauri-plugin-store` 등)로 교체할 수 있게 분리한다.
 */

export function getSessionItem(key: string): string | null {
  try {
    return sessionStorage.getItem(key)
  } catch {
    return null
  }
}

export function setSessionItem(key: string, value: string): void {
  try {
    sessionStorage.setItem(key, value)
  } catch {
    // 저장소를 쓸 수 없는 환경에서는 메모리 상태만 유지한다.
  }
}

export function removeSessionItem(key: string): void {
  try {
    sessionStorage.removeItem(key)
  } catch {
    // 저장소를 쓸 수 없으면 지울 것도 없다.
  }
}

export function getPersistentItem(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

export function setPersistentItem(key: string, value: string): void {
  try {
    localStorage.setItem(key, value)
  } catch {
    // 저장소를 쓸 수 없는 환경에서는 무시한다.
  }
}

export function removePersistentItem(key: string): void {
  try {
    localStorage.removeItem(key)
  } catch {
    // 저장소를 쓸 수 없으면 지울 것도 없다.
  }
}
