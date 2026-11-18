import { useState } from 'react'
import { BrowserView } from './BrowserView'
import { ScreenView } from './ScreenView'
import { useDevices, useEmulators } from './useDevices'
import './devices.css'

/** 연결된 Android 디바이스가 없을 때 목록에 넣는 에뮬레이터 실행 항목. */
const EMULATORS = '__emulators'

export function DevicePanel({ token }: { token: string }) {
  const { devices, error } = useDevices(token)
  const [selected, setSelected] = useState<string | null>(null)
  const showEmulators = selected === EMULATORS || devices?.length === 0
  const current = showEmulators
    ? null
    : (devices?.find((device) => device.id === selected) ?? devices?.[0] ?? null)
  // 브라우저만 있어도 에뮬레이터를 켤 수 있게 한다.
  const emulatorOption =
    !!devices && devices.length > 0 && !devices.some((device) => device.platform === 'android')
  const choices = (devices?.length ?? 0) + (emulatorOption ? 1 : 0)

  return (
    <aside className="device-panel">
      <header className="device-header">
        <h2>화면</h2>
        {devices && choices > 1 && (
          <select
            value={current?.id ?? EMULATORS}
            onChange={(event) => setSelected(event.target.value)}
          >
            {devices.map((device) => (
              <option key={device.id} value={device.id}>
                {device.name} ({device.id})
              </option>
            ))}
            {emulatorOption && <option value={EMULATORS}>Android 에뮬레이터 실행…</option>}
          </select>
        )}
        {choices === 1 && current && (
          <span className="device-name">
            {current.name} · {current.id}
          </span>
        )}
      </header>
      {error && <p className="hint error">{error}</p>}
      {devices === null && !error && <p className="hint">디바이스를 확인하는 중…</p>}
      {current?.platform === 'browser' && (
        <BrowserView key={current.id} token={token} device={current} />
      )}
      {current && current.platform !== 'browser' && (
        <ScreenView key={current.id} token={token} device={current} />
      )}
      {devices && showEmulators && <EmulatorLauncher token={token} />}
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
