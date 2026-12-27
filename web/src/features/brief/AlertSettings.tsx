import { useState } from 'react'
import { putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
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
    <input type="time" aria-label={label} value={data[key]} disabled={disabled} onChange={(event) => event.target.value && void save({ [key]: event.target.value })} />
  )

  return (
    <div className="pt-settings">
      {status}
      <DeliveryHistory />
      <fieldset className="pt-prefs" disabled={saving} aria-busy={saving}>
        <legend>아침 보고와 제안 <small role="status">{saving ? '저장 중…' : ''}</small></legend>
        <div className="pt-set">
          <label>
            <input type="checkbox" checked={data.enabled} onChange={(event) => void save({ enabled: event.target.checked })} /> 아침 보고
          </label>
          {!data.pc_wake && time('아침 보고 시각', 'time', !data.enabled)}
        </div>
        <div className="pt-set">
          <div>
            <label>
              <input type="checkbox" disabled={!data.enabled} checked={data.pc_wake ?? false} onChange={(event) => void save({ pc_wake: event.target.checked })} />
              PC 활동으로 기상 시각 추정
            </label>
            <small>4시간 이상 PC를 쉬고 2분간 입력이 이어지면 첫 입력을 기상 시각으로 봐요. 조용한 시간에는 기다려요.</small>
            <small>입력 내용은 읽지 않아요. 끄면 감지 기록을 지우고 고정 시각에 보고해요. 지난 보고는 남아요.</small>
          </div>
        </div>
        {data.pc_wake && (
          <>
            <div className="pt-set">
              <div>감지 시작<small>새벽에 작업한다면 늦춰 보세요. 오후 4시에 감지를 마쳐요.</small></div>
              {time('감지 시작', 'wake_from', !data.enabled)}
            </div>
            <div className="pt-set">
              <div>예비 보고 시각<small>PC 활동이 없어도 하루 한 번 보고해요.</small></div>
              {time('예비 보고 시각', 'fallback_time', !data.enabled)}
            </div>
          </>
        )}
        <div className="pt-set">
          <label>
            <input type="checkbox" checked={data.quiet} onChange={(event) => void save({ quiet: event.target.checked })} /> 조용한 시간
          </label>
          <span>
            {time('조용한 시간 시작', 'quiet_from', !data.quiet)} ~ {time('조용한 시간 끝', 'quiet_to', !data.quiet)}
          </span>
        </div>
        <div className="pt-set">
          <div>
            <label><input type="checkbox" checked={data.proactive ?? true} onChange={(event) => void save({ proactive: event.target.checked })} /> Peter가 먼저 말 걸기</label>
            <small>하루 최대 4건, 90분 간격으로 09:00~21:59 사이에 물어요. 같은 종류는 하루 한 번만 묻고, 건너뛴 종류는 오늘 다시 묻지 않아요.</small>
          </div>
        </div>
        {data.proactive && data.suggestions && (
          <div className="pt-topics">
            {TOPICS.map(({ id, label, hint }) => (
              <label key={id}>
                <input type="checkbox" checked={data.suggestions[id]} onChange={(e) => void save({ suggestions: { ...data.suggestions, [id]: e.target.checked } })} />
                <span>{label}<small>{hint}</small></span>
              </label>
            ))}
          </div>
        )}
        <h2>이럴 때 알려요</h2>
        {RULES.map((rule) => (
          <div key={rule.id} className="pt-set">
            <div>
              {rule.label}
              <small>{rule.detail}</small>
            </div>
            <div className="pt-seg" role="group" aria-label={rule.label}>
              {WHEN.map((when) => (
                <button key={when.id} type="button" aria-pressed={data.rules[rule.id] === when.id} onClick={() => void save({ rules: { ...data.rules, [rule.id]: when.id } })}>
                  {when.label}
                </button>
              ))}
            </div>
          </div>
        ))}
      </fieldset>
      <p className="pt-none">일정 알림은 캘린더에서 정한 시각에 그대로 와요.</p>
      <div className="cal-side pt-device">
        <NotificationSettings />
      </div>
    </div>
  )
}
