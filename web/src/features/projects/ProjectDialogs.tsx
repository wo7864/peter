import { useState } from 'react'
import { deleteRequest, patchJson, postJson } from '../../shared/api/http'
import type { CreateProjectRequest } from '../../shared/types/CreateProjectRequest'
import type { Project } from '../../shared/types/Project'
import type { UpdateProjectRequest } from '../../shared/types/UpdateProjectRequest'
import { confirmDialog } from '../../shared/ui/confirmStore'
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
  return (
    <div className="folders-field">
      <span className="folders-label">폴더 (첫 폴더가 기본, git 저장소면 스레드마다 전용 브랜치)</span>
      {value.length > 0 && (
        <ul className="folders-list">
          {value.map((path) => (
            <li key={path} title={path}>
              <span className="folders-name">{folderName(path)}</span>
              <span className="folders-path">{path}</span>
              <button type="button" aria-label={`${path} 빼기`} onClick={() => onChange(value.filter((item) => item !== path))}>
                ×
              </button>
            </li>
          ))}
        </ul>
      )}
      <span className="folder-field">
        <input
          value={typed}
          onChange={(event) => setTyped(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              event.preventDefault()
              add(typed)
            }
          }}
          placeholder="C:\projects\app"
          aria-label="추가할 폴더"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
        />
        <button type="button" onClick={() => (typed.trim() ? add(typed) : setPicking(true))}>
          {typed.trim() ? '추가' : '고르기'}
        </button>
      </span>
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
      <h2>새 프로젝트</h2>
      <label>
        이름
        <input value={name} onChange={(event) => setName(event.target.value)} autoFocus />
      </label>
      <FoldersField value={folders} onChange={setFolders} />
      <div className="modal-actions">
        <button type="button" onClick={onClose} disabled={busy}>
          취소
        </button>
        <button type="button" className="primary" onClick={() => void submit()} disabled={busy || !name.trim()}>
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
      <h2>프로젝트 설정</h2>
      <label>
        이름
        <input value={name} onChange={(event) => setName(event.target.value)} />
      </label>
      <FoldersField value={folders} onChange={setFolders} />
      <label>
        지침 (코디네이터와 모든 스레드가 받음)
        <textarea rows={6} value={instructions} onChange={(event) => setInstructions(event.target.value)} />
      </label>
      <label>
        메모리 (에이전트가 쌓는 프로젝트 사실)
        <textarea rows={8} value={memory} onChange={(event) => setMemory(event.target.value)} />
      </label>
      <div className="modal-actions">
        {!project.is_default && (
          <button type="button" className="danger-text" onClick={() => void remove()} disabled={busy}>
            프로젝트 지우기
          </button>
        )}
        <span className="spacer" />
        <button type="button" onClick={onClose} disabled={busy}>
          취소
        </button>
        <button type="button" className="primary" onClick={() => void save()} disabled={busy || !name.trim()}>
          저장
        </button>
      </div>
    </Modal>
  )
}
