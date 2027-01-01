import { useState } from 'react'
import { putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { Icon } from '../../shared/ui/icons'
import { showToast } from '../../shared/ui/toastStore'
import { NotificationSettings } from '../calendar/Sidebar'
import { ReportStatus } from './ReportStatus'
import { DeliveryHistory } from './AssistantCards'
import { RULES, TOPICS, WHEN, type Settings } from './model'

export function AlertSettings() {
  const { data, error, setData, refresh } = usePolled<Settings>('/api/brief/settings', { intervalMs: 60_000, errorLabel: '설정을 읽지 못했습니다' })
  const [saving, setSaving] = useState(false)
  const status = <ReportStatus label="알림 설정" cached={!!data} error={error} refresh={refresh} />
  if (!data) return status

  const save = async (change: Partial<Settings>) => {
    const next = { ...data, ...change }
    if (saving) return
    if (next.pc_wake && (next.wake_from >= next.fallback_time || next.wake_from >= '16:00')) {
      showToast('감지 시작은 예비 보고 시각과 오후 4시보다 빨라야 해요.', 'error')
      return
    }
    setSaving(true)
    setData(() => next)
    try {
      const saved = await putJson<Settings>('/api/brief/settings', next)
      setData(() => saved)
    } catch (cause) {
      showToast(`설정을 저장하지 못했습니다: ${cause instanceof Error ? cause.message : String(cause)}`, 'error')
      setData(() => data)
      await refresh()
    } finally {
      setSaving(false)
    }
  }
  const time = (label: string, key: 'time' | 'wake_from' | 'fallback_time' | 'quiet_from' | 'quiet_to', disabled: boolean) => (
    <input type="time" className="time-chip" aria-label={label} value={data[key]} disabled={disabled} onChange={(event) => event.target.value && void save({ [key]: event.target.value })} />
  )

  const sw = (label: string, checked: boolean, change: (on: boolean) => void, disabled = false) => (
    <input type="checkbox" className="switch" aria-label={label} checked={checked} disabled={disabled} onChange={(event) => change(event.target.checked)} />
  )

  return (
    <div className="pt-settings">
      {status}
      <fieldset className="pt-prefs" disabled={saving} aria-busy={saving}>
        <legend className="set-title">아침 보고 <small role="status">{saving ? '저장 중…' : ''}</small></legend>
        <div className="set-group">
          <div className="set-row">
            <span className="set-lead"><Icon name="sun" size={16} /></span>
            <span className="set-row-main"><b>아침 보고</b></span>
            {!data.pc_wake && time('아침 보고 시각', 'time', !data.enabled)}
            {sw('아침 보고', data.enabled, (on) => void save({ enabled: on }))}
          </div>
          <div className="set-row">
            <span className="set-row-main">
              <b>PC 활동으로 기상 시각 추정</b>
              <small>4시간 넘게 쉬다 2분간 입력이 이어지면 기상으로 봐요. 입력 내용은 읽지 않아요.</small>
            </span>
            {sw('PC 활동으로 기상 시각 추정', data.pc_wake ?? false, (on) => void save({ pc_wake: on }), !data.enabled)}
          </div>
          {data.pc_wake && (
            <>
              <div className="set-row">
                <span className="set-row-main"><b>감지 시작</b><small>오후 4시에 감지를 마쳐요</small></span>
                {time('감지 시작', 'wake_from', !data.enabled)}
              </div>
              <div className="set-row">
                <span className="set-row-main"><b>예비 보고</b><small>PC 활동이 없을 때</small></span>
                {time('예비 보고 시각', 'fallback_time', !data.enabled)}
              </div>
            </>
          )}
          <div className="set-row pt-quiet-row">
            <span className="set-lead"><Icon name="moon" size={16} /></span>
            <span className="set-row-main"><b>조용한 시간</b></span>
            <span className="pt-times">
              {time('조용한 시간 시작', 'quiet_from', !data.quiet)}
              <span className="set-value">–</span>
              {time('조용한 시간 끝', 'quiet_to', !data.quiet)}
            </span>
            {sw('조용한 시간', data.quiet, (on) => void save({ quiet: on }))}
          </div>
        </div>
        <h4 className="set-title">Peter가 먼저 말 걸기</h4>
        <div className="set-group">
          <div className="set-row">
            <span className="set-lead"><Icon name="spark" size={16} /></span>
            <span className="set-row-main">
              <b>먼저 말 걸기</b>
              <small>하루 최대 4건 · 90분 간격 · 09~22시. 같은 종류는 하루 한 번만 물어요.</small>
            </span>
            {sw('Peter가 먼저 말 걸기', data.proactive ?? true, (on) => void save({ proactive: on }))}
          </div>
          {data.proactive &&
            data.suggestions &&
            TOPICS.map(({ id, label, hint }) => (
              <label key={id} className="set-row pt-topic">
                <span className="set-row-main">
                  <b>{label}</b>
                  <small>{hint}</small>
                </span>
                <input
                  type="checkbox"
                  className="switch"
                  aria-label={`${label} ${hint}`}
                  checked={data.suggestions[id]}
                  onChange={(e) => void save({ suggestions: { ...data.suggestions, [id]: e.target.checked } })}
                />
              </label>
            ))}
        </div>
        <h4 className="set-title">이럴 때 알려요</h4>
        <div className="set-group">
          {RULES.map((rule) => (
            <div key={rule.id} className="set-row">
              <span className="set-row-main">
                <b>{rule.label}</b>
                <small>{rule.detail}</small>
              </span>
              <div className="seg" role="group" aria-label={rule.label}>
                {WHEN.map((when) => (
                  <button key={when.id} type="button" aria-pressed={data.rules[rule.id] === when.id} onClick={() => void save({ rules: { ...data.rules, [rule.id]: when.id } })}>
                    {when.label}
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
        <p className="set-note">일정 알림은 캘린더에서 정한 시각에 그대로 와요.</p>
      </fieldset>
      <h4 className="set-title">이 기기</h4>
      <div className="pt-device">
        <NotificationSettings />
      </div>
      <DeliveryHistory />
    </div>
  )
}
