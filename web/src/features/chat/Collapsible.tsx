import { useLayoutEffect, useRef, useState } from 'react'
import { UserContent } from '../a2ui/ChatA2ui'

/** 코디네이터·Peter가 보낸 긴 글. 몇 줄만 보이고 "더보기"로 펼친다. */
export function Collapsible({ text }: { text: string }) {
  const body = useRef<HTMLDivElement>(null)
  const [open, setOpen] = useState(false)
  const [long, setLong] = useState(false)

  useLayoutEffect(() => {
    const element = body.current
    if (element && !open) setLong(element.scrollHeight > element.clientHeight + 1)
  }, [text, open])

  return (
    <>
      <div className="collapsible" data-open={open} data-long={long} ref={body}>
        <UserContent text={text} />
      </div>
      {(long || open) && (
        <button type="button" className="more" onClick={() => setOpen((value) => !value)}>
          {open ? '접기' : '더보기'}
        </button>
      )}
    </>
  )
}
