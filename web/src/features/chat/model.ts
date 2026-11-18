import type { SessionEvent } from '../../shared/types/SessionEvent'
import type { TodoItem } from '../../shared/types/TodoItem'

export type ToolStatus = 'pending' | 'running' | 'done' | 'error'

export type ChatItem =
  | { kind: 'user'; key: string; text: string; queued: boolean }
  | { kind: 'assistant'; key: string; text: string }
  | { kind: 'thinking'; key: string; text: string }
  | {
      kind: 'tool'
      key: string
      id: string
      name: string
      input: unknown
      status: ToolStatus
      summary: string | null
    }
  | { kind: 'notice'; key: string; level: 'info' | 'error'; text: string }

export interface ChatState {
  items: ChatItem[]
  /** 마지막으로 반영한 이벤트 번호. 재접속 시 이 번호 이후부터 받는다. */
  lastSeq: number
  running: boolean
  /** 에이전트의 현재 계획. `todo_updated`가 올 때마다 통째로 바뀐다. */
  todos: TodoItem[]
  usage: { input: number; output: number }
}

export const initialChatState: ChatState = {
  items: [],
  lastSeq: 0,
  running: false,
  todos: [],
  usage: { input: 0, output: 0 },
}

/** 세션 이벤트를 화면 상태에 반영한다. 이미 반영한 seq는 무시한다(재접속 중복 대비). */
export function reduceChat(state: ChatState, { seq, event }: SessionEvent): ChatState {
  if (seq <= state.lastSeq) return state
  const next = { ...state, lastSeq: seq }
  const key = String(seq)

  switch (event.type) {
    case 'user_message':
      return { ...next, items: [...state.items, { kind: 'user', key, text: event.text, queued: event.queued }] }
    case 'turn_started':
      return { ...next, running: true }
    case 'text_delta':
      return { ...next, items: appendText(state.items, 'assistant', key, event.text) }
    case 'thinking_delta':
      return { ...next, items: appendText(state.items, 'thinking', key, event.text) }
    case 'tool_call_started':
      return {
        ...next,
        items: [
          ...state.items,
          { kind: 'tool', key, id: event.id, name: event.name, input: undefined, status: 'pending', summary: null },
        ],
      }
    case 'tool_call_running':
      return {
        ...next,
        items: upsertTool(state.items, key, event.id, event.name, (tool) => ({
          ...tool,
          input: event.input,
          status: 'running',
        })),
      }
    case 'tool_call_finished':
      return {
        ...next,
        items: upsertTool(state.items, key, event.id, '', (tool) => ({
          ...tool,
          status: event.is_error ? 'error' : 'done',
          summary: event.summary,
        })),
      }
    case 'todo_updated':
      return { ...next, todos: event.todos }
    case 'compacted':
      return {
        ...next,
        items: [
          ...state.items,
          { kind: 'notice', key, level: 'info', text: `이전 대화 ${event.replaced.length}개 메시지를 요약해 압축했습니다.` },
        ],
      }
    case 'response_finished':
      return {
        ...next,
        usage: {
          input: state.usage.input + event.usage.input_tokens,
          output: state.usage.output + event.usage.output_tokens,
        },
      }
    case 'turn_finished':
      return {
        ...next,
        running: false,
        items:
          event.reason === 'cancelled'
            ? [...state.items, { kind: 'notice', key, level: 'info', text: '중단했습니다.' }]
            : state.items,
      }
    case 'error':
      return { ...next, items: [...state.items, { kind: 'notice', key, level: 'error', text: event.message }] }
  }
}

/** 마지막 항목이 같은 종류면 이어 붙이고, 아니면 새 항목을 만든다. */
function appendText(items: ChatItem[], kind: 'assistant' | 'thinking', key: string, text: string): ChatItem[] {
  const last = items.at(-1)
  if (last?.kind === kind) {
    return [...items.slice(0, -1), { ...last, text: last.text + text }]
  }
  return [...items, { kind, key, text }]
}

type ToolItem = Extract<ChatItem, { kind: 'tool' }>

function upsertTool(
  items: ChatItem[],
  key: string,
  id: string,
  name: string,
  update: (tool: ToolItem) => ToolItem,
): ChatItem[] {
  const index = items.findLastIndex((item) => item.kind === 'tool' && item.id === id)
  if (index === -1) {
    const created: ToolItem = { kind: 'tool', key, id, name, input: undefined, status: 'pending', summary: null }
    return [...items, update(created)]
  }
  return items.map((item, i) => (i === index ? update(item as ToolItem) : item))
}
