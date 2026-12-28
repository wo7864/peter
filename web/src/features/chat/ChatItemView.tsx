import { showToast } from '../../shared/ui/toastStore'
import { Layer } from '../../shared/ui/Layer'
import { Leaving } from '../../shared/ui/Leaving'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { useEffect, useState } from 'react'
import { postJson } from '../../shared/api/http'
import type { ImageAttachment } from '../../shared/types/ImageAttachment'
import { AssistantContent, UserContent } from '../a2ui/ChatA2ui'
import { fetchAttachmentUrl } from './attachments'
import { Collapsible } from './Collapsible'
import { CalendarToolCard } from './CalendarToolCard'
import { DecisionCard } from './DecisionCard'
import { decisionOf } from './decision'
import type { ChatItem } from './model'
import { useChatStore } from './store'
import { clock } from '../voice/recorder'
import { Icon } from '../../shared/ui/icons'

/** CLI가 보내는 사용 한도 알림("You've hit your 5-hour limit · resets …"). */
const LIMIT_NOTICE = /hit your .*limit|usage limit|limit reached/i

const FROM_LABEL = { coordinator: '코디네이터', peter: 'Peter' } as const

export function ChatItemView({ item, sessionId }: { item: ChatItem; sessionId?: string }) {
  switch (item.kind) {
    case 'user':
      return (
        <div className="item user" data-from={item.from}>
          {item.from && <span className="from">{FROM_LABEL[item.from]}</span>}
          {item.voiceMs !== undefined && (
            <span className="voice-tag">
              <Icon name="mic" size={13} /> 음성 · {clock(item.voiceMs)}
            </span>
          )}
          {sessionId && item.attachments && item.attachments.length > 0 && (
            <AttachmentGallery sessionId={sessionId} attachments={item.attachments} />
          )}
          {item.text && (item.from ? <Collapsible text={item.text} /> : <UserContent text={item.text} />)}
          {item.queued && <span className="tag">진행 중에 보냄</span>}
        </div>
      )
    case 'assistant':
      return (
        <div className="item assistant">
          <AssistantContent text={item.text} itemKey={item.key} sessionId={sessionId} />
        </div>
      )
    case 'thinking':
      return null
    case 'tool':
      // 도구 호출은 보이지 않는다. 성공한 캘린더 도구만 일정 카드로, 결정 카드(`ask_user`)는 고를 수 있는 버튼으로 보여 준다.
      if (item.name.startsWith('calendar_') && item.status === 'done') {
        return <CalendarToolCard name={item.name} summary={item.summary} />
      }
      if (item.name === 'ask_user' && sessionId) {
        const decision = decisionOf(item.input)
        if (decision) return <DecisionCard decision={decision} sessionId={sessionId} cardKey={item.key} />
      }
      return null
    case 'notice':
      return (
        <p className={`item notice ${item.level}`} data-limit={LIMIT_NOTICE.test(item.text) || undefined}>
          <span>{item.text}</span>
        </p>
      )
    case 'checkpoint':
      return sessionId ? <CheckpointView commit={item.commit} before={item.before} sessionId={sessionId} /> : null
  }
}

/** 작업 폴더를 이 지점으로 되돌리는 버튼. 되돌리기 전 상태도 서버가 체크포인트로 남긴다. */
function CheckpointView({
  commit,
  before,
  sessionId,
}: {
  commit: string
  before: 'turn' | 'restore'
  sessionId: string
}) {
  const running = useChatStore((state) => state.running)
  const [busy, setBusy] = useState(false)
  const label = before === 'turn' ? '이 턴 전으로 되돌리기' : '되돌리기 취소'
  const restore = async () => {
    const question =
      before === 'turn'
        ? '작업 폴더의 파일을 이 턴을 시작하기 전 상태로 되돌릴까요? 커밋은 그대로 두고, 차이는 커밋하지 않은 변경으로 남습니다.'
        : '되돌리기 전 상태로 파일을 다시 바꿀까요?'
    if (!(await confirmDialog(question, '되돌리기'))) return
    setBusy(true)
    try {
      await postJson(`/api/sessions/${sessionId}/checkpoints/${commit}/restore`)
    } catch (cause) {
      showToast(`되돌리지 못했습니다: ${String(cause)}`, 'error')
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="item checkpoint">
      <button type="button" disabled={running || busy} onClick={() => void restore()} title={`체크포인트 ${commit.slice(0, 7)}`}>
        ↺ {label}
      </button>
    </div>
  )
}

function AttachmentGallery({
  sessionId,
  attachments,
}: {
  sessionId: string
  attachments: ImageAttachment[]
}) {
  const [expanded, setExpanded] = useState<{ url: string; name: string } | null>(null)

  useEffect(() => {
    if (!expanded) return
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') setExpanded(null)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [expanded])

  return (
    <>
      <div className="user-attachments">
        {attachments.map((attachment) => (
          <AttachmentThumb
            key={attachment.id}
            sessionId={sessionId}
            attachment={attachment}
            onOpen={(url) => setExpanded({ url, name: attachment.name ?? '첨부 이미지' })}
          />
        ))}
      </div>
      {expanded && (
        <Layer>
          <Leaving
            kind="fade"
            className="image-lightbox"
            role="dialog"
            aria-modal="true"
            aria-label={expanded.name}
            onClick={() => setExpanded(null)}
          >
            <div className="image-lightbox-inner" onClick={(event) => event.stopPropagation()}>
              <div className="image-lightbox-bar">
                <span className="image-lightbox-title">{expanded.name}</span>
                <div className="image-lightbox-actions">
                  <a href={expanded.url} target="_blank" rel="noreferrer">
                    새 탭에서 열기
                  </a>
                  <button type="button" aria-label="닫기" onClick={() => setExpanded(null)}>
                    ×
                  </button>
                </div>
              </div>
              <img src={expanded.url} alt={expanded.name} />
            </div>
          </Leaving>
        </Layer>
      )}
    </>
  )
}

function AttachmentThumb({
  sessionId,
  attachment,
  onOpen,
}: {
  sessionId: string
  attachment: ImageAttachment
  onOpen: (url: string) => void
}) {
  const [url, setUrl] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    let active = true
    void fetchAttachmentUrl(sessionId, attachment.id)
      .then((resolved) => {
        if (active) {
          setFailed(false)
          setUrl(resolved)
        }
      })
      .catch(() => {
        if (active) setFailed(true)
      })
    return () => {
      active = false
    }
  }, [sessionId, attachment.id])

  if (failed) {
    return <span className="user-attachment-fallback">이미지를 불러올 수 없습니다</span>
  }
  if (!url) {
    return <span className="user-attachment-loading" aria-label="이미지 불러오는 중" />
  }
  return (
    <button
      type="button"
      className="user-attachment-thumb"
      onClick={() => onOpen(url)}
      title="클릭하여 원본 크기로 보기"
    >
      <img src={url} alt={attachment.name ?? '첨부 이미지'} />
    </button>
  )
}
