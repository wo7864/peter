import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import type { ChatItem } from '../chat/model'
import { useChatStore } from '../chat/store'

export function visible(item: ChatItem): boolean {
  switch (item.kind) {
    case 'user':
      return !item.from
    case 'assistant':
      return true
    case 'tool':
      return item.name === 'ask_user' || item.name === 'project_ask' || item.name === 'thread_start'
    case 'notice':
      return item.level === 'error'
    default:
      return false
  }
}

const LATEST = 'peter:latest'

/** 화면 밖(오른쪽 칸·사이드바)에서 대화 끝으로 보낸다. */
export function showLatest(): void {
  window.dispatchEvent(new Event(LATEST))
}

/** 처음에는 최근 대화를 보이고, 자동 이동은 사용자가 끝을 보고 있는 동안에만 한다. */
export function usePeterScroll() {
  const scroller = useRef<HTMLDivElement>(null)
  const content = useRef<HTMLDivElement>(null)
  const following = useRef(true)
  const loaded = useChatStore(state => state.loaded)
  const lastKey = useChatStore(state => state.items.findLast(visible)?.key)
  const running = useChatStore(state => state.running)
  const hasChat = loaded && (!!lastKey || running)
  const [seen, setSeen] = useState<string>()
  const [atEnd, setAtEnd] = useState(true)
  const [initialized, setInitialized] = useState(false)
  if (loaded && (!initialized || (atEnd && lastKey !== seen))) {
    setInitialized(true)
    setSeen(lastKey)
  }
  const unseen = !!lastKey && lastKey !== seen && !atEnd

  const latest = useCallback(() => {
    const el = scroller.current
    if (!el) return
    following.current = true
    el.scrollTop = el.scrollHeight
    setAtEnd(true)
  }, [])

  useLayoutEffect(() => {
    const el = scroller.current
    const body = content.current
    if (!el || !body) return
    const gap = () => el.scrollHeight - el.clientHeight - el.scrollTop
    const measure = () => setAtEnd(gap() < 2)
    let height = el.clientHeight
    let width = body.clientWidth
    const scroll = () => {
      // 키보드·회전·입력창·오늘 보고 여닫기로 크기가 바뀔 때 브라우저의 보정 스크롤이 ResizeObserver보다
      // 먼저 올 수 있다. 이 경우 사용자가 위로 읽기 시작한 것으로 판단하지 않는다.
      if (el.clientHeight !== height || body.clientWidth !== width) return
      following.current = gap() < 48
      measure()
    }
    const resize = () => {
      height = el.clientHeight
      width = body.clientWidth
      if (following.current) el.scrollTop = el.scrollHeight
      measure()
    }
    const observer = new ResizeObserver(resize)
    observer.observe(el)
    observer.observe(body)
    el.addEventListener('scroll', scroll)
    window.addEventListener(LATEST, latest)
    resize()
    return () => {
      observer.disconnect()
      el.removeEventListener('scroll', scroll)
      window.removeEventListener(LATEST, latest)
    }
  }, [latest])

  // 첫 기록을 받으면 끝에서 시작한다. 같은 답변의 스트리밍 중에는 높이 변화만 따라간다.
  useLayoutEffect(() => {
    if (loaded && following.current) latest()
  }, [loaded, lastKey, latest])

  return { scroller, content, latest, unseen, showJump: hasChat && !atEnd }
}
