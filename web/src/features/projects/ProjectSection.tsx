import { useCallback, useEffect, useState } from 'react'
import { deleteRequest, getJson, patchJson, postJson } from '../../shared/api/http'
import type { Artifact } from '../../shared/types/Artifact'
import type { CreateProjectRequest } from '../../shared/types/CreateProjectRequest'
import type { Project } from '../../shared/types/Project'
import type { ProjectDetailInfo } from '../../shared/types/ProjectDetailInfo'
import type { UpdateProjectRequest } from '../../shared/types/UpdateProjectRequest'
import { FolderPicker } from './FolderPicker'
import './projects.css'

/** 펼친 프로젝트의 스레드·아티팩트를 다시 읽는 간격. */
const POLL_MS = 4_000
const WORK_DIR_KEY = 'agent.workDir'

interface Props {
  token: string
  /** 지금 열린 대화(코디네이터·스레드 표시용). */
  current: string | null
  /** 지금 열린 대화가 속한 프로젝트. */
  currentProject?: string | null
  onOpenSession: (id: string) => void
  onOpenArtifact: (artifact: Artifact) => void
  /** 프로젝트·스레드가 바뀌었을 때(대화 목록 다시 읽기). */
  onChanged?: () => void
}

/** 프로젝트 목록. 프로젝트를 누르면 코디네이터 대화를 열고 스레드·아티팩트를 펼친다. */
export function ProjectSection({ token, current, currentProject, onOpenSession, onOpenArtifact, onChanged }: Props) {
  const [projects, setProjects] = useState<Project[]>([])
  const [expanded, setExpanded] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const refresh = useCallback(
    () =>
      getJson<Project[]>('/api/projects', token).then(
        (next) => {
          setProjects(next)
          setError(null)
        },
        (cause: unknown) => setError(`프로젝트를 불러올 수 없습니다: ${String(cause)}`),
      ),
    [token],
  )

  useEffect(() => {
    void refresh()
  }, [refresh])

  // 따로 펼친 것이 없으면 지금 열린 대화의 프로젝트를 펼친다.
  const shown = expanded ?? currentProject ?? null

  const [creating, setCreating] = useState(false)

  const create = async (name: string, workDir: string) => {
    const body: CreateProjectRequest = { name, work_dir: workDir.trim() || undefined }
    try {
      const project = await postJson<Project>('/api/projects', token, body)
      if (!project) return
      try {
        if (workDir.trim()) localStorage.setItem(WORK_DIR_KEY, workDir.trim())
      } catch {
        // 기억하지 못해도 만들기는 끝났다.
      }
      setCreating(false)
      setProjects((previous) => [project, ...previous])
      setExpanded(project.id)
      if (project.coordinator) onOpenSession(project.coordinator)
      onChanged?.()
    } catch (cause) {
      window.alert(`프로젝트를 만들 수 없습니다: ${String(cause)}`)
    }
  }

  return (
    <section className="project-section" aria-label="프로젝트">
      <div className="project-head">
        <span>프로젝트</span>
        <button type="button" className="project-add" onClick={() => setCreating(true)} title="새 프로젝트">
          +
        </button>
      </div>
      {error && <p className="hint error">{error}</p>}
      {projects.length === 0 && !error && <p className="project-empty">프로젝트가 없습니다.</p>}
      <ul>
        {projects.map((project) => (
          <li key={project.id}>
            <button
              type="button"
              className="project-row"
              data-active={project.coordinator === current}
              onClick={() => {
                if (shown === project.id && project.coordinator === current) {
                  setExpanded('')
                  return
                }
                setExpanded(project.id)
                if (project.coordinator) onOpenSession(project.coordinator)
              }}
              title={project.work_dir ?? undefined}
            >
              <span className="project-caret" aria-hidden="true">
                {shown === project.id ? '▾' : '▸'}
              </span>
              <span className="project-name">{project.name}</span>
            </button>
            {shown === project.id && (
              <ProjectBody
                token={token}
                project={project}
                current={current}
                onOpenSession={onOpenSession}
                onOpenArtifact={onOpenArtifact}
                onUpdated={(next) => setProjects((previous) => previous.map((item) => (item.id === next.id ? next : item)))}
                onDeleted={() => {
                  setProjects((previous) => previous.filter((item) => item.id !== project.id))
                  setExpanded(null)
                  onChanged?.()
                }}
              />
            )}
          </li>
        ))}
      </ul>
      {creating && <NewProject token={token} onCancel={() => setCreating(false)} onCreate={create} />}
    </section>
  )
}

