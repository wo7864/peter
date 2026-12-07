import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
} from '@tauri-apps/plugin-notification'
import { isTauri } from './runtime'

export type NotificationPermissionState = 'granted' | 'default' | 'denied' | 'unsupported'

export interface ReminderNotificationPayload {
  id: string
  instanceId: string
  date: string
  title: string
  body: string
}

export interface ReminderClickTarget {
  reminderId: string
  instanceId: string
  date: string
}

/** 현재 환경의 OS/브라우저 알림 권한 상태를 조회한다. */
export async function getNotificationPermission(): Promise<NotificationPermissionState> {
  if (isTauri()) {
    try {
      const granted = await isPermissionGranted()
      return granted ? 'granted' : 'default'
    } catch {
      return 'granted'
    }
  }
  if (typeof window === 'undefined' || !('Notification' in window)) return 'unsupported'
  return Notification.permission
}

/** OS/브라우저 알림 권한을 요청한다. */
export async function requestNotificationPermission(): Promise<NotificationPermissionState> {
  if (isTauri()) {
    try {
      const granted = await isPermissionGranted()
      if (granted) return 'granted'
      const result = await requestPermission()
      return result === 'granted' ? 'granted' : 'denied'
    } catch {
      return 'granted'
    }
  }
  if (typeof window === 'undefined' || !('Notification' in window)) return 'unsupported'
  return Notification.requestPermission()
}

/**
 * OS 네이티브 알림(Tauri) 또는 브라우저 알림(Web)을 발송한다.
 * - Tauri Windows: Rust WinRT 토스트(`send_reminder_notification`)를 사용해 클릭 시 창 복원·일정 이동을 지원한다.
 * - Tauri 기타/모바일: `tauri-plugin-notification`으로 폴백한다.
 * - 일반 웹: 기존 Web `Notification` API를 사용한다.
 */
export async function sendReminderNotification(
  payload: ReminderNotificationPayload,
  onWebClick?: () => void,
): Promise<void> {
  if (isTauri()) {
    try {
      await invoke('send_reminder_notification', {
        reminderId: payload.id,
        instanceId: payload.instanceId,
        date: payload.date,
        title: payload.title,
        body: payload.body,
      })
      return
    } catch {
      const granted = await isPermissionGranted().catch(() => true)
      if (granted) {
        sendNotification({ title: payload.title, body: payload.body })
      }
      return
    }
  }

  if (typeof window === 'undefined' || !('Notification' in window) || Notification.permission !== 'granted') {
    return
  }
  const notification = new Notification(payload.title, { body: payload.body, tag: payload.id })
  notification.onclick = () => {
    window.focus()
    onWebClick?.()
    notification.close()
  }
}

/**
 * 네이티브 OS 알림(Windows WinRT 토스트 등)을 클릭했을 때 호출되는 리스너를 등록한다.
 * 반환되는 정리 함수를 unmount 시 호출해야 한다.
 */
export function onNativeReminderClick(handler: (target: ReminderClickTarget) => void): () => void {
  if (!isTauri()) return () => {}

  let disposed = false
  let unlisten: (() => void) | null = null
  void listen<ReminderClickTarget>('peter://open-reminder', (event) => {
    if (!disposed) handler(event.payload)
  }).then((fn) => {
    if (disposed) fn()
    else unlisten = fn
  })

  return () => {
    disposed = true
    unlisten?.()
  }
}

/** 데스크톱 환경에서 OS 알림 동작을 즉시 확인하기 위한 테스트 알림을 보낸다. */
export async function sendTestNotification(date: string): Promise<void> {
  await sendReminderNotification({
    id: `test-${Date.now()}`,
    instanceId: '',
    date,
    title: 'Peter 일정 알림',
    body: 'OS 데스크톱 알림이 정상적으로 동작하고 있습니다. 클릭하면 Peter 창이 열립니다.',
  })
}

/**
 * 데스크톱 앱(Tauri)에서 OS 알림을 띄운다. 웹은 서버가 보내는 Web Push가 맡으므로 아무것도 하지 않는다.
 */
export async function sendDesktopNotification(title: string, body: string): Promise<void> {
  if (!isTauri()) return
  const granted = await isPermissionGranted().catch(() => false)
  if (granted) sendNotification({ title, body })
}
