import { useEffect, useRef } from 'react'
import { App } from '../../app/App'
import { fitWidget, type WidgetName } from '../../shared/platform/widget'
import { CalendarWidget } from './CalendarWidget'
import { WidgetHead } from './parts'
import { PeterWidget } from './PeterWidget'
import './widget.css'

/** 위젯 창 하나. 서버 연결과 인증은 앱과 같은 길을 쓴다. */
export function WidgetApp({ name }: { name: WidgetName }) {
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => (root.current ? fitWidget(root.current) : undefined), [])
  return (
    <div ref={root} className="wg">
      <App waiting={<Waiting name={name} />}>{name === 'peter' ? <PeterWidget /> : <CalendarWidget />}</App>
    </div>
  )
}

function Waiting({ name }: { name: WidgetName }) {
  return (
    <WidgetHead title={name === 'peter' ? 'Peter' : '캘린더'}>
      <span className="wg-note" data-tauri-drag-region>
        연결하는 중
      </span>
    </WidgetHead>
  )
}
