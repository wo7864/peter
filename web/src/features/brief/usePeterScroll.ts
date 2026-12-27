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

/** 자동 이동은 사용자가 끝을 보고 있는 동안에만 허용한다. */
export function usePeterScroll(mobile: boolean) {
  const scroller = useRef<HTMLDivElement>(null)
  const content = useRef<HTMLDivElement>(null)
  const navigation = useRef<HTMLElement>(null)
  const following = useRef(false)
  const started = useRef(false)
  const loaded = useChatStore(state => state.loaded)
  const lastKey = useChatStore(state => state.items.findLast(visible)?.key)
  const running = useChatStore(state => state.running)
  const hasChat = loaded && (!!lastKey || running)
  const [long, setLong] = useState(false)
  const [seen, setSeen] = useState<string>()
  const [atTop, setAtTop] = useState(true)
  const [atEnd, setAtEnd] = useState(false)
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

  const report = useCallback(() => {
    following.current = false
    scroller.current?.scrollTo(0, 0)
  }, [])

  useLayoutEffect(() => {
    const el = scroller.current
    const body = content.current
    if (!el || !body) return
    const measure = () => {
      const gap = el.scrollHeight - el.clientHeight - el.scrollTop
      setAtTop(el.scrollTop < 2)
      setAtEnd(gap < 2)
    }
    let height = el.clientHeight
    const scroll = () => {
      // 키보드·회전·입력창 크기 변경 시 브라우저의 보정 스크롤이 ResizeObserver보다
      // 먼저 올 수 있다. 이 경우 사용자가 위로 읽기 시작한 것으로 판단하지 않는다.
      if (el.clientHeight !== height) return
      following.current = el.scrollTop > 0 && el.scrollHeight - el.clientHeight - el.scrollTop < 48
      measure()
    }
    const resize = () => {
      height = el.clientHeight
      if (following.current) el.scrollTop = el.scrollHeight
      // 바로가기 자체 높이 때문에 나타났다 사라지지 않게 한다.
      const nav = navigation.current
      setLong(el.scrollHeight - el.clientHeight - (nav?.clientHeight ?? 0) > 64)
      measure()
    }
    const observer = new ResizeObserver(resize)
    observer.observe(el)
    observer.observe(body)
    el.addEventListener('scroll', scroll)
    resize()
    return () => {
      observer.disconnect()
      el.removeEventListener('scroll', scroll)
    }
  }, [])

  // 첫 기록은 새 메시지로 세지 않는다. 같은 답변의 스트리밍 중에는 높이 변화만 따라간다.
  useLayoutEffect(() => {
    if (!loaded) return
    if (!started.current) {
      started.current = true
      if (!mobile && hasChat && !scroller.current?.scrollTop) latest()
    } else if (following.current) {
      latest()
    }
  }, [loaded, mobile, hasChat, lastKey, latest])

  return { scroller, content, navigation, latest, report, atTop, atEnd, unseen, showJumps: hasChat && long }
}
