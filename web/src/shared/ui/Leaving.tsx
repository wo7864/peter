import { useRef, type ComponentPropsWithoutRef } from 'react'
import { useLeave, type LeaveKind } from './motion'

/** 사라질 때 `kind` 모습을 보이는 `div`. */
export function Leaving({ kind, ...props }: { kind: LeaveKind } & ComponentPropsWithoutRef<'div'>) {
  const ref = useRef<HTMLDivElement>(null)
  useLeave(ref, kind)
  return <div {...props} ref={ref} />
}
