import { useState } from 'react'
import type { ProviderStatus } from '../../shared/types/ProviderStatus'
import { resetText } from '../usage/model'
import { durationText } from './model'
import './status.css'

/** 공급자별 버전과 실행 요약. 지금 문제가 있을 때만 경고 한 줄을 더한다. */
export function CliStatusView({ status }: { status: ProviderStatus[] | null }) {
  if (status === null) return <p className="set-note">불러오는 중…</p>
  if (status.length === 0) return <p className="set-note">이 백엔드는 실행 상태를 알려 주지 않습니다.</p>
  return (
    <div className="set-group cli-status">
      {status.map((provider) => (
        <ProviderView key={provider.provider} provider={provider} />
      ))}
    </div>
  )
}

function ProviderView({ provider }: { provider: ProviderStatus }) {
  const [now] = useState(() => new Date())
  // 이미 풀린 한도는 보이지 않는다.
  const limited = provider.limited_until !== null && provider.limited_until * 1000 > now.getTime() ? resetText(provider.limited_until, now) : null
  const problem = provider.warning ?? (limited ? `한도 초과: ${limited}까지 다른 모델로 보냅니다` : null)
  return (
    <section className="set-row cli-status-provider">
      <span className="set-row-main">
        <b>
          {provider.provider} <span className="cli-status-muted">{provider.model}{provider.version && ` · v${provider.version}`}</span>
        </b>
        <small>
          실행 {provider.calls}회 · 실패 {provider.failures}회
          {provider.avg_ms !== null && ` · 평균 ${durationText(provider.avg_ms)}`}
        </small>
        {problem && <small className="cli-status-alert">{problem}</small>}
      </span>
      <span className="set-dot" data-tone={problem ? 'warn' : 'ok'} />
    </section>
  )
}
