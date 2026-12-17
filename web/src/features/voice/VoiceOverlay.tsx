import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useProjectPolling, useProjects } from '../projects/useProjects'
import { lastProject, rememberProject } from './lastProject'
import { clock } from './recorder'
import { deliverVoice, UNDO_MS, type VoiceTarget } from './send'
import { HOLD_MS } from './ChatVoice'
import { useVoice } from './useVoice'
import { Meter, Preview, TargetChips } from './VoiceParts'
import './voice.css'

const close = () => void getCurrentWindow().close()

/**
 * 전역 단축키(Ctrl+Shift+Space)로 뜨는 작은 창. 누르는 동안 녹음하고, 떼면 받아 적어 보여 준다.
 * Esc 버리기 · Tab 보낼 곳 바꾸기 · Enter 보내기.
 */
export function VoiceOverlay() {
  useProjectPolling()
  const projects = useProjects((state) => state.list)
  const voice = useVoice()
  const { phase, start, stop } = voice
  const [picked, setPicked] = useState(0)
  const [sending, setSending] = useState<{ text: string; ms: number; target: VoiceTarget } | null>(null)
  const [failure, setFailure] = useState<string | null>(null)

  const targets = useMemo<VoiceTarget[]>(() => {
    const summary = projects.find((item) => item.project.id === lastProject()) ?? projects.find((item) => item.project.is_default) ?? projects[0]
    if (!summary) return []
    const list: VoiceTarget[] = []
    if (summary.project.coordinator) list.push({ id: 'coordinator', label: `${summary.project.name} 코디네이터`, session: summary.project.coordinator })
    list.push({ id: 'new', label: `${summary.project.name} 새 스레드`, project: summary.project.id })
    return list
  }, [projects])
  const target = targets[picked % Math.max(1, targets.length)]

  // 열리자마자 녹음한다. 단축키를 이미 뗐으면(짧게 눌러 열었으면) 다시 누를 때까지 녹음한다.
  const locked = useRef(false)
  useEffect(() => {
    void start()
    const stopOnRelease = (held: number) => {
      if (held >= HOLD_MS) void stop()
      else locked.current = true
    }
    const released = listen<number>('peter://voice-release', (event) => stopOnRelease(event.payload))
    const pressed = listen('peter://voice-press', () => void stop())
    void invoke<number | null>('voice_released').then((held) => held !== null && stopOnRelease(held))
    return () => {
      void released.then((off) => off())
      void pressed.then((off) => off())
    }
  }, [start, stop])

  const send = useCallback(() => {
    if (phase.name !== 'preview' || !phase.text.trim() || !target) return
    if (target.id !== 'new') rememberProject(projects.find((item) => item.project.coordinator === target.session)?.project.id ?? '')
    setSending({ text: phase.text.trim(), ms: phase.ms, target })
  }, [phase, target, projects])

  // 되돌리기 시간이 지나면 보내고 닫는다.
  useEffect(() => {
    if (!sending) return
    const timer = window.setTimeout(() => {
      deliverVoice(sending.target, sending.text, sending.ms).then(close, (cause: unknown) => {
        setFailure(String(cause))
        setSending(null)
      })
    }, UNDO_MS)
    return () => window.clearTimeout(timer)
  }, [sending])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (sending) setSending(null)
        else close()
      } else if (event.key === 'Tab' && targets.length > 1) setPicked((value) => value + 1)
      else if (event.key === 'Enter' && phase.name === 'recording') void stop()
      else return
      event.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [phase.name, sending, stop, targets.length])

  const chips = target && (
    <TargetChips targets={targets} selected={target.id} onSelect={(id) => setPicked(Math.max(0, targets.findIndex((item) => item.id === id)))} />
  )

  return (
    <div className="voice-overlay" data-tauri-drag-region>
      {sending ? (
        <>
          <p className="voice-busy">{sending.target.label}에 보냅니다 · {clock(sending.ms)}</p>
          <p className="voice-overlay-text">{sending.text}</p>
          <div className="voice-buttons">
            <button type="button" onClick={() => setSending(null)}>
              실행 취소 (Esc)
            </button>
          </div>
        </>
      ) : (
        <>
          {chips}
          {failure && <p className="hint error">보내지 못했습니다: {failure}</p>}
          {phase.name === 'recording' && (
            <>
              <Meter voice={voice} />
              <span className="voice-hint">떼면 끝납니다 · Enter 끝내기 · Tab 보낼 곳 · Esc 버리기</span>
            </>
          )}
          {phase.name === 'transcribing' && (
            <p className="voice-busy" role="status">
              <span className="voice-spinner" aria-hidden="true" /> 변환 중 · {clock(phase.ms)}
            </p>
          )}
          {phase.name === 'preview' && (
            <Preview text={phase.text} onEdit={voice.edit} onRetry={() => void start()} onSend={send} onCancel={close} autoFocus />
          )}
          {phase.name === 'idle' && !failure && <p className="voice-busy">녹음이 끝났습니다. Esc로 닫으세요.</p>}
        </>
      )}
    </div>
  )
}
