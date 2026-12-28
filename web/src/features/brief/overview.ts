import { useCallback, useEffect, useRef, useState } from 'react'
import { create } from 'zustand'
import { getJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { findSession, type LocatedSession } from '../workspace/openSession'
import type { Overview } from './model'

/** Peter 화면이나 사이드바가 보이는 동안과 그 밖의 읽기 간격. */
export const POLL_MS = 10_000
export const SLOW_MS = 60_000

/** 오늘 보고. 화면으로 돌아오거나 연결이 살아나면 바로 다시 읽는다. */
export function useOverview(intervalMs: number) {
  const polled = usePolled<Overview>('/api/brief', { intervalMs, errorLabel: '보고를 읽지 못했습니다' })
  const { refresh } = polled
  useEffect(() => {
    const resume = () => {
      if (!document.hidden) void refresh()
    }
    document.addEventListener('visibilitychange', resume)
    window.addEventListener('online', resume)
    return () => {
      document.removeEventListener('visibilitychange', resume)
      window.removeEventListener('online', resume)
    }
  }, [refresh])
  return polled
}

/** 대화를 찾는 동안 화면을 옮겼거나 대화가 사라졌으면 지금 화면을 유지한다. */
export function useOpenSession(open: (session: LocatedSession) => void) {
  const pending = useRef(0)
  const latest = useRef(open)
  useEffect(() => { latest.current = open })
  useEffect(() => () => { pending.current++ }, [])
  return useCallback(async (id: string) => {
    const request = ++pending.current
    const hash = window.location.hash
    const session = await findSession(id)
    if (session && request === pending.current && hash === window.location.hash) latest.current(session)
  }, [])
}

interface Chief {
  project: string
  session: string
}

// 화면과 사이드바가 같은 대화를 본다. 다시 연결하면 양쪽이 함께 바뀐다.
const useChiefStore = create<{ chief: Chief | null; failed: boolean }>(() => ({ chief: null, failed: false }))
const loadChief = () => {
  getJson<Chief>('/api/peter')
    .then((chief) => useChiefStore.setState({ chief, failed: false }))
    .catch(() => useChiefStore.setState((state) => ({ failed: !state.chief })))
}

/** Peter 섹션의 대화. 프로젝트 대화와 따로 서버가 하나 만들어 둔다. */
export function useChief() {
  const { chief, failed } = useChiefStore()
  const [attempt, setAttempt] = useState(0)
  useEffect(loadChief, [attempt])
  const retry = useCallback(() => {
    useChiefStore.setState({ failed: false })
    setAttempt((value) => value + 1)
  }, [])
  useEffect(() => {
    if (!failed) return
    window.addEventListener('online', retry)
    return () => window.removeEventListener('online', retry)
  }, [failed, retry])
  return { chief, failed, retry }
}
