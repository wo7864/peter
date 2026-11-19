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
      {usage.limit_reached && <span data-level="full">한도 도달</span>}
    </div>
  )
}
