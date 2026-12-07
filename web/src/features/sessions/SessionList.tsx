import { confirmDialog } from '../../shared/ui/confirmStore'
import type { SessionInfo } from '../../shared/types/SessionInfo'
import { placeLabel, sessionTime, sessionTitle } from './model'
import './sessions.css'

interface Props {
  list: SessionInfo[]
  current: string | null
  onOpen: (id: string) => void
  onCreate: () => void
  /** 작업 폴더를 정해 새 대화를 만든다. */
  onCreateInFolder: () => void
  onDelete: (id: string) => void
}

export function SessionList({ list, current, onOpen, onCreate, onCreateInFolder, onDelete }: Props) {
  const confirmDelete = async (session: SessionInfo) => {
    if (await confirmDialog(`"${sessionTitle(session)}" 대화를 삭제할까요?`, '삭제')) onDelete(session.id)
  }

  return (
    <nav className="session-list" aria-label="세션 목록">
      <button type="button" className="new-session" onClick={onCreate}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
          <path d="M12 5v14M5 12h14" />
        </svg>
        새 대화
      </button>
      <button
        type="button"
        className="new-session"
        onClick={onCreateInFolder}
        title="PC의 폴더를 정하면 에이전트가 그 폴더에서 파일을 고치고 명령을 실행합니다"
      >
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
        </svg>
        폴더에서 새 대화
      </button>
      <ul>
        {list.map((session) => (
          <li key={session.id} data-active={session.id === current}>
            <button
              type="button"
              className="open"
              onClick={() => onOpen(session.id)}
              title={session.work_dir ?? undefined}
            >
              <span className="title">
                {session.running && <span className="running-dot" aria-hidden="true" />}
                <span className="title-text">{sessionTitle(session)}</span>
              </span>
              <span className="meta">
                {sessionTime(session.created_at)} · {placeLabel(session) ?? session.model}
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
