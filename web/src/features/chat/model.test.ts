import { describe, expect, it } from 'vitest'
import type { AgentEvent } from '../../shared/types/AgentEvent'
import { initialChatState, reduceChat, toolLabel, type ChatState } from './model'

function run(events: AgentEvent[], state: ChatState = initialChatState): ChatState {
  return events.reduce(
    (current, event, index) => reduceChat(current, { seq: state.lastSeq + index + 1, event }),
    state,
  )
}

describe('reduceChat', () => {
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
})

describe('toolLabel', () => {
  it('describes device actions in words', () => {
    expect(toolLabel('android_tap', { x: 540, y: 2210 })).toBe('(540, 2210) 누름')
    expect(toolLabel('android_tap', { element_id: 3 })).toBe('요소 #3 누름')
    expect(toolLabel('android_wait_for', { text: '랭킹' })).toBe('“랭킹” 나타날 때까지 대기')
    expect(toolLabel('windows_press_key', { key: 's', modifiers: ['ctrl'] })).toBe('ctrl+s 키 누름')
  })

  it('returns null for unknown tools', () => {
    expect(toolLabel('rankingdak_ranking', {})).toBeNull()
  })
})
