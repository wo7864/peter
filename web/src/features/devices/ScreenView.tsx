import { useEffect, useRef, useState, type PointerEvent } from 'react'
import type { SocketStatus } from '../../shared/api/events'
import { postJson } from '../../shared/api/http'
import { ScreenSocket } from '../../shared/api/screen'
import type { DeviceInfo } from '../../shared/types/DeviceInfo'
import type { DeviceInput } from '../../shared/types/DeviceInput'
import type { Point } from '../../shared/types/Point'

/** 이 거리(CSS px)보다 짧게 움직이면 탭, 길면 스와이프로 본다. */
const TAP_SLOP = 8
const SWIPE_MS = { min: 100, max: 2_000 }

const KEYS = [
  { key: 'back', label: '뒤로' },
  { key: 'home', label: '홈' },
  { key: 'recents', label: '최근 앱' },
] as const

const STATUS_LABEL: Record<SocketStatus, string> = {
  connecting: '연결 중',
  open: '실시간',
  closed: '끊김',
}

interface Press {
  x: number
  y: number
  at: number
}

export function ScreenView({ token, device }: { token: string; device: DeviceInfo }) {
  const [frame, setFrame] = useState<string | null>(null)
  const [size, setSize] = useState<{ width: number; height: number } | null>(null)
  const [status, setStatus] = useState<SocketStatus>('connecting')
  const [notice, setNotice] = useState<string | null>(null)
  const press = useRef<Press | null>(null)

  useEffect(() => {
    let current: string | null = null
    const socket = new ScreenSocket({
      token,
      device: device.id,
      onStatus: setStatus,
      onFrame: (blob) => {
        const next = URL.createObjectURL(blob)
        if (current) URL.revokeObjectURL(current)
        current = next
        setFrame(next)
        setNotice(null)
      },
      onMessage: (message) => {
        if (message.type === 'size') {
          setSize({ width: message.device_width, height: message.device_height })
        } else {
          setNotice(message.message)
        }
      },
    })
    return () => {
      socket.dispose()
      if (current) URL.revokeObjectURL(current)
    }
  }, [token, device.id])

  const send = (input: DeviceInput) => {
    postJson(`/api/devices/${encodeURIComponent(device.id)}/input`, token, input).catch((cause: unknown) =>
      setNotice(`조작 실패: ${String(cause)}`),
    )
  }

  /** 화면 위 위치(CSS px)를 디바이스 픽셀로 바꾼다. */
  const toDevice = (rect: DOMRect, clientX: number, clientY: number): Point | null => {
    if (!size || rect.width === 0 || rect.height === 0) return null
    const clamp = (value: number, max: number) => Math.min(Math.max(Math.round(value), 0), max - 1)
    return {
      x: clamp(((clientX - rect.left) / rect.width) * size.width, size.width),
      y: clamp(((clientY - rect.top) / rect.height) * size.height, size.height),
    }
  }

  const onPointerDown = (event: PointerEvent<HTMLImageElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId)
    press.current = { x: event.clientX, y: event.clientY, at: performance.now() }
  }

  const onPointerUp = (event: PointerEvent<HTMLImageElement>) => {
    const start = press.current
    press.current = null
    const rect = event.currentTarget.getBoundingClientRect()
    const end = toDevice(rect, event.clientX, event.clientY)
    if (!start || !end) return
    const moved = Math.hypot(event.clientX - start.x, event.clientY - start.y)
    if (moved < TAP_SLOP) {
      send({ type: 'tap', at: end })
      return
    }
    const from = toDevice(rect, start.x, start.y)
    if (!from) return
    const duration = Math.min(Math.max(performance.now() - start.at, SWIPE_MS.min), SWIPE_MS.max)
    send({ type: 'swipe', from, to: end, duration_ms: Math.round(duration) })
  }

  return (
    <div className="screen">
      <div className="screen-status">
        <span data-state={status}>{STATUS_LABEL[status]}</span>
        {size && (
          <span>
            {size.width}×{size.height}
          </span>
        )}
      </div>
      <div className="screen-frame">
        {frame ? (
          <img
            src={frame}
            alt={`${device.name} 화면`}
            draggable={false}
            onPointerDown={onPointerDown}
            onPointerUp={onPointerUp}
            onPointerCancel={() => (press.current = null)}
          />
        ) : (
          <p className="hint">화면을 기다리는 중…</p>
        )}
      </div>
      {notice && <p className="hint error">{notice}</p>}
      <div className="screen-keys">
        {KEYS.map(({ key, label }) => (
          <button key={key} type="button" onClick={() => send({ type: 'key', key })}>
            {label}
          </button>
        ))}
      </div>
    </div>
  )
}
