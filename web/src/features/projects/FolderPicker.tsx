import { useCallback, useEffect, useState } from 'react'
import { getJson, postJson } from '../../shared/api/http'
import type { CreateDirRequest } from '../../shared/types/CreateDirRequest'
import type { DirEntry } from '../../shared/types/DirEntry'
import type { DirListing } from '../../shared/types/DirListing'

interface Props {
  token: string
  /** 처음 열 폴더. 없거나 못 찾으면 최근 폴더·시작 위치를 보여 준다. */
  initial?: string
  onPick: (path: string) => void
  onClose: () => void
}

function fetchListing(token: string, path?: string): Promise<DirListing> {
  return getJson<DirListing>(`/api/fs/dirs${path ? `?path=${encodeURIComponent(path)}` : ''}`, token)
}

/** PC 폴더를 둘러보고 작업 폴더를 고른다. 경로를 치기 어려운 휴대폰에서도 쓸 수 있게 탭으로 이동한다. */
export function FolderPicker({ token, initial, onPick, onClose }: Props) {
  const [listing, setListing] = useState<DirListing | null>(null)
  const [typed, setTyped] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [newName, setNewName] = useState<string | null>(null)
  const [gitInit, setGitInit] = useState(true)

  const show = useCallback((next: DirListing) => {
    setListing(next)
    setTyped(next.path ?? '')
    setNewName(null)
  }, [])

  const open = async (path?: string) => {
    setBusy(true)
    setError(null)
    try {
      show(await fetchListing(token, path))
    } catch (cause) {
      setError(String(cause))
    } finally {
      setBusy(false)
    }
  }

  // 처음 연 경로가 없으면 이유를 보여 주고 시작 화면을 연다.
  useEffect(() => {
    let cancelled = false
    const start = initial?.trim()
    const first = start
      ? fetchListing(token, start).catch((cause: unknown) => {
          if (!cancelled) setError(String(cause))
          return fetchListing(token)
        })
      : fetchListing(token)
    first.then(
      (next) => {
        if (!cancelled) show(next)
      },
      (cause: unknown) => {
        if (!cancelled) setError(String(cause))
      },
    )
    return () => {
      cancelled = true
    }
  }, [token, initial, show])

  const make = async () => {
    const name = newName?.trim()
    if (!listing?.path || !name) return
    setBusy(true)
    setError(null)
    try {
      const body: CreateDirRequest = { parent: listing.path, name, git_init: gitInit }
      const made = await postJson<DirEntry>('/api/fs/dirs', token, body)
      if (made) onPick(made.path)
    } catch (cause) {
      setError(String(cause))
    } finally {
      setBusy(false)
    }
  }

  const here = listing?.path ?? null
  const row = (item: DirEntry, withPath = false) => (
    <li key={item.path}>
      <button type="button" className="folder-row" onClick={() => void open(item.path)} disabled={busy}>
        <span className="folder-name">{item.name}</span>
        {item.git && <span className="folder-git">git</span>}
        {withPath && item.path !== item.name && <span className="folder-path">{item.path}</span>}
      </button>
    </li>
  )

  return (
    <div className="project-dialog-backdrop" role="presentation" onClick={onClose}>
      <div
        className="project-dialog folder-picker"
        role="dialog"
        aria-label="작업 폴더 고르기"
        onClick={(event) => event.stopPropagation()}
      >
        <h2>작업 폴더 고르기</h2>
        <form
          className="folder-path-form"
          onSubmit={(event) => {
            event.preventDefault()
            if (typed.trim()) void open(typed.trim())
          }}
        >
          <button
            type="button"
            onClick={() => void open(listing?.parent ?? undefined)}
            disabled={busy || !here}
            title="위 폴더"
            aria-label="위 폴더"
          >
            ↑
          </button>
          <input
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
            placeholder="경로 입력 (예: C:\projects)"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
          />
          <button type="submit" disabled={busy || !typed.trim()}>
            이동
          </button>
        </form>
        {error && <p className="folder-error">{error}</p>}
        <div className="folder-list">
          {listing && !here && (
            <>
              {listing.recent.length > 0 && (
                <>
                  <h3>최근 작업 폴더</h3>
                  <ul>{listing.recent.map((item) => row(item, true))}</ul>
                </>
              )}
              <h3>둘러보기</h3>
              <ul>{listing.entries.map((item) => row(item, true))}</ul>
            </>
          )}
          {listing && here && (
            <>
              <button type="button" className="folder-home" onClick={() => void open()} disabled={busy}>
                처음으로 (최근 폴더)
              </button>
              {listing.entries.length === 0 ? (
                <p className="folder-empty">하위 폴더가 없습니다.</p>
              ) : (
                <ul>{listing.entries.map((item) => row(item))}</ul>
              )}
            </>
          )}
          {!listing && !error && <p className="folder-empty">불러오는 중…</p>}
        </div>
        {here && newName !== null && (
          <div className="folder-new">
            <input
              value={newName}
              onChange={(event) => setNewName(event.target.value)}
              placeholder="새 폴더 이름"
              autoFocus
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
            />
            <label className="folder-check">
              <input type="checkbox" checked={gitInit} onChange={(event) => setGitInit(event.target.checked)} />
              git 저장소로 만들기
            </label>
            <div className="project-dialog-actions">
              <button type="button" onClick={() => setNewName(null)} disabled={busy}>
                취소
              </button>
              <button type="button" className="primary" onClick={() => void make()} disabled={busy || !newName.trim()}>
                만들고 고르기
              </button>
            </div>
          </div>
        )}
        <div className="project-dialog-actions">
          <button type="button" onClick={onClose} disabled={busy}>
            닫기
          </button>
          {here && newName === null && (
            <button type="button" onClick={() => setNewName('')} disabled={busy}>
              새 폴더
            </button>
          )}
          <button type="button" className="primary" onClick={() => here && onPick(here)} disabled={busy || !here}>
            이 폴더 선택
          </button>
        </div>
        {here && !listing?.git && (
          <p className="folder-hint">git 저장소가 아니면 스레드가 전용 브랜치 없이 이 폴더에서 바로 일합니다.</p>
        )}
      </div>
    </div>
  )
}
