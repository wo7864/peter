// UI 시험용 가짜 백엔드. `/api`와 `/ws`를 브라우저 안에서 가로채 답하므로 Peter 서버도, 어떤 CLI(agy 포함)도 뜨지 않는다.
// 응답 모양은 `src/shared/types`(ts-rs가 만든 서버 타입)를 따른다.
import type { Page, Route, WebSocketRoute } from '@playwright/test'
import type { Goals } from '../src/features/brief/goals'
import type { GoalFocus, Overview } from '../src/features/brief/model'
import { JOBS, JOB_EVENTS, JOB_USE } from './jobs-fixture'
import { TOKEN_REPORT } from './token-fixture'

/** 화면에 찍히는 시각을 고정한다(상대 시간 표시 때문). */
export const NOW = Date.UTC(2026, 11, 14, 3, 0, 0)
const MIN = 60_000

type Json = Record<string, unknown>
type AgentEvent = Json

export interface MockProject {
  id: string
  name: string
  is_default?: boolean
  color?: string
  icon?: string
  coordinator: string
  threads: string[]
  last_title?: string | null
  question?: string | null
}

export interface MockSession {
  id: string
  title: string | null
  project: string
  role: 'coordinator' | 'thread'
  events: { seq: number; event: AgentEvent }[]
  running?: boolean
}

/** Peter 섹션 대화(총책임자). */
const CHIEF = 'peter-chief'

export class Backend {
  mailData: { status?: unknown; suggested?: unknown[]; applied?: unknown[] } | null = null
  mailCalls: { call: string; body: Record<string, unknown> }[] = []
  projects: MockProject[] = []
  sessions = new Map<string, MockSession>()
  /** 서버가 받은 `POST /api/sessions/:id/messages` 본문. */
  sent: { session: string; text: string }[] = []
  /** `GET /api/tokens/summary`로 들어온 쿼리 문자열. */
  tokenRequests: string[] = []
  /** `/api/jobs`로 들어온 고치기 요청. */
  jobCalls: { call: string; body: Json }[] = []
  /** 모의하지 않은 요청. 시험이 끝나면 비어 있어야 한다. */
  unhandled: string[] = []
  private sockets = new Map<string, Set<WebSocketRoute>>()
  private counter = 0
  /** 사용자 메시지에 대한 가짜 답. 기본은 입력을 되풀이한다. */
  reply: (text: string) => string = (text) => `**가짜 답변** — “${text}”을(를) 받았습니다.\n\n- 첫째 항목\n- 둘째 항목`

  private id(prefix: string): string {
    this.counter += 1
    return `${prefix}${String(this.counter).padStart(4, '0')}`
  }

  addProject(input: { name: string; is_default?: boolean; color?: string; last_title?: string | null; question?: string | null }): MockProject {
    const id = this.id('prj-')
    const coordinator = this.id('ses-')
    const project: MockProject = { id, coordinator, threads: [], ...input }
    this.projects.push(project)
    this.sessions.set(coordinator, { id: coordinator, title: null, project: id, role: 'coordinator', events: [] })
    return project
  }

  addThread(projectId: string, title: string | null): MockSession {
    const project = this.projects.find((item) => item.id === projectId)
    if (!project) throw new Error(`없는 프로젝트: ${projectId}`)
    const id = this.id('ses-')
    const session: MockSession = { id, title, project: projectId, role: 'thread', events: [] }
    this.sessions.set(id, session)
    project.threads.push(id)
    return session
  }

  /** 세션에 대화 한 쌍(사용자 + 답)을 기록으로 심는다. */
  seedTurn(sessionId: string, user: string, answer: string): void {
    const session = this.mustSession(sessionId)
    for (const event of turnEvents(user, answer)) this.append(session, event, false)
  }

  /** 세션에 이벤트를 더하고, 구독 중인 화면에 보낸다. */
  private append(session: MockSession, event: AgentEvent, push = true): void {
    const seq = session.events.length + 1
    session.events.push({ seq, event })
    if (push) {
      const frame = JSON.stringify({ type: 'event', seq, at_ms: NOW, event })
      for (const socket of this.sockets.get(session.id) ?? []) socket.send(frame)
    }
  }

  private mustSession(id: string): MockSession {
    const session = this.sessions.get(id)
    if (!session) throw new Error(`없는 세션: ${id}`)
    return session
  }

