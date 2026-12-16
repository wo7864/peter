// 구직 화면 시험 자료. 회사는 모두 지어낸 이름이다.
type Row = Record<string, unknown>

const row = (id: number, company: string, over: Row = {}): Row => ({
  id, company, size: null, site: 'remember', external_id: String(1000 + id), url: `https://example.test/${id}`, title: null, deadline: null,
  status: 'applied', draft: false, applied_at: null, resume: null, memo: null, summary: null, summary_at: null, fit: null, fit_reason: null, ...over,
})

const applications: Row[] = [
  row(1, '가나랩', { status: 'candidate', title: '풀스택 엔지니어', deadline: '2026-12-16', size: '80명', fit: 82, fit_reason: 'React·FastAPI 경험이 주 업무와 맞습니다. Kubernetes 운영은 이력서에 근거가 약합니다.', summary: 'AI 상담 제품의 화면과 API를 함께 개발. 경력 3~7년.', summary_at: '2026-12-13' }),
  row(2, '다라소프트', { status: 'candidate', title: 'AI 백엔드', deadline: '2026-12-22' }),
  row(3, '마바게임즈', { status: 'candidate', site: 'direct', draft: true, title: 'AI 엔지니어' }),
  row(4, '사아증권', { site: 'direct', title: 'Backend Engineer', applied_at: '2026-12-04', resume: 2 }),
  row(5, '자차모빌리티', { site: 'jobkorea', title: 'LLM 개발자', applied_at: '2026-12-03', resume: 2 }),
  row(6, '카타연구원'),
  row(7, '파하넷', { site: 'wanted' }),
]

export const JOBS = {
  today: '2026-12-14',
  counts: { candidate: 3, applied: 4, passed: 0, interview: 0, rejected: 0, hold: 0 },
  applications,
  closing: [1, 2], silent: [], soon_silent: [5],
  resumes: [
    { id: 1, name: '이력서_Fullstack_20261210.pdf', label: 'Fullstack', path: '', modified_at: '2026-12-10', note: '첫 줄을 발송 서버 경험으로 바꿈', current: true, applications: 0, replies: 0 },
    { id: 2, name: '이력서_AI_Application_20261204.pdf', label: 'AI Application', path: '', modified_at: '2026-12-04', note: null, current: false, applications: 2, replies: 0 },
  ],
  resume_dir: 'C:/docs/resume',
  sites: [
    { site: 'wanted', resume: null, modified_at: null, checked_at: null, state: 'unknown' },
    { site: 'remember', resume: 1, modified_at: '2026-12-11', checked_at: '2026-12-13', state: 'ok' },
    { site: 'saramin', resume: null, modified_at: null, checked_at: null, state: 'unknown' },
    { site: 'jobkorea', resume: 2, modified_at: '2026-12-04', checked_at: '2026-12-13', state: 'stale' },
  ],
  insights: [],
  stats: { results: 0, replies: 0, enough: false, needed: 10, by_role: [], by_size: [], by_resume: [] },
  synced_at: '2026-12-13 09:10',
  last_sync: [
    { site: 'wanted', state: 'login', found: 0, added: [], changed: [], message: '로그인이 필요합니다' },
    { site: 'remember', state: 'ok', found: 2, added: [], changed: [], message: null },
  ],
}

export const JOB_EVENTS = [{ at: '2026-12-13 10:00', actor: 'talk', text: '후보로 추가' }]

export const JOB_USE = [
  { site: '사람인', action: 'search', calls: 4, cached: 0, errors: 0, tokens: 1120, raw_tokens: 2430000 },
  { site: '잡코리아', action: 'detail', calls: 6, cached: 5, errors: 0, tokens: 5400, raw_tokens: 98000 },
]
