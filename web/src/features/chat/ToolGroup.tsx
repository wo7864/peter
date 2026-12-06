import { useState } from 'react'
import { BottomSheet } from '../../shared/ui/BottomSheet'
import { Icon } from '../../shared/ui/icons'
import { ChatItemView, ToolStatusIcon } from './ChatItemView'
import { groupStatus, toolLabel, type ToolItem } from './model'

const STATUS_TEXT = { pending: '실행 중', running: '실행 중', done: '완료', error: '오류' } as const

/**
 * 휴대폰 대화의 도구 호출 묶음 한 줄: `도구 3개 · 화면 누르기 ✓`.
 * 누르면 바텀 시트에서 각 호출의 인자·결과를 펼쳐 본다.
 */
export function ToolGroup({ tools, token }: { tools: ToolItem[]; token: string }) {
  const [open, setOpen] = useState(false)
  const status = groupStatus(tools)
  // 진행 중이면 지금 실행 중인 도구, 아니면 마지막 도구를 대표로 보여 준다.
  const shown = tools.findLast((tool) => tool.status === 'running' || tool.status === 'pending') ?? tools[tools.length - 1]
  const label = toolLabel(shown.name, shown.input) ?? shown.name
  const errors = tools.filter((tool) => tool.status === 'error').length
  const count = tools.length > 1 ? `도구 ${tools.length}개` : '도구'

  return (
    <>
      <button
        type="button"
        className="item tool-group"
        data-status={status}
        aria-label={`${count}, ${label}, ${STATUS_TEXT[status]}${errors ? `, 오류 ${errors}개` : ''}. 자세히 보기`}
        onClick={() => setOpen(true)}
      >
        <ToolStatusIcon status={status} />
        <span className="tool-group-count">{count}</span>
        <span className="tool-group-label">{label}</span>
        {errors > 0 && <span className="tag" data-strong={status === 'error'}>오류 {errors}</span>}
        <Icon name="chevron" size={16} />
      </button>
      {open && (
        <BottomSheet title={count === '도구' ? '도구 호출' : `${count} 호출`} onClose={() => setOpen(false)}>
          <div className="tool-sheet">
            {tools.map((tool) => (
              <ChatItemView key={tool.key} item={tool} token={token} />
            ))}
          </div>
        </BottomSheet>
      )}
    </>
  )
}
