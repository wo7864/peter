import type { ReactNode } from 'react'
import { Icon } from './icons'
import './ui.css'

interface Props {
  title: ReactNode
  /** 제목 아래 작은 줄(모델·연결 상태 등). */
  subtitle?: ReactNode
  /** 뒤로 버튼. 없으면 루트 화면이다. */
  back?: { label: string; onBack: () => void }
  /** 오른쪽 동작 버튼들. */
  actions?: ReactNode
  /** 큰 제목(탭 루트 화면). */
  large?: boolean
}

/** 휴대폰 화면 상단 바: `[‹ 부모] 제목 [동작]`. 상태 표시줄(Safe Area) 아래에 놓인다. */
export function TopBar({ title, subtitle, back, actions, large }: Props) {
  return (
    <header className={large ? 'm-topbar large' : 'm-topbar'}>
      {back && (
        <button type="button" className="m-icon-btn m-back" aria-label={`${back.label}(으)로 돌아가기`} onClick={back.onBack}>
          <Icon name="back" />
        </button>
      )}
      <div className="m-title">
        <h1>{title}</h1>
        {subtitle && <div className="m-subtitle">{subtitle}</div>}
      </div>
      {actions && <div className="m-actions">{actions}</div>}
    </header>
  )
}

/** 상단 바·목록에 쓰는 44pt 아이콘 버튼. */
export function IconButton({
  label,
  onClick,
  children,
  disabled,
  className,
}: {
  label: string
  onClick: () => void
  children: ReactNode
  disabled?: boolean
  className?: string
}) {
  return (
    <button
      type="button"
      className={className ? `m-icon-btn ${className}` : 'm-icon-btn'}
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onClick}
    >
      {children}
    </button>
  )
}
