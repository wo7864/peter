import { useState } from 'react'
import { deleteRequest, patchJson, postJson } from '../../shared/api/http'
import type { CreateProjectRequest } from '../../shared/types/CreateProjectRequest'
import type { Project } from '../../shared/types/Project'
import type { UpdateProjectRequest } from '../../shared/types/UpdateProjectRequest'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { Icon } from '../../shared/ui/icons'
import { isTauri } from '../../shared/platform/runtime'
import { Modal } from '../../shared/ui/Modal'
import { showToast } from '../../shared/ui/toastStore'
import { folderName } from '../sessions/model'
import { FolderPicker } from './FolderPicker'
import { useProjects } from './useProjects'
import './projects.css'

/** 프로젝트가 쓰는 폴더 목록. 같은 폴더를 여러 프로젝트가 같이 써도 된다. */
function FoldersField({ value, onChange }: { value: string[]; onChange: (value: string[]) => void }) {
  const [typed, setTyped] = useState('')
  const [picking, setPicking] = useState(false)
  const add = (path: string) => {
    const clean = path.trim()
    if (clean && !value.includes(clean)) onChange([...value, clean])
    setTyped('')
  }
  /** 데스크톱 앱은 윈도우 폴더 선택 창을, 브라우저·폰은 서버 PC의 폴더를 훑는 자체 선택 창을 쓴다. */
  const browse = async () => {
    if (!isTauri()) return setPicking(true)
    const { open } = await import('@tauri-apps/plugin-dialog')
    const picked = await open({ directory: true, defaultPath: value.at(-1) })
    if (typeof picked === 'string') add(picked)
  }
  return (
    <div className="pd-field">
      <span className="pd-label">작업 폴더</span>
      {value.length > 0 && (
        <ul className="pd-folders">
          {value.map((path, index) => (
            <li key={path} title={path}>
              <Icon name="folder" size={16} strokeWidth={1.7} />
              <span className="pd-folder-text">
                <span className="pd-folder-name">
                  {folderName(path)}
                  {index === 0 && <span className="pd-badge">기본</span>}
                </span>
                <span className="pd-folder-path">{path}</span>
              </span>
              <button type="button" className="pd-remove" aria-label={`${path} 빼기`} onClick={() => onChange(value.filter((item) => item !== path))}>
                <Icon name="close" size={14} />
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="pd-folder-add">
        <span className="pd-input pd-path">
          <Icon name="folder" size={16} strokeWidth={1.7} />
          <input
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
                event.preventDefault()
                add(typed)
              }
            }}
            placeholder="경로를 붙여 넣고 Enter"
            aria-label="추가할 폴더"
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
          />
        </span>
        <button type="button" className="pd-button" onClick={() => (typed.trim() ? add(typed) : void browse())}>
          {typed.trim() ? '추가' : '찾아보기…'}
        </button>
      </div>
      <span className="pd-hint">첫 폴더가 기본 작업 위치예요. git 저장소면 스레드마다 전용 브랜치를 씁니다.</span>
      {picking && (
        <FolderPicker
          initial={value.at(-1)}
          onClose={() => setPicking(false)}
          onPick={(path) => {
            add(path)
            setPicking(false)
          }}
        />
      )}
    </div>
  )
}

/** 새 프로젝트: 이름과 폴더. 만들면 `onCreated`로 넘긴다. */
export function NewProjectDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (project: Project) => void }) {
  const [name, setName] = useState('')
  const [folders, setFolders] = useState<string[]>([])
  const [busy, setBusy] = useState(false)

  const submit = async () => {
    setBusy(true)
    const body: CreateProjectRequest = { name: name.trim(), folders }
    try {
      const project = await postJson<Project>('/api/projects', body)
      if (!project) return
      useProjects.getState().put(project)
      onCreated(project)
    } catch (cause) {
      showToast(`프로젝트를 만들 수 없습니다: ${String(cause)}`, 'error')
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal title="새 프로젝트" className="project-dialog" header={false} onClose={onClose}>
      <header className="pd-head">
        <h2>새 프로젝트</h2>
        <p>대화와 작업 폴더를 한 프로젝트로 묶습니다.</p>
      </header>
      <label className="pd-field">
        <span className="pd-label">이름</span>
        <input
          className="pd-input"
          value={name}
          onChange={(event) => setName(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing && name.trim() && !busy) void submit()
          }}
          placeholder="예: 쇼핑몰 리뉴얼"
          autoFocus
        />
      </label>
      <FoldersField value={folders} onChange={setFolders} />
      <div className="pd-actions">
        <button type="button" className="pd-button" onClick={onClose} disabled={busy}>
          취소
        </button>
        <button type="button" className="pd-button pd-primary" onClick={() => void submit()} disabled={busy || !name.trim()}>
          만들기
        </button>
      </div>
    </Modal>
  )
}

