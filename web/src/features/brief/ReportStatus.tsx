import { useState } from 'react'
import { Icon } from '../../shared/ui/icons'

interface Props {
  label: string
  error: string | null
  cached: boolean
  refresh: () => Promise<void>
  /** 불러오는 중 문구를 직접 그리는 화면은 자리를 따로 차지하지 않게 숨긴다. */
  quiet?: boolean
}

export function ReportStatus({ label, error, cached, refresh, quiet }: Props) {
  const [busy, setBusy] = useState(false)
  if (!error) return cached || quiet ? null : <p className="pt-none" role="status">{label} 불러오는 중…</p>
  return (
    <div role="alert" className="pt-retry">
      <Icon name="alert" size={16} />
      <span>{label} 연결 실패{cached ? ' · 마지막으로 받은 내용을 표시하고 있어요.' : ' · 연결 상태를 확인해 주세요.'}</span>
      <button type="button" className="pt-quiet" disabled={busy} onClick={async () => {
        setBusy(true)
        try { await refresh() } finally { setBusy(false) }
      }}>
        {busy ? '확인 중…' : '다시 시도'}
      </button>
    </div>
  )
}
