import type { AccountUsage } from '../../shared/types/AccountUsage'
import { Modal } from '../../shared/ui/Modal'
import { ThemePicker } from '../../shared/ui/ThemePicker'
import { ConnectSection } from '../mail/ConnectSection'
import { RouterRolesView } from '../models/RouterRoles'
import { useRouterRoles } from '../models/useRouterRoles'
import { CliStatusView } from '../status/CliStatus'
import { OPEN_POLL_MS, useCliStatus } from '../status/useCliStatus'
import { UsageBadge } from '../usage/UsageBadge'

/** 설정: 화면 테마, 계정 사용량(한도), 역할별 모델, 모델 상태. */
export function SettingsDialog({ usage, onClose }: { usage: AccountUsage[]; onClose: () => void }) {
  const roles = useRouterRoles()
  const status = useCliStatus(OPEN_POLL_MS)
  return (
    <Modal title="설정" className="settings-dialog" onClose={onClose}>
      <div className="settings-body">
        <h3>화면</h3>
        <ThemePicker />
        <ConnectSection />
        {usage.length > 0 && (
          <>
            <h3>계정 사용량</h3>
            <UsageBadge usages={usage} />
          </>
        )}
        {roles.roles !== null && (
          <>
            <h3>모델 선택</h3>
            <RouterRolesView state={roles} />
          </>
        )}
        {status !== null && status.length > 0 && (
          <>
            <h3>모델 상태</h3>
            <CliStatusView status={status} />
          </>
        )}
      </div>
    </Modal>
  )
}
