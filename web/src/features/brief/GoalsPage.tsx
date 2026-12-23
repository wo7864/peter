import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Icon } from '../../shared/ui/icons'
import { GoalEditor } from './GoalEditor'
import { useGoals, type Goal, type Goals } from './goals'
import { clock, dayName, type GoalFocus } from './model'
import './goals.css'

export function GoalPreview({ goal, onOpen }: { goal: GoalFocus; onOpen: () => void }) {
  return (
    <button type="button" className="pt-goal-preview" onClick={onOpen}>
      <span>
        <small>{goal.pinned ? '오늘 먼저' : '오늘의 한 가지'} · {goal.title}</small>
        <strong>{goal.next}</strong>
      </span>
      <Icon name="chevron" size={18} />
    </button>
  )
}

function GoalProgress({ goal }: { goal: Goal }) {
  const { target, steps, finished_at } = goal
  if (!target) return null
  return (
    <div className="pg-progress">
      <div>
        <span>{steps}회 / 목표 {target}회</span>
        {steps >= target && finished_at === null && <strong>목표 횟수 달성</strong>}
      </div>
      <progress aria-label="목표 진행률" max={target} value={Math.min(steps, target)} />
    </div>
  )
}

/** 접힌 목표와 행동 기록은 펼칠 때만 그린다. 최대 3,000개의 시각 변환을 피한다. */
function GoalDetails({ className, label, children }: { className: string; label: string; children: () => ReactNode }) {
  const [expanded, setExpanded] = useState(false)
  return (
    <details className={className} onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary>{label}</summary>
      {expanded && children()}
    </details>
  )
}

function History({ goal }: { goal: Goal }) {
  if (!goal.steps) return null
  return (
    <GoalDetails className="pg-history" label={`행동 기록 ${goal.steps}건`}>
      {() => (
        <>
          {goal.steps > goal.history.length && <small>최근 {goal.history.length}건을 보여 드려요.</small>}
          <ul>
            {goal.history.map((step, index) => (
              <li key={goal.steps - index}>
                <small>{dayName(step.at)} · {clock(step.at)}</small>
                {step.text}
              </li>
            ))}
          </ul>
        </>
      )}
    </GoalDetails>
  )
}

type Actions = Pick<ReturnType<typeof useGoals>, 'open' | 'saving' | 'send'>

function GoalCard({ goal, data, open, saving, send }: Actions & { goal: Goal; data: Goals }) {
  const { id, title, next, category, due, finished_at } = goal
  const focus = id === data.focus
  const pinned = focus && data.pinned
  const deferred = goal.deferred_on === data.date
  const finished = finished_at !== null
  const action = (name: 'pin' | 'unpin' | 'defer') => void send({ action: name, id }, data)
  return (
    <article aria-label={title} className="pg-card" data-goal-id={id} tabIndex={-1} data-focus={focus || undefined}>
      <div className="pg-meta">
        {focus && <strong>{pinned ? '오늘 먼저' : '오늘의 한 가지'}</strong>}
        {deferred && <strong>내일부터</strong>}
        {category && <span>{category}</span>}
        {finished ? <span>{dayName(finished_at)} 달성</span> : due && (
          <span data-late={due < data.date || undefined}>
            {due === data.date ? '오늘까지' : due < data.date ? `목표일 지남 · ${due}` : `${due}까지`}
          </span>
        )}
      </div>
      <h3>{title}</h3>
      {!finished && <p className="pg-next">{next}</p>}
      <GoalProgress goal={goal} />
      <div className="pg-buttons">
        {finished ? (
          <button type="button" disabled={saving} onClick={() => open({ mode: 'reopen', goal })}>다시 시작</button>
        ) : (
          <>
            {focus && <button type="button" className="pg-primary" disabled={saving} onClick={() => open({ mode: 'advance', goal })}>
              <Icon name="check" size={16} />행동 완료
            </button>}
            <button type="button" onClick={() => action(pinned ? 'unpin' : 'pin')} disabled={saving}>
              {pinned ? '고정 해제' : focus ? '오늘 고정' : '오늘 먼저'}
            </button>
            {focus && <button type="button" onClick={() => action('defer')} disabled={saving}>내일로</button>}
            {!focus && <button type="button" disabled={saving} onClick={() => open({ mode: 'advance', goal })}>행동 완료</button>}
          </>
        )}
      </div>
      <div className="pg-foot">
        <History goal={goal} />
        <div className="pg-buttons">
          {!finished && <button type="button" disabled={saving} onClick={() => open({ mode: 'edit', goal })}>수정</button>}
          <button type="button" disabled={saving} onClick={() => open({ mode: 'delete', goal })}>삭제</button>
        </div>
      </div>
    </article>
  )
}

