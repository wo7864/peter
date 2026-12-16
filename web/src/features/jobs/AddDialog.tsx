import { useState, type FormEvent } from 'react'
import { HttpError, postJson } from '../../shared/api/http'
import { Modal } from '../../shared/ui/Modal'
import { SITES, STATUSES, siteLabel, statusLabel, type Application, type Site, type Status } from './model'

/** 공고 주소로 후보를 더하거나, 읽을 수 없는 곳은 손으로 적는다. 같은 회사가 있으면 먼저 알린다. */
export function AddDialog({ onClose, onAdded }: { onClose: () => void; onAdded: (item: Application) => void }) {
  const [manual, setManual] = useState(false)
  const [posting, setPosting] = useState('')
  const [company, setCompany] = useState('')
  const [title, setTitle] = useState('')
  const [site, setSite] = useState<Site>('direct')
  const [status, setStatus] = useState<Status>('candidate')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [same, setSame] = useState<Application | null>(null)

  const save = async (force: boolean) => {
    setBusy(true)
    setError(null)
    try {
      const body = manual ? { new: { company, title: title || null, site, status, url: posting || null }, force } : { posting, force }
      const item = await postJson<Application>('/api/jobs/applications', body)
      onClose()
      if (item) onAdded(item)
    } catch (cause) {
      if (cause instanceof HttpError && cause.status === 409) setSame(JSON.parse(cause.message) as Application)
      else setError(cause instanceof Error ? cause.message : String(cause))
      setBusy(false)
    }
  }
  const submit = (event: FormEvent) => {
    event.preventDefault()
    setSame(null)
    void save(false)
  }

  return (
    <Modal title="공고 추가" onClose={onClose} className="jb-add">
      <form onSubmit={submit}>
        <label>
          공고 주소
          <input autoFocus type="url" required={!manual} value={posting} placeholder="원티드·리멤버·사람인·잡코리아 공고" onChange={(event) => setPosting(event.target.value)} />
        </label>
        {manual && (
          <>
            <label>
              회사
              <input required value={company} onChange={(event) => setCompany(event.target.value)} />
            </label>
            <label>
              직무
              <input value={title} onChange={(event) => setTitle(event.target.value)} />
            </label>
            <div className="jb-pair">
              <label>
                사이트
                <select value={site} onChange={(event) => setSite(event.target.value as Site)}>
                  {SITES.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                상태
                <select value={status} onChange={(event) => setStatus(event.target.value as Status)}>
                  {STATUSES.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.label}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          </>
        )}
        {error && <p className="hint error">{error}</p>}
        {same && (
          <p className="jb-same" role="alert">
            이미 있는 회사입니다: {same.company} · {siteLabel(same.site)} · {statusLabel(same.status)}
          </p>
        )}
        <div className="jb-actions">
          <button type="button" className="jb-quiet" onClick={() => setManual(!manual)}>
            {manual ? '주소로 넣기' : '직접 적기'}
          </button>
          {same && (
            <button type="button" disabled={busy} onClick={() => void save(true)}>
              그래도 추가
            </button>
          )}
          <button type="submit" className="jb-primary" disabled={busy}>
            {busy ? '읽는 중…' : '추가'}
          </button>
        </div>
      </form>
    </Modal>
  )
}
