import type { AccountUsage } from '../../shared/types/AccountUsage'
import { limitReached, providerLabel, tokenText, usageLines } from './model'
import './usage.css'

/** 상단 바의 공급자별 플랜·한도 사용률과 누적 토큰. */
export function UsageBadge({ usages }: { usages: AccountUsage[] }) {
  if (usages.length === 0) return null
  return (
    <div className="usage-badge">
      {usages.map((usage, index) => (
        <ProviderUsage key={usage.provider ?? index} usage={usage} />
      ))}
    </div>
  )
}

function ProviderUsage({ usage }: { usage: AccountUsage }) {
  const lines = usageLines(usage)
  const provider = providerLabel(usage)
  const tokens = tokenText(usage.tokens)
  return (
    <div className="usage-provider" title={usage.model ?? '계정 한도 사용률'}>
      {provider && <span className="provider">{provider}</span>}
      {usage.plan && <span className="plan">{usage.plan}</span>}
      {lines.map((line) => (
        <span
          key={line.label}
          className="usage-line"
          data-level={line.level}
          title={line.resets ? `${line.resets} 초기화` : undefined}
        >
          {line.label}
          <span className="usage-bar" aria-hidden="true">
            <span style={{ width: `${Math.min(line.percent, 100)}%` }} />
          </span>
          <span className="usage-percent">{line.percent}%</span>
        </span>
      ))}
      {tokens && (
        <span className="usage-tokens" title="서버를 띄운 뒤 누적. 비용은 CLI가 알려 준 API 가격 기준 참고값">
          {tokens}
        </span>
      )}
      {limitReached(usage) && <span data-level="full">한도 도달</span>}
    </div>
  )
}
