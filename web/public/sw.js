// Peter 서비스 워커: Web Push 알림 표시·클릭 처리와 앱 셸 오프라인 폴백.
// 빌드를 거치지 않고 그대로 배포된다(`/sw.js`, 캐시 없이 매번 확인).

const SHELL_CACHE = 'peter-shell-v1'
const SHELL_URL = '/'

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(SHELL_CACHE)
      .then((cache) => cache.add(SHELL_URL))
      .catch(() => {}),
  )
  self.skipWaiting()
})

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      for (const key of await caches.keys()) {
        if (key !== SHELL_CACHE) await caches.delete(key)
      }
      await self.clients.claim()
    })(),
  )
})

// 페이지 이동만 네트워크 우선으로 처리하고, PC에 닿지 않으면 마지막 앱 셸을 보여 준다.
// API·WebSocket·정적 자산은 건드리지 않는다.
self.addEventListener('fetch', (event) => {
  const request = event.request
  if (request.mode !== 'navigate' || request.method !== 'GET') return
  event.respondWith(
    (async () => {
      try {
        const response = await fetch(request)
        if (response.ok) {
          const cache = await caches.open(SHELL_CACHE)
          await cache.put(SHELL_URL, response.clone())
        }
        return response
      } catch (error) {
        const cached = await caches.match(SHELL_URL)
        if (cached) return cached
        throw error
      }
    })(),
  )
})

// iOS는 보이지 않는 푸시를 허용하지 않으므로 받은 푸시마다 반드시 알림을 띄운다.
self.addEventListener('push', (event) => {
  let message = {}
  try {
    message = event.data ? event.data.json() : {}
  } catch {
    message = { body: event.data ? event.data.text() : '' }
  }
  const title = message.title || 'Peter'
  event.waitUntil(
    self.registration
      .showNotification(title, {
        body: message.body || '',
        tag: message.tag || undefined,
        icon: '/icons/icon-192.png',
        badge: '/icons/icon-192.png',
        data: { url: message.url || '/' },
      })
      .then(updateBadge)
      .then(() => reportReceived(message.tag)),
  )
})

// 알림을 실제로 띄웠다고 서버에 알린다. 푸시 서버의 접수와 달리 휴대폰에서 표시된 증거가 된다.
async function reportReceived(tag) {
  if (!tag) return
  try {
    await fetch('/api/push/received', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ tag }),
      keepalive: true,
    })
  } catch {
    // 서버에 닿지 않으면(PC 꺼짐·VPN 꺼짐) 기록만 못 남긴다.
  }
}

// 홈 화면 아이콘 배지: 알림 센터에 남은(아직 확인하지 않은) 알림 수. 앱이 보이면 앱이 지운다.
async function updateBadge() {
  if (!self.navigator.setAppBadge) return
  try {
    const shown = await self.registration.getNotifications()
    if (shown.length > 0) await self.navigator.setAppBadge(shown.length)
    else await self.navigator.clearAppBadge()
  } catch {
    // 배지를 지원하지 않거나 권한이 없으면 건너뛴다.
  }
}

// 알림을 누르면 열린 Peter 창을 앞으로 가져와 해당 화면으로 보내고, 없으면 새로 연다.
self.addEventListener('notificationclick', (event) => {
  event.notification.close()
  void updateBadge()
  const url = new URL((event.notification.data && event.notification.data.url) || '/', self.location.origin)
  event.waitUntil(
    (async () => {
      const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
      for (const client of windows) {
        if (new URL(client.url).origin !== url.origin) continue
        await client.focus()
        client.postMessage({ type: 'peter:open', url: url.pathname + url.search + url.hash })
        return
      }
      await self.clients.openWindow(url.href)
    })(),
  )
})
