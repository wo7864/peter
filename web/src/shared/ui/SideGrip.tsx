import { useNarrowScreen } from '../platform/viewport'
import type { SideWidth } from './sideWidth'
import './ui.css'

/** 오른쪽 칸의 왼쪽 가장자리 손잡이. 칸(`position`이 있는 요소)의 첫 자식으로 둔다. 휴대폰에서는 칸이 전체 화면이라 없다. */
export function SideGrip({ side, label }: { side: SideWidth; label: string }) {
  if (useNarrowScreen()) return null
  return (
    <div
      className="side-grip"
      role="separator"
      aria-orientation="vertical"
      aria-label={`${label} 너비 조절`}
      aria-valuenow={side.width}
      aria-valuemin={side.min}
      aria-valuemax={side.max}
      tabIndex={0}
      title="끌어서 너비 조절 (두 번 누르면 원래대로)"
      onPointerDown={side.startDrag}
      onKeyDown={side.onKey}
      onDoubleClick={side.reset}
    />
  )
}
