import { useCallback, useEffect, useRef, useState, type PointerEvent } from 'react'
import { BottomSheet } from '../../shared/ui/BottomSheet'
import { Icon } from '../../shared/ui/icons'
import { useProject } from '../projects/useProjects'
import { clock } from './recorder'
import { queueVoice, type VoiceTarget } from './send'
import { useVoice } from './useVoice'
import { Meter, Preview, TargetChips } from './VoiceParts'
import { rememberProject } from './lastProject'
import './voice.css'

/** 이보다 오래 누르고 있었으면 떼는 순간 녹음을 끝낸다(눌러서 말하기). */
export const HOLD_MS = 400

/** 대화 입력창의 음성 명령: 마이크 단추와, 녹음·확인 화면. */
export function useChatVoice(project: string | null, sessionId: string, narrow: boolean) {
  const voice = useVoice()
  const summary = useProject(project ?? '')
  const coordinator = summary?.project.coordinator ?? null
  const targets: VoiceTarget[] = []
  if (coordinator) targets.push({ id: 'coordinator', label: '코디네이터', session: coordinator })
  if (sessionId !== coordinator) targets.push({ id: 'current', label: coordinator ? '이 스레드' : '이 대화', session: sessionId })
  if (project) targets.push({ id: 'new', label: '새 스레드', project })

  const home: VoiceTarget['id'] = sessionId === coordinator ? 'coordinator' : 'current'
  const [picked, setPicked] = useState<VoiceTarget['id'] | null>(null)
  const target = targets.find((item) => item.id === (picked ?? home)) ?? targets[0]
  const { phase, start, stop, cancel, listening } = voice

  const begin = useCallback(() => {
    setPicked(null)
    if (project) rememberProject(project)
    void start()
  }, [project, start])

  const send = () => {
    if (phase.name !== 'preview' || !phase.text.trim()) return
    const { text, ms } = phase
    cancel()
    queueVoice(target, text.trim(), ms, () => voice.restore(text, ms))
  }

  // 데스크톱에서는 입력창에 초점이 없어도 Esc로 버리고 Enter로 끝낸다.
  useEffect(() => {
    if (narrow || (phase.name !== 'recording' && phase.name !== 'transcribing')) return
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') cancel()
      else if (event.key === 'Enter' && phase.name === 'recording') void stop()
      else return
      event.preventDefault()
      event.stopPropagation()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [narrow, phase.name, cancel, stop])

  // 누르면 시작, 다시 누르면 끝. 길게 눌렀다가 떼면 바로 끝낸다.
  const release = useRef<(() => void) | null>(null)
  const pointed = useRef(false)
  useEffect(() => () => release.current?.(), [])
  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0) return
    pointed.current = true
    if (phase.name === 'recording') {
      void stop()
      return
    }
    if (phase.name !== 'idle') return
    const pressed = performance.now()
    release.current?.()
    const onUp = () => {
      release.current?.()
      // 권한을 묻는 동안 뗐으면 눌러서 말하기가 아니라 누르기로 본다.
      if (performance.now() - pressed >= HOLD_MS && listening()) void stop()
    }
    release.current = () => {
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', onUp)
      release.current = null
    }
    window.addEventListener('pointerup', onUp)
    window.addEventListener('pointercancel', onUp)
    begin()
  }

  const mic = (
    <button
      type="button"
      className="mic"
      aria-label={phase.name === 'recording' ? '녹음 끝내기' : '음성으로 말하기'}
      title="음성으로 말하기 (누르고 있으면 떼는 순간 끝납니다)"
      aria-pressed={phase.name === 'recording'}
      disabled={phase.name === 'transcribing'}
      onPointerDown={onPointerDown}
      // 마우스·터치는 누르는 순간 처리하고, 여기서는 키보드로 누른 경우만 처리한다.
      onClick={() => {
        if (pointed.current) {
          pointed.current = false
          return
        }
        if (phase.name === 'recording') void stop()
        else if (phase.name === 'idle') begin()
      }}
      onContextMenu={(event) => event.preventDefault()}
    >
      <Icon name={phase.name === 'recording' && !narrow ? 'stop' : 'mic'} size={18} />
    </button>
  )

  const chips = <TargetChips targets={targets} selected={target.id} onSelect={setPicked} />
  const transcribing = phase.name === 'transcribing' && (
    <p className="voice-busy" role="status">
      <span className="voice-spinner" aria-hidden="true" /> 변환 중 · {clock(phase.ms)}
    </p>
  )
  const preview = phase.name === 'preview' && (
    <Preview text={phase.text} onEdit={voice.edit} onRetry={begin} onSend={send} onCancel={cancel} autoFocus={!narrow} />
  )

  /** 데스크톱: 녹음·변환 중에 입력창 글칸 자리를 차지한다. */
  const inline =
    !narrow && (phase.name === 'recording' || phase.name === 'transcribing') ? (
      <div className="voice-inline">
        {phase.name === 'recording' ? <Meter voice={voice} /> : transcribing}
        <span className="voice-hint">{phase.name === 'recording' ? 'Enter 끝내기 · Esc 취소' : 'Esc 취소'}</span>
      </div>
    ) : null

  let panel = null
  if (phase.name !== 'idle') {
    if (narrow) {
      panel = (
        <BottomSheet title="음성 명령" onClose={cancel}>
          <div className="voice-sheet">
            {chips}
            {phase.name === 'recording' && (
              <>
                <Meter voice={voice} />
                <button type="button" className="voice-big" aria-label="녹음 끝내기" onClick={() => void stop()}>
                  <Icon name="stop" size={22} strokeWidth={2.6} />
                </button>
              </>
            )}
            {transcribing}
            {preview}
          </div>
        </BottomSheet>
      )
    } else if (phase.name === 'preview') {
      panel = (
        <div className="voice-panel" role="group" aria-label="음성 명령 확인">
          {chips}
          {preview}
        </div>
      )
    }
  }

  return { mic, inline, panel }
}
