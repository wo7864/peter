import { create } from 'zustand'
import { setPointer, type Json, type Surface } from './protocol'

// 사용자가 폼에 입력 중인 값. 에이전트의 데이터 모델 위에 덮어 보여 주고, 에이전트가 데이터 모델을 바꾸면 버린다.

interface Overlay {
  rev: number
  /** 입력 순서대로 쌓은 (포인터, 값). */
  writes: [string, Json][]
}

interface InputStore {
  overlays: Record<string, Overlay>
  write: (key: string, rev: number, pointer: string, value: Json) => void
  clear: (prefix: string) => void
}

export const useA2uiInputStore = create<InputStore>((set) => ({
  overlays: {},
  write: (key, rev, pointer, value) =>
    set((state) => {
      const current = state.overlays[key]
      const writes = current && current.rev === rev ? current.writes.filter(([path]) => path !== pointer) : []
      return { overlays: { ...state.overlays, [key]: { rev, writes: [...writes, [pointer, value]] } } }
    }),
  clear: (prefix) =>
    set((state) => ({
      overlays: Object.fromEntries(Object.entries(state.overlays).filter(([key]) => !key.startsWith(prefix))),
    })),
}))

/** 에이전트 데이터 모델에 사용자 입력을 얹은 값. */
export function effectiveData(surface: Surface, overlay: Overlay | undefined): Json {
  if (!overlay || overlay.rev !== surface.dataRev) return surface.dataModel
  return overlay.writes.reduce<Json>((data, [pointer, value]) => setPointer(data, pointer, value), surface.dataModel)
}
