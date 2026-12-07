import { createElement, useEffect, useState } from 'react'
import { getJson } from '../../shared/api/http'
import type { Artifact } from '../../shared/types/Artifact'
import type { ArtifactVersion } from '../../shared/types/ArtifactVersion'
import { artifactRenderer, openableType } from './renderers'
import './artifacts.css'

/** 새 버전이 나왔는지 확인하는 간격. */
const POLL_MS = 4_000

/** 아티팩트 한 개: 버전 고르기와 종류별 렌더러. 기본은 마지막 버전을 따라간다. */
export function ArtifactView({ token, artifactId }: { token: string; artifactId: string }) {
  const [artifact, setArtifact] = useState<Artifact | null>(null)
  /** 사용자가 고른 버전. `null`이면 마지막 버전을 따라간다. */
  const [picked, setPicked] = useState<number | null>(null)
  const [version, setVersion] = useState<ArtifactVersion | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false
    const load = () =>
      getJson<Artifact>(`/api/artifacts/${artifactId}`, token).then(
        (next) => {
          if (cancelled) return
          setArtifact((previous) => (previous && previous.version === next.version && previous.title === next.title ? previous : next))
          setError(null)
        },
        (cause: unknown) => !cancelled && setError(`아티팩트를 불러올 수 없습니다: ${String(cause)}`),
      )
    void load()
    const timer = window.setInterval(() => void load(), POLL_MS)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [token, artifactId])

  const shown = picked ?? artifact?.version ?? null
  useEffect(() => {
    if (shown === null) return
    let cancelled = false
    getJson<ArtifactVersion>(`/api/artifacts/${artifactId}/versions/${shown}`, token).then(
      (next) => !cancelled && setVersion(next),
      (cause: unknown) => !cancelled && setError(`버전을 불러올 수 없습니다: ${String(cause)}`),
    )
    return () => {
      cancelled = true
    }
  }, [token, artifactId, shown])

  if (error && !artifact) return <p className="hint error">{error}</p>
  if (!artifact) return <p className="hint">아티팩트를 불러오는 중…</p>

  const mime = openableType(artifact.kind)
  const openInWindow = () => {
    if (!version || !mime) return
    const url = URL.createObjectURL(new Blob([version.content], { type: mime }))
    window.open(url, '_blank', 'noopener')
    window.setTimeout(() => URL.revokeObjectURL(url), 60_000)
  }

  return (
    <div className="artifact-view">
      <div className="artifact-bar">
        <strong className="artifact-title" title={artifact.title}>{artifact.title}</strong>
        <span className="artifact-kind">{artifact.kind}</span>
        <select
          aria-label="버전"
          value={picked ?? 'latest'}
          onChange={(event) => setPicked(event.target.value === 'latest' ? null : Number(event.target.value))}
        >
          <option value="latest">최신 (v{artifact.version})</option>
          {Array.from({ length: artifact.version }, (_, index) => artifact.version - index).map((number) => (
            <option key={number} value={number}>
              v{number}
            </option>
          ))}
        </select>
        {mime && (
          <button type="button" onClick={openInWindow} disabled={!version}>
            새 창
          </button>
        )}
      </div>
      {version?.note && <p className="artifact-note">v{version.version}: {version.note}</p>}
      <div className="artifact-body">
        {version ? (
          createElement(artifactRenderer(artifact.kind), {
            key: version.version,
            content: version.content,
            kind: artifact.kind,
            title: artifact.title,
          })
        ) : (
          <p className="hint">불러오는 중…</p>
        )}
      </div>
    </div>
  )
}
