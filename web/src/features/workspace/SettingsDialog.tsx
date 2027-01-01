import { useState } from 'react'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { Icon } from '../../shared/ui/icons'
import { Modal } from '../../shared/ui/Modal'
import { useRouterRoles } from '../models/useRouterRoles'
import { SECTIONS, SectionBody, topUsage, type SettingsSection } from '../settings/Sections'
import { OPEN_POLL_MS, useCliStatus } from '../status/useCliStatus'

/** 설정: 왼쪽 목차(일반·연결·알림·모델·사용량)와 오른쪽 내용. */
export function SettingsDialog({ usage, onClose }: { usage: AccountUsage[]; onClose: () => void }) {
  const roles = useRouterRoles()
  const status = useCliStatus(OPEN_POLL_MS)
  const [section, setSection] = useState<SettingsSection>('general')
  const top = topUsage(usage)
  const current = SECTIONS.find((item) => item.id === section) ?? SECTIONS[0]
  return (
    <Modal title="설정" className="settings-dialog" header={false} onClose={onClose}>
      <nav className="settings-nav" aria-label="설정 구역">
        <h2>설정</h2>
        {SECTIONS.map((item) => (
          <button key={item.id} type="button" aria-current={item.id === section ? 'page' : undefined} onClick={() => setSection(item.id)}>
            <Icon name={item.icon} size={17} />
            {item.label}
            {item.id === 'usage' && top?.warn && (
              <span className="set-value" data-tone="warn">
                {top.percent}%
              </span>
            )}
          </button>
        ))}
      </nav>
      <div className="settings-main">
        <header>
          <h3>{current.label}</h3>
          <button type="button" aria-label="닫기" onClick={onClose}>
            <Icon name="close" size={18} />
          </button>
        </header>
        <div className="settings-body">
          <SectionBody section={section} usage={usage} roles={roles} status={status} />
        </div>
      </div>
    </Modal>
  )
}
