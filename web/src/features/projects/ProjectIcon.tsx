import type { Project } from '../../shared/types/Project'
import { iconOf } from './projectLook'
import { projectColor } from './useProjects'

/** 프로젝트 색을 옅게 깐 둥근 타일 위의 아이콘. */
export function ProjectIcon({ project, size = 28 }: { project: Pick<Project, 'id' | 'is_default' | 'icon' | 'color'>; size?: number }) {
  return <IconTile icon={project.icon} color={projectColor(project)} size={size} />
}

export function IconTile({ icon, color, size = 28 }: { icon: string | null; color: string; size?: number }) {
  const Glyph = iconOf(icon)
  return (
    <span className="project-icon" style={{ width: size, height: size, ['--tint' as string]: color }} aria-hidden="true">
      <Glyph size={Math.round(size * 0.62)} strokeWidth={2} />
    </span>
  )
}