  private summary(project: MockProject) {
    return {
      project: this.projectJson(project),
      running: 0,
      queued: 0,
      coordinator_running: false,
      activity: null,
      question: project.question ?? null,
      waiting: project.question ? 1 : 0,
      last_title: project.last_title ?? null,
      last_at: project.last_title ? NOW - 5 * MIN : null,
    }
  }

  private projectJson(project: MockProject) {
    return {
      id: project.id,
      name: project.name,
      folders: [],
      instructions: '',
      memory: '',
      coordinator: project.coordinator,
      is_default: project.is_default ?? false,
      icon: project.icon ?? null,
      color: project.color ?? null,
      created_at: NOW - 86_400_000,
    }
  }

  private thread(id: string) {
    const session = this.mustSession(id)
    return {
      id,
      title: session.title,
      running: false,
      resolved: false,
      queued: false,
      branch: null,
      work_dir: null,
      activity: null,
      last_at: NOW - 10 * MIN,
      created_at: NOW - 60 * MIN,
    }
  }

  private sessionInfo(id: string) {
    const session = this.mustSession(id)
    return {
      id,
      title: session.title,
      created_at: NOW - 60 * MIN,
      backend: 'claude',
      model: 'mock-model',
      work_dir: null,
      repo: null,
      branch: null,
      running: false,
      project: session.project,
      role: session.role,
    }
  }

  /** Peter 탭의 알림 설정. */
  brief: Partial<Overview> = {}
  wake: Json | null = null
  deliveries: Json[] = []
  wakeCalls: Json[] = []
  suggestionReplies: Json[] = []
  suggestion: Json | null = null
  goal: GoalFocus | null = null
  goals: Goals = { date: '2026-12-14', revision: 0, pinned: false, focus: null, undo: null, goals: [] }
  goalCalls: Json[] = []
  goalReplies: Goals[] = []
  briefSettings: Json = {
    proactive: true,
    pc_wake: true,
    wake_from: '06:00',
    suggestions: { projects: true, hiring: true, quota: true, planning: false },
    fallback_time: '12:00',
    enabled: true,
    time: '07:30',
    quiet: true,
    quiet_from: '23:00',
    quiet_to: '07:30',
    rules: { ask: 'now', deadline: 'now', failure: 'now', ledger: 'brief', silent: 'brief', done: 'brief', mail: 'now' },
  }

