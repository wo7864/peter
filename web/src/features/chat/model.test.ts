import { describe, expect, it } from 'vitest'
import type { AgentEvent } from '../../shared/types/AgentEvent'
import { groupStatus, groupTools, initialChatState, reduceChat, toolLabel, type ChatItem, type ChatState, type ToolItem } from './model'

function run(events: AgentEvent[], state: ChatState = initialChatState): ChatState {
  return events.reduce(
    (current, event, index) => reduceChat(current, { seq: state.lastSeq + index + 1, event }),
    state,
  )
}

describe('reduceChat', () => {
  it('adds checkpoints and a backup after a restore', () => {
    const state = run([
      { type: 'user_message', text: 'fix it', queued: false },
      { type: 'checkpoint', commit: 'abc1234def' },
      { type: 'turn_started' },
      { type: 'turn_finished', reason: 'completed' },
      { type: 'checkpoint_restored', commit: 'abc1234def', backup: 'fff0000' },
    ])
    expect(state.items.map((item) => item.kind)).toEqual(['user', 'checkpoint', 'notice', 'checkpoint'])
    expect(state.items[1]).toMatchObject({ commit: 'abc1234def', before: 'turn' })
    expect(state.items[3]).toMatchObject({ commit: 'fff0000', before: 'restore' })
  })

  it('merges streaming deltas and tracks a tool call through its lifecycle', () => {
    const state = run([
      { type: 'user_message', text: 'hi', queued: false },
      { type: 'turn_started' },
      { type: 'thinking_delta', text: 'pla' },
      { type: 'thinking_delta', text: 'n' },
      { type: 'text_delta', text: 'Hel' },
      { type: 'text_delta', text: 'lo' },
      { type: 'tool_call_started', id: 't1', name: 'echo' },
      { type: 'tool_call_running', id: 't1', name: 'echo', input: { text: 'x' } },
      { type: 'tool_call_finished', id: 't1', summary: 'x', is_error: false },
      { type: 'text_delta', text: 'Done' },
      {
        type: 'response_finished',
        stop: 'end_turn',
        usage: { input_tokens: 10, output_tokens: 5, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 },
      },
      { type: 'turn_finished', reason: 'completed' },
    ])

    expect(state.items.map((item) => item.kind)).toEqual(['user', 'thinking', 'assistant', 'tool', 'assistant'])
    expect(state.items[1]).toMatchObject({ text: 'plan' })
    expect(state.items[2]).toMatchObject({ text: 'Hello' })
    expect(state.items[3]).toMatchObject({ status: 'done', summary: 'x', input: { text: 'x' } })
    expect(state.running).toBe(false)
    expect(state.usage).toEqual({ input: 10, output: 5 })
    expect(state.lastSeq).toBe(12)
  })

  it('ignores events it has already applied', () => {
    const once = run([{ type: 'text_delta', text: 'a' }])
    const again = reduceChat(once, { seq: 1, event: { type: 'text_delta', text: 'a' } })
    expect(again).toBe(once)
  })

  it('shows cancellation and errors as notices', () => {
    const state = run([
      { type: 'turn_started' },
      { type: 'error', message: 'boom' },
      { type: 'turn_finished', reason: 'cancelled' },
    ])
    expect(state.items).toMatchObject([
      { kind: 'notice', level: 'error', text: 'boom' },
      { kind: 'notice', level: 'info' },
    ])
  })

  it('replaces the todo list with each update', () => {
    const state = run([
      { type: 'todo_updated', todos: [{ content: 'a', status: 'in_progress' }, { content: 'b', status: 'pending' }] },
      { type: 'todo_updated', todos: [{ content: 'a', status: 'completed' }] },
    ])
    expect(state.todos).toEqual([{ content: 'a', status: 'completed' }])
    expect(state.items).toEqual([])
  })

  it('marks the compaction point with a notice', () => {
    const state = run([{ type: 'compacted', summary: 's', replaced: [{ role: 'user', content: [] }] }])
    expect(state.items).toMatchObject([{ kind: 'notice', level: 'info', text: '이전 대화 1개 메시지를 요약해 압축했습니다.' }])
  })

  it('opens, updates, and closes workspace tabs', () => {
    const state = run([
      {
        type: 'tab_opened',
        tab: { id: 'browser:example.com', title: 'example.com', kind: { type: 'browser', url: 'https://example.com' } },
      },
      {
        type: 'tab_opened',
        tab: { id: 'emulator', title: '에뮬레이터', kind: { type: 'emulator' } },
      },
      { type: 'tab_closed', id: 'emulator' },
    ])
    expect(state.tabs).toHaveLength(1)
    expect(state.tabs[0].id).toBe('browser:example.com')
    expect(state.activeTabId).toBe('browser:example.com')

    const cleared = run([
      { type: 'tab_opened', tab: { id: 'emulator', title: '에뮬레이터', kind: { type: 'emulator' } } },
      { type: 'tab_closed' },
    ])
    expect(cleared.tabs).toEqual([])
    expect(cleared.activeTabId).toBeNull()
  })
})

