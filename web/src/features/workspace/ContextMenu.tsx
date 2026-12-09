import { useLayoutEffect, useRef, useState } from 'react'
import { Icon, type IconName } from '../../shared/ui/icons'

export interface MenuItem {
  icon: IconName
  label: string
  danger?: boolean
  run: () => void
}

/** 누른 자리에 뜨는 메뉴. 화면 밖으로 나가면 안쪽으로 당긴다. */
export function ContextMenu({ x, y, title, items, onClose }: { x: number; y: number; title: string; items: MenuItem[]; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ x, y })

  useLayoutEffect(() => {
    const menu = ref.current
    if (!menu) return
    const { width, height } = menu.getBoundingClientRect()
    setPos({ x: Math.min(x, window.innerWidth - width - 8), y: Math.min(y, window.innerHeight - height - 8) })
  }, [x, y])

  return (
    <>
      <div
        className="menu-backdrop"
        onClick={onClose}
        onContextMenu={(event) => {
          event.preventDefault()
          onClose()
        }}
      />
      <div
        className="ctx-menu"
        ref={ref}
        role="menu"
        aria-label={title}
        style={{ left: pos.x, top: pos.y }}
        onKeyDown={(event) => {
          if (event.key === 'Escape') onClose()
        }}
      >
        {items.map((item) => (
          <button
            key={item.label}
            type="button"
            role="menuitem"
            className="menu-row"
            data-danger={item.danger || undefined}
            onClick={() => {
              onClose()
              item.run()
            }}
          >
            <Icon name={item.icon} size={15} />
            <span>{item.label}</span>
          </button>
        ))}
      </div>
    </>
  )
}
