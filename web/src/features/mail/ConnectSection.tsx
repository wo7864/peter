import { useState } from 'react'
import { deleteRequest, getJson, postJson, putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { showToast } from '../../shared/ui/toastStore'
import type { MailRule, MailSettings, MailStatus } from './model'
import './mail.css'

const TOGGLES: { key: keyof MailSettings; label: string; note?: string; disabled?: boolean }[] = [
  { key: 'jobs', label: '구직' },
  { key: 'card', label: '카드 명세서' },
  { key: 'peter', label: 'Peter 보고에 올리기' },
  { key: 'other', label: '그 밖의 중요 메일', note: '아직 준비 중', disabled: true },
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

  return (
    <div className="ml-connect">
      <h3>연결</h3>
      <div className="ml-service">
        <p>
          Google 캘린더
          <small>{calendar.data?.sync ? (CALENDAR[calendar.data.sync.state] ?? '동기화 중') : ''}</small>
        </p>
      </div>
      <div className="ml-service">
        <p>
          Gmail
          <small>gmail.readonly · 같은 Google 계정 · 보내기·지우기 권한 없음</small>
          {data.email && <small>{data.email}{data.synced_at ? ` · 마지막 확인 ${data.synced_at}` : ''}</small>}
        </p>
        <span className="ml-pill">읽기 전용</span>
        {data.connected ? (
          <button type="button" className="ml-chip" onClick={() => void disconnect()}>
            연결 끊기
          </button>
        ) : (
          <button type="button" className="ml-chip" disabled={!data.configured} onClick={() => void connect()}>
            연결
          </button>
        )}
      </div>
      {!data.configured && <p className="tk-note">서버에 GOOGLE_CLIENT_ID·GOOGLE_CLIENT_SECRET이 있어야 연결할 수 있어요.</p>}
      {data.error && <p className="hint error">{data.error}</p>}
      {data.notice && !data.error && <p className="tk-note">{data.notice}</p>}
      {consent && !data.connected && (
        <p className="tk-note">
          <a href={consent} target="_blank" rel="noreferrer">
            동의 화면 열기
          </a>{' '}
          (서버 PC에서 열어야 돌아올 수 있어요)
        </p>
      )}
      {TOGGLES.map((toggle) => (
        <label key={toggle.key} className="ml-toggle">
          <span>
            {toggle.label}
            {toggle.note && <small>{toggle.note}</small>}
          </span>
          <input
            type="checkbox"
            checked={data.settings[toggle.key]}
            disabled={toggle.disabled}
            onChange={(event) => void run(() => putJson('/api/mail/settings', { ...data.settings, [toggle.key]: event.target.checked }))}
          />
        </label>
      ))}
      <p className="ml-pipeline">
        {['Gmail 5분마다', '머리글만', '규칙', '필요한 칸만', '모델(애매할 때만)', '제안'].map((step) => (
          <span key={step}>{step}</span>
        ))}
      </p>
      <p className="tk-note">
        최근 7일: 가져옴 {stats.fetched} · 규칙 판정 {stats.ruled} · 모델 호출 {stats.model_calls} (약 {(stats.tokens / 1000).toFixed(1)}k 토큰) · 무시 {stats.ignored}
      </p>
      <div className="ml-service">
        <p>배운 규칙 {data.rules}개</p>
        {data.rules > 0 && (
          <button type="button" className="ml-chip" onClick={() => (rules ? setRules(null) : void loadRules())}>
            {rules ? '접기' : '관리'}
          </button>
        )}
      </div>
      {rules && (
        <ul className="ml-list">
          {rules.map((rule) => (
            <li key={rule.id} className="ml-row">
              <span className="ml-main">
                <b>{rule.created_from}</b>
                <small>{rule.match.split(' | ')[0]}</small>
              </span>
              <button type="button" className="ml-chip" onClick={() => void run(() => deleteRequest(`/api/mail/rules/${rule.id}`)).then(loadRules)}>
                지우기
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
