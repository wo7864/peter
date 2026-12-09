import { showToast } from '../../shared/ui/toastStore'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { useState } from 'react'
import { postJson } from '../../shared/api/http'
import { AssistantContent, UserContent } from '../a2ui/ChatA2ui'
import { Collapsible } from './Collapsible'
import { CalendarToolCard } from './CalendarToolCard'
import { DecisionCard } from './DecisionCard'
import { decisionOf } from './decision'
import type { ChatItem } from './model'
import { useChatStore } from './store'

const FROM_LABEL = { coordinator: '코디네이터', peter: 'Peter' } as const

export function ChatItemView({ item, sessionId }: { item: ChatItem; sessionId?: string }) {
  switch (item.kind) {
    case 'user':
      return (
        <div className="item user" data-from={item.from}>
          {item.from && <span className="from">{FROM_LABEL[item.from]}</span>}
          {item.from ? <Collapsible text={item.text} /> : <UserContent text={item.text} />}
          {item.queued && <span className="tag">진행 중에 보냄</span>}
        </div>
      )
    case 'assistant':
      return (
        <div className="item assistant">
          <AssistantContent text={item.text} itemKey={item.key} sessionId={sessionId} />
        </div>
      )
    case 'thinking':
      return null
    case 'tool':
      // 도구 호출은 보이지 않는다. 성공한 캘린더 도구만 일정 카드로, 결정 카드(`ask_user`)는 고를 수 있는 버튼으로 보여 준다.
      if (item.name.startsWith('calendar_') && item.status === 'done') {
        return <CalendarToolCard name={item.name} summary={item.summary} />
      }
      if (item.name === 'ask_user' && sessionId) {
        const decision = decisionOf(item.input)
        if (decision) return <DecisionCard decision={decision} sessionId={sessionId} cardKey={item.key} />
      }
      return null
    case 'notice':
      return <p className={`item notice ${item.level}`}>{item.text}</p>
    case 'checkpoint':
      return sessionId ? <CheckpointView commit={item.commit} before={item.before} sessionId={sessionId} /> : null
  }
}

/** 작업 폴더를 이 지점으로 되돌리는 버튼. 되돌리기 전 상태도 서버가 체크포인트로 남긴다. */
function CheckpointView({
  commit,
  before,
  sessionId,
}: {
  commit: string
  before: 'turn' | 'restore'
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
      await postJson(`/api/sessions/${sessionId}/checkpoints/${commit}/restore`)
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
