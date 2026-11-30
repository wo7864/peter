import type { GameInfo } from '../../shared/types/GameInfo'
import { sessionTime } from '../sessions/model'
import { parseJournal } from './journal'
import { useGameJournal, useGameSessions } from './useGuide'

/** 에이전트가 판마다 남긴 진행 기록. 최근 항목이 위에 온다. */
export function JournalTab({ token, game }: { token: string; game: GameInfo }) {
  const journal = useGameJournal(token, game.id)
  const entries = parseJournal(journal.data?.text ?? '')

  return (
    <div className="records-tab">
      {journal.error && <p className="overview-error">{journal.error}</p>}
      {journal.data && (
        <p className="overview-meta">
          <code>{journal.data.path}</code> · 에이전트가 <code>irpg_journal</code>로 판마다 덧붙인다
        </p>
      )}
      {!journal.data && !journal.error && <p className="hint">불러오는 중…</p>}
      {journal.data && entries.length === 0 && <p className="hint">아직 기록이 없습니다.</p>}
      <ol className="journal">
        {entries.map((entry, index) => (
          <li key={entries.length - index} className="journal-entry">
            <div className="journal-head">
              {entry.run !== null && <span className="screen-pill">{entry.run}판</span>}
              <b>{entry.title}</b>
            </div>
            {entry.lines.length > 0 && (
              <ul>
                {entry.lines.map((line, lineIndex) => (
                  <li key={lineIndex}>{line}</li>
                ))}
              </ul>
            )}
          </li>
        ))}
      </ol>
    </div>
  )
}

/** 이 게임 도구를 부른 세션. 열면 작업 공간에서 그 대화를 본다. */
export function SessionsTab({
  token,
  game,
  onOpenSession,
}: {
  token: string
  game: GameInfo
  onOpenSession: (id: string) => void
}) {
  const sessions = useGameSessions(token, game.id)
  const list = sessions.data ?? []

  return (
    <div className="records-tab">
      {sessions.error && <p className="overview-error">{sessions.error}</p>}
      {!sessions.data && !sessions.error && <p className="hint">불러오는 중…</p>}
      {sessions.data && list.length === 0 && <p className="hint">이 게임을 플레이한 세션이 없습니다.</p>}
      <ul className="play-sessions">
        {list.map((session) => (
          <li key={session.id}>
            <button type="button" onClick={() => onOpenSession(session.id)}>
              <span className="play-session-head">
                {session.running && <span className="running-dot" aria-hidden="true" />}
                <span className="play-session-time">{sessionTime(session.created_at)}</span>
                <span className="screen-pill">{session.scheduled ? '예약' : '직접 지시'}</span>
                <span className="play-session-calls">
                  게임 도구 {session.game_calls} · 전체 {session.tool_calls}
                </span>
              </span>
              <span className="play-session-result">
                {session.running ? '진행 중…' : (session.result ?? '답 없음')}
              </span>
            </button>
          </li>
        ))}
      </ul>
      <p className="overview-meta">최근 세션 중 이 게임 도구를 부른 것만, 최대 40개.</p>
    </div>
  )
}