  async install(page: Page): Promise<void> {
    await page.route(/^https?:\/\/[^/]+\/api\//, (route) => this.api(route))
    await page.routeWebSocket((url) => url.pathname.startsWith('/ws/'), (socket) => this.ws(socket))
  }

  private respond(route: Route, body: unknown, status = 200): Promise<void> {
    return route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) })
  }

  private async api(route: Route): Promise<void> {
    const request = route.request()
    const url = new URL(request.url())
    const path = url.pathname
    const method = request.method()
    const body = (): Json => (request.postData() ? (JSON.parse(request.postData()!) as Json) : {})
    let m: RegExpMatchArray | null

    if (path === '/api/token' && method === 'POST') return this.respond(route, { token: 'mock-token' })
    if (path === '/api/health') return this.respond(route, { ok: true })
    if (path === '/api/tokens/summary') {
      this.tokenRequests.push(url.search)
      return this.respond(route, { ...TOKEN_REPORT, range: url.searchParams.get('range') ?? '7d' })
    }
    if (path === '/api/tokens/model') return this.respond(route, { choice: 'auto', options: [{ id: 'gemini:gemini-4-neon-medium', label: 'Gemini Neon' }, { id: 'claude:opus', label: 'Opus 5.5' }] })
    if (path === '/api/tokens/talk' && method === 'POST') {
      const id = this.id('tok-')
      this.sessions.set(id, { id, title: '토큰 상담', project: '', role: 'thread', events: [] })
      return this.respond(route, { session_id: id })
    }
    if (path === '/api/peter') {
      if (!this.sessions.has(CHIEF)) this.sessions.set(CHIEF, { id: CHIEF, title: 'Peter', project: 'peter-chief', role: 'coordinator', events: [] })
      return this.respond(route, { project: 'peter-chief', session: CHIEF })
    }
    if (path === '/api/brief') return this.respond(route, { ...BRIEF, ...this.brief, wake: this.wake, suggestion: this.suggestion, goal: this.goal })
    if (path === '/api/brief/goals') {
      if (method === 'POST') {
        const update = body()
        this.goalCalls.push(update)
        if (update.date !== this.goals.date || update.revision !== this.goals.revision) return this.respond(route, '최신 내용을 확인해 주세요.', 409)
        const next = this.goalReplies.shift()
        if (!next) return this.respond(route, '저장하지 못했어요.', 500)
        this.goals = next
      }
      return this.respond(route, this.goals)
    }
    if (path === '/api/brief/wake' && method === 'POST') {
      const change = body()
      this.wakeCalls.push(change)
      if (!this.wake || this.wake.date !== change.date) return this.respond(route, '날짜가 바뀌었어요.', 409)
      const at = change.time ? Date.parse(`${change.date}T${change.time}:00+09:00`) : NOW
      this.wake = { ...this.wake, manual: change.action === 'awake', at: change.action === 'awake' ? at : null,
        paused_until: change.action === 'rest' ? NOW + 120 * MIN : null }
      return this.respond(route, true)
    }
    if (path === '/api/brief/dismiss' && method === 'POST') {
      const change = body()
      if (!this.suggestion || this.suggestion.id !== change.id) return this.respond(route, '이미 처리한 제안이에요.', 409)
      this.suggestionReplies.push(change)
      if (change.action === 'accept') {
        if (!this.sessions.has(CHIEF)) this.sessions.set(CHIEF, { id: CHIEF, title: 'Peter', project: 'peter-chief', role: 'coordinator', events: [] })
        const session = CHIEF
        const text = this.suggestion.prompt
        this.sent.push({ session, text })
        this.converse(session, text)
      }
      this.suggestion = null
      return this.respond(route, true)
    }
    if (path === '/api/brief/deliveries') return this.respond(route, this.deliveries)
    if (path === '/api/brief/reports') return this.respond(route, BRIEF_REPORTS)
    if (path === '/api/brief/settings') {
      if (method === 'PUT') this.briefSettings = body()
      return this.respond(route, this.briefSettings)
    }
    if (path.startsWith('/api/jobs')) return this.jobs(route, path, method, body())
    if (path.startsWith('/api/mail')) return this.mail(route, path, method, body())
    if (path === '/api/projects' && method === 'GET') return this.respond(route, this.projects.map((p) => this.summary(p)))
    if (path === '/api/projects' && method === 'POST') {
      const project = this.addProject({ name: String(body().name) })
      return this.respond(route, this.projectJson(project))
    }
    if ((m = path.match(/^\/api\/projects\/([^/]+)$/))) {
      const project = this.projects.find((item) => item.id === m![1])
      if (!project) return this.respond(route, 'not found', 404)
      if (method === 'PATCH') {
        Object.assign(project, { name: String(body().name ?? project.name) })
        return this.respond(route, this.projectJson(project))
      }
      return this.respond(route, {
        project: this.projectJson(project),
        coordinator_running: false,
        threads: project.threads.map((id) => this.thread(id)),
        artifacts: [],
      })
    }
    if ((m = path.match(/^\/api\/projects\/([^/]+)\/threads$/)) && method === 'POST') {
      const session = this.addThread(m[1], (body().title as string | undefined) ?? null)
      return this.respond(route, { id: session.id })
    }
    if (path === '/api/voice/transcribe' && method === 'POST') return this.respond(route, { text: '받아 적은 말입니다', audio_ms: 2000, latency_ms: 300 })
    if ((m = path.match(/^\/api\/sessions\/([^/]+)$/))) return this.respond(route, this.sessionInfo(m[1]))
    if ((m = path.match(/^\/api\/sessions\/([^/]+)\/messages$/)) && method === 'POST') {
      const text = String(body().text)
      this.sent.push({ session: m[1], text })
      this.converse(m[1], text)
      return route.fulfill({ status: 202 })
    }
    if (path.match(/^\/api\/sessions\/[^/]+\/cancel$/)) return route.fulfill({ status: 202 })

    // 설정·사이드 화면이 부팅할 때 읽는 목록들: 빈 값으로 답한다.
    const empty: Record<string, unknown> = {
      '/api/schedules': [],
      '/api/calendar/settings': { sync: { state: 'idle' } },
      '/api/calendar/reminders/missed': [],
      '/api/usages': [],
      '/api/status': [],
      '/api/router': { think: 'mock-think', code: 'mock-code', options: [{ id: 'mock-think', label: 'Mock Think' }, { id: 'mock-code', label: 'Mock Code' }] },
      '/api/toolsets': [],
      '/api/sessions': Array.from(this.sessions.keys(), id => this.sessionInfo(id)),
      '/api/playbooks': [],
      '/api/devices': [],
      '/api/emulators': [],
      '/api/games': [],
      '/api/push/subscriptions': [],
      '/api/self-heal/status': { enabled: false },
    }
    if (method === 'GET' && path in empty) return this.respond(route, empty[path])

    this.unhandled.push(`${method} ${path}`)
    return this.respond(route, 'mock: 모의하지 않은 요청', 501)
  }

  /** 메일 제안은 시험이 `mailData`를 채울 때만 있다. */
  private mail(route: Route, path: string, method: string, body: Record<string, unknown>) {
    if (method !== 'GET') {
      this.mailCalls.push({ call: `${method} ${path}`, body })
      return this.respond(route, null)
    }
    if (path === '/api/mail/status') return this.respond(route, this.mailData?.status ?? null)
    if (path === '/api/mail/rules') return this.respond(route, [])
    const state = new URL(route.request().url()).searchParams.get('state')
    return this.respond(route, this.mailData?.[state === 'applied' ? 'applied' : 'suggested'] ?? [])
  }

  private jobs(route: Route, path: string, method: string, body: Json): Promise<void> {
    if (path === '/api/jobs/usage') return this.respond(route, JOB_USE)
    if (path === '/api/jobs/model') return this.respond(route, { choice: 'auto', options: [{ id: 'claude:opus', label: 'Opus 5.5' }] })
    if (path === '/api/jobs/talk') {
      const id = this.id('job-')
      this.sessions.set(id, { id, title: '구직 대화', project: '', role: 'thread', events: [] })
      return this.respond(route, { session_id: id })
    }
    if (path === '/api/jobs') return this.respond(route, JOBS)
    const item = JOBS.applications.find((row) => path.startsWith(`/api/jobs/applications/${row.id}`))
    if (method === 'GET' && item) return this.respond(route, { ...item, events: JOB_EVENTS })
    this.jobCalls.push({ call: `${method} ${path}`, body })
    if (path === '/api/jobs/applications') return body.force ? this.respond(route, JOBS.applications[1]) : this.respond(route, JOBS.applications[5], 409)
    if (path.startsWith('/api/jobs/asks/')) return this.respond(route, '알겠어요')
    if (path === '/api/jobs/sync') return this.respond(route, [{ site: 'remember', state: 'ok', found: 3, added: ['파하넷'], changed: [], message: null }, JOBS.last_sync[0]])
    if (path.endsWith('/fill')) return this.respond(route, { filled: ['이름', '이메일'], left: ['지원 동기'], checks: 2 })
    return this.respond(route, item ?? null)
  }

  private converse(sessionId: string, text: string): void {
    const session = this.mustSession(sessionId)
    this.append(session, { type: 'user_message', text, queued: false })
    this.append(session, { type: 'turn_started' })
    const answer = this.reply(text)
    this.append(session, { type: 'text_delta', text: answer })
    this.append(session, { type: 'response_finished', stop: 'end_turn', usage: { input_tokens: 10, output_tokens: 20, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 } })
    this.append(session, { type: 'turn_finished', reason: 'completed' })
  }

  private ws(socket: WebSocketRoute): void {
    const url = new URL(socket.url())
    if (url.pathname !== '/ws/events') return // 캘린더·화면 소켓은 열어 두기만 한다.
    socket.send(JSON.stringify({ type: 'hello', server_version: 'mock' }))
    const id = url.searchParams.get('session')
    if (!id || !this.sessions.has(id)) return
    const last = Number(url.searchParams.get('last_seq') ?? 0)
    const session = this.mustSession(id)
    for (const { seq, event } of session.events) {
      if (seq > last) socket.send(JSON.stringify({ type: 'event', seq, at_ms: NOW - 20 * MIN, event }))
    }
    const set = this.sockets.get(id) ?? new Set()
    set.add(socket)
    this.sockets.set(id, set)
    socket.onMessage((message) => {
      const parsed = JSON.parse(String(message)) as { type?: string; nonce?: number }
      if (parsed.type === 'ping') socket.send(JSON.stringify({ type: 'pong', nonce: parsed.nonce }))
    })
    socket.onClose(() => set.delete(socket))
  }
}