/** 프로젝트 이름·폴더·지침·메모리 고치기와 지우기(기본 프로젝트는 지울 수 없다). */
export function ProjectSettingsDialog({
  project,
  onClose,
  onDeleted,
}: {
  project: Project
  onClose: () => void
  onDeleted: () => void
}) {
  const [name, setName] = useState(project.name)
  const [folders, setFolders] = useState(project.folders)
  const [instructions, setInstructions] = useState(project.instructions)
  const [memory, setMemory] = useState(project.memory)
  const [busy, setBusy] = useState(false)

  const save = async () => {
    setBusy(true)
    const body: UpdateProjectRequest = { name, folders, instructions, memory }
    try {
      useProjects.getState().put(await patchJson<Project>(`/api/projects/${project.id}`, body))
      onClose()
    } catch (cause) {
      showToast(`저장하지 못했습니다: ${String(cause)}`, 'error')
    } finally {
      setBusy(false)
    }
  }

  const remove = async () => {
    if (!(await confirmDialog(`"${project.name}" 프로젝트를 지울까요? 대화는 기본 프로젝트로 옮겨지고, 워크트리와 아티팩트는 남습니다.`, '지우기'))) return
    try {
      await deleteRequest(`/api/projects/${project.id}`)
      useProjects.getState().remove(project.id)
      onDeleted()
    } catch (cause) {
      showToast(`지우지 못했습니다: ${String(cause)}`, 'error')
    }
  }

  return (
    <Modal title="프로젝트 설정" className="project-dialog" header={false} onClose={onClose}>
      <header className="pd-head">
        <h2>프로젝트 설정</h2>
      </header>
      <label className="pd-field">
        <span className="pd-label">이름</span>
        <input className="pd-input" value={name} onChange={(event) => setName(event.target.value)} />
      </label>
      <FoldersField value={folders} onChange={setFolders} />
      <label className="pd-field">
        <span className="pd-label">지침</span>
        <textarea className="pd-input" rows={6} value={instructions} onChange={(event) => setInstructions(event.target.value)} />
        <span className="pd-hint">코디네이터와 모든 스레드가 받습니다.</span>
      </label>
      <label className="pd-field">
        <span className="pd-label">메모리</span>
        <textarea className="pd-input" rows={8} value={memory} onChange={(event) => setMemory(event.target.value)} />
        <span className="pd-hint">에이전트가 쌓는 프로젝트 사실입니다.</span>
      </label>
      <div className="pd-actions">
        {!project.is_default && (
          <button type="button" className="pd-button pd-danger" onClick={() => void remove()} disabled={busy}>
            프로젝트 지우기
          </button>
        )}
        <span className="spacer" />
        <button type="button" className="pd-button" onClick={onClose} disabled={busy}>
          취소
        </button>
        <button type="button" className="pd-button pd-primary" onClick={() => void save()} disabled={busy || !name.trim()}>
          저장
        </button>
      </div>
    </Modal>
  )
}
