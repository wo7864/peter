import { useState } from 'react'
import type { DeviceInfo } from '../../shared/types/DeviceInfo'
import { toolLabel, type ChatItem } from '../chat/model'
import { useChatStore } from '../chat/store'
import { ScreenView, type AgentTap } from './ScreenView'
import { useDevices, useEmulators } from './useDevices'
import './devices.css'

type ToolItem = Extract<ChatItem, { kind: 'tool' }>

export function DevicePanel({
  token,
  initialDevice = null,
  embedded = false,
}: {
  token: string
  initialDevice?: string | null
  embedded?: boolean
}) {
  const { devices: allDevices, error } = useDevices(token)
  // 브라우저는 전용 브라우저 탭(`BrowserView`)이 다루므로 여기서는 에뮬레이터·기기만 보여준다.
  const devices = allDevices?.filter((device) => device.platform !== 'browser') ?? null
  const [selected, setSelected] = useState<string | null>(initialDevice)
  const current =
    devices?.find((device) => device.id === (selected ?? initialDevice)) ?? devices?.[0] ?? null
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const lastTool = current ? lastDeviceTool(items, current) : null

  return (
    <aside className={embedded ? 'device-panel embedded' : 'device-panel'}>
      <header className="device-header">
        <h2>화면</h2>
        {devices && devices.length > 1 && (
          <div className="device-tabs" role="tablist" aria-label="디바이스">
            {devices.map((device) => (
              <button
                key={device.id}
                type="button"
                role="tab"
                aria-selected={device.id === current?.id}
                title={device.id}
                onClick={() => setSelected(device.id)}
              >
                {device.name}
              </button>
            ))}
          </div>
        )}
        {devices?.length === 1 && current && (
          <span className="device-name">
            {current.name} · {current.id}
          </span>
        )}
      </header>
      {lastTool && (
        <p className="agent-status" data-active={running && lastTool.status !== 'done'}>
          {running ? '에이전트가 조작 중' : '마지막 동작'} · {toolLabel(lastTool.name, lastTool.input) ?? lastTool.name}
        </p>
      )}
      {error && <p className="hint error">{error}</p>}
      {devices === null && !error && <p className="hint">디바이스를 확인하는 중…</p>}
      {current && (
        <ScreenView
          key={current.id}
          token={token}
          device={current}
          agentTap={lastTool?.status === 'running' ? agentTap(lastTool) : null}
        />
      )}
      {devices?.length === 0 && <EmulatorLauncher token={token} />}
    </aside>
  )
}

function EmulatorLauncher({ token }: { token: string }) {
  const { names, started, error, start } = useEmulators(token)

  return (
    <div className="launcher">
      <p className="hint">연결된 디바이스가 없습니다. 에뮬레이터를 실행하세요.</p>
      {error && <p className="hint error">{error}</p>}
      {started && <p className="hint">{started} 부팅 중… 1~2분 걸릴 수 있습니다.</p>}
      {names?.length === 0 && <p className="hint">AVD가 없습니다. Android Studio에서 먼저 만드세요.</p>}
      <ul>
        {names?.map((name) => (
          <li key={name}>
            <span>{name}</span>
            <button type="button" disabled={started !== null} onClick={() => start(name)}>
              실행
            </button>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** 이 디바이스를 조작한 마지막 도구 호출. 안드로이드는 `device`를 지정하지 않으면 기본 디바이스로 본다. */
function lastDeviceTool(items: ChatItem[], device: DeviceInfo): ToolItem | null {
  const prefix = `${device.platform}_`
  const tool = items.findLast(
    (item): item is ToolItem => item.kind === 'tool' && item.name.startsWith(prefix),
  )
  if (!tool) return null
  const target = typeof tool.input === 'object' && tool.input !== null ? (tool.input as { device?: unknown }).device : undefined
  return typeof target === 'string' && target !== device.id ? null : tool
}

/** 에이전트가 누른 위치(디바이스 픽셀). 좌표로 누른 안드로이드 탭·스와이프만 안다. */
function agentTap(tool: ToolItem): AgentTap | null {
  const input = (tool.input ?? {}) as Record<string, unknown>
  const [x, y] =
    tool.name === 'android_swipe'
      ? [input.x1, input.y1]
      : tool.name === 'android_tap' || tool.name === 'android_long_press'
        ? [input.x, input.y]
        : []
  return typeof x === 'number' && typeof y === 'number' ? { key: tool.key, x, y } : null
}
