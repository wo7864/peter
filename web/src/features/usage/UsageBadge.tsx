import type { AccountUsage } from '../../shared/types/AccountUsage'
import { usageLines } from './model'
import './usage.css'

/** 상단 바의 계정 플랜·한도 사용률. */
export function UsageBadge({ usage }: { usage: AccountUsage | null }) {
  if (!usage) return null
  const lines = usageLines(usage)
  return (
    <div className="usage-badge" title="Codex 계정 한도 사용률">
      {usage.plan && <span className="plan">{usage.plan}</span>}
      {lines.map((line) => (
        <span key={line.label} data-level={line.level}>
          {line.label} {line.percent}%{line.resets && <small> ({line.resets} 초기화)</small>}
        </span>
      ))}
      {usage.limit_reached && <span data-level="full">한도 도달</span>}
    </div>
  )
}
