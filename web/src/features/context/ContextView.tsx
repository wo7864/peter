import { useState } from 'react'
import { postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import type { ContextGroup } from '../../shared/types/ContextGroup'
import type { ContextItem } from '../../shared/types/ContextItem'
import type { ProjectDetailInfo } from '../../shared/types/ProjectDetailInfo'
import type { SessionContext } from '../../shared/types/SessionContext'
import { Icon } from '../../shared/ui/icons'
import { showToast } from '../../shared/ui/toastStore'
import './context.css'

const ORDER = ['cli', 'role', 'memory', 'search', 'summary', 'chat']
const BUDGETS = [1000, 1500, 3000, 5000, 8000]
const SEARCH_LABEL: Record<string, string> = {
  hybrid: '검색: 키워드+의미',
  preparing: '검색: 키워드만 (임베딩 모델 받는 중)',
  broken: '검색: 키워드만 (임베딩 모델 오류, 10분마다 다시 시도)',
  keyword: '검색: 키워드만 (임베딩 꺼짐)',
}
const RECORD_LABEL: Record<string, string> = { memory: '내린 메모리', thread: '스레드', chat: '대화', artifact: '아티팩트' }

/** 컨텍스트 탭: 코디네이터나 스레드가 지금 무엇을 읽는지, 다음 새로 시작에 무엇이 들어가는지. */
export function ContextView({ project, session }: { project: string; session?: string }) {
  const { data: detail } = usePolled<ProjectDetailInfo>(`/api/projects/${project}`, { intervalMs: 10_000 })
  const coordinator = detail?.project.coordinator ?? null
  const [picked, setPicked] = useState<string | null>(session ?? null)
  const target = picked ?? coordinator
  const { data, error, setData, refresh } = usePolled<SessionContext>(target ? `/api/sessions/${target}/context` : null, {
    intervalMs: 5_000,
    errorLabel: '맥락을 불러오지 못했습니다',
  })
  const threads = (detail?.threads ?? []).filter((thread) => !thread.resolved)

  const act = async (path: string, body?: unknown) => {
    try {
      const next = await postJson<SessionContext>(path, body)
      if (next) setData(() => next)
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : String(cause), 'error')
    }
  }
  const memoryAction = async (item: ContextItem, action: string) => {
    if (!data) return
    try {
      await postJson(`/api/projects/${data.project}/memory/${item.id}`, { action })
      await refresh()
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : String(cause), 'error')
    }
  }

  const setBudget = async (tokens: number) => {
    if (!data) return
    try {
      await postJson(`/api/projects/${data.project}/memory-budget`, { tokens })
      await refresh()
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : String(cause), 'error')
    }
  }

  const groups = data ? ORDER.map((kind) => data.groups.find((group) => group.kind === kind)).filter((g): g is ContextGroup => !!g) : []
  const total = data?.context_tokens ?? 0
  const scale = Math.max(data?.max_context_tokens ?? 1, total, 1)
  const pending = data
    ? (data.groups.find((g) => g.kind === 'search')?.items.filter((item) => item.excluded).length ?? 0) + (data.fresh_requested ? 1 : 0)
    : 0

  return (
    <div className="ctx">
      <div className="ctx-who">
        <span>보는 대상</span>
        <select value={target ?? ''} onChange={(event) => setPicked(event.target.value || null)} aria-label="보는 대상">
          {coordinator && <option value={coordinator}>코디네이터</option>}
          {threads.map((thread) => (
            <option key={thread.id} value={thread.id}>
              {thread.title ?? '스레드'}
            </option>
          ))}
        </select>
      </div>
      {error && <p className="ctx-note error">{error}</p>}
      {!data && !error && <p className="ctx-note">불러오는 중…</p>}
      {data && (
        <>
          <div className="ctx-total">
            <b>{total.toLocaleString()}</b>
            <span>/ {kilo(data.max_context_tokens)} 토큰</span>
          </div>
          <p className="ctx-sub">
            {total === 0
              ? '아직 모델 호출이 없습니다'
              : `새로 시작까지 ${kilo(Math.max(0, data.max_context_tokens - total))}${data.cache_hit_percent !== null ? ` · 캐시 적중 ${data.cache_hit_percent}%` : ''}${data.last_run_ms ? ` · ${ago(data.last_run_ms)}` : ''}`}
          </p>
          <div className="ctx-bar" role="img" aria-label="맥락 구성">
            {groups.map((group) => (
              <div key={group.kind} data-kind={group.kind} style={{ width: `${(group.tokens / scale) * 100}%` }} />
            ))}
          </div>
          <div className="ctx-legend">
            {groups
              .filter((group) => group.tokens > 0)
              .map((group) => (
                <span key={group.kind} data-kind={group.kind}>
                  {group.label} {kilo(group.tokens)}
                </span>
              ))}
          </div>
          <p className="ctx-sub">새로 시작하면 역할·메모리·검색·요약 약 {kilo(reinject(groups))} 토큰을 다시 넣어요</p>
          <div className="ctx-fresh" data-pending={pending > 0 || undefined}>
            <span>
              {data.fresh_requested
                ? '다음 메시지부터 요약으로 새로 시작해요'
                : pending > 0
                  ? `${pending}개 변경이 다음 새로 시작에 적용돼요`
                  : '고정·빼기·메모리 변경은 다음 새로 시작에 적용돼요'}
            </span>
            {!data.fresh_requested && (
              <button type="button" onClick={() => void act(`/api/sessions/${data.session}/context/fresh`)}>
                새로 시작
              </button>
            )}
          </div>
          {groups.map((group) => (
            <Group key={group.kind} group={group}>
              {group.kind === 'memory' &&
                group.items.map((item) => (
                  <div className="ctx-item" key={item.id}>
                    <button
                      type="button"
                      className="ctx-icon"
                      data-on={item.pinned || undefined}
                      title={item.pinned ? '고정 풀기' : '고정(예산을 넘어도 내리지 않음)'}
                      aria-label={item.pinned ? '고정 풀기' : '고정'}
                      onClick={() => void memoryAction(item, item.pinned ? 'unpin' : 'pin')}
                    >
                      <Icon name="pin" size={14} />
                    </button>
                    <span className="ctx-text" title={item.text}>
                      {item.text}
                    </span>
                    {item.protected && !item.pinned && (
                      <span className="ctx-src" title="규칙·제약으로 보여 다른 항목보다 나중에 내립니다">
                        규칙
                      </span>
                    )}
                    <span className="ctx-num">{item.tokens}</span>
                    <span className="ctx-actions">
                      <button type="button" className="ctx-icon" title="검색 기록으로 내리기" aria-label="내리기" onClick={() => void memoryAction(item, 'demote')}>
                        <Icon name="down" size={14} />
                      </button>
                      <button type="button" className="ctx-icon" title="삭제" aria-label="삭제" onClick={() => void memoryAction(item, 'delete')}>
                        <Icon name="close" size={14} />
                      </button>
                    </span>
                  </div>
                ))}
              {group.kind === 'memory' && (
                <label className="ctx-who ctx-budget">
                  <span>메모리 예산(토큰)</span>
                  <select value={data.memory_budget} onChange={(event) => void setBudget(Number(event.target.value))}>
                    {[...new Set([...BUDGETS, data.memory_budget])]
                      .sort((a, b) => a - b)
                      .map((tokens) => (
                        <option key={tokens} value={tokens}>
                          {tokens.toLocaleString()}
                        </option>
                      ))}
                  </select>
                </label>
              )}
              {group.kind === 'search' &&
                group.items.map((item) => (
                  <div className="ctx-item" key={item.id} data-excluded={item.excluded || undefined}>
                    <button
                      type="button"
                      className="ctx-icon"
                      title="메모리로 올리기"
                      aria-label="메모리로 올리기"
                      onClick={() => void act(`/api/sessions/${data.session}/context/promote`, { text: item.text, kind: item.kind, key: item.key })}
                    >
                      <Icon name="up" size={14} />
                    </button>
                    <span className="ctx-text" title={item.text}>
                      {item.text}
                    </span>
                    {item.source && <span className="ctx-src">{item.source}</span>}
                    <span className="ctx-num">{item.tokens}</span>
                    <span className="ctx-actions">
                      <button
                        type="button"
                        className="ctx-icon"
                        title={item.excluded ? '다시 넣기' : '다음 새로 시작에서 빼기'}
                        aria-label={item.excluded ? '다시 넣기' : '빼기'}
                        onClick={() => void act(`/api/sessions/${data.session}/context/exclude`, { id: item.id, excluded: !item.excluded })}
                      >
                        <Icon name={item.excluded ? 'plus' : 'close'} size={14} />
                      </button>
                    </span>
                  </div>
                ))}
            </Group>
          ))}
          <p className="ctx-records">
            <Icon name="search" size={14} />
            프로젝트 기록{' '}
            {data.records.length === 0
              ? '없음'
              : data.records.map((record) => `${RECORD_LABEL[record.kind] ?? record.kind} ${record.count}`).join(' · ')}
          </p>
          <p className={data.search_status === 'broken' ? 'ctx-note error' : 'ctx-note'} title={data.search_error ?? undefined}>
            {SEARCH_LABEL[data.search_status] ?? data.search_status}
          </p>
        </>
      )}
    </div>
  )
}

