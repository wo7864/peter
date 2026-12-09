import type { Project } from '../../shared/types/Project'
import { pathOf } from './projectLook'
import { projectColor } from './useProjects'

/** 어두운 둥근 타일 위에 프로젝트 색으로 빛나는 아이콘. */
export function ProjectIcon({ project, size = 28 }: { project: Pick<Project, 'id' | 'is_default' | 'icon' | 'color'>; size?: number }) {
  return <IconTile icon={project.icon} color={projectColor(project)} size={size} />
}

export function IconTile({ icon, color, size = 28 }: { icon: string | null; color: string; size?: number }) {
  return (
    <span className="project-icon" style={{ width: size, height: size, ['--tint' as string]: color }} aria-hidden="true">
      <svg width={Math.round(size * 0.6)} height={Math.round(size * 0.6)} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round">
        <path d={pathOf(icon)} />
      </svg>
    </span>
  )
}
