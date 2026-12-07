/** 서버(`/api/router`)가 알려 주는, 역할별로 쓰는 모델과 고를 수 있는 모델. */
export interface RouterRoles {
  think: string
  code: string
  options: { id: string; label: string }[]
}

export type RoleName = 'think' | 'code'

export const ROLE_TEXT: Record<RoleName, { title: string; hint: string }> = {
  think: { title: '생각·계획', hint: '계획, 설계, 분석처럼 깊이 생각할 일 (/think)' },
  code: { title: '코딩·일반', hint: '코딩과 가벼운 일, 기본 응답 (/code)' },
}

/** 선택을 서버에 보내기 전에 화면에 먼저 반영한 값. */
export function withRole(roles: RouterRoles, role: RoleName, model: string): RouterRoles {
  return roles.options.some((option) => option.id === model) ? { ...roles, [role]: model } : roles
}

export function labelOf(roles: RouterRoles, id: string): string {
  return roles.options.find((option) => option.id === id)?.label ?? id
}
