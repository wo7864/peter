// 토큰 화면 시험용 집계. 승인된 시안(docs/mockups/token-dashboard)의 숫자를 그대로 옮겼다.
import type { TokenReport } from '../src/features/tokens/model'

const per = (turns: number, prompt: number, output: number) => ({ turns, avg_prompt: prompt, avg_output: output })
const base = { cost: null, retry_calls: 0, failover_calls: 0, error_calls: 0, cache_write: 0 }

function role(
  name: string,
  turns: number,
  prompt: number,
  cacheShare: number,
  output: number,
  share: number,
  fresh: [number, number],
  resumed: [number, number],
  sections: Record<string, number>,
) {
  const cache_read = Math.round(prompt * cacheShare)
  return {
    role: name,
    turns,
    calls: turns,
    prompt,
    fresh: prompt - cache_read,
    cache_read,
    output,
    ...base,
    latency_p50: 18.9,
    latency_p95: 27.4,
    share,
    fresh_turns: fresh[0] ? per(fresh[0], fresh[1], 3_000) : per(0, 0, 0),
    resumed_turns: resumed[0] ? per(resumed[0], resumed[1], 4_000) : per(0, 0, 0),
    sections,
  }
}

const days = ['12/08', '12/09', '12/10', '12/11', '12/12', '12/13', '12/14']
const daily = [
  [0.9, 0.6, 0.3, 0.4, 0.1],
  [1.2, 0.5, 0.2, 0.3, 0.1],
  [0.8, 0.7, 0.3, 0.2, 0.1],
  [2.1, 0.4, 0.2, 0.3, 0.1],
  [2.6, 0.3, 0.1, 0.2, 0.1],
  [1.9, 0.4, 0.2, 0.1, 0.1],
  [3.6, 0.8, 0.1, 0.2, 0.1],
]
const names = ['ledger', 'thread', 'coordinator', 'game_zone', 'scheduled']

export const TOKEN_REPORT: TokenReport = {
  range: '7d',
  // 화면의 "3분 전"이 고정되도록 NOW(2026-12-14 03:00 UTC)보다 3분 앞.
  generated_at_ms: Date.UTC(2026, 11, 14, 2, 57, 0),
  from_ms: Date.UTC(2026, 11, 7, 15, 0, 0),
  to_ms: Date.UTC(2026, 11, 14, 3, 0, 0),
  bucket: 'day',
  link: 'https://cloud.langfuse.com',
  corrected: 0,
  totals: {
    turns: 142,
    calls: 151,
    prompt: 18_400_000,
    fresh: 4_784_000,
    cache_read: 13_616_000,
    cache_write: 0,
    output: 486_000,
    cost: null,
    retry_calls: 0,
    failover_calls: 0,
    error_calls: 0,
    latency_p50: 18.9,
    latency_p95: 27.4,
  },
  roles: [
    role('ledger', 96, 13_100_000, 0.76, 360_000, 0.71, [10, 26_000], [86, 118_000], { instructions: 1, history: 96, tool_results: 2, message: 1 }),
    role('thread', 21, 3_400_000, 0.75, 70_000, 0.18, [8, 41_000], [13, 92_000], { instructions: 1, memory: 1, history: 2, tool_results: 95, message: 1 }),
    role('coordinator', 18, 1_100_000, 0.6, 30_000, 0.06, [18, 69_000], [0, 0], { instructions: 15, memory: 4, history: 78, tool_results: 1, message: 2 }),
    role('game_zone', 12, 900_000, 0.58, 20_000, 0.05, [4, 50_000], [8, 98_000], { instructions: 8, memory: 10, history: 52, tool_results: 26, message: 4 }),
    role('scheduled', 9, 400_000, 0.12, 6_000, 0.02, [9, 24_000], [0, 0], { instructions: 30, history: 10, tool_results: 40, message: 20 }),
  ],
  models: [
    { model: 'gemini-4-hydrogen-medium', turns: 100, calls: 105, prompt: 14_200_000, fresh: 3_400_000, cache_read: 10_800_000, cache_write: 0, output: 300_000, ...base, latency_p50: 18.7, latency_p95: 28.1 },
    { model: 'gemini-4-neon-medium', turns: 20, calls: 21, prompt: 2_900_000, fresh: 700_000, cache_read: 2_200_000, cache_write: 0, output: 100_000, ...base, latency_p50: 19.6, latency_p95: 23.4 },
    { model: 'claude-opus-5-5', turns: 18, calls: 20, prompt: 1_200_000, fresh: 600_000, cache_read: 600_000, cache_write: 0, output: 80_000, ...base, latency_p50: 14.2, latency_p95: 31.0 },
    { model: 'claude-sonnet-5-5', turns: 4, calls: 5, prompt: 100_000, fresh: 50_000, cache_read: 50_000, cache_write: 0, output: 6_000, ...base, latency_p50: 6.1, latency_p95: 9.0 },
  ],
  daily: daily.map((values, index) => ({
    key: `2026-12-${String(8 + index).padStart(2, '0')}`,
    label: days[index],
    by_role: Object.fromEntries(values.map((value, slot) => [names[slot], Math.round(value * 1_000_000)])),
  })),
  insights: [
    {
      tone: 'wait',
      text: '가계부 대화의 이어 하는 턴이 평균 11.8만 토큰을 읽습니다',
      detail: '새로 시작한 턴(2.6만)의 4.5배, 그중 90%는 캐시. 전체 입력의 71%가 가계부 대화입니다',
      ask: '가계부 대화의 이어 하는 턴이 왜 이렇게 커졌는지, 어떻게 줄일지 알려줘',
    },
    { tone: 'wait', text: '스레드 프롬프트의 95%가 도구 결과입니다', detail: '이 기간 평균. 그 앞 기간은 61%', ask: '스레드 프롬프트에서 도구 결과가 왜 이렇게 큰지, 줄일 방법을 알려줘' },
    { tone: 'ok', text: '재시도·페일오버·오류 없음', detail: null, ask: null },
  ],
}
