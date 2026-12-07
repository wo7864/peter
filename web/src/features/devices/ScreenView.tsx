import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
} from 'react'
import type { SocketStatus } from '../../shared/api/socket'
import { postJson } from '../../shared/api/http'
import { ScreenSocket } from '../../shared/api/screen'
import type { DeviceInfo } from '../../shared/types/DeviceInfo'
import type { DeviceInput } from '../../shared/types/DeviceInput'
import type { Point } from '../../shared/types/Point'
import { H264Player, canDecodeH264 } from './H264Player'
import { InputQueue, deviceKey } from './keyboard'

/** 이 거리(CSS px)보다 짧게 움직이면 탭, 길면 스와이프로 본다. */
const TAP_SLOP = 8
const SWIPE_MS = { min: 100, max: 2_000 }
/** 터치 표시가 남아 있는 시간. CSS 애니메이션 길이와 같다. */
const MARK_MS = 600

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

/** 화면 영역 기준 터치 표시 위치(CSS px). */
interface Mark {
  id: number
  x: number
  y: number
  agent?: boolean
}

/** 에이전트가 누른 위치(디바이스 픽셀). `key`가 바뀔 때마다 한 번 표시한다. */
export interface AgentTap {
  key: string
  x: number
  y: number
}

/** 에이전트 터치 표시가 남아 있는 시간. CSS 애니메이션 길이와 같다. */
const AGENT_MARK_MS = 1_200

interface Props {
  token: string
  device: DeviceInfo
  agentTap?: AgentTap | null
}

