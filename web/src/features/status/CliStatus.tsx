import { useEffect, useState } from 'react'
import type { CliCall } from '../../shared/types/CliCall'
import type { ProviderStatus } from '../../shared/types/ProviderStatus'
import { resetText } from '../usage/model'
import { durationText, hasTrouble } from './model'
import { CLOSED_POLL_MS, OPEN_POLL_MS, useCliStatus } from './useCliStatus'
import './status.css'

const OUTCOME_LABEL: Record<string, string> = {
  completed: '완료',
  cancelled: '취소',
  limit: '한도',
  transient: '일시 오류',
  fatal: '오류',
}

function timeText(ms: number): string {
  return new Date(ms).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false })
}

/** 공급자별 버전·한도·오류 요약과 최근 실행 목록. */
export function CliStatusView({ status }: { status: ProviderStatus[] | null }) {
  if (status === null) return <p className="cli-status-empty">불러오는 중…</p>
  if (status.length === 0) return <p className="cli-status-empty">이 백엔드는 실행 상태를 알려 주지 않습니다.</p>
  return (
    <div className="cli-status">
      {status.map((provider) => (
        <ProviderView key={provider.provider} provider={provider} />
      ))}
    </div>
  )
}

function ProviderView({ provider }: { provider: ProviderStatus }) {
  const [now] = useState(() => new Date())
  const limited = resetText(provider.limited_until, now)
  return (
    <section className="cli-status-provider">
      <header>
        <strong>{provider.provider}</strong>
        <span className="cli-status-muted">{provider.model}</span>
        {provider.version && <span className="cli-status-muted">v{provider.version}</span>}
      </header>
      {provider.warning && <p className="cli-status-alert">{provider.warning}</p>}
      {limited && <p className="cli-status-alert">한도 초과: {limited}까지 다른 모델로 보냅니다</p>}
      <p className="cli-status-muted">
        실행 {provider.calls}회 · 실패 {provider.failures}회
        {provider.avg_ms !== null && ` · 평균 ${durationText(provider.avg_ms)}`}
      </p>
      {provider.last_error && (
        <p className="cli-status-error" title={provider.last_error}>
          마지막 오류{provider.last_error_at !== null && ` (${timeText(provider.last_error_at)})`}: {provider.last_error}
        </p>
      )}
      {provider.recent.length > 0 && (
        <ol className="cli-status-calls">
          {provider.recent.map((call, index) => (
            <CallRow key={`${call.at_ms}-${index}`} call={call} />
          ))}
        </ol>
      )}
    </section>
  )
}

function CallRow({ call }: { call: CliCall }) {
  return (
    <li data-outcome={call.outcome} title={call.error ?? call.session ?? undefined}>
      <span className="cli-status-time">{timeText(call.at_ms)}</span>
      <span className="cli-status-outcome">
        {OUTCOME_LABEL[call.outcome] ?? call.outcome}
        {call.retried && ' → 재시도'}
      </span>
      <span className="cli-status-duration">{durationText(call.duration_ms)}</span>
      <span className="cli-status-detail">
        {call.error ?? `${call.input_tokens.toLocaleString()} → ${call.output_tokens.toLocaleString()} 토큰`}
      </span>
    </li>
  )
}

/** 상단 바의 "모델 상태" 단추. 누르면 상태를 띄운다. 문제가 있으면 경고색이 된다. */
export function CliStatusButton({ token }: { token: string }) {
  const [open, setOpen] = useState(false)
  // 닫혀 있어도 경고색을 보이려고 1분마다는 읽는다.
  const status = useCliStatus(token, open ? OPEN_POLL_MS : CLOSED_POLL_MS)
  const trouble = hasTrouble(status)
  useEffect(() => {
    if (!open) return
    const close = (event: MouseEvent) => {
      if (!(event.target instanceof Element) || !event.target.closest('.cli-status-anchor')) setOpen(false)
    }
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false)
    }
    document.addEventListener('mousedown', close)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('mousedown', close)
      document.removeEventListener('keydown', escape)
    }
  }, [open])
  if (status !== null && status.length === 0) return null
  return (
    <span className="cli-status-anchor">
      <button
        type="button"
        className="cli-status-button"
        data-trouble={trouble}
        title="모델 CLI의 최근 실행, 오류, 응답 시간, 한도, 버전"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        {trouble ? '⚠ 모델 상태' : '모델 상태'}
      </button>
      {open && (
        <div className="cli-status-popover" role="dialog" aria-label="모델 상태">
          <CliStatusView status={status} />
        </div>
      )}
    </span>
  )
}
