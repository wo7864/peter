/**
 * 홈 화면 아이콘 배지(Badging API). 서비스 워커가 푸시 알림을 띄울 때 놓친 알림 수로 올리고,
 * 앱이 다시 보이면 지운다. 지원하지 않거나 알림 권한이 없으면 조용히 건너뛴다(Tauri 포함).
 */

type BadgeNavigator = Navigator & { clearAppBadge?: () => Promise<void> }

function clearBadge(): void {
  const nav = navigator as BadgeNavigator
  if (typeof nav.clearAppBadge !== 'function') return
  nav.clearAppBadge().catch(() => {})
}

/** 앱이 보일 때마다 배지를 지운다. */
export function trackAppBadge(): void {
  if (typeof document === 'undefined') return
  const onVisible = () => {
    if (document.visibilityState === 'visible') clearBadge()
  }
  document.addEventListener('visibilitychange', onVisible)
  onVisible()
}
