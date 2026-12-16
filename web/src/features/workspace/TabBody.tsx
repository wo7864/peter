import { ArtifactView } from '../artifacts/ArtifactView'
import { DiffView } from '../changes/DiffView'
import { ChatView } from '../chat/ChatView'
import { ChatStoreProvider } from '../chat/store'
import { ContextView } from '../context/ContextView'
import { BrowserView } from '../devices/BrowserView'
import { DevicePanel } from '../devices/DevicePanel'
import { useDevices } from '../devices/useDevices'
import { useProjects } from '../projects/useProjects'
import type { PaneTab } from './layout'

/** 칸에 띄운 탭의 내용. */
export function TabBody({ tab, project }: { tab: PaneTab; project: string }) {
  switch (tab.kind.type) {
    case 'thread':
      return <ChatPane key={tab.id} sessionId={tab.kind.session} project={project} placeholder="이 스레드에 지시하기" />
    case 'emulator':
      return <DevicePanel key={tab.id} initialDevice={tab.kind.device ?? null} embedded />
    case 'diff':
      return <DiffView key={tab.id} sessionId={tab.kind.session} />
    case 'artifact':
      return <ArtifactView key={tab.id} artifactId={tab.kind.artifact} />
    case 'context':
      return <ContextView key={tab.id} project={project} session={tab.kind.session} />
    case 'browser':
      return <CdpBrowserPane key={tab.id} initialUrl={tab.kind.url || undefined} />
  }
}

/** 대화 하나: 대화 상태를 만들고 채팅 화면을 그린다. */
export function ChatPane({ sessionId, project, placeholder }: { sessionId: string; project: string; placeholder?: string }) {
  return (
    <ChatStoreProvider sessionId={sessionId}>
      <ChatView
        sessionId={sessionId}
        project={project}
        placeholder={placeholder}
        onSessionLost={() => void useProjects.getState().refresh()}
      />
    </ChatStoreProvider>
  )
}

/** 서버의 내장 CDP Chrome(`device-browser`)을 연결해 렌더링하는 브라우저 탭. */
export function CdpBrowserPane({ initialUrl }: { initialUrl?: string }) {
  const { devices, error } = useDevices()
  const browserDevice = devices?.find((device) => device.platform === 'browser') ?? null

  return (
    <div className="device-panel embedded">
      {error && <p className="hint error">{error}</p>}
      {devices === null && !error && <p className="hint">내장 브라우저를 확인하는 중…</p>}
      {devices !== null && !browserDevice && (
        <p className="hint">내장 브라우저 툴셋(`browser`)이 켜져 있지 않습니다. 서버를 재시작해 확인하세요.</p>
      )}
      {browserDevice && <BrowserView device={browserDevice} initialUrl={initialUrl} />}
    </div>
  )
}
