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

/** 세션 작업 폴더의 변경 사항(diff 리뷰) 탭. 세션마다 하나. */
export function createDiffTab(session: string, title = '변경 사항'): WorkspaceTab {
  return {
    id: `diff-${session}`,
    title,
    kind: { type: 'diff', session },
  }
}

/** 에이전트가 발행한 아티팩트 탭. 아티팩트마다 하나. */
export function createArtifactTab(artifact: string, title: string): WorkspaceTab {
  return {
    id: `artifact-${artifact}`,
    title,
    kind: { type: 'artifact', artifact },
  }
}
