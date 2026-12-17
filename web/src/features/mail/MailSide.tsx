import { BottomSheet } from '../../shared/ui/BottomSheet'
import { Icon } from '../../shared/ui/icons'
import { SideGrip } from '../../shared/ui/SideGrip'
import { useSideWidth } from '../../shared/ui/sideWidth'
import type { Application } from '../jobs/model'
import { ACTION_LABELS, act, link, type Run } from './actions'
import { ApplicationPicker } from './JobsMail'
import { KIND_LABELS, changeLabel, shortAt, type Suggestion } from './model'
import './mail.css'

interface Props {
  item: Suggestion
  applications: Application[]
  /** 휴대폰에서는 아래에서 올라오는 시트로 보인다. */
  narrow: boolean
  run: Run
  onClose: () => void
}

/** "메일에서 읽은 것": 읽은 값, 지원과 맞춘 이유, 반영하면 바뀌는 것. */
export function MailSide({ item, applications, narrow, run, onClose }: Props) {
  const resize = useSideWidth('peter.jobsTalk.width')
  const body = <MailDetail item={item} applications={applications} run={run} onDone={onClose} />
  if (narrow) {
    return (
      <BottomSheet title="메일에서 읽은 것" onClose={onClose}>
        {body}
      </BottomSheet>
    )
  }
  return (
    <aside className="lt panes-pane jb-side" aria-label="메일에서 읽은 것" style={resize.style}>
      <SideGrip side={resize} label="메일" />
      <div className="lt-head">
        <b>메일에서 읽은 것</b>
        <button type="button" aria-label="닫기" title="닫기" onClick={onClose}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <div className="lt-body">{body}</div>
    </aside>
  )
}

function MailDetail({ item, applications, run, onDone }: { item: Suggestion; applications: Application[]; run: Run; onDone: () => void }) {
  const waiting = item.state === 'suggested'
  const done = (ok: boolean) => {
    if (ok) onDone()
  }
  return (
    <div className="ml-detail">
      <dl className="jb-kv">
        <dt>보낸 곳</dt>
        <dd>
          {item.sender} <span className="tk-muted">{item.from}</span>
        </dd>
        <dt>제목</dt>
        <dd>{item.subject}</dd>
        <dt>받은 때</dt>
        <dd>{shortAt(item.received_at)}</dd>
        <dt>종류</dt>
        <dd>
          <span className="ml-pill">{KIND_LABELS[item.kind]}</span>
        </dd>
        {item.datetime && (
          <>
            <dt>다음 단계</dt>
            <dd>
              {shortAt(item.datetime)}
              {item.place ? ` · ${item.place}` : ''}
            </dd>
          </>
        )}
      </dl>
      {item.reasons.length > 0 && (
        <section>
          <h3>이 지원과 맞춘 이유</h3>
          <ul className="ml-reasons">
            {item.reasons.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
        </section>
      )}
      {waiting && item.application_id !== null && (
        <section className="ml-box">
          <h3>반영하면</h3>
          <p>
            {item.company} · {changeLabel(item)}
          </p>
          {item.record_line && <p className="tk-muted">기록: {item.record_line}</p>}
        </section>
      )}
      {waiting && (
        <div className="ml-actions ml-wrap">
          {item.actions.map((action) =>
            action === 'link' ? (
              <ApplicationPicker
                key={action}
                label={item.application_id === null ? '고르기' : ACTION_LABELS.link}
                applications={applications}
                onPick={(id) => void link(run, item, id)}
              />
            ) : (
              <button
                key={action}
                type="button"
                className={action === 'both' || (action === 'apply' && !item.actions.includes('both')) ? 'ml-chip jb-primary' : 'ml-chip'}
                onClick={() => void act(run, item, action).then(done)}
              >
                {action === 'apply' && item.actions.includes('both') ? '상태만 반영' : ACTION_LABELS[action]}
              </button>
            ),
          )}
        </div>
      )}
      <a className="jb-link ml-open" href={item.url} target="_blank" rel="noreferrer">
        Gmail에서 열기
      </a>
      <p className="tk-note">본문은 저장하지 않아요</p>
    </div>
  )
}
