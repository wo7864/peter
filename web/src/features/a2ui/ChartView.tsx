// A2UI Chart: bar·stacked·line·area는 직교 좌표, pie·donut은 조각. 값은 SVG에 직접 그린다(외부 라이브러리 없음).
// 마우스를 올리거나 손가락으로 누르면 그 칸의 값을 그래프 위 줄에 보인다(작은 툴팁 대신 — 휴대폰에서 손가락에 가려지지 않게).
import { useState } from 'react'
import { arcPath, chartSlices, compactNumber, niceTicks, type ChartModel } from './catalog'

const COLORS = ['var(--accent)', '#f59e0b', '#10b981', '#ef4444', '#8b5cf6', '#06b6d4', '#ec4899', '#84cc16']
const color = (i: number) => COLORS[i % COLORS.length]

const W = 320
const H = 176
const PAD = { left: 34, right: 8, top: 8, bottom: 20 }

function fmt(value: number, unit: string): string {
  return `${Math.round(value * 100) / 100 === value ? value.toLocaleString('ko') : value.toLocaleString('ko', { maximumFractionDigits: 2 })}${unit}`
}

function clip(text: string, max: number): string {
  const chars = [...text]
  return chars.length > max ? `${chars.slice(0, max - 1).join('')}…` : text
}

export function ChartView({ model, title, aria }: { model: ChartModel; title: string; aria?: string }) {
  const round = model.kind === 'pie' || model.kind === 'donut'
  return (
    <figure className="a2ui-chart" aria-label={aria ?? title}>
      {title && <figcaption>{title}</figcaption>}
      {round ? <RoundChart model={model} /> : <CartesianChart model={model} />}
    </figure>
  )
}

function Readout({ children }: { children?: React.ReactNode }) {
  return <div className="a2ui-chart-readout" aria-live="polite">{children}</div>
}

function CartesianChart({ model }: { model: ChartModel }) {
  const { kind, labels, series, unit } = model
  const [active, setActive] = useState<number | null>(null)
  const stacked = kind === 'stacked'
  const count = Math.max(labels.length, ...series.map((item) => item.values.length), 1)
  const totals = Array.from({ length: count }, (_, i) => series.reduce((sum, item) => sum + (item.values[i] ?? 0), 0))
  const peak = stacked ? Math.max(...totals, 0) : Math.max(...series.flatMap((item) => item.values), 0)
  const ticks = niceTicks(peak)
  const top = ticks[ticks.length - 1] || 1
  const plotW = W - PAD.left - PAD.right
  const plotH = H - PAD.top - PAD.bottom
  const base = PAD.top + plotH
  const slot = plotW / count
  const y = (value: number) => base - (value / top) * plotH
  const cx = (i: number) => PAD.left + slot * (i + 0.5)
  // 라벨이 많으면 건너뛰며 보인다(좁은 화면에서도 겹치지 않게).
  const every = Math.max(1, Math.ceil(count / 7))
  const barW = stacked ? slot * 0.56 : (slot * 0.68) / Math.max(series.length, 1)
  const showDots = kind === 'line' && count <= 14

  const pick = (i: number | null) => setActive(i)

  return (
    <>
      <Readout>
        {active !== null && (
          <>
            <b>{labels[active] ?? active + 1}</b>
            {series.map((item, s) => (
              <span key={s}>
                <i style={{ background: color(s) }} />
                {item.name && `${item.name} `}
                {fmt(item.values[active] ?? 0, unit)}
              </span>
            ))}
            {stacked && series.length > 1 && <span className="a2ui-chart-total">합계 {fmt(totals[active], unit)}</span>}
          </>
        )}
      </Readout>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" onPointerLeave={(event) => event.pointerType === 'mouse' && pick(null)}>
        {ticks.map((tick) => (
          <g key={tick}>
            <line x1={PAD.left} x2={W - PAD.right} y1={y(tick)} y2={y(tick)} stroke="var(--border)" strokeDasharray={tick === 0 ? undefined : '2 3'} />
            <text x={PAD.left - 5} y={y(tick) + 3} textAnchor="end" fontSize={9} fill="var(--muted)">
              {compactNumber(tick)}
            </text>
          </g>
        ))}
        {active !== null && <rect x={PAD.left + slot * active} y={PAD.top} width={slot} height={plotH} fill="var(--text)" opacity={0.06} rx={3} />}
        {kind === 'bar' &&
          series.map((item, s) =>
            item.values.map((value, i) => (
              <rect key={`${s}-${i}`} x={PAD.left + slot * i + (slot - barW * series.length) / 2 + s * barW} y={y(value)} width={Math.max(barW - 1, 1)} height={base - y(value)} rx={2} fill={color(s)} />
            )),
          )}
        {stacked &&
          Array.from({ length: count }, (_, i) => {
            let acc = 0
            return series.map((item, s) => {
              const value = item.values[i] ?? 0
              const rect = <rect key={`${s}-${i}`} x={cx(i) - barW / 2} y={y(acc + value)} width={barW} height={Math.max(y(acc) - y(acc + value), 0)} fill={color(s)} />
              acc += value
              return rect
            })
          })}
        {(kind === 'line' || kind === 'area') &&
          series.map((item, s) => {
            const points = item.values.map((value, i) => `${cx(i)},${y(value)}`)
            return (
              <g key={s}>
                {kind === 'area' && item.values.length > 1 && (
                  <polygon points={`${cx(0)},${base} ${points.join(' ')} ${cx(item.values.length - 1)},${base}`} fill={color(s)} opacity={0.14} />
                )}
                <polyline fill="none" stroke={color(s)} strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" points={points.join(' ')} />
                {(showDots || active !== null) &&
                  item.values.map((value, i) =>
                    showDots || i === active ? <circle key={i} cx={cx(i)} cy={y(value)} r={i === active ? 4 : 2.5} fill={color(s)} stroke="var(--panel)" strokeWidth={1.5} /> : null,
                  )}
              </g>
            )
          })}
        {labels.map((label, i) =>
          i % every === 0 ? (
            <text key={i} x={cx(i)} y={H - 6} textAnchor="middle" fontSize={9} fill={i === active ? 'var(--text)' : 'var(--muted)'}>
              {clip(label, 6)}
            </text>
          ) : null,
        )}
        {/* 칸마다 투명한 터치 영역: 마우스 올림·손가락 누름 모두 받는다. */}
        {Array.from({ length: count }, (_, i) => (
          <rect
            key={i}
            x={PAD.left + slot * i}
            y={PAD.top}
            width={slot}
            height={plotH + PAD.bottom}
            fill="transparent"
            style={{ touchAction: 'pan-y' }}
            onPointerEnter={() => pick(i)}
            onPointerDown={() => pick(i)}
          />
        ))}
      </svg>
      {series.length > 1 && (
        <div className="a2ui-legend">
          {series.map((item, s) => (
            <span key={s}>
              <i style={{ background: color(s) }} />
              {item.name}
            </span>
          ))}
        </div>
      )}
    </>
  )
}

