import { useState } from 'react'
import { Icon } from '../../shared/ui/icons'
import { ProjectIcon } from '../projects/ProjectIcon'
import { useProjects } from '../projects/useProjects'
import { elapsed } from '../widget/model'
import { clock, OUTCOMES, type Work } from './model'

interface Team {
  name: string
  running: Work[]
  done: Work[]
}

function teamOf(running: Work[], done: Work[]): Team[] {
  const groups = new Map<string, Team>()
  const group = (name: string) => {
    const found = groups.get(name) ?? { name, running: [], done: [] }
    groups.set(name, found)
    return found
  }
  // 진행 중인 프로젝트부터 추가한다. 완료된 작업은 서버의 최신순을 유지한다.
  for (const work of running) group(work.project_name).running.push(work)
  for (const work of done) group(work.project_name).done.push(work)
  return [...groups.values()]
}

const interrupted = (work: Work) => !!work.outcome && work.outcome !== 'completed' && work.outcome !== 'cancelled'

function statusOf(work: Work, active: boolean) {
  if (active) return '진행 중'
  return work.outcome ? OUTCOMES[work.outcome] : '끝남'
}

function timeOf(work: Work, active: boolean, now: number) {
  if (work.at == null) return ''
  return active ? elapsed(work.at, now).replace(/(분|시간)$/, '$1째') : clock(work.at)
}

interface Props {
  now: number
  onOpenSession: (id: string) => void
}

function TeamRow({ group, now, onOpenSession }: Props & { group: Team }) {
  const project = useProjects(state => state.list.find(item => item.project.name === group.name)?.project)
  const [expanded, setExpanded] = useState(false)
  const { running, done } = group
  const tasks = [...running, ...done]
  const first = tasks[0]
  const multi = tasks.length > 1
  const working = running.length > 0
  const stopped = done.filter(interrupted).length
  const cancelled = done.filter(item => item.outcome === 'cancelled').length
  const completed = done.length - stopped - cancelled
  const summary = [
    working && `진행 ${running.length}`,
    stopped > 0 && `중단 ${stopped}`,
    completed > 0 && `완료 ${completed}`,
    cancelled > 0 && `취소 ${cancelled}`,
  ].filter(Boolean).join(' · ')
  const name = group.name === 'Peter' ? 'Peter가 직접' : group.name || '프로젝트'
  return (
    <li>
      <button type="button" className="pt-row" aria-expanded={multi ? expanded : undefined}
        onClick={() => multi ? setExpanded(!expanded) : onOpenSession(first.session)}>
        <span className="pt-team-icon">{project ? <ProjectIcon project={project} size={24} /> : <img src="/favicon.svg" width={24} height={24} alt="" />}</span>
        <span className="pt-main">
          <span>{name}</span>
          <small data-interrupted={!!stopped || undefined}>
            {stopped ? <Icon name="alert" size={13} /> : working ? <i className="pt-dot" data-tone="run" /> : <Icon name={cancelled ? 'close' : 'check'} size={13} />}
            {multi ? summary : working ? first.title : `${first.title} · ${statusOf(first, false)}`}
          </small>
        </span>
        {multi ? <Icon name="caret" size={16} /> : <time>{timeOf(first, working, now)}</time>}
      </button>
      {multi && expanded && (
        <ul className="pt-tasks">
          {tasks.map((task, index) => {
            const active = index < running.length
            return (
              <li key={task.session}>
                <button type="button" className="pt-row" onClick={() => onOpenSession(task.session)}>
                  <span className="pt-main">
                    <span>{task.title}</span>
                    <small data-interrupted={interrupted(task) || undefined}>{statusOf(task, active)}</small>
                  </span>
                  <time>{timeOf(task, active, now)}</time>
                </button>
              </li>
            )
          })}
        </ul>
      )}
    </li>
  )
}

export function TeamStatus({ running, done, ...props }: Props & { running: Work[]; done: Work[] }) {
  if (!running.length && !done.length) return null
  return (
    <section className="pt-section">
      <h2>팀 현황</h2>
      <ul>{teamOf(running, done).map(group => <TeamRow key={group.name} group={group} {...props} />)}</ul>
    </section>
  )
}
