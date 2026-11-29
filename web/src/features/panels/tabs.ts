import type { WorkspaceTab } from '../../shared/types/WorkspaceTab'

let nextManualTab = 1

export function createEmulatorTab(): WorkspaceTab {
  return {
    id: 'emulator',
    title: '에뮬레이터',
    kind: { type: 'emulator' },
  }
}

export function createBrowserTab(url = 'https://example.com'): WorkspaceTab {
  const id = `browser-manual-${nextManualTab++}`
  let title = '브라우저'
  try {
    title = new URL(url).host || '브라우저'
  } catch {
    // 기본 제목 유지
  }
  return {
    id,
    title,
    kind: { type: 'browser', url },
  }
}
