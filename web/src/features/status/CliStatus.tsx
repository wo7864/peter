import { useState } from 'react'
import type { CliCall } from '../../shared/types/CliCall'
import type { ProviderStatus } from '../../shared/types/ProviderStatus'
import { resetText } from '../usage/model'
import { durationText } from './model'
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