function lastWorkDir(): string {
  try {
    return localStorage.getItem(WORK_DIR_KEY) ?? ''
  } catch {
    return ''
  }
}

/** 작업 폴더 입력칸과 폴더 고르기 버튼. */
function WorkDirField({ token, value, onChange }: { token: string; value: string; onChange: (value: string) => void }) {
  const [picking, setPicking] = useState(false)
  return (
    <label>
      작업 폴더 (비우면 폴더 없이, git 저장소면 스레드마다 전용 브랜치)
      <span className="folder-field">
        <input
          value={value}
          onChange={(event) => onChange(event.target.value)}
          placeholder="C:\projects\app"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
        />
        <button type="button" onClick={() => setPicking(true)}>
          고르기
        </button>
      </span>
      {picking && (
        <FolderPicker
          token={token}
          initial={value.trim() || undefined}
          onClose={() => setPicking(false)}
          onPick={(path) => {
            onChange(path)
            setPicking(false)
          }}
        />
      )}
    </label>
  )
}

/** 새 프로젝트: 이름과 작업 폴더. */
function NewProject({
  token,
  onCancel,
  onCreate,
}: {
  token: string
  onCancel: () => void
  onCreate: (name: string, workDir: string) => Promise<void>
}) {
  const [name, setName] = useState('')
  const [workDir, setWorkDir] = useState(lastWorkDir)
  const [busy, setBusy] = useState(false)

  const submit = async () => {
    setBusy(true)
    try {
      await onCreate(name.trim(), workDir)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="project-dialog-backdrop" role="presentation" onClick={onCancel}>
      <div className="project-dialog" role="dialog" aria-label="새 프로젝트" onClick={(event) => event.stopPropagation()}>
        <h2>새 프로젝트</h2>
        <label>
          이름
          <input value={name} onChange={(event) => setName(event.target.value)} autoFocus />
        </label>
        <WorkDirField token={token} value={workDir} onChange={setWorkDir} />
        <div className="project-dialog-actions">
          <button type="button" onClick={onCancel} disabled={busy}>
            취소
          </button>
          <button type="button" className="primary" onClick={() => void submit()} disabled={busy || !name.trim()}>
            만들기
          </button>
        </div>
      </div>
    </div>
  )
}

function ProjectBody({
  token,
  project,
  current,
  onOpenSession,
  onOpenArtifact,
  onUpdated,
  onDeleted,
}: {
  token: string
  project: Project
  current: string | null
  onOpenSession: (id: string) => void
  onOpenArtifact: (artifact: Artifact) => void
  onUpdated: (project: Project) => void
  onDeleted: () => void
}) {
  const [detail, setDetail] = useState<ProjectDetailInfo | null>(null)
  const [settings, setSettings] = useState(false)

  useEffect(() => {
    let cancelled = false
    const load = () =>
      getJson<ProjectDetailInfo>(`/api/projects/${project.id}`, token).then(
        (next) => !cancelled && setDetail(next),
        () => undefined,
      )
    void load()
    const timer = window.setInterval(() => void load(), POLL_MS)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [token, project.id])

  const remove = async () => {
    if (!window.confirm(`"${project.name}" 프로젝트를 지울까요? 대화와 워크트리, 아티팩트는 남습니다.`)) return
    try {
      await deleteRequest(`/api/projects/${project.id}`, token)
      onDeleted()
    } catch (cause) {
      window.alert(`지우지 못했습니다: ${String(cause)}`)
    }
  }

  const threads = detail?.threads ?? []
  const open = threads.filter((thread) => !thread.resolved)
  const resolved = threads.filter((thread) => thread.resolved)

  return (
    <div className="project-body">
      <button
        type="button"
        className="project-item"
        data-active={project.coordinator === current}
        onClick={() => project.coordinator && onOpenSession(project.coordinator)}
      >
        {detail?.coordinator_running && <span className="running-dot" aria-hidden="true" />}
        <span className="project-item-title">코디네이터</span>
      </button>
      <p className="project-label">스레드 {open.length > 0 && `· ${open.length}`}</p>
      {open.length === 0 && <p className="project-empty">코디네이터에게 일을 맡기면 여기에 생깁니다.</p>}
      {open.map((thread) => (
        <button
          key={thread.id}
          type="button"
          className="project-item"
          data-active={thread.id === current}
          title={thread.branch ?? undefined}
          onClick={() => onOpenSession(thread.id)}
        >
          {thread.running && <span className="running-dot" aria-hidden="true" />}
          <span className="project-item-title">{thread.title ?? '스레드'}</span>
          {thread.queued && <span className="project-item-meta">대기</span>}
        </button>
      ))}
      {resolved.length > 0 && (
        <details className="project-resolved">
          <summary>해결됨 {resolved.length}</summary>
          {resolved.map((thread) => (
            <button
              key={thread.id}
              type="button"
              className="project-item"
              data-active={thread.id === current}
              onClick={() => onOpenSession(thread.id)}
            >
              <span className="project-item-title">{thread.title ?? '스레드'}</span>
            </button>
          ))}
        </details>
      )}
      {(detail?.artifacts.length ?? 0) > 0 && <p className="project-label">아티팩트</p>}
      {detail?.artifacts.map((artifact) => (
        <button key={artifact.id} type="button" className="project-item" onClick={() => onOpenArtifact(artifact)}>
          <span className="project-item-title">{artifact.title}</span>
          <span className="project-item-meta">v{artifact.version}</span>
        </button>
      ))}
      <div className="project-actions">
        <button type="button" onClick={() => setSettings(true)}>
          설정
        </button>
        <button type="button" onClick={() => void remove()}>
          삭제
        </button>
      </div>
      {settings && (
        <ProjectSettings
          token={token}
          project={detail?.project ?? project}
          onClose={() => setSettings(false)}
          onSaved={(next) => {
            onUpdated(next)
            setSettings(false)
          }}
        />
      )}
    </div>
  )
}

/** 프로젝트 이름·작업 폴더·지침·메모리 고치기. */
function ProjectSettings({
  token,
  project,
  onClose,
  onSaved,
}: {
  token: string
  project: Project
  onClose: () => void
  onSaved: (project: Project) => void
}) {
  const [name, setName] = useState(project.name)
  const [workDir, setWorkDir] = useState(project.work_dir ?? '')
  const [instructions, setInstructions] = useState(project.instructions)
  const [memory, setMemory] = useState(project.memory)
  const [busy, setBusy] = useState(false)

  const save = async () => {
    setBusy(true)
    const body: UpdateProjectRequest = { name, work_dir: workDir, instructions, memory }
    try {
      onSaved(await patchJson<Project>(`/api/projects/${project.id}`, token, body))
    } catch (cause) {
      window.alert(`저장하지 못했습니다: ${String(cause)}`)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="project-dialog-backdrop" role="presentation" onClick={onClose}>
      <div className="project-dialog" role="dialog" aria-label="프로젝트 설정" onClick={(event) => event.stopPropagation()}>
        <h2>프로젝트 설정</h2>
        <label>
          이름
          <input value={name} onChange={(event) => setName(event.target.value)} />
        </label>
        <WorkDirField token={token} value={workDir} onChange={setWorkDir} />
        <label>
          지침 (코디네이터와 모든 스레드가 받음)
          <textarea rows={6} value={instructions} onChange={(event) => setInstructions(event.target.value)} />
        </label>
        <label>
          메모리 (에이전트가 쌓는 프로젝트 사실)
          <textarea rows={8} value={memory} onChange={(event) => setMemory(event.target.value)} />
        </label>
        <div className="project-dialog-actions">
          <button type="button" onClick={onClose} disabled={busy}>
            취소
          </button>
          <button type="button" className="primary" onClick={() => void save()} disabled={busy || !name.trim()}>
            저장
          </button>
        </div>
      </div>
    </div>
  )
}