const BRIEF = {
  now: NOW,
  reported_at: NOW - 190 * MIN,
  headline: '답해 주실 것이 1개 있고, 1개를 진행하고 있어요.',
  asks: [{ session: 'ask-1', project_name: '쇼핑몰 리뉴얼', title: '결제 화면 개편', question: '결제 화면을 main에 합칠까요?', options: ['합치기', '나중에'] }],
  confirms: [{ kind: 'mail', title: '사아증권 · 면접 일정', detail: '지원함 → 면접 2026-12-22 14:00', href: '#jobs' }],
  running: [{ session: 'run-1', project_name: '가계부', title: '예산 표 정리', activity: '파일 읽는 중', at: NOW - 4 * MIN }],
  coding: [
    { id: 'c-1', tool: 'claude', title: '가맹점 이름 보정', folder: 'agent', state: 'waiting', at: NOW - 6 * MIN },
    { id: 'c-2', tool: 'claude', title: '이력서 문구 다듬기', folder: 'resume', state: 'running', at: NOW - 12 * MIN },
  ],
  done: [{ session: 'done-1', project_name: '쇼핑몰 리뉴얼', title: '쿠폰 입력 오류 고치기', activity: null, at: NOW - 300 * MIN }],
  today: [
    { kind: 'calendar', title: '18:00 치과', detail: '일정', href: '#calendar' },
    { kind: 'jobs', title: '내일 마감 · 다라랩', detail: '아직 지원 전이에요', href: '#jobs' },
  ],
  notes: [
    { kind: 'ledger', title: '어제 42,300원', detail: '평소보다 4,300원 많아요 · 확인할 결제 1건', href: '#ledger' },
    { kind: 'tokens', title: 'Claude 주간 62% 사용', detail: '월요일 09:00에 다시 채워져요', href: '#tokens' },
  ],
  problems: [],
}

