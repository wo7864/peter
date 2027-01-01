import { useState } from 'react'
import { deleteRequest, getJson, postJson, putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { showToast } from '../../shared/ui/toastStore'
import { Icon, type IconName } from '../../shared/ui/icons'
import type { MailRule, MailSettings, MailStatus } from './model'
import './mail.css'

const TOGGLES: { key: keyof MailSettings; label: string; note: string; icon: IconName; disabled?: boolean }[] = [
  { key: 'jobs', label: '구직', note: '지원 결과·면접 일정을 구직 기록에 반영', icon: 'jobs' },
  { key: 'card', label: '카드 명세서', note: '가계부와 맞춰 봐요', icon: 'ledger' },
  { key: 'peter', label: 'Peter 보고에 올리기', note: '확인할 메일을 아침 보고에 넣어요', icon: 'spark' },
  { key: 'other', label: '그 밖의 중요 메일', note: '아직 준비 중', icon: 'mail', disabled: true },
]

const CALENDAR: Record<string, string> = {
  not_configured: '이 PC의 캘린더만 사용',
  needs_reconnect: '다시 연결이 필요해요',
  error: '마지막 동기화 실패',
}

/** 설정의 "연결": Google 캘린더와 Gmail(읽기 전용). */
export function ConnectSection() {
  const status = usePolled<MailStatus>('/api/mail/status', { intervalMs: 5_000 })
  const calendar = usePolled<{ sync?: { state: string } }>('/api/calendar/settings', { intervalMs: 60_000 })
  const [rules, setRules] = useState<MailRule[] | null>(null)
  const [consent, setConsent] = useState<string | null>(null)
  const data = status.data
  if (!data?.settings) return null

  const run = async (job: () => Promise<unknown>) => {
    try {
      await job()
      await status.refresh()
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : String(cause), 'error')
    }
  }
  const connect = () =>
    run(async () => {
      const result = await postJson<{ url: string; opened: boolean }>('/api/mail/connect')
      if (!result) return
      setConsent(result.url)
      showToast(result.opened ? '서버 PC의 브라우저에서 동의해 주세요' : '아래 링크를 서버 PC에서 열어 주세요')
    })
  const disconnect = async () => {
    if (!(await confirmDialog('Gmail 연결을 끊을까요? 읽어 둔 메일 정보와 배운 규칙이 지워집니다.', '끊기'))) return
    await run(() => postJson('/api/mail/disconnect'))
    setRules(null)
  }
  const loadRules = () => run(async () => setRules(await getJson<MailRule[]>('/api/mail/rules')))
  const { stats } = data

  const calendarState = calendar.data?.sync ? (CALENDAR[calendar.data.sync.state] ?? '동기화 중') : ''

  return (
    <div className="ml-connect">
      <h4 className="set-title">Google 계정</h4>
      <div className="set-group">
        <div className="set-row">
          <span className="set-lead"><Icon name="mail" size={16} /></span>
          <span className="set-row-main">
            <b>{data.email ?? 'Gmail'}</b>
            <small>
              <span className="set-dot" data-tone={data.connected ? (data.error ? 'error' : 'ok') : undefined} />
              {data.connected ? '연결됨' : '연결 안 됨'}
              {data.synced_at ? ` · 마지막 확인 ${data.synced_at}` : ''}
            </small>
          </span>
          <span className="ml-pill">읽기 전용</span>
          {data.connected ? (
            <button type="button" className="btn-sm" onClick={() => void disconnect()}>
              연결 끊기
            </button>
          ) : (
            <button type="button" className="btn-sm btn-pri" disabled={!data.configured} onClick={() => void connect()}>
              연결
            </button>
          )}
        </div>
        <div className="set-row">
          <span className="set-lead"><Icon name="calendar" size={16} /></span>
          <span className="set-row-main">
            <b>Google 캘린더</b>
            {calendarState && <small>{calendarState}</small>}
          </span>
        </div>
      </div>
      <p className="set-note">같은 Google 계정으로 보내기·지우기 권한 없이 읽기만 해요.</p>
      {!data.configured && <p className="set-note">서버에 GOOGLE_CLIENT_ID·GOOGLE_CLIENT_SECRET이 있어야 연결할 수 있어요.</p>}
      {data.error && <p className="set-note error">{data.error}</p>}
      {data.notice && !data.error && <p className="set-note">{data.notice}</p>}
      {consent && !data.connected && (
        <p className="set-note">
          <a href={consent} target="_blank" rel="noreferrer">
            동의 화면 열기
          </a>{' '}
          (서버 PC에서 열어야 돌아올 수 있어요)
        </p>
      )}
      <h4 className="set-title">Gmail에서 읽을 것</h4>
      <div className="set-group">
        {TOGGLES.map((toggle) => (
          <label key={toggle.key} className="set-row">
            <span className="set-lead"><Icon name={toggle.icon} size={16} /></span>
            <span className="set-row-main">
              <b>{toggle.label}</b>
              <small>{toggle.note}</small>
            </span>
            <input
              type="checkbox"
              className="switch"
              checked={data.settings[toggle.key]}
              disabled={toggle.disabled}
              onChange={(event) => void run(() => putJson('/api/mail/settings', { ...data.settings, [toggle.key]: event.target.checked }))}
            />
          </label>
        ))}
      </div>
      <p className="set-note">
        5분마다 머리글만 읽고, 규칙으로 못 가를 때만 모델에게 물어요. 최근 7일 {stats.fetched}통 중 규칙 {stats.ruled} · 모델 {stats.model_calls}회
        {stats.tokens > 0 && `(약 ${(stats.tokens / 1000).toFixed(1)}k 토큰)`} · 무시 {stats.ignored}
      </p>
      <div className="set-group ml-rules">
        <div className="set-row">
          <span className="set-row-main">
            <b>배운 규칙 {data.rules}개</b>
          </span>
          {data.rules > 0 && (
            <button type="button" className="btn-sm" onClick={() => (rules ? setRules(null) : void loadRules())}>
              {rules ? '접기' : '관리'}
            </button>
          )}
        </div>
        {rules?.map((rule) => (
          <div key={rule.id} className="set-row">
            <span className="set-row-main">
              <b>{rule.created_from}</b>
              <small>{rule.match.split(' | ')[0]}</small>
            </span>
            <button type="button" className="btn-sm btn-danger" onClick={() => void run(() => deleteRequest(`/api/mail/rules/${rule.id}`)).then(loadRules)}>
              지우기
            </button>
          </div>
        ))}
      </div>
    </div>
  )
}
