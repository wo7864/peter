import { useEffect, useRef, useState } from 'react'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { useLeave } from '../../shared/ui/motion'
import './boot.css'

/** 이 시간이 지나도 연결되지 않으면 로딩 대신 연결 오류로 본다. */
const GRACE_MS = 8_000

/** 앱을 열 때 서버에 연결되기 전 화면. 처음에는 로딩만 보이고, 오래 걸리거나 오프라인이면 오류를 알린다. */
export function BootScreen() {
  const narrow = useNarrowScreen()
  const [slow, setSlow] = useState(false)
  const [online, setOnline] = useState(() => navigator.onLine)

  useEffect(() => {
    const timer = window.setTimeout(() => setSlow(true), GRACE_MS)
    const update = () => setOnline(navigator.onLine)
    window.addEventListener('online', update)
    window.addEventListener('offline', update)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('online', update)
      window.removeEventListener('offline', update)
    }
  }, [])

  // 연결되면 작업 화면 위에서 흐려진다.
  const root = useRef<HTMLElement>(null)
  useLeave(root, 'boot')

  const failed = slow || !online
  return (
    <main ref={root} className="boot" data-failed={failed || undefined}>
      <PeterMark />
      {failed ? (
        <div className="boot-error" role="alert">
          <h1>{online ? '서버에 연결할 수 없습니다' : '인터넷에 연결되어 있지 않습니다'}</h1>
          <p>
            {!online
              ? '연결되면 자동으로 다시 시도합니다.'
              : narrow
                ? 'PC가 꺼져 있거나 절전 상태이거나, 휴대폰의 Tailscale 연결이 꺼져 있을 수 있습니다. 계속 다시 시도하고 있습니다.'
                : '서버가 켜져 있는지 확인하세요. 계속 다시 시도하고 있습니다.'}
          </p>
          <button type="button" onClick={() => window.location.reload()}>
            다시 시도
          </button>
        </div>
      ) : (
        <p className="boot-label" role="status">
          불러오는 중
        </p>
      )}
    </main>
  )
}

/** 앱 아이콘(헤드셋을 쓴 알 모양 로봇)을 선으로 옮긴 그림. 렌즈의 고리가 도는 동안이 로딩이다. */
function PeterMark() {
  return (
    <svg className="boot-mark" viewBox="0 0 512 440" aria-hidden="true">
      <ellipse className="boot-shadow" cx="256" cy="418" rx="112" ry="10" />
      <g className="boot-float">
        <g transform="rotate(-7 256 270)">
          <path className="boot-band" d="M96 232A160 160 0 0 1 416 232" />
          <rect className="boot-part" x="46" y="198" width="42" height="104" rx="21" />
          <rect className="boot-part" x="424" y="198" width="42" height="104" rx="21" />
          <path
            className="boot-part"
            d="M256 140C352 140 444 172 444 246C444 318 380 380 256 380C132 380 68 318 68 246C68 172 160 140 256 140Z"
          />
          <ellipse className="boot-eye" cx="186" cy="256" rx="22" ry="32" />
          <g transform="translate(318 256)">
            <circle className="boot-track" r="60" />
            <circle className="boot-arc" r="60" pathLength="100" />
            <circle className="boot-iris" r="20" />
          </g>
        </g>
      </g>
    </svg>
  )
}
