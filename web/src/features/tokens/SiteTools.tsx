import { usePolled } from '../../shared/api/usePolled'
import { man, type Range } from './model'

/** 서버 `GET /api/jobs/usage`의 한 줄. */
interface SiteUse {
  site: string
  action: string
  calls: number
  cached: number
  errors: number
  tokens: number
  raw_tokens: number
}

const ACTION: Record<string, string> = { search: '검색', detail: '공고 읽기', sync: '지원 현황' }
const DAYS: Record<Range, number> = { today: 1, '7d': 7, '30d': 30 }

/** 구직 사이트 도구가 모델에 돌려준 글의 크기. 쓴 적이 없으면 보이지 않는다. */
export function SiteTools({ range }: { range: Range }) {
  const { data } = usePolled<SiteUse[]>(`/api/jobs/usage?days=${DAYS[range]}`, { intervalMs: 5 * 60_000 })
  if (!data || data.length === 0) return null
  return (
    <section className="tk-sec">
      <h2>
        구직 사이트 도구<span>추정 토큰</span>
      </h2>
      <table className="tk-table tk-still">
        <thead>
          <tr>
            <th>사이트</th>
            <th className="tk-left">하는 일</th>
            <th>호출</th>
            <th className="tk-hide-p">저장된 것으로 답함</th>
            <th>사이트 원문</th>
            <th>모델에 준 글</th>
          </tr>
        </thead>
        <tbody>
          {data.map((row) => (
            <tr key={`${row.site}:${row.action}`}>
              <td>{row.site}</td>
              <td className="tk-left tk-muted">{ACTION[row.action] ?? row.action}</td>
              <td>
                {row.calls}
                {row.errors > 0 && <span className="tk-warn"> · 실패 {row.errors}</span>}
              </td>
              <td className="tk-hide-p">{row.cached || <span className="tk-muted">0</span>}</td>
              <td className="tk-muted">{row.raw_tokens > 0 ? man(row.raw_tokens) : '—'}</td>
              <td>{row.tokens > 0 ? man(row.tokens) : '0'}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  )
}
