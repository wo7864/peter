import type { Application } from '../jobs/model'
import { ACTION_LABELS, act, link, type Run } from './actions'
import { changeLabel, shortAt, type Suggestion } from './model'
import './mail.css'

interface Props {
  suggestions: Suggestion[]
  applied: Suggestion[]
  applications: Application[]
  selected: number | null
  run: Run
  onOpen: (item: Suggestion) => void
}

/** 구직 현황의 "메일에서 찾은 결과". 누르기 전에는 지원 기록이 바뀌지 않는다. */
export function JobsMail({ suggestions, applied, applications, selected, run, onOpen }: Props) {
  if (suggestions.length === 0 && applied.length === 0) return null
  return (
    <>
      {suggestions.length > 0 && (
        <section className="tk-sec">
          <h2>
            메일에서 찾은 결과 · 확인 {suggestions.length}
          </h2>
          <ul className="ml-list">
            {suggestions.map((item) => (
              <li key={item.id} className="ml-row" data-picked={item.id === selected || undefined}>
                <button type="button" className="ml-main" onClick={() => onOpen(item)}>
                  <b>{item.application_id === null ? '어느 지원인지 모름' : `${item.company ?? item.sender}${item.role ? ` · ${item.role}` : ''}`}</b>
                  <small>
                    {item.sender} · {item.subject} · {shortAt(item.received_at)}
                  </small>
                </button>
                {changeLabel(item) && <span className="ml-pill">{changeLabel(item)}</span>}
                <div className="ml-actions">
                  {item.application_id === null ? (
                    <>
                      <ApplicationPicker label="고르기" applications={applications} onPick={(id) => void link(run, item, id)} />
                      <button type="button" className="tk-ask-chip ml-chip" onClick={() => void act(run, item, 'ignore')}>
                        무시
                      </button>
                    </>
                  ) : (
                    <>
                      <button type="button" className="ml-chip jb-primary" onClick={() => (item.actions.includes('both') ? onOpen(item) : void act(run, item, 'apply'))}>
                        반영
                      </button>
                      <button type="button" className="ml-chip" onClick={() => void act(run, item, 'reject')}>
                        {ACTION_LABELS.reject}
                      </button>
                    </>
                  )}
                </div>
              </li>
            ))}
          </ul>
        </section>
      )}
      {applied.length > 0 && (
        <section className="tk-sec">
          <h2>최근 반영됨</h2>
          <ul className="ml-list">
            {applied.slice(0, 3).map((item) => (
              <li key={item.id} className="ml-row">
                <button type="button" className="ml-main" onClick={() => onOpen(item)}>
                  <b>{item.company ?? item.sender}</b>
                  <small>
                    {item.subject} · {shortAt(item.decided_at)}
                  </small>
                </button>
                <span className="ml-pill">{changeLabel(item)}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </>
  )
}

export function ApplicationPicker({ label, applications, onPick }: { label: string; applications: Application[]; onPick: (id: number) => void }) {
  return (
    <select className="ml-pick" aria-label={label} value="" onChange={(event) => event.target.value && onPick(Number(event.target.value))}>
      <option value="">{label}</option>
      {applications
        .filter((item) => item.status !== 'candidate')
        .map((item) => (
          <option key={item.id} value={item.id}>
            {item.company}
            {item.title ? ` · ${item.title}` : ''}
          </option>
        ))}
    </select>
  )
}