export function GoalsPage() {
  const [query, setQuery] = useState<string | null>(null)
  const searchButton = useRef<HTMLButtonElement>(null)
  const container = useRef<HTMLDivElement>(null)
  const created = useRef<number | null>(null)
  const { data, error, refresh, saving, failure, editor, open, send, clearFailure } = useGoals((id) => {
    created.current = id
    setQuery(null)
  })
  useEffect(() => {
    if (created.current === null || editor) return
    const card = container.current?.querySelector<HTMLElement>(`[data-goal-id="${created.current}"]`)
    created.current = null
    card?.focus({ preventScroll: true })
    card?.scrollIntoView({ block: 'nearest' })
  }, [data, editor])
  const retry = error && (
    <div role="alert" className="pt-error">
      <p>{error}</p>
      <button type="button" onClick={() => void refresh()}>다시 불러오기</button>
    </div>
  )
  if (!data) return <div className="pt-goals">{retry || <p role="status">목표를 불러오는 중…</p>}</div>

  const current = data.goals.find((goal) => goal.id === data.focus)
  const undo = data.goals.find((goal) => goal.id === data.undo)
  const other = data.goals.filter((goal) => goal.finished_at === null && goal.id !== data.focus)
  const done = data.goals.filter((goal) => goal.finished_at !== null).sort((a, b) => (b.finished_at ?? 0) - (a.finished_at ?? 0))
  const card = (goal: Goal) => <GoalCard key={goal.id} goal={goal} data={data} open={open} saving={saving} send={send} />
  const term = query?.trim().toLowerCase()
  const matches = term ? [...(current ? [current] : []), ...other, ...done].filter((goal) =>
    [goal.title, goal.category, goal.next].some((value) => value.toLowerCase().includes(term))) : null
  const full = data.goals.length >= 100

  function closeSearch() {
    setQuery(null)
    searchButton.current?.focus()
  }

  return (
    <div className="pt-goals" ref={container}>
      <div className="pg-toolbar">
        <div>
          <h2>{dayName(data.date)}</h2>
          <small>진행 중 {other.length + Number(!!current)}개 · 완료 {done.length}개</small>
        </div>
        <div className="pg-buttons">
          {(data.goals.length > 1 || query !== null) && (
            <button type="button" ref={searchButton} className="pg-search-toggle" aria-expanded={query !== null}
              aria-label={query === null ? '목표 검색' : '검색 닫기'} onClick={() => query === null ? setQuery('') : closeSearch()}>
              <Icon name={query === null ? 'search' : 'close'} size={18} />
            </button>
          )}
          <button type="button" className="pg-primary" disabled={saving || full} onClick={() => open({ mode: 'create' })}>
            <Icon name="plus" size={17} />목표 추가
          </button>
        </div>
      </div>
      {full && <p className="pg-limit">목표를 100개 보관 중이에요. 새 목표를 추가하려면 기존 목표를 하나 삭제해 주세요.</p>}
      {query !== null && (
        <input className="pg-search" type="search" autoFocus aria-label="목표 검색" placeholder="목표, 분야, 다음 행동 검색"
          value={query} onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Escape' && !event.nativeEvent.isComposing && !query) closeSearch()
          }} />
      )}
      {retry}
      {!editor && failure && <p role="alert" className="pt-error">{failure}</p>}
      {undo && (
        <div className="pg-undo">
          <span>{undo.title} · {undo.finished_at === null ? '행동 완료' : '목표 완료'}</span>
          <button type="button" disabled={saving} onClick={() => void send({ action: 'undo', id: undo.id }, data)}>
            완료 취소
          </button>
        </div>
      )}
      {matches ? (
        <div className="pg-results">
          <p role="status">{matches.length ? `검색 결과 ${matches.length}개` : '검색 결과가 없어요.'}</p>
          {matches.map(card)}
        </div>
      ) : current ? card(current) : (
        <div className="pg-empty">
          {other.length ? <><h3>오늘은 여기까지예요.</h3><p>다시 하려면 아래에서 ‘오늘 먼저’를 눌러 주세요.</p></>
            : <><h3>{done.length ? '진행 중인 목표를 모두 마쳤어요.' : '이번에 이루고 싶은 일은 무엇인가요?'}</h3>
              <p>목표를 추가하고 지금 할 수 있는 행동 한 가지를 적어 보세요.</p></>}
        </div>
      )}
      {!matches && !!other.length && (
        <section>
          <h2>다른 목표 {other.length}개</h2>
          {other.map(card)}
        </section>
      )}
      {!matches && !!done.length && (
        <GoalDetails className="pg-done" label={`완료한 목표 ${done.length}개`}>{() => done.map(card)}</GoalDetails>
      )}
      <details className="pg-help">
        <summary>오늘 할 일은 어떻게 정하나요?</summary>
        <p>오늘 고정한 목표가 먼저예요. 따로 고르지 않으면 목표일이 빠른 순서로, 같으면 마지막 행동이나 시작일이 오래된 순서로 하나를 보여 드려요.</p>
        <p>고정과 ‘내일로’는 Peter 서버의 자정에 풀려요. 목표 내용은 푸시나 대화로 보내지 않아요.</p>
        <p>목표 횟수를 채워도 계속 기록할 수 있어요. 목표를 마치려면 ‘행동 완료’에서 완료 방법을 선택하세요.</p>
        <p>직전 완료는 다른 변경을 저장하기 전까지 취소할 수 있어요.</p>
      </details>
      {editor && <GoalEditor editor={editor} data={data} saving={saving} failure={failure}
        clearFailure={clearFailure} onClose={() => open(null)} onSave={send} />}
    </div>
  )
}
