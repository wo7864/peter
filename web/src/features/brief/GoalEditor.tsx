import { useEffect, useRef, useState, type FormEvent } from 'react'
import { Modal } from '../../shared/ui/Modal'
import type { Change, Editor, Goals } from './goals'

const TITLES = {
  create: '목표 추가', edit: '목표 수정', advance: '행동 완료', reopen: '다시 시작', delete: '목표 삭제',
}

const FIELDS = { title: '목표', next: '다음 행동', category: '분야', due: '목표일', target: '목표 횟수' }
const FIELD_KEYS = Object.keys(FIELDS) as (keyof typeof FIELDS)[]

interface Props {
  editor: Editor
  data: Goals
  saving: boolean
  failure: string
  clearFailure: () => void
  onClose: () => void
  onSave: (change: Change, base: Goals) => Promise<void>
}

/** 입력을 시작한 버전과 초안은 폴링이나 다른 기기의 저장이 바뀌어도 유지한다. */
export function GoalEditor({ editor, data, saving, failure, clearFailure, onClose, onSave }: Props) {
  const { mode, goal } = editor
  const [base, setBase] = useState(data)
  const [title, setTitle] = useState(goal?.title ?? '')
  const [category, setCategory] = useState(goal?.category ?? '')
  const [due, setDue] = useState(goal?.due ?? '')
  const [target, setTarget] = useState(String(goal?.target ?? ''))
  const [next, setNext] = useState(mode === 'edit' ? goal.next : '')
  const [after, setAfter] = useState<'next' | 'repeat' | 'finish' | 'complete'>('next')
  const [defer, setDefer] = useState(false)
  const [discarding, setDiscarding] = useState(false)
  const previousField = useRef<HTMLInputElement | null>(null)
  const notice = useRef<HTMLDivElement>(null)
  const editing = mode === 'create' || mode === 'edit'
  const needNext = mode !== 'delete' && (mode !== 'advance' || after === 'next')
  const stale = base.revision !== data.revision || base.date !== data.date
  const latest = goal && data.goals.find((item) => item.id === goal.id)
  const original = goal && base.goals.find((item) => item.id === goal.id)
  const changes = original && latest ? FIELD_KEYS.filter((key) => original[key] !== latest[key]) : []
  const changed = changes.length > 0
  // 진행 기록이 달라졌다면 예전 행동을 새 행동으로 잘못 완료하거나 삭제할 수 없다.
  const blocked = goal && (!latest || latest.steps !== goal.steps || latest.finished_at !== goal.finished_at ||
    (changed && mode !== 'edit'))
  const invalidCount = editing && target !== '' && !/^[1-9]\d{0,3}$/.test(target)
  const valid = !invalidCount && (!editing || !!title.trim()) && (!needNext || !!next.trim())
  const dirty = editing
    ? title !== (original?.title ?? '') || category !== (original?.category ?? '') ||
      due !== (original?.due ?? '') || target !== String(original?.target ?? '') || next !== (original?.next ?? '')
    : next !== '' || after !== 'next' || defer

  useEffect(() => {
    if (!discarding) previousField.current?.focus()
  }, [discarding])

  // 직접 저장을 시도했을 때만 안내까지 이동한다. 자동 갱신 중에는 쓰던 위치를 지킨다.
  useEffect(() => {
    if (failure && !saving) notice.current?.scrollIntoView({ block: 'nearest' })
  }, [failure, saving, stale])

  function close() {
    if (saving) return
    if (discarding) setDiscarding(false)
    else if (dirty) setDiscarding(true)
    else onClose()
  }

  function acceptLatest() {
    if (mode === 'edit' && original && latest) {
      // 직전 확인 시점부터 직접 바꾼 값만 유지한다.
      if (title === original.title) setTitle(latest.title)
      if (category === original.category) setCategory(latest.category)
      if (due === (original.due ?? '')) setDue(latest.due ?? '')
      if (target === String(original.target ?? '')) setTarget(String(latest.target ?? ''))
      if (next === original.next) setNext(latest.next)
    }
    setBase(data)
    clearFailure()
  }

  function submit(event: FormEvent) {
    event.preventDefault()
    if (!valid || saving || stale || discarding) return
    const fields = {
      title: title.trim(), category: category.trim(), due: due || null,
      next: next.trim(), target: target ? Number(target) : null,
    }
    let change: Change
    switch (mode) {
      case 'create': change = { action: 'create', ...fields }; break
      case 'edit': change = { action: 'edit', id: goal.id, ...fields }; break
      case 'delete': change = { action: 'delete', id: goal.id }; break
      case 'reopen': change = { action: 'reopen', id: goal.id, next: fields.next }; break
      case 'advance':
        change = after === 'finish' || after === 'complete'
          ? { action: after, id: goal.id }
          : { action: 'advance', id: goal.id, next: after === 'repeat' ? goal.next : fields.next, defer: after === 'repeat' || defer }
    }
    void onSave(change, base)
  }

  const submitText = mode === 'delete' ? '삭제하기' : mode === 'advance'
    ? after === 'finish' || after === 'complete' ? '목표 완료' : '완료 기록' : mode === 'reopen' ? '다시 시작' : '저장'

  return (
    <Modal title={discarding ? '입력한 내용을 버릴까요?' : TITLES[mode]} className="pt-goal-modal" onClose={close} trapFocus>
      {discarding && (
        <div className="pt-goals pg-discard">
          <p>지금 닫으면 저장하지 않은 내용이 사라져요.</p>
          <div className="pg-buttons">
            <button type="button" className="pg-danger" onClick={onClose}>입력 버리기</button>
            <button type="button" className="pg-primary" autoFocus onClick={close}>계속 작성</button>
          </div>
        </div>
      )}
      <form className="pt-goals pt-goal-form" hidden={discarding} aria-busy={saving} onSubmit={submit}
        onFocus={(event) => { if (event.target instanceof HTMLInputElement) previousField.current = event.target }}>
        {goal && !editing && (
          <div className="pg-summary">
            <strong>{goal.title}</strong>
            {mode === 'advance' && <p>{goal.next}</p>}
            {mode === 'delete' && <p>이 목표와 행동 기록 {goal.steps}건을 모두 삭제합니다. 되돌릴 수 없어요.</p>}
          </div>
        )}
        {editing && (
          <label>목표
            <input disabled={saving} required maxLength={80} placeholder="예) 첫 백엔드 개발자 지원서 제출" value={title} onChange={(e) => setTitle(e.target.value)} />
          </label>
        )}
        {mode === 'advance' && (
          <fieldset disabled={saving}>
            <legend>어떻게 기록할까요?</legend>
            <label><input type="radio" name="after" checked={after === 'next'} onChange={() => setAfter('next')} />다음 행동 정하기</label>
            <label><input type="radio" name="after" checked={after === 'repeat'} onChange={() => setAfter('repeat')} />내일 같은 행동 반복하기</label>
            <label><input type="radio" name="after" checked={after === 'finish'} onChange={() => setAfter('finish')} />목표까지 달성했어요</label>
            <label><input type="radio" name="after" checked={after === 'complete'} onChange={() => setAfter('complete')} />행동 기록 없이 목표만 완료</label>
          </fieldset>
        )}
        {mode === 'advance' && (goal.target || after === 'complete') && (
          <small role="status">
            {after === 'complete' ? `완료 횟수는 ${goal.steps}회로 유지돼요.`
              : `기록하면 ${goal.steps + 1}회 / 목표 ${goal.target}회`}
          </small>
        )}
        {needNext && (
          <label>다음 행동
            <input disabled={saving} required maxLength={160} placeholder="예) 채용 공고 한 건에서 필수 요건 표시하기" value={next} onChange={(e) => setNext(e.target.value)} />
          </label>
        )}
        {mode === 'advance' && after === 'next' && (
          <label className="pg-check"><input disabled={saving} type="checkbox" checked={defer} onChange={(e) => setDefer(e.target.checked)} />내일부터 보여 주기</label>
        )}
        {editing && (
          <div className="pg-fields">
            <label>분야 (선택)
              <input disabled={saving} maxLength={20} value={category} placeholder="개발, 취업, 운동 등" onChange={(e) => setCategory(e.target.value)} />
            </label>
            <label>목표 횟수 (선택)
              <input disabled={saving} inputMode="numeric" placeholder="예) 10" value={target} onChange={(e) => setTarget(e.target.value)}
                aria-invalid={invalidCount} aria-describedby={invalidCount ? 'pg-count-error' : undefined} />
            </label>
            <label>목표일 (선택)
              <input disabled={saving} type="date" min="0001-01-01" max="9999-12-31" value={due} onChange={(e) => setDue(e.target.value)} />
            </label>
          </div>
        )}
        {invalidCount && <p id="pg-count-error" role="alert" className="pt-error">목표 횟수는 1~9,999 사이의 정수로 입력해 주세요.</p>}
        {stale ? (
          <div className="pg-conflict" role="alert" ref={notice}>
            <strong>{changed ? '다른 곳에서 수정한 내용이에요.' : base.date !== data.date ? '날짜가 바뀌었어요.' : '목표 목록이 바뀌었어요.'}</strong>
            {latest && changed && (
              <dl>
                {changes.map((key) => (
                  <div key={key}>
                    <dt>{FIELDS[key]}</dt>
                    <dd>{latest[key] ? key === 'target' ? `${latest.target}회` : latest[key] : '없음'}</dd>
                  </div>
                ))}
              </dl>
            )}
            {blocked ? <p>이 목표가 바뀌었거나 삭제됐어요. 필요한 내용을 복사하고 목록에서 다시 확인해 주세요.</p>
              : <>
                {changed && <p>직접 수정한 항목은 내 입력을 유지하고 나머지는 최신 내용으로 채워요.</p>}
                <button type="button" disabled={saving} onClick={acceptLatest}>{changed ? '확인했어요. 내 입력으로 계속' : '최신 목록으로 계속'}</button>
              </>}
          </div>
        ) : failure && <div ref={notice} className="pt-error" role="alert">{failure}</div>}
        <div className="pg-buttons">
          <button type="button" disabled={saving} onClick={close}>취소</button>
          <button type="submit" className={mode === 'delete' ? 'pg-danger' : 'pg-primary'} disabled={!valid || saving || stale}>
            {saving ? '저장 중…' : submitText}
          </button>
        </div>
      </form>
    </Modal>
  )
}
