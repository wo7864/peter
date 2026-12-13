import { useLayoutEffect, useRef, useState } from 'react'
import { openHeight } from '../../shared/ui/motion'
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
    if (open && body.current && closedHeight.current !== null) openHeight(body.current, closedHeight.current)
    closedHeight.current = null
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
