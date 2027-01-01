import type { AccountUsage } from '../../shared/types/AccountUsage'
import type { IconName } from '../../shared/ui/icons'
import { ThemePicker } from '../../shared/ui/ThemePicker'
import { AlertSettings } from '../brief/AlertSettings'
import { ConnectSection } from '../mail/ConnectSection'
import { RouterRolesView } from '../models/RouterRoles'
import type { RouterRolesState } from '../models/useRouterRoles'
import { CliStatusView } from '../status/CliStatus'
import type { ProviderStatus } from '../../shared/types/ProviderStatus'
import { limitReached, providerLabel, tokenText, usageLines } from '../usage/model'
import './settings.css'

export type SettingsSection = 'general' | 'connect' | 'notify' | 'models' | 'usage'

export const SECTIONS: { id: SettingsSection; label: string; icon: IconName; hint: string }[] = [
  { id: 'general', label: '일반', icon: 'sun', hint: '화면' },
  { id: 'connect', label: '연결', icon: 'link', hint: 'Gmail · Google 캘린더' },
  { id: 'notify', label: '알림', icon: 'bell', hint: '아침 보고 · 먼저 말 걸기' },
  { id: 'models', label: '모델', icon: 'spark', hint: '역할별 모델 · 상태' },
  { id: 'usage', label: '사용량', icon: 'gauge', hint: '계정 한도' },
]

/** 가장 많이 쓴 한도 창. 목차에 경고로 붙인다. */
export function topUsage(usage: AccountUsage[]): { percent: number; warn: boolean } | null {
  const lines = usage.flatMap((item) => usageLines(item))
  if (lines.length === 0) return null
  const top = lines.reduce((a, b) => (b.percent > a.percent ? b : a))
  return { percent: top.percent, warn: top.level !== 'ok' }
}

interface Props {
  section: SettingsSection
  usage: AccountUsage[]
  roles: RouterRolesState
  status: ProviderStatus[] | null
}

/** 설정 한 구역의 내용. PC 설정 창과 휴대폰 하위 화면이 같이 쓴다. */
export function SectionBody({ section, usage, roles, status }: Props) {
  if (section === 'general')
    return (
      <>
        <h4 className="set-title">화면</h4>
        <div className="set-group">
          <ThemePicker />
        </div>
      </>
    )
  if (section === 'connect') return <ConnectSection />
  if (section === 'notify') return <AlertSettings />
  if (section === 'models')
    return (
      <>
        <h4 className="set-title">모델 선택</h4>
        {roles.roles === null ? <p className="set-note">불러오는 중…</p> : <RouterRolesView state={roles} />}
        {status !== null && status.length > 0 && (
          <>
            <h4 className="set-title">모델 상태</h4>
            <CliStatusView status={status} />
          </>
        )}
      </>
    )
  return <UsageRows usage={usage} />
}

function UsageRows({ usage }: { usage: AccountUsage[] }) {
  if (usage.length === 0) return <p className="set-note">아직 사용량을 받지 못했어요.</p>
  return (
    <>
      {usage.map((item, index) => {
        const tokens = tokenText(item.tokens)
        return (
          <div key={item.provider ?? index}>
            <h4 className="set-title">
              {providerLabel(item) ?? '계정'}
              {item.plan && <span className="set-plan">{item.plan}</span>}
            </h4>
            <div className="set-group">
              {usageLines(item).map((line) => (
                <div key={line.label} className="set-row set-usage">
                  <span className="set-row-main">
                    <b>{line.label}</b>
                    <span className="set-bar" data-level={line.level} aria-hidden="true">
                      <span style={{ width: `${Math.min(line.percent, 100)}%` }} />
                    </span>
                  </span>
                  <span className="set-value" data-tone={line.level === 'ok' ? undefined : 'warn'}>
                    {line.percent}%{line.resets && ` · ${line.resets} 초기화`}
                  </span>
                </div>
              ))}
              {limitReached(item) && (
                <div className="set-row">
                  <span className="set-row-main"><b>한도 도달</b></span>
                </div>
              )}
            </div>
            {tokens && <p className="set-note">서버를 띄운 뒤 누적 {tokens}</p>}
          </div>
        )
      })}
    </>
  )
}
