import { create } from 'zustand'
import { withSidebarMotion } from './sidebarMotion'

/** 사이드바를 접어 두었는지(`hidden`). */
const KEY = 'peter.sidebar'

interface SidebarState {
  hidden: boolean
  /** 사이드바가 있는 화면(데스크톱 작업 공간)이 떠 있는지. 상단바의 접기 단추를 보일지 정한다. */
  mounted: boolean
  toggle: () => void
}

export const useSidebar = create<SidebarState>((set) => ({
  hidden: localStorage.getItem(KEY) === 'hidden',
  mounted: false,
  toggle: () =>
    withSidebarMotion(() =>
      set((state) => {
        localStorage.setItem(KEY, state.hidden ? 'full' : 'hidden')
        return { hidden: !state.hidden }
      }),
    ),
}))
