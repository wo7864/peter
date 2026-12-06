import type { ReactNode } from 'react'
import { Icon, type IconName } from './icons'
import './ui.css'

/** 내용이 없을 때 보여 주는 안내. */
export function EmptyState({
  icon,
  title,
  description,
  action,
}: {
  icon: IconName
  title: string
  description?: ReactNode
  action?: ReactNode
}) {
  return (
    <div className="m-empty">
      <span className="m-empty-icon">
        <Icon name={icon} size={28} />
      </span>
      <p className="m-empty-title">{title}</p>
      {description && <p className="m-empty-desc">{description}</p>}
      {action}
    </div>
  )
}

/** 목록을 읽는 동안의 자리 표시. */
export function SkeletonList({ rows = 5, label = '불러오는 중' }: { rows?: number; label?: string }) {
  return (
    <div className="m-skeleton-list" role="status" aria-label={label}>
      {Array.from({ length: rows }, (_, index) => (
        <div key={index} className="m-skeleton-row" aria-hidden="true">
          <span className="m-skeleton" style={{ width: `${70 - (index % 3) * 12}%` }} />
          <span className="m-skeleton short" />
        </div>
      ))}
    </div>
  )
}
