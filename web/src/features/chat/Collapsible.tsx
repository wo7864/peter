import { useLayoutEffect, useRef, useState } from 'react'
import { revealBelow } from '../../shared/ui/motion'
import { UserContent } from '../a2ui/ChatA2ui'

/** 코디네이터·Peter가 보낸 긴 글. 몇 줄만 보이고 "더보기"로 펼친다. */
export function Collapsible({ text }: { text: string }) {
  const body = useRef<HTMLDivElement>(null)
  const [open, setOpen] = useState(false)
  const [long, setLong] = useState(false)
  const closedHeight = useRef<number | null>(null)

  useLayoutEffect(() => {
    const element = body.current
    if (element && !open) setLong(element.scrollHeight > element.clientHeight + 1)
  }, [text, open])

  useLayoutEffect(() => {
    const from = closedHeight.current
    closedHeight.current = null
    if (!open || !body.current || from === null) return
    // 높이는 움직이지 않고, 새로 드러난 아랫부분만 나타난다.
    revealBelow(body.current, from)
  }, [open])

  const toggle = () => {
    closedHeight.current = body.current?.offsetHeight ?? null
    setOpen((value) => !value)
  }

  return (
    <>
      <div className="collapsible" data-open={open} data-long={long} ref={body}>
        <UserContent text={text} />
      </div>
      {(long || open) && (
        <button type="button" className="more" onClick={toggle}>
          {open ? '접기' : '더보기'}
        </button>
      )}
    </>
  )
}