const BRIEF_REPORTS = [
  { date: '2026-12-14', at: NOW - 190 * MIN, headline: '답해 주실 것이 1개 있어요.', lines: ['답 필요: 결제 화면을 main에 합칠까요? (쇼핑몰 리뉴얼)', '18:00 치과'] },
  { date: '2026-12-13', at: NOW - 1630 * MIN, headline: '지금은 답하실 것도, 오늘 남은 일정도 없어요.', lines: [] },
]

function turnEvents(user: string, answer: string): AgentEvent[] {
  return [
    { type: 'user_message', text: user, queued: false },
    { type: 'turn_started' },
    { type: 'text_delta', text: answer },
    { type: 'response_finished', stop: 'end_turn', usage: { input_tokens: 10, output_tokens: 20, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 } },
    { type: 'turn_finished', reason: 'completed' },
  ]
}

/** 기본 시나리오: 기본 프로젝트 하나와 이름 있는 프로젝트 둘, 대화가 있는 스레드 하나. */
export function seedDefault(backend: Backend): void {
  const inbox = backend.addProject({ name: '받은 대화', is_default: true })
  const shop = backend.addProject({ name: '쇼핑몰 리뉴얼', color: '#9db4ff', last_title: '결제 화면 개편' })
  backend.addProject({ name: '가계부', color: '#8fd6a8', question: '이번 달 예산을 정할까요?' })
  backend.seedTurn(inbox.coordinator, '안녕, Peter', '안녕하세요! 무엇을 도와드릴까요?')
  backend.seedTurn(shop.coordinator, '결제 화면을 어떻게 바꿀까?', '**제안**입니다.\n\n1. 단계를 두 개로 줄입니다.\n2. 쿠폰 입력을 위로 올립니다.')
  const thread = backend.addThread(shop.id, '결제 화면 개편')
  backend.seedTurn(thread.id, '결제 화면 초안을 만들어줘', '초안을 만들었습니다. 변경 사항을 검토해 주세요.')
}