function RoundChart({ model }: { model: ChartModel }) {
  const slices = chartSlices(model)
  const [active, setActive] = useState<number | null>(null)
  const total = slices.reduce((sum, slice) => sum + slice.value, 0)
  const donut = model.kind === 'donut'
  const size = 160
  const c = size / 2
  const outer = c - 2
  const inner = donut ? outer * 0.62 : 0
  let acc = 0
  const shown = active !== null ? slices[active] : null
  if (!slices.length) return <div className="a2ui-chart-empty">표시할 값이 없어요</div>
  return (
    <div className="a2ui-chart-round">
      <svg viewBox={`0 0 ${size} ${size}`} role="img" onPointerLeave={(event) => event.pointerType === 'mouse' && setActive(null)}>
        {slices.map((slice, i) => {
          const from = acc / total
          acc += slice.value
          const to = acc / total
          const dim = active !== null && active !== i
          return (
            <path
              key={i}
              d={arcPath(c, c, outer, inner, from, to)}
              fill={color(i)}
              stroke="var(--panel)"
              strokeWidth={slices.length > 1 ? 1.5 : 0}
              opacity={dim ? 0.35 : 1}
              style={{ touchAction: 'pan-y', transition: 'opacity 120ms' }}
              onPointerEnter={() => setActive(i)}
              onPointerDown={() => setActive(i)}
            />
          )
        })}
        {donut && (
          <g textAnchor="middle" pointerEvents="none">
            <text x={c} y={c - 2} fontSize={shown ? 15 : 13} fontWeight={600} fill="var(--text)">
              {shown ? `${Math.round(shown.percent * 10) / 10}%` : compactNumber(total)}
            </text>
            <text x={c} y={c + 14} fontSize={9} fill="var(--muted)">
              {shown ? clip(shown.label, 8) : `합계${model.unit}`}
            </text>
          </g>
        )}
      </svg>
      <ul className="a2ui-chart-slices">
        {slices.map((slice, i) => (
          <li key={i} className={active === i ? 'active' : undefined} onPointerEnter={() => setActive(i)} onPointerDown={() => setActive(i)}>
            <i style={{ background: color(i) }} />
            <span className="name">{slice.label}</span>
            <span className="val">{fmt(slice.value, model.unit)}</span>
            <span className="pct">{Math.round(slice.percent * 10) / 10}%</span>
          </li>
        ))}
      </ul>
    </div>
  )
}
