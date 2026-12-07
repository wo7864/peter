import { useRef, useState, type ReactNode, type RefObject, type TouchEvent } from 'react'
import type { SessionInfo } from '../../shared/types/SessionInfo'
import { EmptyState, SkeletonList } from '../../shared/ui/EmptyState'
import { Icon } from '../../shared/ui/icons'
import { PullToRefresh } from '../../shared/ui/PullToRefresh'
import { IconButton, TopBar } from '../../shared/ui/TopBar'
import { placeLabel, sessionTime, sessionTitle } from './model'
import './sessions.css'

/** 삭제 버튼 폭. 이만큼 밀면 버튼이 다 보인다(px). */
const DELETE_PX = 88

interface Props {
  list: SessionInfo[]
  current: string | null
  loaded: boolean
  scrollRef: RefObject<HTMLDivElement | null>
  onOpen: (id: string) => void
  onCreate: () => void
  /** 작업 폴더를 정해 새 대화를 만든다. */
  onCreateInFolder: () => void
  onDelete: (id: string) => void
  onRefresh: () => Promise<unknown>
  /** 목록 위에 놓을 것(프로젝트 목록 등). */
  header?: ReactNode
}

/** 휴대폰 채팅 탭의 첫 화면: 대화 목록. 왼쪽으로 밀어 지우고, 당겨서 새로고침한다. */
export function SessionScreen({
  list,
  current,
  loaded,
  scrollRef,
  onOpen,
  onCreate,
  onCreateInFolder,
  onDelete,
  onRefresh,
  header,
}: Props) {
  const [swiped, setSwiped] = useState<string | null>(null)

  return (
    <>
      <TopBar
        title="채팅"
        large
        actions={
          <>
            <IconButton label="폴더에서 새 대화" onClick={onCreateInFolder}>
              <Icon name="folder" />
            </IconButton>
            <IconButton label="새 대화" className="accent" onClick={onCreate}>
              <Icon name="compose" />
            </IconButton>
          </>
        }
      />
      <PullToRefresh className="m-scroll" onRefresh={onRefresh} scrollRef={scrollRef}>
        {header}
        {!loaded && <SkeletonList label="대화 목록을 불러오는 중" />}
        {loaded && list.length === 0 && (
          <EmptyState
            icon="chat"
            title="대화가 없습니다"
            description="새 대화를 시작해 보세요."
            action={
              <button type="button" onClick={onCreate}>
                새 대화
              </button>
            }
          />
        )}
        <ul className="m-list m-sessions" aria-label="대화 목록">
          {list.map((session) => (
            <SessionRow
              key={session.id}
              session={session}
              active={session.id === current}
              open={swiped === session.id}
              onSwipe={(open) => setSwiped(open ? session.id : null)}
              onOpen={() => (swiped ? setSwiped(null) : onOpen(session.id))}
              onDelete={() => {
                setSwiped(null)
                onDelete(session.id)
              }}
            />
          ))}
        </ul>
      </PullToRefresh>
    </>
  )
}

function SessionRow({
  session,
  active,
  open,
  onSwipe,
  onOpen,
  onDelete,
}: {
  session: SessionInfo
  active: boolean
  open: boolean
  onSwipe: (open: boolean) => void
  onOpen: () => void
  onDelete: () => void
}) {
  const row = useRef<HTMLButtonElement>(null)
  const drag = useRef<{ x: number; y: number; dx: number; horizontal: boolean | null } | null>(null)
  const title = sessionTitle(session)

  const onTouchStart = (event: TouchEvent) => {
    const touch = event.touches[0]
    drag.current = { x: touch.clientX, y: touch.clientY, dx: 0, horizontal: null }
  }
  const onTouchMove = (event: TouchEvent) => {
    const state = drag.current
    if (!state || !row.current) return
    const touch = event.touches[0]
    const moveX = touch.clientX - state.x
    const moveY = touch.clientY - state.y
    if (state.horizontal === null && Math.abs(moveX) + Math.abs(moveY) > 8) {
      state.horizontal = Math.abs(moveX) > Math.abs(moveY)
    }
    if (!state.horizontal) return
    const base = open ? -DELETE_PX : 0
    state.dx = Math.min(0, Math.max(-DELETE_PX * 1.4, base + moveX))
    row.current.style.transition = 'none'
    row.current.style.transform = `translateX(${state.dx}px)`
  }
  const onTouchEnd = () => {
    const state = drag.current
    drag.current = null
    if (!row.current) return
    row.current.style.transition = ''
    row.current.style.transform = ''
    if (state?.horizontal) onSwipe(state.dx < -DELETE_PX / 2)
  }

  return (
    <li className="m-session" data-open={open}>
      {/* VoiceOver는 밀기 대신 이 버튼을 바로 고를 수 있다. */}
      <button type="button" className="m-session-delete" aria-label={`${title} 삭제`} onClick={onDelete}>
        삭제
      </button>
      <button
        ref={row}
        type="button"
        className="m-session-row"
        data-active={active}
        aria-label={`${title}${session.running ? ', 진행 중' : ''}`}
        onClick={onOpen}
        onTouchStart={onTouchStart}
        onTouchMove={onTouchMove}
        onTouchEnd={onTouchEnd}
        onTouchCancel={onTouchEnd}
      >
        <span className="m-session-title">
          {session.running && <span className="running-dot" aria-hidden="true" />}
          <span>{title}</span>
        </span>
        <span className="m-session-meta">
          {sessionTime(session.created_at)} · {placeLabel(session) ?? session.model}
        </span>
      </button>
    </li>
  )
}
