import { useCallback, useEffect, useRef, useState } from 'react'
import { postBlob } from '../../shared/api/http'
import { showToast } from '../../shared/ui/toastStore'
import type { TranscribeResponse } from '../../shared/types/TranscribeResponse'
import { MAX_RECORD_MS, startRecording, type Recording } from './recorder'

export type VoicePhase =
  | { name: 'idle' }
  | { name: 'recording' }
  | { name: 'transcribing'; ms: number }
  | { name: 'preview'; text: string; ms: number }

/** 파형 막대 수와 갱신 간격. */
export const BARS = 32
const TICK_MS = 80

/** 녹음 → 받아 적기 → 미리 보기 상태. */
export function useVoice() {
  const [phase, setPhase] = useState<VoicePhase>({ name: 'idle' })
  const [elapsed, setElapsed] = useState(0)
  const [levels, setLevels] = useState<number[]>([])
  const recording = useRef<Recording | null>(null)
  const timer = useRef(0)
  // 취소하거나 다시 시작하면 늦게 온 결과를 버리는 데 쓴다.
  const turn = useRef(0)

  const release = useCallback(() => {
    window.clearInterval(timer.current)
    recording.current?.cancel()
    recording.current = null
  }, [])

  const cancel = useCallback(() => {
    turn.current += 1
    release()
    setPhase({ name: 'idle' })
  }, [release])

  useEffect(
    () => () => {
      turn.current += 1
      release()
    },
    [release],
  )

  const stop = useCallback(async () => {
    const current = recording.current
    // 마이크가 열리기 전에 끝내라고 하면 녹음한 것이 없으니 그만둔다.
    if (!current) {
      cancel()
      return
    }
    recording.current = null
    window.clearInterval(timer.current)
    const mine = turn.current
    const { blob, ms } = await current.stop()
    if (mine !== turn.current) return
    setPhase({ name: 'transcribing', ms })
    try {
      const reply = await postBlob<TranscribeResponse>('/api/voice/transcribe', blob)
      if (mine !== turn.current) return
      if (!reply.text) {
        showToast('들린 말이 없습니다.')
        setPhase({ name: 'idle' })
      } else setPhase({ name: 'preview', text: reply.text, ms })
    } catch (cause) {
      if (mine !== turn.current) return
      showToast(cause instanceof Error ? cause.message : String(cause), 'error')
      setPhase({ name: 'idle' })
    }
  }, [cancel])

  const start = useCallback(async () => {
    release()
    const mine = ++turn.current
    setElapsed(0)
    setLevels([])
    setPhase({ name: 'recording' })
    try {
      const next = await startRecording()
      if (mine !== turn.current) {
        next.cancel()
        return
      }
      recording.current = next
      const begun = performance.now()
      timer.current = window.setInterval(() => {
        const passed = performance.now() - begun
        setElapsed(passed)
        setLevels((list) => [...list.slice(1 - BARS), next.level()])
        if (passed >= MAX_RECORD_MS) void stop()
      }, TICK_MS)
    } catch (cause) {
      if (mine !== turn.current) return
      showToast(cause instanceof Error ? cause.message : String(cause), 'error')
      setPhase({ name: 'idle' })
    }
  }, [release, stop])

  /** 마이크가 열려 녹음하고 있는지. */
  const listening = useCallback(() => recording.current !== null, [])
  const restore = useCallback((text: string, ms: number) => setPhase({ name: 'preview', text, ms }), [])
  const edit = useCallback(
    (text: string) => setPhase((now) => (now.name === 'preview' ? { ...now, text } : now)),
    [],
  )
  return { phase, elapsed, levels, start, stop, cancel, listening, restore, edit }
}

export type Voice = ReturnType<typeof useVoice>
