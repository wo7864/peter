import { useLayoutEffect, useRef, type FormEvent } from 'react'
import { create } from 'zustand'
import { postJson } from '../../shared/api/http'
import { Icon } from '../../shared/ui/icons'
import { useChatStore } from '../chat/store'
import { useChatVoice } from '../voice/ChatVoice'

interface Draft {
  text: string
  sending: boolean
  failed?: string
}

// 하위 화면이나 회전을 거쳐도 초안을 유지한다. 대화 본문은 기기 저장소에 쓰지 않는다.
const empty: Draft = { text: '', sending: false }
const useDrafts = create<Record<string, Draft>>(() => ({}))
function update(session: string, change: Partial<Draft>) {
  useDrafts.setState(state => ({ [session]: { ...empty, ...state[session], ...change } }))
}

interface Props {
  project: string
  session: string
  mobile: boolean
  onSent: () => void
}

export function PeterComposer({ project, session, mobile, onSent }: Props) {
  const voice = useChatVoice(project, session, mobile)
  const running = useChatStore(state => state.running)
  const socket = useChatStore(state => state.socket)
  const loaded = useChatStore(state => state.loaded)
  const { text, sending, failed } = useDrafts(state => state[session] ?? empty)
  const input = useRef<HTMLTextAreaElement>(null)
  const hidden = !!voice.inline

  useLayoutEffect(() => {
    const field = input.current
    if (!field || hidden) return
    const resize = () => {
      field.style.height = 'auto'
      field.style.height = `${field.scrollHeight}px`
      if (field.selectionStart === field.value.length) field.scrollTop = field.scrollHeight
    }
    resize()
    window.addEventListener('resize', resize)
    return () => window.removeEventListener('resize', resize)
  }, [text, hidden])

  const send = async (event: FormEvent) => {
    event.preventDefault()
    const body = text.trim()
    if (!body || hidden || failed || useDrafts.getState()[session]?.sending) return
    update(session, { text: '', sending: true, failed: undefined })
    if (!mobile) input.current?.focus()
    try {
      await postJson(`/api/sessions/${session}/messages`, { text: body })
      update(session, { sending: false })
      onSent()
    } catch {
      const next = useDrafts.getState()[session].text
      // 전송 중 작성한 다음 문장과 실패한 요청을 임의로 합쳐 보내지 않는다.
      update(session, next ? { sending: false, failed: text } : { sending: false, text, failed: '' })
    }
  }

  return (
    <>
      {voice.panel}
      {failed !== undefined && (
        <div className="pt-send-error" role="alert">
          {failed ? (
            <>
              <span>전송을 확인하지 못했어요. 다음 초안은 그대로 남아 있어요.</span>
              <button className="pt-quiet" type="button" onClick={() => update(session, { text: text ? `${failed}\n${text}` : failed, failed: undefined })}>
                앞에 복원
              </button>
            </>
          ) : <span>전송을 확인하지 못했어요. 대화를 확인한 뒤 다시 보내 주세요.</span>}
          <button className="pt-quiet" type="button" onClick={() => update(session, { failed: undefined })}>{failed ? '이전 요청 버리기' : '닫기'}</button>
        </div>
      )}
      {loaded && socket !== 'open' && <div className="pt-connection" role="status">대화를 다시 연결하는 중이에요. 답변이 늦게 보일 수 있어요.</div>}
      <form className="pt-composer" onSubmit={send}>
        {voice.inline}
        <label className="pt-entry" hidden={hidden}>
          <textarea
            ref={input}
            rows={1}
            aria-label="Peter에게 말하기"
            aria-description={mobile ? '줄바꿈은 Enter, 전송은 보내기 버튼' : 'Enter로 보내기, Shift와 Enter로 줄바꿈'}
            placeholder={sending ? '보내는 중…' : running ? 'Peter가 일하는 중 · 이어서 말하기' : 'Peter에게 말하기'}
            value={text}
            onChange={event => update(session, { text: event.target.value })}
            onKeyDown={event => {
              if (mobile || event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return
              event.preventDefault()
              if (!event.repeat) event.currentTarget.form?.requestSubmit()
            }}
          />
        </label>
        {voice.mic}
        <button type="submit" aria-label={sending ? '보내는 중' : '보내기'} disabled={hidden || !text.trim() || sending || !!failed}>
          <Icon name={sending ? 'clock' : 'send'} size={19} />
        </button>
      </form>
    </>
  )
}
