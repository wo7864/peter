import { useServerConnection } from './useServerConnection'

const AUTH_LABEL = {
  checking: '인증 확인 중',
  ok: '인증됨',
  unauthorized: '토큰이 올바르지 않습니다',
  unreachable: '서버에 연결할 수 없습니다',
} as const

const SOCKET_LABEL = {
  connecting: '연결 중',
  open: '연결됨',
  closed: '끊김(재연결 대기)',
} as const

export function ConnectionStatus({ token }: { token: string }) {
  const { auth, socket, serverVersion } = useServerConnection(token)

  return (
    <dl className="connection">
      <dt>서버</dt>
      <dd data-state={auth}>{AUTH_LABEL[auth]}</dd>
      <dt>이벤트 스트림</dt>
      <dd data-state={socket}>{auth === 'ok' ? SOCKET_LABEL[socket] : '-'}</dd>
      <dt>서버 버전</dt>
      <dd>{serverVersion ?? '-'}</dd>
    </dl>
  )
}
