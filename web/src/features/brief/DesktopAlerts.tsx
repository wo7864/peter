import { useEffect } from 'react'
import { getJson } from '../../shared/api/http'
import { sendDesktopNotification } from '../../shared/platform/notify'
import { isTauri } from '../../shared/platform/runtime'
import { isAppFocused } from '../../shared/platform/window'
import type { Overview, Report } from './model'

const SEEN_KEY = 'peter.desktopAlerts.seen'
const POLL_MS = 30_000
const FRESH_MS = 15 * 60_000

interface Sent {
  kind: 'report' | 'suggestion'
  at: number
  retry: boolean
}

/** PC 앱: 서버가 휴대폰으로 보낸 아침 보고와 먼저 묻는 질문을 Windows 알림으로도 띄운다. */
export function DesktopAlerts() {
  useEffect(() => {
    if (!isTauri()) return
    let stopped = false
    const check = async () => {
      try {
        const list = await getJson<Sent[]>('/api/brief/deliveries')
        const stored = Number(localStorage.getItem(SEEN_KEY))
        const newest = list.reduce((max, item) => Math.max(max, item.at), 0)
        // 처음 켠 날에는 지난 알림을 한꺼번에 띄우지 않는다.
        if (!stored) {
          localStorage.setItem(SEEN_KEY, String(newest))
          return
        }
        const fresh = list.filter((item) => item.at > stored && !item.retry && Date.now() - item.at < FRESH_MS)
        if (newest > stored) localStorage.setItem(SEEN_KEY, String(newest))
        if (!fresh.length || (await isAppFocused())) return
        for (const item of fresh.sort((a, b) => a.at - b.at)) {
          if (stopped) return
          if (item.kind === 'suggestion') {
            const view = await getJson<Overview>('/api/brief')
            if (view.suggestion) void sendDesktopNotification('Peter가 묻고 있어요', view.suggestion.question)
          } else {
            const [report] = await getJson<Report[]>('/api/brief/reports')
            if (report) void sendDesktopNotification('Peter 아침 보고', [report.headline, ...report.lines].join(' · '))
          }
        }
      } catch {
        // 서버가 잠시 닿지 않으면 다음 주기에 다시 본다.
      }
    }
    void check()
    const timer = window.setInterval(() => void check(), POLL_MS)
    return () => {
      stopped = true
      window.clearInterval(timer)
    }
  }, [])
  return null
}
