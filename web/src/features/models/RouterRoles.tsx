import { ROLE_TEXT, type RoleName } from './model'
import type { RouterRolesState } from './useRouterRoles'
import './models.css'

const ROLES: RoleName[] = ['think', 'code']

/** 생각·코딩 역할마다 쓸 모델을 고르는 목록. */
export function RouterRolesView({ state }: { state: RouterRolesState }) {
  const { roles, error, select } = state
  if (roles === null) return null
  return (
    <div className="router-roles">
      <div className="set-group">
        {ROLES.map((role) => (
          <label key={role} className="set-row router-role">
            <span className="set-row-main">
              <b>{ROLE_TEXT[role].title}</b>
              <small>{ROLE_TEXT[role].hint}</small>
            </span>
            <select value={roles[role]} aria-label={`${ROLE_TEXT[role].title} 모델`} onChange={(event) => select(role, event.target.value)}>
              {roles.options.map((option) => (
                <option key={option.id} value={option.id}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>
        ))}
      </div>
      <p className="set-note">바꾸면 다음 메시지부터 적용돼요. 이어지던 대화는 새 모델에게 원문으로 넘겨 줘요.</p>
      {error && <p className="set-note error">{error}</p>}
    </div>
  )
}
