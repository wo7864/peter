import { useState } from 'react'
import { chartModel } from '../a2ui/catalog'
import { ChartView } from '../a2ui/ChartView'
import '../a2ui/a2ui.css'
import { dayLabel, money, versus, type SettlementReport } from './model'

/** 매일 자정에 남기는 하루 정산. 가장 최근 것은 펼쳐 보이고, 지난 것은 눌러서 연다. */
export function Settlements({ reports }: { reports: SettlementReport[] }) {
  const [openDate, setOpenDate] = useState<string | null>(null)
  const [latest, ...older] = reports
  if (!latest) return null
  return (
    <section className="settle" aria-label="하루 정산">
      <SettlementCard report={latest} />
      {older.length > 0 && (
        <ul className="settle-older">
          {older.map((report) => (
            <li key={report.date}>
              <button type="button" className="settle-older-head" aria-expanded={openDate === report.date} onClick={() => setOpenDate(openDate === report.date ? null : report.date)}>
                <span>{dayLabel(report.date)} 정산</span>
                <span>{report.count === 0 ? (report.facts.unread?.length ? '확인 필요' : '결제 없음') : money(report.spent)}</span>
              </button>
              {openDate === report.date && <SettlementCard report={report} bare />}
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

function SettlementCard({ report, bare = false }: { report: SettlementReport; bare?: boolean }) {
  const { facts } = report
  const day = versus(facts.spent, facts.average)
  const month = versus(facts.month_spent, facts.previous_month_spent)
  const top = Math.max(1, ...facts.categories.map((line) => Math.max(line.spent, 0)))
  return (
    <article className={bare ? 'settle-card bare' : 'settle-card'}>
      {!bare && (
        <header>
          <div>
            <span className="settle-kicker">하루 정산</span>
            <h2>{dayLabel(report.date)}</h2>
          </div>
          <div className="settle-sum">
            <strong>{facts.count === 0 ? (facts.unread?.length ? '확인 필요' : '결제 없음') : money(facts.spent)}</strong>
            {facts.count > 0 && <span>{facts.count}건</span>}
          </div>
        </header>
      )}
      <p className="settle-text">{report.analysis}</p>
      {report.charts && report.charts.length > 0 && (
        <div className="settle-charts">
          {report.charts.map((chart, index) => (
            <ChartView key={index} model={chartModel(chart)} title={chart.title} />
          ))}
        </div>
      )}
      <dl className="settle-compare">
        {facts.average !== null && (
          <div>
            <dt>하루 평균 {money(facts.average)}</dt>
            <dd>{day ?? '—'}</dd>
          </div>
        )}
        <div>
          <dt>이번 달 {facts.month_day}일까지 {money(facts.month_spent)}</dt>
          <dd>{month ? `지난달보다 ${month}` : '—'}</dd>
        </div>
      </dl>
      {facts.categories.length > 0 && (
        <ul className="settle-cats">
          {facts.categories.map((line) => (
            <li key={line.category ?? '(분류 없음)'}>
              <span>{line.category ?? '분류 없음'}</span>
              <span className="settle-bar" aria-hidden>
                <i style={{ width: `${Math.max(2, (Math.max(line.spent, 0) / top) * 100)}%` }} />
              </span>
              <span>{money(line.spent)}</span>
            </li>
          ))}
        </ul>
      )}
      {facts.notable.length > 0 && (
        <ul className="settle-notable">
          {facts.notable.map((item) => (
            <li key={item.id}>
              <span className="settle-notable-main">
                <b>{item.merchant || '(가맹점 미확인)'}</b>
                <i>{item.why.join(' · ')}</i>
              </span>
              <span>{item.amount < 0 ? '−' : ''}{money(Math.abs(item.amount))}</span>
            </li>
          ))}
        </ul>
      )}
      {report.source === 'plain' && <p className="settle-note">모델을 쓰지 못해 기본 문장으로 정리했어요.</p>}
    </article>
  )
}
