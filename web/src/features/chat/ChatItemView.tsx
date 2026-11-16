import type { ChatItem } from './model'

const TOOL_STATUS_LABEL = {
  pending: '준비 중',
  running: '실행 중',
  done: '완료',
  error: '오류',
} as const

export function ChatItemView({ item }: { item: ChatItem }) {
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
          <p>{item.text}</p>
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
      return (
        <details className="item tool" data-status={item.status}>
          <summary>
            <code>{item.name}</code>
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
