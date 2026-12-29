/**
 * Web Push(아이폰 PWA 등) 어댑터: 서비스 워커 등록, 푸시 구독·해제, 알림 클릭 이동.
 * Tauri 데스크톱은 WinRT 토스트(`notify.ts`)를 쓰므로 여기서는 다루지 않는다.
 */
import { getJson, postJson } from '../api/http'
import { isTauri } from './runtime'

/**
 * - `unsupported`: 이 브라우저는 Web Push를 못 쓴다.
 * - `needs-install`: iOS Safari 탭이다. 홈 화면에 추가한 앱에서만 푸시를 받을 수 있다.
 * - `denied`: 알림이 차단됐다.
 * - `off`/`on`: 이 기기의 구독 상태.
 */
export type PushState = 'unsupported' | 'needs-install' | 'denied' | 'off' | 'on'

const SW_URL = '/sw.js'
const READY_TIMEOUT_MS = 5_000

export function isIosUserAgent(userAgent: string, maxTouchPoints = 0): boolean {
  // iPadOS Safari는 데스크톱 Mac처럼 보이므로 터치 지원으로 가린다.
  return /iPhone|iPad|iPod/.test(userAgent) || (/Macintosh/.test(userAgent) && maxTouchPoints > 1)
}

/** 홈 화면에 추가한 앱(standalone)으로 실행 중인지. */
export function isStandalone(): boolean {
  if (typeof window === 'undefined') return false
  const legacy = (navigator as Navigator & { standalone?: boolean }).standalone === true
  return legacy || window.matchMedia?.('(display-mode: standalone)').matches === true
}

/** 구독에 붙일 사람이 읽을 기기 이름. */
export function deviceLabel(userAgent: string, maxTouchPoints = 0): string {
  if (/iPhone/.test(userAgent)) return 'iPhone'
  if (/iPad/.test(userAgent) || (/Macintosh/.test(userAgent) && maxTouchPoints > 1)) return 'iPad'
  if (/Android/.test(userAgent)) return 'Android'
  if (/Macintosh/.test(userAgent)) return 'Mac'
  if (/Windows/.test(userAgent)) return 'Windows'
  return '브라우저'
}

/** VAPID 공개키(URL-safe base64)를 `applicationServerKey`용 바이트로 바꾼다. */
export function decodeBase64Url(text: string): Uint8Array<ArrayBuffer> {
  const base64 = text.replace(/-/g, '+').replace(/_/g, '/').padEnd(Math.ceil(text.length / 4) * 4, '=')
  const binary = atob(base64)
  const bytes = new Uint8Array(new ArrayBuffer(binary.length))
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return bytes
}

function sameBytes(a: ArrayBuffer | null | undefined, b: Uint8Array): boolean {
  if (!a) return false
  const left = new Uint8Array(a)
  return left.length === b.length && left.every((value, index) => value === b[index])
}

/** 알림 클릭으로 받은 앱 경로(`/#calendar/...`)에서 이동할 해시를 꺼낸다. */
export function hashOf(url: string): string {
  try {
    return new URL(url, 'https://peter.invalid').hash
  } catch {
    return ''
  }
}

export function pushSupported(): boolean {
  return (
    typeof window !== 'undefined' &&
    !isTauri() &&
    window.isSecureContext &&
    'serviceWorker' in navigator &&
    'PushManager' in window &&
    'Notification' in window
  )
}

/** 빌드된 앱에서 서비스 워커를 등록한다(개발 서버·Tauri 제외). */
export function registerServiceWorker(): void {
  if (isTauri() || typeof navigator === 'undefined' || !('serviceWorker' in navigator)) return
  if (!import.meta.env.PROD) return
  void navigator.serviceWorker.register(SW_URL).catch(() => {})
}

async function registration(): Promise<ServiceWorkerRegistration | null> {
  if (!('serviceWorker' in navigator)) return null
  const timeout = new Promise<null>((resolve) => window.setTimeout(() => resolve(null), READY_TIMEOUT_MS))
  return Promise.race([navigator.serviceWorker.ready, timeout])
}

