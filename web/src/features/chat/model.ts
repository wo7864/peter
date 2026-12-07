import type { SessionEvent } from '../../shared/types/SessionEvent'
import type { TodoItem } from '../../shared/types/TodoItem'
import type { WorkspaceTab } from '../../shared/types/WorkspaceTab'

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
  /** 작업 폴더를 되돌릴 수 있는 지점. `before`가 `turn`이면 턴 시작 전, `restore`면 되돌리기 직전 상태. */
  | { kind: 'checkpoint'; key: string; commit: string; before: 'turn' | 'restore' }

export interface ChatState {
  items: ChatItem[]
  /** 마지막으로 반영한 이벤트 번호. 재접속 시 이 번호 이후부터 받는다. */
  lastSeq: number
  running: boolean
  /** 에이전트의 현재 계획. `todo_updated`가 올 때마다 통째로 바뀐다. */
  todos: TodoItem[]
  /** 작업 공간 우측 패널의 열린 탭들(에이전트 이벤트와 사용자 조작이 함께 관리). */
  tabs: WorkspaceTab[]
  activeTabId: string | null
  usage: { input: number; output: number }
}

export const initialChatState: ChatState = {
  items: [],
  lastSeq: 0,
  running: false,
  todos: [],
  tabs: [],
  activeTabId: null,
  usage: { input: 0, output: 0 },
}

export function upsertWorkspaceTab(tabs: WorkspaceTab[], tab: WorkspaceTab): WorkspaceTab[] {
  const index = tabs.findIndex((item) => item.id === tab.id)
  if (index === -1) return [...tabs, tab]
  return tabs.map((item, i) => (i === index ? tab : item))
}

