import { useEffect, useState, type ReactNode } from 'react'
import { getJson, HttpError } from '../../shared/api/http'

type AuthState = 'checking' | 'ok' | 'unauthorized' | 'unreachable'

const MESSAGE: Record<Exclude<AuthState, 'ok'>, string> = {
  checking: '서버 인증을 확인하는 중입니다.',
  unauthorized: '토큰이 올바르지 않습니다. 서버 콘솔에 출력된 주소로 다시 접속하세요.',
  unreachable: '서버에 연결할 수 없습니다. 서버가 뜨면 자동으로 다시 연결합니다.',
}

const RETRY_MS = 2_000

/** 토큰으로 서버 인증을 확인한 뒤에만 `children`을 보여준다. 서버가 아직 없으면 주기적으로 다시 확인한다. */
export function AuthGate({
  token,
  children,
  onUnauthorized,
  waiting,
}: {
  token: string
  children: ReactNode
  /** 확인 중이거나 서버에 닿지 않을 때 문구 대신 보여 줄 화면(휴대폰 연결 화면). */
  waiting?: ReactNode
  /** 토큰이 틀렸을 때(서버가 다시 켜져 바뀜). 있으면 메시지 대신 이것을 부른다. */
  onUnauthorized?: () => void
}) {
  const [state, setState] = useState<AuthState>('checking')

  useEffect(() => {
    let cancelled = false
    let timer: number | undefined
    const check = () =>
      getJson('/api/health', token)
        .then(() => !cancelled && setState('ok'))
        .catch((error: unknown) => {
          if (cancelled) return
          const unauthorized = error instanceof HttpError && error.status === 401
          if (unauthorized && onUnauthorized) {
            onUnauthorized()
            return
          }
          setState(unauthorized ? 'unauthorized' : 'unreachable')
          if (!unauthorized) timer = window.setTimeout(check, RETRY_MS)
        })
    void check()
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [token, onUnauthorized])

  if (state === 'ok') return children
  if (waiting && state !== 'unauthorized') return waiting
  return <p className={state === 'checking' ? 'hint' : 'hint error'}>{MESSAGE[state]}</p>
}
