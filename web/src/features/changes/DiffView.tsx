import { confirmDialog } from '../../shared/ui/confirmStore'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { getJson, postJson } from '../../shared/api/http'
import type { CommitRequest } from '../../shared/types/CommitRequest'
import type { DiscardRequest } from '../../shared/types/DiscardRequest'
import type { SessionChanges } from '../../shared/types/SessionChanges'
import { useChatStore } from '../chat/store'
import { splitPatch, STATUS_LABEL } from './model'
import './changes.css'

/** 세션 작업 폴더의 커밋하지 않은 변경을 보여 주고 커밋·버리기를 한다. */
export function DiffView({ token, sessionId }: { token: string; sessionId: string }) {
  const [changes, setChanges] = useState<SessionChanges | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState('')
  // 보고 있는 대화에 턴이 진행 중이 아닐 때 이벤트(턴 끝, 되돌리기 등)가 오면 다시 읽는다.
  // 진행 중에는 -1로 고정해 스트리밍 중에 계속 읽지 않는다. 다른 대화의 탭이면 몇 번 더 읽을 뿐이다.
  const idleSeq = useChatStore((state) => (state.running ? -1 : state.lastSeq))

  const base = `/api/sessions/${sessionId}/changes`

  const load = useCallback(() => {
    getJson<SessionChanges>(base, token).then(
      (next) => {
        setChanges(next)
        setError(null)
      },
      (cause: unknown) => setError(`변경 사항을 읽지 못했습니다: ${String(cause)}`),
    )
  }, [base, token])

  useEffect(() => {
    load()
  }, [load, idleSeq])

  const act = async (work: () => Promise<unknown>) => {
    setBusy(true)
    try {
      await work()
      setError(null)
    } catch (cause) {
      setError(String(cause))
    } finally {
      setBusy(false)
      load()
    }
  }

  const commit = () =>
    act(async () => {
      const body: CommitRequest = { message: message.trim() }
      await postJson(`${base}/commit`, token, body)
      setMessage('')
    })

  const discard = async (path?: string) => {
    const question = path ? `${path}의 변경을 버릴까요? 되돌릴 수 없습니다.` : '커밋하지 않은 변경을 모두 버릴까요? 되돌릴 수 없습니다.'
    if (!(await confirmDialog(question, '버리기'))) return
    const body: DiscardRequest = path ? { path } : {}
    void act(() => postJson(`${base}/discard`, token, body))
  }

  const patches = useMemo(() => splitPatch(changes?.patch ?? ''), [changes?.patch])
  const locked = busy

  return (
    <div className="diff-view">
      <div className="diff-toolbar">
        <div className="diff-where" title={changes?.work_dir}>
          {changes?.branch ? <code>{changes.branch}</code> : null}
          <span>{changes ? `${changes.files.length}개 파일 변경` : '읽는 중…'}</span>
        </div>
        <button type="button" onClick={load} disabled={busy} title="다시 읽기">
          새로 고침
        </button>
      </div>
      {error && <p className="hint error">{error}</p>}

      {changes && changes.files.length > 0 && (
        <form
          className="diff-commit"
          onSubmit={(event) => {
            event.preventDefault()
            if (message.trim()) void commit()
          }}
        >
          <input
            value={message}
            onChange={(event) => setMessage(event.target.value)}
            placeholder="커밋 메시지"
            aria-label="커밋 메시지"
          />
          <button type="submit" className="primary" disabled={locked || !message.trim()}>
            커밋
          </button>
          <button type="button" className="danger" disabled={locked} onClick={() => discard()}>
            모두 버리기
          </button>
        </form>
      )}

      {changes && changes.files.length === 0 && <p className="hint">커밋하지 않은 변경이 없습니다.</p>}

      <div className="diff-files">
        {changes?.files.map((file) => {
          const patch = patches.find((item) => item.path === file.path)
          return (
            <details key={file.path} className="diff-file" open>
              <summary>
                <span className="diff-status" data-status={file.status}>
                  {STATUS_LABEL[file.status] ?? file.status}
                </span>
                <span className="diff-path">{file.path}</span>
                {file.additions !== null && <span className="diff-add">+{file.additions}</span>}
                {file.deletions !== null && <span className="diff-del">−{file.deletions}</span>}
                <button
                  type="button"
                  className="diff-revert"
                  disabled={locked}
                  onClick={(event) => {
                    event.preventDefault()
                    discard(file.path)
                  }}
                >
                  되돌리기
                </button>
              </summary>
              {patch && patch.lines.length > 0 && (
                <pre className="diff-lines">
                  {patch.lines.map((line, index) => (
                    <div key={index} className={`diff-line ${line.kind}`}>
                      {line.text || ' '}
                    </div>
                  ))}
                </pre>
              )}
            </details>
          )
        })}
      </div>
      {changes?.truncated && <p className="hint">diff가 너무 길어 뒷부분을 생략했습니다.</p>}
    </div>
  )
}
