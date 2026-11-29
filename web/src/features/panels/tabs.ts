import type { WorkspaceTab } from '../../shared/types/WorkspaceTab'

export function createEmulatorTab(): WorkspaceTab {
  return {
    id: 'emulator',
    title: '에뮬레이터',
    kind: { type: 'emulator' },
  }
}

export function createBrowserTab(url = ''): WorkspaceTab {
  let title = '브라우저'
  if (url) {
    try {
      title = new URL(url).host || '브라우저'
    } catch {
      // 기본 제목 유지
    }
  }
  return {
    id: 'browser',
    title,
    kind: { type: 'browser', url },
  }
}
