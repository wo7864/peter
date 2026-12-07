import { showToast } from '../../shared/ui/toastStore'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { useState } from 'react'
import { postJson } from '../../shared/api/http'
import { AssistantContent, UserContent } from '../a2ui/ChatA2ui'
import { CalendarToolCard } from './CalendarToolCard'
import { DecisionCard } from './DecisionCard'
import { decisionOf } from './decision'
import { toolLabel, type ChatItem, type ToolStatus } from './model'
import { useChatStore } from './store'

const TOOL_STATUS_LABEL = {
  pending: '준비 중',
  running: '실행 중',
  done: '완료',
  error: '오류',
} as const

export function ChatItemView({ item, token, sessionId }: { item: ChatItem; token: string; sessionId?: string }) {
  switch (item.kind) {
    case 'user':
      return (
        <div className="item user">
          <UserContent text={item.text} />
          {item.queued && <span className="tag">진행 중에 보냄</span>}
        </div>
      )
    case 'assistant':
      return (
        <div className="item assistant">
          <AssistantContent text={item.text} itemKey={item.key} token={token} sessionId={sessionId} />
        </div>
      )
    case 'thinking':
      return (
        <details className="item thinking">
          <summary>생각</summary>
          <p>{item.text}</p>
        </details>
      )
    case 'tool':
      // 캘린더 도구는 성공하면 일반 도구 카드 대신 일정 카드로 보여 준다.
      if (item.name.startsWith('calendar_') && item.status === 'done') {
        return <CalendarToolCard name={item.name} summary={item.summary} token={token} />
      }
      // 코디네이터의 결정 카드(`ask_user`)는 고를 수 있는 버튼으로 보여 준다.
      if (item.name === 'ask_user' && sessionId) {
        const decision = decisionOf(item.input)
        if (decision) return <DecisionCard decision={decision} token={token} sessionId={sessionId} cardKey={item.key} />
      }
      return (
        <details className="item tool" data-status={item.status}>
          <summary>
            <ToolStatusIcon status={item.status} />
            <span className="tool-label">{toolLabel(item.name, item.input) ?? item.name}</span>
            {toolLabel(item.name, item.input) !== null && <code>{item.name}</code>}
            <span className="tag">{TOOL_STATUS_LABEL[item.status]}</span>
          </summary>
          {item.input !== undefined && <pre>{JSON.stringify(item.input, null, 2)}</pre>}
          {item.summary !== null && <pre className="result">{item.summary}</pre>}
        </details>
      )
    case 'notice':
      return <p className={`item notice ${item.level}`}>{item.text}</p>
    case 'checkpoint':
      return sessionId ? <CheckpointView commit={item.commit} before={item.before} token={token} sessionId={sessionId} /> : null
  }
}

/** 작업 폴더를 이 지점으로 되돌리는 버튼. 되돌리기 전 상태도 서버가 체크포인트로 남긴다. */
function CheckpointView({
  commit,
  before,
  token,
  sessionId,
}: {
  commit: string
  before: 'turn' | 'restore'
  token: string
  sessionId: string
}) {
  const running = useChatStore((state) => state.running)
  const [busy, setBusy] = useState(false)
  const label = before === 'turn' ? '이 턴 전으로 되돌리기' : '되돌리기 취소'
  const restore = async () => {
    const question =
      before === 'turn'
        ? '작업 폴더의 파일을 이 턴을 시작하기 전 상태로 되돌릴까요? 커밋은 그대로 두고, 차이는 커밋하지 않은 변경으로 남습니다.'
        : '되돌리기 전 상태로 파일을 다시 바꿀까요?'
    if (!(await confirmDialog(question, '되돌리기'))) return
    setBusy(true)
    try {
      await postJson(`/api/sessions/${sessionId}/checkpoints/${commit}/restore`, token)
    } catch (cause) {
      showToast(`되돌리지 못했습니다: ${String(cause)}`, 'error')
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="item checkpoint">
      <button type="button" disabled={running || busy} onClick={() => void restore()} title={`체크포인트 ${commit.slice(0, 7)}`}>
        ↺ {label}
      </button>
    </div>
  )
}

export function ToolStatusIcon({ status }: { status: ToolStatus }) {
  const path = { pending: 'M21 12a9 9 0 1 1-6.2-8.6', running: 'M21 12a9 9 0 1 1-6.2-8.6', done: 'M5 12l5 5 9-10', error: 'M6 6l12 12M18 6L6 18' }[status]
  return (
    <svg className="tool-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" aria-hidden="true">
      <path d={path} />
    </svg>
  )
}
