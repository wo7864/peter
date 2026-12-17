/** 전역 단축키 창이 보낼 곳을 정하려고, 마지막으로 말을 건 프로젝트를 기억한다. */
const KEY = 'peter.voice.project'

export function rememberProject(id: string): void {
  localStorage.setItem(KEY, id)
}

export function lastProject(): string | null {
  return localStorage.getItem(KEY)
}
