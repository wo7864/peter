import type { TodoItem } from '../../shared/types/TodoItem'
import type { TodoStatus } from '../../shared/types/TodoStatus'
import './todos.css'

const STATUS_MARK: Record<TodoStatus, string> = {
  pending: '○',
  in_progress: '◐',
  completed: '✓',
}

const STATUS_LABEL: Record<TodoStatus, string> = {
  pending: '대기',
  in_progress: '진행 중',
  completed: '완료',
}

/** 에이전트의 현재 계획과 진행 상태. 목록이 없으면 그리지 않는다. */
export function TodoPanel({ todos }: { todos: TodoItem[] }) {
  if (todos.length === 0) return null
  const done = todos.filter((todo) => todo.status === 'completed').length

  return (
    <details className="todo-panel" open>
      <summary>
        <span className="todo-title">할 일</span>
        <span className="todo-progress" aria-hidden="true">
          <span style={{ transform: `scaleX(${done / todos.length})` }} />
        </span>
        <span className="todo-count">{`${done} / ${todos.length}`}</span>
      </summary>
      <ol>
        {todos.map((todo, index) => (
          <li key={index} data-status={todo.status}>
            <span key={todo.status} className="mark" aria-label={STATUS_LABEL[todo.status]} title={STATUS_LABEL[todo.status]}>
              {STATUS_MARK[todo.status]}
            </span>
            <span className="content">{todo.content}</span>
          </li>
        ))}
      </ol>
    </details>
  )
}
