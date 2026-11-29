import { useState, type FormEvent } from 'react'
import { useChatStore } from '../chat/store'
import { DevicePanel } from '../devices/DevicePanel'
import { createBrowserTab, createEmulatorTab } from './tabs'
import './panels.css'

/** 작업 공간 우측 멀티탭 패널. 에이전트가 연 탭과 사용자가 직접 연 탭을 함께 보여 준다. */
export function RightPanel({ token }: { token: string }) {
  const tabs = useChatStore((state) => state.tabs)
  const activeTabId = useChatStore((state) => state.activeTabId)
  const openTab = useChatStore((state) => state.openTab)
  const selectTab = useChatStore((state) => state.selectTab)
  const closeTab = useChatStore((state) => state.closeTab)
  const closeAllTabs = useChatStore((state) => state.closeAllTabs)
  const updateBrowserUrl = useChatStore((state) => state.updateBrowserUrl)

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
                title={tab.kind.type === 'browser' ? tab.kind.url : tab.title}
                onClick={() => selectTab(tab.id)}
              >
                <span className="panel-tab-kind" aria-hidden="true">
                  {tab.kind.type === 'emulator' ? '폰' : '웹'}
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
            title="새 브라우저 탭 열기"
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
        ) : (
          <BrowserPane
            key={active.id}
            url={active.kind.url}
            onNavigate={(nextUrl) => updateBrowserUrl(active.id, nextUrl)}
          />
        )}
      </div>
    </section>
  )
}

function BrowserPane({
  url,
  onNavigate,
}: {
  url: string
  onNavigate: (url: string) => void
}) {
  const [draft, setDraft] = useState(url)
  const [reloadKey, setReloadKey] = useState(0)

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const normalized = normalizeInputUrl(draft)
    if (!normalized) return
    setDraft(normalized)
    onNavigate(normalized)
  }

  return (
    <div className="browser-pane">
      <form className="browser-toolbar" onSubmit={submit}>
        <input
          type="text"
          className="browser-url"
          value={draft}
          aria-label="브라우저 주소"
          placeholder="https://example.com"
          onChange={(event) => setDraft(event.target.value)}
        />
        <button type="submit">이동</button>
        <button
          type="button"
          title="새로고침"
          aria-label="새로고침"
          onClick={() => setReloadKey((k) => k + 1)}
        >
          ↻
        </button>
        <a
          className="browser-external"
          href={url}
          target="_blank"
          rel="noopener noreferrer"
          title="새 창에서 열기"
        >
          새 창 ↗
        </a>
      </form>
      <div className="browser-frame-wrap">
        <iframe
          key={`${url}#${reloadKey}`}
          className="browser-frame"
          src={url}
          title={url}
          sandbox="allow-same-origin allow-scripts allow-forms allow-popups"
        />
      </div>
      <p className="browser-hint">
        보안 정책(X-Frame-Options)으로 내장 표시가 막힌 사이트는 우측 상단 <strong>새 창 ↗</strong>으로 열어 확인하세요.
      </p>
    </div>
  )
}

function normalizeInputUrl(raw: string): string | null {
  const trimmed = raw.trim()
  if (!trimmed) return null
  if (/^https?:\/\//i.test(trimmed)) return trimmed
  if (/^[a-z]+:/i.test(trimmed)) return null
  return `https://${trimmed}`
}
