import type { KeyboardEvent } from 'react'
import { Icon } from '../../shared/ui/icons'
import { clock, MAX_RECORD_MS } from './recorder'
import type { VoiceTarget } from './send'
import { BARS, type Voice } from './useVoice'

export function TargetChips({ targets, selected, onSelect }: { targets: VoiceTarget[]; selected: VoiceTarget['id']; onSelect: (id: VoiceTarget['id']) => void }) {
  return (
    <div className="voice-targets" role="radiogroup" aria-label="보낼 곳">
      {targets.map((target) => (
        <button
          key={target.id}
          type="button"
          role="radio"
          aria-checked={target.id === selected}
          className="voice-chip"
          onClick={() => onSelect(target.id)}
        >
          {target.label}
        </button>
      ))}
    </div>
  )
}

export function Meter({ voice }: { voice: Voice }) {
  const silent = Array<number>(Math.max(0, BARS - voice.levels.length)).fill(0)
  return (
    <div className="voice-meter">
      <span className="voice-dot" aria-hidden="true" />
      <span className="voice-wave" aria-hidden="true">
        {[...silent, ...voice.levels].map((level, index) => (
          <i key={index} style={{ height: `${3 + level * 25}px` }} />
        ))}
      </span>
      <span className="voice-time" role="timer">
        {clock(voice.elapsed)} / {clock(MAX_RECORD_MS)}
      </span>
    </div>
  )
}

export function Preview({
  text,
  onEdit,
  onRetry,
  onSend,
  onCancel,
  autoFocus,
}: {
  text: string
  onEdit: (text: string) => void
  onRetry: () => void
  onSend: () => void
  onCancel: () => void
  autoFocus?: boolean
}) {
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      onSend()
    } else if (event.key === 'Escape') onCancel()
  }
  return (
    <>
      <textarea
        className="voice-text"
        aria-label="받아 적은 글"
        rows={3}
        value={text}
        autoFocus={autoFocus}
        onChange={(event) => onEdit(event.target.value)}
        onKeyDown={onKeyDown}
      />
      <div className="voice-buttons">
        <button type="button" className="voice-retry" onClick={onRetry}>
          <Icon name="rotate" size={16} /> 다시
        </button>
        <button type="button" className="voice-send" disabled={!text.trim()} onClick={onSend}>
          <Icon name="send" size={16} /> 보내기
        </button>
      </div>
    </>
  )
}
