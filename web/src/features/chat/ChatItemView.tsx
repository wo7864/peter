import { CalendarToolCard } from './CalendarToolCard'
import { Markdown } from './MarkdownView'
import { toolLabel, type ChatItem, type ToolStatus } from './model'

const TOOL_STATUS_LABEL = {
  pending: '준비 중',
  running: '실행 중',
  done: '완료',
  error: '오류',
} as const

export function ChatItemView({ item, token }: { item: ChatItem; token: string }) {
  switch (item.kind) {
    case 'user':
      return (
        <div className="item user">
          <p>{item.text}</p>
          {item.queued && <span className="tag">진행 중에 보냄</span>}
        </div>
      )
    case 'assistant':
      return (
        <div className="item assistant">
          <Markdown text={item.text} />
        </div>
      )
    case 'thinking':
      return (
        <details className="item thinking">
          <summary>생각</summary>
          <p>{item.text}</p>
        </details>
      )
    case 'tool':
      // 캘린더 도구는 성공하면 일반 도구 카드 대신 일정 카드로 보여 준다.
      if (item.name.startsWith('calendar_') && item.status === 'done') {
        return <CalendarToolCard name={item.name} summary={item.summary} token={token} />
      }
      return (
        <details className="item tool" data-status={item.status}>
          <summary>
            <ToolStatusIcon status={item.status} />
            <span className="tool-label">{toolLabel(item.name, item.input) ?? item.name}</span>
            {toolLabel(item.name, item.input) !== null && <code>{item.name}</code>}
            <span className="tag">{TOOL_STATUS_LABEL[item.status]}</span>
          </summary>
          {item.input !== undefined && <pre>{JSON.stringify(item.input, null, 2)}</pre>}
          {item.summary !== null && <pre className="result">{item.summary}</pre>}
        </details>
      )
    case 'notice':
      return <p className={`item notice ${item.level}`}>{item.text}</p>
  }
}

export function ToolStatusIcon({ status }: { status: ToolStatus }) {
  const path = { pending: 'M21 12a9 9 0 1 1-6.2-8.6', running: 'M21 12a9 9 0 1 1-6.2-8.6', done: 'M5 12l5 5 9-10', error: 'M6 6l12 12M18 6L6 18' }[status]
  return (
    <svg className="tool-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" aria-hidden="true">
      <path d={path} />
    </svg>
  )
}