function Group({ group, children }: { group: ContextGroup; children: React.ReactNode }) {
  const [open, setOpen] = useState(group.kind === 'memory' || group.kind === 'search')
  const expandable = group.items.length > 0
  return (
    <section className="ctx-group" data-kind={group.kind}>
      <button type="button" className="ctx-head" onClick={() => setOpen((value) => !value)} disabled={!expandable}>
        <span className="ctx-caret">{expandable ? (open ? '▾' : '▸') : ''}</span>
        <span className="ctx-dot" />
        <span className="ctx-label">{group.label}</span>
        {group.note && <span className="ctx-group-note">{group.note}</span>}
        <span className="ctx-num">{group.tokens.toLocaleString()}</span>
      </button>
      {open && expandable && children}
    </section>
  )
}

function reinject(groups: ContextGroup[]): number {
  return groups.filter((group) => group.kind !== 'cli' && group.kind !== 'chat').reduce((sum, group) => sum + group.tokens, 0)
}

function kilo(tokens: number): string {
  return tokens >= 1000 ? `${(tokens / 1000).toFixed(tokens >= 10_000 ? 0 : 1)}k` : `${tokens}`
}

function ago(ms: number): string {
  const minutes = Math.round((Date.now() - ms) / 60_000)
  if (minutes < 1) return '방금 호출'
  if (minutes < 60) return `${minutes}분 전 호출`
  return `${Math.round(minutes / 60)}시간 전 호출`
}