describe('toolLabel', () => {
  it('describes device actions in words', () => {
    expect(toolLabel('android_tap', { x: 540, y: 2210 })).toBe('(540, 2210) 누름')
    expect(toolLabel('android_tap', { element_id: 3 })).toBe('요소 #3 누름')
    expect(toolLabel('android_wait_for', { text: '랭킹' })).toBe('“랭킹” 나타날 때까지 대기')
    expect(toolLabel('windows_press_key', { key: 's', modifiers: ['ctrl'] })).toBe('ctrl+s 키 누름')
  })

  it('describes Claude CLI built-in tools', () => {
    expect(toolLabel('Edit', { file_path: 'C:\\repo\\src\\main.rs' })).toBe('main.rs 수정')
    expect(toolLabel('Read', { file_path: '/repo/a.ts' })).toBe('a.ts 읽기')
    expect(toolLabel('Bash', { command: 'cargo test' })).toBe('$ cargo test')
    expect(toolLabel('Grep', { pattern: 'fn main' })).toBe('“fn main” 검색')
  })

  it('returns null for unknown tools', () => {
    expect(toolLabel('rankingdak_ranking', {})).toBeNull()
  })
})

describe('groupTools', () => {
  const tool = (key: string, name: string, status: ToolItem['status'] = 'done'): ToolItem => ({
    kind: 'tool',
    key,
    id: key,
    name,
    input: {},
    status,
    summary: null,
  })

  it('collects consecutive tool calls and keeps other items in order', () => {
    const items: ChatItem[] = [
      { kind: 'assistant', key: 'a', text: 'hi' },
      tool('t1', 'android_tap'),
      tool('t2', 'android_screenshot'),
      { kind: 'thinking', key: 'th', text: '...' },
      tool('t3', 'browser_open'),
    ]
    const entries = groupTools(items)
    expect(entries.map((entry) => (entry.kind === 'tools' ? entry.tools.map((t) => t.key) : entry.item.key))).toEqual([
      'a',
      ['t1', 't2'],
      'th',
      ['t3'],
    ])
  })

  it('leaves successful calendar tools as their own cards', () => {
    const entries = groupTools([tool('t1', 'android_tap'), tool('c1', 'calendar_create'), tool('t2', 'android_tap')])
    expect(entries.map((entry) => entry.kind)).toEqual(['tools', 'item', 'tools'])
    expect(groupTools([tool('c2', 'calendar_create', 'error')])[0].kind).toBe('tools')
  })

  it('reports running first, then the last call failing, otherwise done', () => {
    expect(groupStatus([tool('a', 'x'), tool('b', 'x', 'error'), tool('c', 'x', 'running')])).toBe('running')
    expect(groupStatus([tool('a', 'x'), tool('c', 'x', 'pending')])).toBe('running')
    expect(groupStatus([tool('a', 'x'), tool('b', 'x', 'error')])).toBe('error')
    expect(groupStatus([tool('b', 'x', 'error'), tool('a', 'x')])).toBe('done')
  })
})
