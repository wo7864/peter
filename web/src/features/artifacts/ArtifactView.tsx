import { createElement, useEffect, useState } from 'react'
import { getJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import type { Artifact } from '../../shared/types/Artifact'
import type { ArtifactVersion } from '../../shared/types/ArtifactVersion'
import type { ArtifactVersionInfo } from '../../shared/types/ArtifactVersionInfo'
import { sessionTime } from '../sessions/model'
import { artifactBlob, openableType } from './files'
import { artifactRenderer } from './renderers'
import './artifacts.css'

/** 새 버전이 나왔는지 확인하는 간격. */
const POLL_MS = 4_000

/** 아티팩트 한 개: 버전 고르기와 종류별 렌더러. 기본은 마지막 버전을 따라간다. */
export function ArtifactView({ artifactId }: { artifactId: string }) {
  const polled = usePolled<Artifact>(`/api/artifacts/${artifactId}`, {
    intervalMs: POLL_MS,
    errorLabel: '아티팩트를 불러올 수 없습니다',
    // 같은 버전·제목이면 이전 객체를 유지해 렌더러가 다시 그려지지 않게 한다.
    keep: (previous, next) => (previous.version === next.version && previous.title === next.title ? previous : next),
  })
  const artifact = polled.data
  /** 사용자가 고른 버전. `null`이면 마지막 버전을 따라간다. */
  const [picked, setPicked] = useState<number | null>(null)
  const [version, setVersion] = useState<ArtifactVersion | null>(null)
  const [versionError, setVersionError] = useState<string | null>(null)
  const error = polled.error ?? versionError

  const [history, setHistory] = useState<ArtifactVersionInfo[]>([])
  const latest = artifact?.version ?? null
  useEffect(() => {
    if (latest === null) return
    let cancelled = false
    getJson<ArtifactVersionInfo[]>(`/api/artifacts/${artifactId}/versions`).then(
      (next) => !cancelled && setHistory(next),
      // 판 목록을 못 읽어도 번호만으로 고를 수 있다.
      () => {},
    )
    return () => {
      cancelled = true
    }
  }, [artifactId, latest])

  const shown = picked ?? artifact?.version ?? null
  useEffect(() => {
    if (shown === null) return
    let cancelled = false
    getJson<ArtifactVersion>(`/api/artifacts/${artifactId}/versions/${shown}`).then(
      (next) => !cancelled && setVersion(next),
      (cause: unknown) => !cancelled && setVersionError(`버전을 불러올 수 없습니다: ${String(cause)}`),
    )
    return () => {
      cancelled = true
    }
  }, [artifactId, shown])

  if (error && !artifact) return <p className="hint error">{error}</p>
  if (!artifact) return <p className="hint">아티팩트를 불러오는 중…</p>

  const mime = openableType(artifact.kind)
  const openInWindow = () => {
    const blob = version && artifactBlob(version.content, artifact.kind)
    if (!blob) return
    const url = URL.createObjectURL(blob)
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
              {versionLabel(number, history.find((item) => item.version === number))}
            </option>
          ))}
        </select>
        {mime && (
          <button type="button" onClick={openInWindow} disabled={!version}>
            새 창
          </button>
        )}
      </div>
      {picked !== null && picked < artifact.version && (
        <p className="artifact-old">
          지난 판(v{picked})을 보고 있어요.
          <button type="button" onClick={() => setPicked(picked - 1)} disabled={picked <= 1}>
            ‹ 이전 판
          </button>
          <button type="button" onClick={() => setPicked(picked + 1 >= artifact.version ? null : picked + 1)}>
            다음 판 ›
          </button>
          <button type="button" onClick={() => setPicked(null)}>
            최신으로
          </button>
        </p>
      )}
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

/** 판 고르기 한 줄: 번호, 바뀐 점, 시각. */
function versionLabel(number: number, info: ArtifactVersionInfo | undefined): string {
  if (!info) return `v${number}`
  const note = info.note ? ` · ${info.note.length > 24 ? `${info.note.slice(0, 24)}…` : info.note}` : ''
  return `v${number}${note} · ${sessionTime(info.created_at)}`
}
