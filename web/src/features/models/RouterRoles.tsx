import { useEffect, useState } from 'react'
import { labelOf, ROLE_TEXT, type RoleName } from './model'
import { type RouterRolesState, useRouterRoles } from './useRouterRoles'
import './models.css'

const ROLES: RoleName[] = ['think', 'code']

/** 생각·코딩 역할마다 쓸 모델을 고르는 목록. */
export function RouterRolesView({ state }: { state: RouterRolesState }) {
  const { roles, error, select } = state
  if (roles === null) return null
  return (
    <div className="router-roles">
      {ROLES.map((role) => (
        <label key={role} className="router-role">
          <span className="router-role-title">{ROLE_TEXT[role].title}</span>
          <select
            value={roles[role]}
            aria-label={`${ROLE_TEXT[role].title} 모델`}
            onChange={(event) => select(role, event.target.value)}
          >
            {roles.options.map((option) => (
              <option key={option.id} value={option.id}>
                {option.label}
              </option>
            ))}
          </select>
          <span className="router-role-hint">{ROLE_TEXT[role].hint}</span>
        </label>
      ))}
      <p className="router-roles-note">바꾸면 다음 메시지부터 적용돼요. 이어지던 대화는 새 모델에게 원문으로 넘겨 줘요.</p>
      {error && <p className="router-roles-error">{error}</p>}
    </div>
  )
}

/** 상단 바의 "모델 선택" 단추. 누르면 역할별 모델 선택을 띄운다. */
export function RouterRolesButton() {
  const state = useRouterRoles()
  const [open, setOpen] = useState(false)
  useEffect(() => {
    if (!open) return
    const close = (event: MouseEvent) => {
      if (!(event.target instanceof Element) || !event.target.closest('.router-roles-anchor')) setOpen(false)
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
  const { roles } = state
  if (roles === null) return null
  return (
    <span className="cli-status-anchor router-roles-anchor">
      <button
        type="button"
        className="cli-status-button"
        title="생각·계획과 코딩에 쓸 모델을 고릅니다"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        {labelOf(roles, roles.think)} · {labelOf(roles, roles.code)}
      </button>
      {open && (
        <div className="cli-status-popover" role="dialog" aria-label="모델 선택">
          <RouterRolesView state={state} />
        </div>
      )}
    </span>
  )
}
