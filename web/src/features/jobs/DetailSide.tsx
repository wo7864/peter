import { useState } from 'react'
import { deleteRequest, patchJson, postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { Icon } from '../../shared/ui/icons'
import { SideGrip } from '../../shared/ui/SideGrip'
import { useSideWidth } from '../../shared/ui/sideWidth'
import { STATUSES, day, daysLeft, leftLabel, resumeName, siteLabel, type Application, type JobEvent, type Overview } from './model'

interface Props {
  item: Application
  data: Overview
  run: (job: () => Promise<unknown>, done?: string) => Promise<boolean>
  onAsk: (text: string, item: Application) => void
  onApply: () => void
  onClose: () => void
}

/** 지원 한 건: 고칠 수 있는 값, 적합도와 공고 요약, 상태 이력. */
export function DetailSide({ item, data, run, onAsk, onApply, onClose }: Props) {
  const path = `/api/jobs/applications/${item.id}`
  const detail = usePolled<{ events: JobEvent[] }>(path, { intervalMs: 60_000, reloadKey: item.status })
  // 같은 자리에 뜨는 구직 대화와 너비를 같이 쓴다.
  const resize = useSideWidth('peter.jobsTalk.width')
  const [memo, setMemo] = useState(item.memo ?? '')
  const change = (body: Record<string, unknown>) => run(() => patchJson(path, body))
  const left = daysLeft(item.deadline, data.today)
  const candidate = item.status === 'candidate'
  const events = detail.data?.events ?? []

  const remove = async () => {
    if (!(await confirmDialog(`${item.company}을(를) 후보에서 뺄까요? 읽어 둔 공고 요약은 남습니다.`, '빼기'))) return
    if (await run(() => deleteRequest(path))) onClose()
  }

  return (
    <aside className="lt panes-pane jb-side" aria-label={`${item.company} 상세`} style={resize.style}>
      <SideGrip side={resize} label="상세" />
      <div className="lt-head">
        <b>{item.company}</b>
        {item.url && (
          <a className="jb-link" href={item.url} target="_blank" rel="noreferrer">
            공고 보기
          </a>
        )}
        <button type="button" aria-label="닫기" title="닫기" onClick={onClose}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <div className="lt-body">
        <p className="jb-sub">
          {item.title ? `${item.title} · ` : ''}{siteLabel(item.site)}
          {item.draft && ' · 임시저장'}
        </p>
        <dl className="jb-kv">
          <dt>상태</dt>
          <dd>
            <select aria-label="상태" value={item.status} onChange={(event) => void change({ status: event.target.value })}>
              {STATUSES.map((status) => (
                <option key={status.id} value={status.id}>
                  {status.label}
                </option>
              ))}
            </select>
          </dd>
          {candidate ? (
            <>
              <dt>마감</dt>
              <dd>
                <DateInput label="마감" value={item.deadline} onChange={(deadline) => void change({ deadline })} />
                {left !== null && <span className={left <= 3 ? 'tk-warn' : 'tk-muted'}>{leftLabel(left)}</span>}
              </dd>
            </>
          ) : (
            <>
              <dt>지원일</dt>
              <dd>
                <DateInput label="지원일" value={item.applied_at} onChange={(applied_at) => void change({ applied_at })} />
              </dd>
            </>
          )}
          {item.size && (
            <>
              <dt>규모</dt>
              <dd>{item.size}</dd>
            </>
          )}
          <dt>이력서</dt>
          <dd>
            <select aria-label="이력서" value={item.resume ?? ''} onChange={(event) => void change({ resume: Number(event.target.value) })}>
              <option value="" disabled>
                모름
              </option>
              {data.resumes.map((resume) => (
                <option key={resume.id} value={resume.id}>
                  {resumeName(resume, data.today)}
                </option>
              ))}
            </select>
          </dd>
        </dl>

        {item.fit !== null ? (
          <section>
            <h3>적합도</h3>
            <div className="jb-fit">
              <strong>{item.fit}</strong>
              <span>{item.fit_reason}</span>
            </div>
          </section>
        ) : (
          item.external_id && (
            <button type="button" className="jb-wide" onClick={() => onAsk('이 공고를 읽고 이력서와 견줘서 적합도와 이유, 요약을 기록에 남겨줘', item)}>
              이력서와 견주기
            </button>
          )
        )}
        {item.summary && (
          <section>
            <h3>
              공고 요약<span>{day(item.summary_at, data.today)} 저장</span>
            </h3>
            <p className="jb-text">{item.summary}</p>
          </section>
        )}
        <section>
          <h3>메모</h3>
          <textarea
            aria-label="메모"
            rows={2}
            value={memo}
            placeholder="메모 쓰기"
            onChange={(event) => setMemo(event.target.value)}
            onBlur={() => {
              if (memo.trim() !== (item.memo ?? '')) void change({ memo })
            }}
          />
        </section>
        {events.length > 0 && (
          <section>
            <h3>기록</h3>
            <ul className="jb-events">
              {events.map((event) => (
                <li key={`${event.at}${event.text}`}>
                  <span>{day(event.at, data.today)}</span>
                  {event.text}
                  {event.actor === 'sync' && <i>동기화</i>}
                  {event.actor === 'talk' && <i>대화</i>}
                  {event.actor === 'gmail' && <i>메일</i>}
                </li>
              ))}
            </ul>
            {events.some((event) => event.text.includes('→')) && (
              <button type="button" className="jb-quiet" onClick={() => void run(() => postJson(`${path}/undo`)).then(() => detail.refresh())}>
                마지막 상태 변경 되돌리기
              </button>
            )}
          </section>
        )}
        {(candidate || item.status === 'hold') && (
          <button type="button" className="jb-quiet" onClick={() => void remove()}>
            후보에서 빼기
          </button>
        )}
      </div>
      {candidate && item.url && (
        <div className="lt-foot jb-foot">
          <button type="button" className="jb-primary" onClick={onApply}>
            지원 화면 열기
          </button>
          <small>동의 체크와 제출은 직접 합니다</small>
        </div>
      )}
    </aside>
  )
}

/** 날짜를 다 고른 뒤에만 저장한다. 비우면 날짜를 지운다. */
function DateInput({ label, value, onChange }: { label: string; value: string | null; onChange: (value: string) => void }) {
  return (
    <input
      key={value ?? ''}
      type="date"
      aria-label={label}
      defaultValue={value ?? ''}
      onBlur={(event) => {
        if (event.target.value !== (value ?? '') && event.target.validity.valid) onChange(event.target.value)
      }}
    />
  )
}
