import { postJson } from '../../shared/api/http'
import type { MailAction, Suggestion } from './model'

export type Run = (job: () => Promise<unknown>, done?: string) => Promise<boolean>

export const ACTION_LABELS: Record<MailAction, string> = {
  apply: '반영',
  both: '둘 다 하기',
  calendar: '일정만',
  link: '다른 지원에 연결',
  ignore: '무시',
  reject: '아니에요',
  ok: '괜찮아요',
}

/** `link`는 지원을 고르는 칸이 따로 있다. */
export function act(run: Run, item: Suggestion, action: Exclude<MailAction, 'link'>): Promise<boolean> {
  const path = `/api/mail/suggestions/${item.id}`
  if (action === 'ignore' || action === 'ok' || action === 'reject') {
    return run(() => postJson(`${path}/dismiss`, { rule: action === 'reject' }), action === 'reject' ? '다시 묻지 않을게요' : undefined)
  }
  const body = { status: action !== 'calendar', calendar: action !== 'apply' }
  return run(() => postJson(`${path}/apply`, body), action === 'calendar' ? '캘린더에 더했어요' : '반영했어요')
}

export const link = (run: Run, item: Suggestion, applicationId: number) =>
  run(() => postJson(`/api/mail/suggestions/${item.id}/link`, { application_id: applicationId }))
