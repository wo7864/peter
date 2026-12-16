import { postJson } from '../../shared/api/http'
import { showToast, useToastStore } from '../../shared/ui/toastStore'
import type { SendMessageRequest } from '../../shared/types/SendMessageRequest'

/** 보내기 전에 되돌릴 수 있는 시간. */
export const UNDO_MS = 5_000

export type VoiceTarget =
  | { id: 'coordinator' | 'current'; label: string; session: string }
  | { id: 'new'; label: string; project: string }

/** 음성 메시지를 지금 보낸다. 새 스레드면 먼저 만든다. */
export async function deliverVoice(target: VoiceTarget, text: string, ms: number): Promise<void> {
  let session = target.id === 'new' ? null : target.session
  if (target.id === 'new') {
    const created = await postJson<{ id: string }>(`/api/projects/${target.project}/threads`, {})
    if (!created) throw new Error('스레드를 만들지 못했습니다.')
    session = created.id
  }
  const body: SendMessageRequest = { text, voice_ms: ms }
  await postJson(`/api/sessions/${session}/messages`, body)
}

/** 아직 보내지 않고 기다리는 메시지를 지금 보내는 함수. */
let flush: (() => void) | null = null

/**
 * 잠깐 기다렸다가 보낸다. 그동안 알림에서 되돌릴 수 있다.
 * 보낸 말은 에이전트가 바로 일을 시작해 거둘 수 없으므로, 되돌리기는 보내기 전에만 한다.
 */
export function queueVoice(target: VoiceTarget, text: string, ms: number, onUndo: () => void): void {
  flush?.()
  const run = () => {
    window.clearTimeout(timer)
    flush = null
    deliverVoice(target, text, ms).catch((cause: unknown) => {
      showToast(`보내지 못했습니다: ${String(cause)}`, 'error')
      onUndo()
    })
  }
  const timer = window.setTimeout(run, UNDO_MS)
  flush = run
  useToastStore.getState().show(`${target.label}에 보냅니다`, 'info', {
    ms: UNDO_MS,
    label: '실행 취소',
    run: () => {
      if (flush !== run) return
      window.clearTimeout(timer)
      flush = null
      onUndo()
    },
  })
}

// 휴대폰에서 앱을 벗어나면 타이머가 멈추므로 그 전에 보낸다.
if (typeof document !== 'undefined') {
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') flush?.()
  })
}