export function ScreenView({ token, device, agentTap }: Props) {
  const [image, setImage] = useState<string | null>(null)
  const [showVideo, setShowVideo] = useState(false)
  const [size, setSize] = useState<{ width: number; height: number } | null>(null)
  const [status, setStatus] = useState<SocketStatus>('connecting')
  const [notice, setNotice] = useState<string | null>(null)
  const [marks, setMarks] = useState<Mark[]>([])
  /** 디코더가 망가지면 값을 바꿔 연결을 새로 맺는다(서버가 키프레임부터 다시 보낸다). */
  const [generation, setGeneration] = useState(0)
  const canvas = useRef<HTMLCanvasElement>(null)
  const frame = useRef<HTMLDivElement>(null)
  const keyboard = useRef<HTMLTextAreaElement>(null)
  const [typing, setTyping] = useState(false)
  const press = useRef<Press | null>(null)
  const nextMark = useRef(0)
  /** 화면을 그릴 수 있는 영역 크기(CSS px). */
  const [area, setArea] = useState<{ width: number; height: number } | null>(null)

  useEffect(() => {
    const target = frame.current
    if (!target) return
    const observer = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect
      setArea({ width, height })
    })
    observer.observe(target)
    return () => observer.disconnect()
  }, [])
  const sizeRef = useRef<{ width: number; height: number } | null>(null)
  const isBrowser = device.platform === 'browser'
  useEffect(() => {
    sizeRef.current = size
  }, [size])

  useEffect(() => {
    const target = canvas.current
    if (!target) return
    let imageUrl: string | null = null
    let video = false
    const player = canDecodeH264()
      ? new H264Player(
          target,
          () => setShowVideo(true),
          (message) => {
            setNotice(message)
            setGeneration((value) => value + 1)
          },
        )
      : null

    const showImage = (data: ArrayBuffer) => {
      const next = URL.createObjectURL(new Blob([data], { type: 'image/jpeg' }))
      if (imageUrl) URL.revokeObjectURL(imageUrl)
      imageUrl = next
      setImage(next)
      setNotice(null)
    }

    const socket = new ScreenSocket({
      token,
      device: device.id,
      codec: player ? 'h264' : undefined,
      onStatus: setStatus,
      onBinary: (data) => (video ? player?.decode(data) : showImage(data)),
      onMessage: (message) => {
        switch (message.type) {
          case 'size':
            setSize({ width: message.device_width, height: message.device_height })
            break
          case 'video':
            video = true
            player?.configure(message.codec)
            break
          case 'images':
            video = false
            setShowVideo(false)
            break
          case 'error':
            setNotice(message.message)
            break
        }
      },
    })
    return () => {
      socket.dispose()
      player?.close()
      if (imageUrl) URL.revokeObjectURL(imageUrl)
    }
  }, [token, device.id, generation])

  // 입력은 순서가 중요하므로 큐로 하나씩 보낸다.
  const [queue] = useState(
    () =>
      new InputQueue(
        (input) =>
          postJson(`/api/devices/${encodeURIComponent(device.id)}/input`, token, input).then(() =>
            // 이전 실패 안내는 다음 입력이 성공하면 지운다.
            setNotice(null),
          ),
        (cause) => setNotice(`조작 실패: ${String(cause)}`),
      ),
  )
  useEffect(() => () => queue.dispose(), [queue])
  const send = (input: DeviceInput) => queue.send(input)

  /** 화면을 누르면 숨은 입력란에 포커스를 줘서 PC 키보드 입력을 받는다. */
  const focusKeyboard = () => keyboard.current?.focus({ preventScroll: true })

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing) return
    const key = deviceKey(event.key, device.platform, {
      ctrl: event.ctrlKey,
      alt: event.altKey,
      meta: event.metaKey,
      shift: event.shiftKey,
    })
    if (!key) return
    event.preventDefault()
    send({ type: 'key', key })
  }

  /** 조합이 끝난 글자와 붙여 넣은 글자를 보낸다. 한글은 조합이 끝났을 때 보낸다. */
  const takeTypedText = (field: HTMLTextAreaElement) => {
    const text = field.value
    field.value = ''
    queue.typeText(text)
  }

  /** 입력이 들어갔음을 화면이 바뀌기 전에 바로 보여준다. */
  const mark = (clientX: number, clientY: number, agent = false) => {
    const area = frame.current?.getBoundingClientRect()
    if (!area) return
    const id = nextMark.current++
    setMarks((current) => [...current, { id, x: clientX - area.left, y: clientY - area.top, agent }])
    window.setTimeout(
      () => setMarks((current) => current.filter((item) => item.id !== id)),
      agent ? AGENT_MARK_MS : MARK_MS,
    )
  }

  // 에이전트의 탭 좌표(디바이스 픽셀)를 지금 보이는 화면 위치로 바꿔 표시한다.
  // 같은 호출은 한 번만 표시한다.
  const shownTap = useRef<string | null>(null)
  useEffect(() => {
    if (!agentTap || !size || shownTap.current === agentTap.key) return
    const screen = showVideo ? canvas.current : frame.current?.querySelector('img')
    const rect = screen?.getBoundingClientRect()
    if (!rect || rect.width === 0) return
    shownTap.current = agentTap.key
    mark(rect.left + (agentTap.x / size.width) * rect.width, rect.top + (agentTap.y / size.height) * rect.height, true)
  }, [agentTap, size, showVideo])

  /** 화면 위 위치(CSS px)를 디바이스 픽셀로 바꾼다. */
  const toDevice = (rect: DOMRect, clientX: number, clientY: number): Point | null => {
    if (!size || rect.width === 0 || rect.height === 0) return null
    const clamp = (value: number, max: number) => Math.min(Math.max(Math.round(value), 0), max - 1)
    return {
      x: clamp(((clientX - rect.left) / rect.width) * size.width, size.width),
      y: clamp(((clientY - rect.top) / rect.height) * size.height, size.height),
    }
  }

  const onPointerDown = (event: PointerEvent<HTMLElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId)
    press.current = { x: event.clientX, y: event.clientY, at: performance.now() }
  }

  const onPointerUp = (event: PointerEvent<HTMLElement>) => {
    const start = press.current
    press.current = null
    focusKeyboard()
    // 테두리를 뺀 실제 화면 영역 기준으로 바꾼다.
    const element = event.currentTarget
    const outer = element.getBoundingClientRect()
    const rect = new DOMRect(
      outer.left + element.clientLeft,
      outer.top + element.clientTop,
      element.clientWidth,
      element.clientHeight,
    )
    const end = toDevice(rect, event.clientX, event.clientY)
    if (!start || !end) return
    const moved = Math.hypot(event.clientX - start.x, event.clientY - start.y)
    if (moved < TAP_SLOP) {
      if (!isBrowser) mark(event.clientX, event.clientY)
      send({ type: 'tap', at: end })
      return
    }
    const from = toDevice(rect, start.x, start.y)
    if (!from) return
    if (!isBrowser) {
      mark(start.x, start.y)
      mark(event.clientX, event.clientY)
    }
    const duration = Math.min(Math.max(performance.now() - start.at, SWIPE_MS.min), SWIPE_MS.max)
    send({ type: 'swipe', from, to: end, duration_ms: Math.round(duration) })
  }

  // 브라우저에서는 마우스 휠을 짧은 간격으로 묶어 CDP wheel 이벤트로 전달한다.
  useEffect(() => {
    if (!isBrowser) return
    const area = frame.current
    if (!area) return
    let pending: { at: Point; dx: number; dy: number } | null = null
    let timer: number | undefined

    const flush = () => {
      timer = undefined
      if (!pending) return
      const { at, dx, dy } = pending
      pending = null
      if (dx !== 0 || dy !== 0) {
        queue.send({ type: 'scroll', at, dx: Math.round(dx), dy: Math.round(dy) })
      }
    }

    const onWheel = (event: WheelEvent) => {
      const currentSize = sizeRef.current
      const screen = area.querySelector('img') ?? area.querySelector('canvas')
      if (!currentSize || !screen) return
      const rect = screen.getBoundingClientRect()
      if (rect.width === 0 || rect.height === 0) return
      event.preventDefault()
      const clamp = (value: number, max: number) => Math.min(Math.max(Math.round(value), 0), max - 1)
      const at: Point = {
        x: clamp(((event.clientX - rect.left) / rect.width) * currentSize.width, currentSize.width),
        y: clamp(((event.clientY - rect.top) / rect.height) * currentSize.height, currentSize.height),
      }
      const scale = event.deltaMode === 1 ? 40 : event.deltaMode === 2 ? 400 : 1
      const dx = event.deltaX * scale
      const dy = event.deltaY * scale
      if (pending) {
        pending.at = at
        pending.dx += dx
        pending.dy += dy
      } else {
        pending = { at, dx, dy }
      }
      if (timer === undefined) {
        timer = window.setTimeout(flush, 35)
      }
    }

    area.addEventListener('wheel', onWheel, { passive: false })
    return () => {
      area.removeEventListener('wheel', onWheel)
      window.clearTimeout(timer)
    }
  }, [isBrowser, queue])

  // 비율을 지키면서 영역에 꽉 차게 그린다. 요소 크기가 곧 화면 크기이므로 좌표 변환은 그대로 맞다.
  const fit = fitSize(size, area)
  const pointer = {
    onPointerDown,
    onPointerUp,
    onPointerCancel: () => (press.current = null),
    style: fit,
  }

  return (
    <div className="screen">
      <div className="screen-status">
        <span data-state={status}>
          {STATUS_LABEL[status]}
          {status === 'open' && (showVideo ? ' · 영상' : ' · 이미지')}
          {typing && ' · 키보드 입력 중'}
        </span>
        {size && (
          <span>
            {size.width}×{size.height}
          </span>
        )}
      </div>
      <div
        className="screen-frame"
        ref={frame}
        data-typing={typing}
        data-platform={device.platform}
        style={size ? ({ '--screen-aspect': `${size.width} / ${size.height}` } as CSSProperties) : undefined}
      >
        <textarea
          ref={keyboard}
          className="keyboard-capture"
          aria-label={`${device.name} 키보드 입력`}
          autoComplete="off"
          spellCheck={false}
          onKeyDown={onKeyDown}
          onInput={(event) => {
            if (!(event.nativeEvent as InputEvent).isComposing) takeTypedText(event.currentTarget)
          }}
          onCompositionEnd={(event) => takeTypedText(event.currentTarget)}
          onFocus={() => setTyping(true)}
          onBlur={() => setTyping(false)}
        />
        <canvas ref={canvas} hidden={!showVideo} aria-label={`${device.name} 화면`} {...pointer} />
        {!showVideo &&
          (image ? (
            <img src={image} alt={`${device.name} 화면`} draggable={false} {...pointer} />
          ) : (
            <p className="hint">화면을 기다리는 중…</p>
          ))}
        {marks.map((item) => (
          <span
            key={item.id}
            className="touch-mark"
            data-agent={item.agent}
            style={{ left: item.x, top: item.y }}
          />
        ))}
      </div>
      {notice && <p className="hint error">{notice}</p>}
      {device.platform === 'android' && (
        <div className="screen-keys">
          {KEYS.map(({ key, label }) => (
            <button key={key} type="button" onClick={() => send({ type: 'key', key })}>
              {label}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

/** 화면 비율을 지키며 영역 안에 들어가는 가장 큰 크기. 모르면 CSS 기본값에 맡긴다. */
function fitSize(
  size: { width: number; height: number } | null,
  area: { width: number; height: number } | null,
): { width: number; height: number } | undefined {
  if (!size || !area || size.width === 0 || size.height === 0) return undefined
  if (area.width === 0 || area.height === 0) return undefined
  const scale = Math.min(area.width / size.width, area.height / size.height)
  return { width: Math.floor(size.width * scale), height: Math.floor(size.height * scale) }
}