export function removeWorkspaceTab(
  tabs: WorkspaceTab[],
  activeTabId: string | null,
  id?: string,
): { tabs: WorkspaceTab[]; activeTabId: string | null } {
  if (!id) return { tabs: [], activeTabId: null }
  const index = tabs.findIndex((item) => item.id === id)
  if (index === -1) return { tabs, activeTabId }
  const nextTabs = tabs.filter((item) => item.id !== id)
  if (activeTabId !== id) return { tabs: nextTabs, activeTabId }
  const fallback = nextTabs[Math.min(index, nextTabs.length - 1)]?.id ?? null
  return { tabs: nextTabs, activeTabId: fallback }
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
    case 'tab_opened':
      return {
        ...next,
        tabs: upsertWorkspaceTab(state.tabs, event.tab),
        activeTabId: event.tab.id,
      }
    case 'tab_closed': {
      const closed = removeWorkspaceTab(state.tabs, state.activeTabId, event.id ?? undefined)
      return { ...next, ...closed }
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
    case 'checkpoint':
      return { ...next, items: [...state.items, { kind: 'checkpoint', key, commit: event.commit, before: 'turn' }] }
    case 'checkpoint_restored':
      return {
        ...next,
        items: [
          ...state.items,
          { kind: 'notice', key, level: 'info', text: `작업 폴더를 체크포인트 ${event.commit.slice(0, 7)} 상태로 되돌렸습니다.` },
          { kind: 'checkpoint', key: `${key}-backup`, commit: event.backup, before: 'restore' },
        ],
      }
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

export type ToolItem = Extract<ChatItem, { kind: 'tool' }>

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

/** 도구 호출을 사람이 읽는 문장으로. 모르는 도구거나 입력이 아직 없으면 `null`. */
export function toolLabel(name: string, input: unknown): string | null {
  const field = (key: string): unknown =>
    typeof input === 'object' && input !== null ? (input as Record<string, unknown>)[key] : undefined
  const text = (key: string): string | null => {
    const value = field(key)
    return typeof value === 'string' ? value : null
  }
  const quoted = (value: string | null) => (value === null ? '' : `“${clip(value)}” `)
  const point = (x = 'x', y = 'y') => {
    const element = field('element_id')
    if (typeof element === 'number') return `요소 #${element}`
    const px = field(x)
    const py = field(y)
    return typeof px === 'number' && typeof py === 'number' ? `(${px}, ${py})` : null
  }

  switch (name) {
    case 'calendar_list_calendars':
      return '캘린더 목록'
    case 'calendar_list_events':
      return `일정 조회${text('from') ? ` · ${text('from')} – ${text('to') ?? ''}` : ''}`
    case 'calendar_create_event':
      return `일정 추가 ${quoted(text('title'))}`.trim()
    case 'calendar_update_event':
      return '일정 수정'
    case 'calendar_delete_event':
      return '일정 삭제'
    case 'android_launch_app':
      return `앱 실행${text('package') ? ` · ${text('package')}` : ''}`
    case 'android_tap':
      return `${point() ?? '화면'} 누름`
    case 'android_long_press':
      return `${point() ?? '화면'} 길게 누름`
    case 'android_swipe': {
      const from = point('x1', 'y1')
      const to = point('x2', 'y2')
      return from && to ? `${from} → ${to} 스와이프` : '스와이프'
    }
    case 'android_type_text':
    case 'windows_type_text':
      return `${quoted(text('text'))}입력`
    case 'android_press_key':
    case 'windows_press_key': {
      const modifiers = field('modifiers')
      const keys = [...(Array.isArray(modifiers) ? modifiers : []), text('key')].filter(Boolean)
      return keys.length > 0 ? `${keys.join('+')} 키 누름` : '키 누름'
    }
    case 'android_screenshot':
    case 'windows_screenshot':
      return '화면 캡처'
    case 'android_get_ui_tree':
    case 'windows_get_ui_tree':
      return '화면 요소 읽기'
    case 'android_current_app':
      return '현재 앱 확인'
    case 'android_list_apps':
      return '앱 목록 확인'
    case 'android_list_devices':
      return '디바이스 목록 확인'
    case 'android_wait_for':
      return `${quoted(text('text'))}${field('gone') === true ? '사라질' : '나타날'} 때까지 대기`
    case 'windows_click':
      return `${point() ?? '화면'} ${field('double') === true ? '더블클릭' : '클릭'}`
    case 'windows_list_windows':
      return '창 목록 확인'
    case 'windows_scroll':
      return `${point() ?? '화면'} 스크롤`
    case 'playbook_read':
      return '플레이북 읽기'
    case 'todo_write':
      return '할 일 갱신'
    case 'panel_open':
      return text('kind') === 'emulator'
        ? '에뮬레이터 패널 열기'
        : `브라우저 패널 열기${text('url') ? ` · ${clip(text('url') ?? '')}` : ''}`
    case 'panel_close':
      return '패널 닫기'
    // Claude CLI 내장 도구
    case 'Read':
      return `${fileName(text('file_path'))} 읽기`.trim()
    case 'Write':
      return `${fileName(text('file_path'))} 쓰기`.trim()
    case 'Edit':
    case 'MultiEdit':
    case 'NotebookEdit':
      return `${fileName(text('file_path') ?? text('notebook_path'))} 수정`.trim()
    case 'Bash':
    case 'PowerShell':
      return `$ ${clip(text('description') ?? text('command') ?? '', 60)}`
    case 'Grep':
      return `${quoted(text('pattern'))}검색`
    case 'Glob':
      return `${quoted(text('pattern'))}파일 찾기`
    case 'WebFetch':
      return `웹 페이지 읽기${text('url') ? ` · ${clip(text('url') ?? '')}` : ''}`
    case 'WebSearch':
      return `${quoted(text('query'))}웹 검색`
    case 'TodoWrite':
      return '할 일 갱신'
    case 'Task':
    case 'Agent':
      return `하위 작업${text('description') ? ` · ${clip(text('description') ?? '')}` : ''}`
    default:
      return null
  }
}

/** 경로의 마지막 부분. 경로가 없으면 빈 문자열. */
function fileName(path: string | null): string {
  return path?.split(/[\\/]/).filter(Boolean).at(-1) ?? ''
}

function clip(value: string, max = 30): string {
  return value.length > max ? `${value.slice(0, max)}…` : value
}

/** 휴대폰 대화에서 한 줄로 보이는 단위: 일반 항목 하나, 또는 이어진 도구 호출 묶음. */
export type ChatEntry = { kind: 'item'; item: ChatItem } | { kind: 'tools'; key: string; tools: ToolItem[] }

/** 성공한 캘린더 도구는 일정 카드로 따로 보여 주므로 묶지 않는다. */
function groupable(item: ChatItem): item is ToolItem {
  return item.kind === 'tool' && !(item.name.startsWith('calendar_') && item.status === 'done')
}

/** 이어진 도구 호출을 한 묶음으로 모은다(휴대폰에서 도구 카드가 화면을 덮지 않게). */
export function groupTools(items: ChatItem[]): ChatEntry[] {
  const entries: ChatEntry[] = []
  for (const item of items) {
    const last = entries.at(-1)
    if (!groupable(item)) entries.push({ kind: 'item', item })
    else if (last?.kind === 'tools') last.tools.push(item)
    else entries.push({ kind: 'tools', key: item.key, tools: [item] })
  }
  return entries
}

/**
 * 묶음의 대표 상태: 진행 중이 있으면 실행 중, 마지막 호출이 실패했으면 오류, 아니면 완료.
 * 중간에 실패했다가 이어서 성공한 경우는 완료로 보고, 오류 수는 따로 표시한다.
 */
export function groupStatus(tools: ToolItem[]): ToolStatus {
  if (tools.some((tool) => tool.status === 'running' || tool.status === 'pending')) return 'running'
  return tools.at(-1)?.status === 'error' ? 'error' : 'done'
}
