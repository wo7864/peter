import { useEffect, useRef, useState } from 'react'
import { HttpError, postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { showToast } from '../../shared/ui/toastStore'
import type { GoalFocus } from './model'

type Fields = Omit<GoalFocus, 'pinned'> & { target: number | null }

export interface Goal extends Fields {
  id: number
  steps: number
  created_at: number
  finished_at: number | null
  deferred_on: string | null
  history: { at: number; text: string }[]
}

export interface Goals {
  date: string
  revision: number
  focus: number | null
  pinned: boolean
  undo: number | null
  goals: Goal[]
}

export type Change =
  | ({ action: 'create' } & Fields)
  | ({ action: 'edit'; id: number } & Fields)
  | { action: 'pin' | 'unpin' | 'defer' | 'finish' | 'complete' | 'undo' | 'delete'; id: number }
  | { action: 'reopen'; id: number; next: string }
  | { action: 'advance'; id: number; next: string; defer: boolean }

export type Editor =
  | { mode: 'create'; goal?: undefined }
  | { mode: 'edit' | 'advance' | 'reopen' | 'delete'; goal: Goal }

const PATH = '/api/brief/goals'
const DONE: Record<Change['action'], string> = {
  create: '목표를 추가했어요.',
  edit: '목표를 수정했어요.',
  pin: '오늘 먼저 할 목표로 정했어요.',
  unpin: '오늘의 우선순위를 자동으로 정해요.',
  defer: '내일 다시 보여 드릴게요.',
  finish: '목표를 달성했어요!',
  complete: '행동을 추가하지 않고 목표를 마쳤어요.',
  undo: '완료하기 전으로 되돌렸어요.',
  advance: '행동을 완료했어요.',
  reopen: '다시 시작했어요.',
  delete: '목표와 기록을 삭제했어요.',
}

// 변경 직전 시작한 읽기가 뒤늦게 도착해도 완료된 행동을 되살리지 않는다.
function keep(previous: Goals, next: Goals) {
  return previous.revision > next.revision || (previous.revision === next.revision && previous.date >= next.date)
    ? previous
    : next
}

export function useGoals(onCreated: (id: number) => void) {
  const { data, error, refresh, setData } = usePolled<Goals>(PATH, {
    intervalMs: 30_000, errorLabel: '목표를 불러오지 못했어요', keep,
  })
  const [saving, setSaving] = useState(false)
  const writing = useRef(false)
  const [failure, setFailure] = useState('')
  const [editor, setEditor] = useState<Editor | null>(null)
  useEffect(() => {
    const update = () => { if (!document.hidden) void refresh() }
    document.addEventListener('visibilitychange', update)
    return () => document.removeEventListener('visibilitychange', update)
  }, [refresh])

  function open(value: Editor | null) {
    if (writing.current) return
    setFailure('')
    setEditor(value)
  }

  async function send(change: Change, base: Goals) {
    if (writing.current) return
    writing.current = true
    setSaving(true)
    setFailure('')
    try {
      const result = await postJson<Goals>(PATH, { date: base.date, revision: base.revision, change })
      if (!result) throw new Error('저장 결과를 확인하지 못했어요.')
      setData((prev) => prev ? keep(prev, result) : result)
      setEditor(null)
      if (change.action === 'create') {
        const existing = new Set(base.goals.map((goal) => goal.id))
        const created = result.goals.find((goal) => !existing.has(goal.id))
        if (created) onCreated(created.id)
      }
      showToast(DONE[change.action])
    } catch (cause) {
      setFailure(cause instanceof Error ? cause.message : '저장하지 못했어요. 연결을 확인해 주세요.')
      if (cause instanceof HttpError && cause.status === 409) await refresh()
    } finally {
      writing.current = false
      setSaving(false)
    }
  }

  return { data, error, refresh, saving, failure, editor, open, send, clearFailure: () => setFailure('') }
}
