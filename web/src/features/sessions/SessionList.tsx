import type { SessionInfo } from '../../shared/types/SessionInfo'
import { sessionTime, sessionTitle } from './model'
import './sessions.css'

interface Props {
  list: SessionInfo[]
  current: string | null
  onOpen: (id: string) => void
  onCreate: () => void
  onDelete: (id: string) => void
}

export function SessionList({ list, current, onOpen, onCreate, onDelete }: Props) {
  const confirmDelete = (session: SessionInfo) => {
    if (window.confirm(`"${sessionTitle(session)}" 대화를 삭제할까요?`)) onDelete(session.id)
  }

  return (
    <nav className="session-list" aria-label="세션 목록">
      <button type="button" className="new-session" onClick={onCreate}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
          <path d="M12 5v14M5 12h14" />
        </svg>
        새 대화
      </button>
      <ul>
        {list.map((session) => (
          <li key={session.id} data-active={session.id === current}>
            <button type="button" className="open" onClick={() => onOpen(session.id)}>
              <span className="title">
                {session.running && <span className="running-dot" aria-hidden="true" />}
                <span className="title-text">{sessionTitle(session)}</span>
              </span>
              <span className="meta">
                {sessionTime(session.created_at)} · {session.model}
                {session.running && ' · 진행 중'}
              </span>
            </button>
            <button
              type="button"
              className="delete"
              aria-label="삭제"
              title="삭제"
              onClick={() => confirmDelete(session)}
            >
              ×
            </button>
          </li>
        ))}
      </ul>
    </nav>
  )
}
