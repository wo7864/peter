import { Icon, type IconName } from '../../shared/ui/icons'

export type MobileTab = 'chat' | 'calendar' | 'games' | 'more'

const TABS: { id: MobileTab; label: string; icon: IconName }[] = [
  { id: 'chat', label: '채팅', icon: 'chat' },
  { id: 'calendar', label: '캘린더', icon: 'calendar' },
  { id: 'games', label: '게임존', icon: 'games' },
  { id: 'more', label: '더보기', icon: 'more' },
]

/** 휴대폰 하단 탭 바. 홈 인디케이터 영역을 피하고, 키보드가 열리면 숨는다(CSS). */
export function TabBar({
  active,
  working,
  onSelect,
}: {
  active: MobileTab
  /** 진행 중인 대화가 있으면 채팅 탭에 점을 찍는다. */
  working: boolean
  onSelect: (tab: MobileTab) => void
}) {
  return (
    <nav className="m-tabbar" aria-label="탭">
      {TABS.map((tab) => (
        <button
          key={tab.id}
          type="button"
          aria-current={tab.id === active ? 'page' : undefined}
          aria-label={tab.id === 'chat' && working ? `${tab.label}, 진행 중인 작업 있음` : tab.label}
          onClick={() => onSelect(tab.id)}
        >
          <span className="m-tab-icon">
            <Icon name={tab.icon} size={24} strokeWidth={tab.id === 'more' ? 3.2 : 1.8} />
            {tab.id === 'chat' && working && <span className="m-tab-dot" aria-hidden="true" />}
          </span>
          <span className="m-tab-label">{tab.label}</span>
        </button>
      ))}
    </nav>
  )
}
