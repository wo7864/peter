import { showToast } from '../../shared/ui/toastStore'
import { useCallback } from 'react'
import { postJson } from '../../shared/api/http'
import type { SendMessageRequest } from '../../shared/types/SendMessageRequest'
import { Markdown } from '../chat/MarkdownView'
import type { ChatItem } from '../chat/model'
import { useChatStore } from '../chat/store'
import { A2uiSurfaceView, type A2uiActionHandler } from './A2uiSurfaceView'
import { actionText, hasA2ui, parseActionText, splitA2ui } from './extract'
import { actionMessage, applyMessages, createdSurfaceId, emptySurfaceSet, type SurfaceSet } from './protocol'

// 채팅과 A2UI를 잇는 부분. 에이전트 답변의 ```a2ui 블록을 화면으로 그리고, 버튼 조작은 사용자 메시지로 에이전트에게 돌려보낸다.

interface ChatSurfaces {
  set: SurfaceSet
  /** 화면 id → 그 화면을 마지막으로 만든 블록(`항목키:블록번호`). 화면은 그 자리에 그린다. */
  placement: Record<string, string>
}

let lastItems: ChatItem[] | null = null
let lastResult: ChatSurfaces = { set: emptySurfaceSet(), placement: {} }

/** 대화 전체의 A2UI 메시지를 차례로 반영한 화면 상태. 같은 항목 배열이면 다시 계산하지 않는다. */
function chatSurfaces(items: ChatItem[]): ChatSurfaces {
  if (items === lastItems) return lastResult
  let set = emptySurfaceSet()
  const placement: Record<string, string> = {}
  for (const item of items) {
    if (item.kind !== 'assistant' || !hasA2ui(item.text)) continue
    splitA2ui(item.text).forEach((segment, index) => {
      if (segment.type !== 'a2ui') return
      for (const message of segment.messages) {
        const created = createdSurfaceId(message)
        if (created) placement[created] = `${item.key}:${index}`
      }
      set = applyMessages(segment.messages, set)
    })
  }
  lastItems = items
  lastResult = { set, placement }
  return lastResult
}

/** 에이전트 답변 본문. A2UI 블록이 없으면 마크다운만 그린다. */
export function AssistantContent({ text, itemKey, token, sessionId }: { text: string; itemKey: string; token: string; sessionId?: string }) {
  if (!hasA2ui(text)) return <Markdown text={text} />
  return <A2uiAssistant text={text} itemKey={itemKey} token={token} sessionId={sessionId} />
}

function A2uiAssistant({ text, itemKey, token, sessionId }: { text: string; itemKey: string; token: string; sessionId?: string }) {
  const items = useChatStore((state) => state.items)
  const { set, placement } = chatSurfaces(items)
  const onAction = useCallback<A2uiActionHandler>(
    async (event, label, dataModel) => {
      if (!sessionId) return
      const summary = event.userMessage || (label ? `‘${label}’ 선택` : event.name)
      const body: SendMessageRequest = { text: actionText(summary, actionMessage(event, dataModel)) }
      try {
        await postJson(`/api/sessions/${sessionId}/messages`, token, body)
      } catch (cause) {
        showToast(`보내지 못했습니다: ${String(cause)}`, 'error')
      }
    },
    [sessionId, token],
  )
  return (
    <>
      {splitA2ui(text).map((segment, index) => {
        if (segment.type === 'text') return <Markdown key={index} text={segment.text} />
        const here = `${itemKey}:${index}`
        const ids = Object.keys(placement).filter((id) => placement[id] === here)
        const shown = ids.filter((id) => set.surfaces[id])
        // 기존 화면을 갱신만 하는 블록은 따로 그릴 것이 없다.
        if (segment.complete && ids.length === 0 && segment.errors.length === 0) return null
        return (
          <div key={index} className="a2ui-block">
            {shown.map((id) => (
              <A2uiSurfaceView key={id} surface={set.surfaces[id]} inputKey={`${sessionId ?? ''}:${id}`} onAction={onAction} disabled={!sessionId} />
            ))}
            {!segment.complete && shown.length === 0 && <div className="a2ui-pending" aria-label="화면을 그리는 중" />}
            {segment.complete && ids.length > 0 && shown.length === 0 && <p className="a2ui-note">닫힌 화면입니다.</p>}
            {segment.complete && segment.errors.length > 0 && <p className="a2ui-errors">{segment.errors.join(' ')}</p>}
          </div>
        )
      })}
    </>
  )
}

/** 사용자 말풍선 글. A2UI 조작으로 보낸 메시지면 JSON 대신 요약만 보인다. */
export function UserContent({ text }: { text: string }) {
  const action = parseActionText(text)
  if (!action) return <p>{text}</p>
  return <p className="a2ui-action-chip">{action.summary}</p>
}
