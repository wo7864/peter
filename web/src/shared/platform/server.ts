import { invoke } from '@tauri-apps/api/core'
import { isTauri } from './runtime'
import { getPersistentItem, removePersistentItem, setPersistentItem } from './storage'

const SERVER_URL_KEY = 'peter.serverUrl'

export type ServerConnectionMode = 'web' | 'embedded' | 'attached' | 'external'

export interface ServerConnection {
  /** 비어 있으면 현재 출처의 상대 경로(`/api/...`)를 사용한다(웹 브라우저 기본). */
  url: string
  /** Tauri 내장·연결 서버가 즉시 제공한 토큰. 없으면 기존 `/api/token` 절차로 받는다. */
  token: string | null
  mode: ServerConnectionMode
}

let currentServerUrl = ''
let currentMode: ServerConnectionMode = 'web'

export function normalizeServerUrl(url: string): string {
  return url.trim().replace(/\/+$/, '')
}

export function getServerUrl(): string {
  return currentServerUrl
}

export function getServerMode(): ServerConnectionMode {
  return currentMode
}

export function setServerUrl(url: string): void {
  const normalized = normalizeServerUrl(url)
  currentServerUrl = normalized
  if (normalized) setPersistentItem(SERVER_URL_KEY, normalized)
  else removePersistentItem(SERVER_URL_KEY)
}

/** REST API 경로(`/api/...`)를 현재 서버 주소에 맞게 완성한다. */
export function apiUrl(path: string, baseUrl: string = currentServerUrl): string {
  const normalizedPath = path.startsWith('/') ? path : `/${path}`
  const base = normalizeServerUrl(baseUrl)
  return base ? `${base}${normalizedPath}` : normalizedPath
}

/** WebSocket 경로(`/ws/...`)를 현재 서버 주소에 맞게 `ws://` 또는 `wss://` URL로 만든다. */
export function wsUrl(path: string, baseUrl: string = currentServerUrl): string {
  const normalizedPath = path.startsWith('/') ? path : `/${path}`
  const base = normalizeServerUrl(baseUrl)
  if (base) {
    const parsed = new URL(base)
    const scheme = parsed.protocol === 'https:' ? 'wss:' : 'ws:'
    return `${scheme}//${parsed.host}${normalizedPath}`
  }
  const scheme = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
  return `${scheme}//${window.location.host}${normalizedPath}`
}

/**
 * 실행 환경에 맞는 서버 연결 정보를 초기화한다.
 * - 일반 웹 브라우저: 같은 출처(상대 경로) 유지
 * - Tauri 앱: Rust 측 `get_server_connection`에서 내장/외부 서버 URL과 토큰을 조회
 */
export async function initServerConnection(): Promise<ServerConnection> {
  if (!isTauri()) {
    const saved = normalizeServerUrl(getPersistentItem(SERVER_URL_KEY) ?? '')
    currentServerUrl = saved
    currentMode = 'web'
    return { url: saved, token: null, mode: 'web' }
  }

  try {
    const connection = await invoke<ServerConnection>('get_server_connection')
    currentServerUrl = normalizeServerUrl(connection.url)
    currentMode = connection.mode
    return {
      url: currentServerUrl,
      token: connection.token,
      mode: connection.mode,
    }
  } catch {
    const saved = normalizeServerUrl(getPersistentItem(SERVER_URL_KEY) ?? 'http://127.0.0.1:7878')
    currentServerUrl = saved
    currentMode = 'external'
    return { url: saved, token: null, mode: 'external' }
  }
}