export async function getPushState(): Promise<PushState> {
  if (!pushSupported()) {
    const ios = typeof navigator !== 'undefined' && isIosUserAgent(navigator.userAgent, navigator.maxTouchPoints)
    return ios && !isStandalone() ? 'needs-install' : 'unsupported'
  }
  if (Notification.permission === 'denied') return 'denied'
  const reg = await registration()
  if (!reg) return 'unsupported'
  const subscription = await reg.pushManager.getSubscription()
  return subscription && Notification.permission === 'granted' ? 'on' : 'off'
}

async function saveSubscription(subscription: PushSubscription): Promise<void> {
  await postJson('/api/push/subscriptions', {
    ...subscription.toJSON(),
    label: deviceLabel(navigator.userAgent, navigator.maxTouchPoints),
  })
}

/**
 * 알림 권한을 받고 이 기기를 구독한다. iOS는 사용자 탭 안에서 바로 권한을 물어야 하므로
 * 버튼 클릭 핸들러에서 다른 `await`보다 먼저 호출해야 한다.
 */
export async function enablePush(): Promise<PushState> {
  if (!pushSupported()) return getPushState()
  const permission = await Notification.requestPermission()
  if (permission !== 'granted') return permission === 'denied' ? 'denied' : 'off'
  const reg = await registration()
  if (!reg) return 'unsupported'
  const { key } = await getJson<{ key: string }>('/api/push/key')
  const serverKey = decodeBase64Url(key)
  let subscription = await reg.pushManager.getSubscription()
  // 서버 키가 바뀌었으면(키 파일을 새로 만든 경우) 다시 구독한다.
  if (subscription && !sameBytes(subscription.options.applicationServerKey, serverKey)) {
    await subscription.unsubscribe()
    subscription = null
  }
  subscription ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: serverKey })
  await saveSubscription(subscription)
  return 'on'
}

/** 구독을 지우고 새로 만든다. 사용자 탭 안에서 호출해야 한다(iOS 권한). */
export async function resetPush(): Promise<PushState> {
  const reg = await registration()
  const subscription = await reg?.pushManager.getSubscription()
  if (subscription) {
    await postJson('/api/push/unsubscribe', { endpoint: subscription.endpoint }).catch(() => null)
    await subscription.unsubscribe()
  }
  return enablePush()
}

export async function disablePush(): Promise<PushState> {
  const reg = await registration()
  const subscription = await reg?.pushManager.getSubscription()
  if (subscription) {
    await postJson('/api/push/unsubscribe', { endpoint: subscription.endpoint }).catch(() => null)
    await subscription.unsubscribe()
  }
  return getPushState()
}

/** 이 기기로 테스트 알림을 보낸다. 받은 기기 수. */
export async function sendTestPush(): Promise<number> {
  const reg = await registration()
  const subscription = await reg?.pushManager.getSubscription()
  if (!subscription) return 0
  const result = await postJson<{ sent: number }>('/api/push/test', { endpoint: subscription.endpoint })
  return result?.sent ?? 0
}

/** 구독이 있으면 서버에 다시 알린다(서버 DB를 지웠거나 다른 PC로 옮긴 경우). 구독 중이면 `true`. */
export async function syncPushSubscription(): Promise<boolean> {
  if (!pushSupported() || Notification.permission !== 'granted') return false
  const reg = await registration()
  const subscription = await reg?.pushManager.getSubscription()
  if (!subscription) return false
  try {
    await saveSubscription(subscription)
    return true
  } catch {
    // 서버에 등록되지 않은 구독을 활성 상태로 보고 로컬 알림을 막지 않는다.
    return false
  }
}

/** 서비스 워커가 알림 클릭으로 열린 창에 보낸 이동 요청을 받는다. 정리 함수를 돌려준다. */
export function onPushOpen(handler: (url: string) => void): () => void {
  if (typeof navigator === 'undefined' || !('serviceWorker' in navigator)) return () => {}
  const listener = (event: MessageEvent) => {
    const data = event.data as { type?: string; url?: string } | null
    if (data?.type === 'peter:open' && typeof data.url === 'string') handler(data.url)
  }
  navigator.serviceWorker.addEventListener('message', listener)
  return () => navigator.serviceWorker.removeEventListener('message', listener)
}
