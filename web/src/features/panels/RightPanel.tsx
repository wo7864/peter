import { ArtifactView } from '../artifacts/ArtifactView'
import { DiffView } from '../changes/DiffView'
import { BrowserView } from '../devices/BrowserView'
import { DevicePanel } from '../devices/DevicePanel'
import { useDevices } from '../devices/useDevices'
import { usePanelStore } from './store'
import { createBrowserTab, createEmulatorTab } from './tabs'
import './panels.css'

/** 작업 공간 우측 멀티탭 패널. 에이전트가 연 탭과 사용자가 직접 연 탭을 함께 보여 준다. */
export function RightPanel({ token }: { token: string }) {
  const tabs = usePanelStore((state) => state.tabs)
  const activeTabId = usePanelStore((state) => state.activeTabId)
  const openTab = usePanelStore((state) => state.openTab)
  const selectTab = usePanelStore((state) => state.selectTab)
  const closeTab = usePanelStore((state) => state.closeTab)
  const closeAllTabs = usePanelStore((state) => state.closeAllTabs)

  if (tabs.length === 0) return null

  const active = tabs.find((tab) => tab.id === activeTabId) ?? tabs[0]

  return (
    <section className="right-panel" aria-label="작업 패널">
      <div className="right-panel-bar">
        <div className="right-panel-tabs" role="tablist" aria-label="열린 패널 탭">
          {tabs.map((tab) => (
            <div
              key={tab.id}
              className="panel-tab"
              data-active={tab.id === active.id}
            >
              <button
                type="button"
                role="tab"
                className="panel-tab-btn"
                aria-selected={tab.id === active.id}
                title={tab.kind.type === 'browser' && tab.kind.url ? tab.kind.url : tab.title}
                onClick={() => selectTab(tab.id)}
              >
                <span className="panel-tab-kind" aria-hidden="true">
                  {tab.kind.type === 'emulator' ? '폰' : tab.kind.type === 'diff' ? '변경' : tab.kind.type === 'artifact' ? '문서' : '웹'}
                </span>
                <span className="panel-tab-title">{tab.title}</span>
              </button>
              <button
                type="button"
                className="panel-tab-close"
                aria-label={`${tab.title} 탭 닫기`}
                onClick={() => closeTab(tab.id)}
              >
                ×
              </button>
            </div>
          ))}
        </div>
        <div className="right-panel-actions">
          <button
            type="button"
            className="panel-add-btn"
            title="에뮬레이터 탭 열기"
            onClick={() => openTab(createEmulatorTab())}
          >
            + 에뮬레이터
          </button>
          <button
            type="button"
            className="panel-add-btn"
            title="브라우저 탭 열기"
            onClick={() => openTab(createBrowserTab())}
          >
            + 브라우저
          </button>
          <button
            type="button"
            className="panel-close-all"
            title="패널 모두 닫기"
            aria-label="패널 모두 닫기"
            onClick={closeAllTabs}
          >
            ×
          </button>
        </div>
      </div>

      <div className="right-panel-body">
        {active.kind.type === 'emulator' ? (
          <DevicePanel
            key={active.id}
            token={token}
            initialDevice={active.kind.device ?? null}
            embedded
          />
        ) : active.kind.type === 'diff' ? (
          <DiffView key={active.id} token={token} sessionId={active.kind.session} />
        ) : active.kind.type === 'artifact' ? (
          <ArtifactView key={active.id} token={token} artifactId={active.kind.artifact} />
        ) : (
          <CdpBrowserPane
            key={active.id}
            token={token}
            initialUrl={active.kind.type === 'browser' ? active.kind.url || undefined : undefined}
          />
        )}
      </div>
    </section>
  )
}

/** 서버의 내장 CDP Chrome(`device-browser`)을 연결해 렌더링하는 브라우저 탭. */
function CdpBrowserPane({ token, initialUrl }: { token: string; initialUrl?: string }) {
  const { devices, error } = useDevices(token)
  const browserDevice = devices?.find((device) => device.platform === 'browser') ?? null

  return (
    <div className="device-panel embedded">
      {error && <p className="hint error">{error}</p>}
      {devices === null && !error && <p className="hint">내장 브라우저를 확인하는 중…</p>}
      {devices !== null && !browserDevice && (
        <p className="hint">
          내장 브라우저 툴셋(`browser`)이 켜져 있지 않습니다. 서버를 재시작해 확인하세요.
        </p>
      )}
      {browserDevice && (
        <BrowserView token={token} device={browserDevice} initialUrl={initialUrl} />
      )}
    </div>
  )
}
