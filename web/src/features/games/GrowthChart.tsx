import { useEffect, useRef, useState } from 'react'
import type { Milestone } from '../../shared/types/Milestone'
import { axisTicks, plateauSpan, type ChartPoint } from './model'

const HEIGHT = 190
const PAD_LEFT = 34
const PAD_RIGHT = 14
const PAD_TOP = 18
const PAD_BOTTOM = 24

const KIND_LABEL = { boss: '보스 격파', heal: '자기개선 롤백', normal: '일반 진행' } as const

/** 컨테이너 너비를 그대로 viewBox로 써서 글자 크기가 화면 폭에 따라 줄지 않게 한다. */
function useWidth(): [React.RefObject<HTMLDivElement | null>, number] {
  const ref = useRef<HTMLDivElement | null>(null)
  const [width, setWidth] = useState(640)
  useEffect(() => {
    const node = ref.current
    if (!node) return
    const measure = () => setWidth(Math.max(260, Math.round(node.clientWidth)))
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(node)
    return () => observer.disconnect()
  }, [])
  return [ref, width]
}

/** 판마다 레벨을 이은 곡선. 점은 보스 격파(초록)·자기개선 롤백(빨강)·일반(회색)이고, 누르면 아래 기록이 그 판으로 이동한다. */
export function GrowthChart({
  points,
  selectedRun,
  onPick,
}: {
  points: ChartPoint[]
  selectedRun: number | null
  onPick: (run: number) => void
}) {
  const [ref, width] = useWidth()
  if (points.length === 0) {
    return <p className="gz-empty">끝난 판이 아직 없어서 곡선을 그릴 수 없습니다. 에이전트가 판을 마치고 진행 기록에 남기면 여기에 나타납니다.</p>
  }

  const ticks = axisTicks(Math.max(...points.map((point) => point.level)))
  const top = ticks[ticks.length - 1]
  const plotW = width - PAD_LEFT - PAD_RIGHT
  const plotH = HEIGHT - PAD_TOP - PAD_BOTTOM
  const x = (index: number) => PAD_LEFT + (points.length === 1 ? plotW / 2 : (index * plotW) / (points.length - 1))
  const y = (level: number) => PAD_TOP + plotH - (level / top) * plotH
  const plateau = plateauSpan(points)
  const labelEvery = Math.max(1, Math.ceil(points.length / Math.max(2, Math.floor(plotW / 56))))
  const fmt = (value: number) => (value >= 10_000 ? `${value / 1000}k` : value.toLocaleString('ko-KR'))

  return (
    <div ref={ref} className="gz-chart">
      <svg viewBox={`0 0 ${width} ${HEIGHT}`} width={width} height={HEIGHT} role="group" aria-label="판별 레벨 성장 곡선">
        {ticks.map((tick) => (
          <g key={tick}>
            <line x1={PAD_LEFT} x2={width - PAD_RIGHT} y1={y(tick)} y2={y(tick)} className="gz-grid" />
            <text x={PAD_LEFT - 6} y={y(tick) + 3} textAnchor="end">
              {fmt(tick)}
            </text>
          </g>
        ))}
        {plateau && (
          <g>
            <rect
              x={x(plateau[0]) - 8}
              y={PAD_TOP - 4}
              width={x(plateau[1]) - x(plateau[0]) + 16}
              height={plotH + 8}
              rx={6}
              className="gz-plateau"
            />
            <text x={x(plateau[0]) - 4} y={PAD_TOP + 8} className="gz-plateau-label">
              정체
            </text>
          </g>
        )}
        <polyline className="gz-line" points={points.map((point, index) => `${x(index)},${y(point.level)}`).join(' ')} />
        {points.map((point, index) => {
          const selected = point.run === selectedRun
          const radius = selected ? 6 : point.kind === 'normal' ? 3 : 4.5
          return (
            <g
              key={point.run}
              className="gz-marker"
              data-kind={point.kind}
              data-selected={selected}
              role="button"
              tabIndex={0}
              aria-label={`${point.run}판 레벨 ${point.level.toLocaleString('ko-KR')} · ${KIND_LABEL[point.kind]}`}
              onClick={() => onPick(point.run)}
              onKeyDown={(event) => {
                if (event.key === 'Enter' || event.key === ' ') {
                  event.preventDefault()
                  onPick(point.run)
                }
              }}
            >
              <circle cx={x(index)} cy={y(point.level)} r={15} className="gz-hit" />
              <circle cx={x(index)} cy={y(point.level)} r={radius} className="gz-dot" />
              <title>{`${point.run}판 · Lv ${point.level.toLocaleString('ko-KR')} · ${KIND_LABEL[point.kind]}`}</title>
            </g>
          )
        })}
        {points.map((point, index) =>
          index % labelEvery === 0 || index === points.length - 1 ? (
            <text key={point.run} x={x(index)} y={HEIGHT - 6} textAnchor="middle">
              {point.run}판
            </text>
          ) : null,
        )}
      </svg>
      <div className="gz-legend">
        <span data-kind="boss">보스 격파</span>
        <span data-kind="heal">자기개선 롤백</span>
        <span data-kind="normal">일반 진행</span>
        <span className="gz-legend-hint">점을 누르면 아래 기록이 그 판으로 이동</span>
      </div>
    </div>
  )
}

/** 엔딩까지의 단계를 칸으로 나눈 막대와 다음 목표 한 줄. */
export function EndingProgress({
  milestones,
  done,
  flags,
  next,
}: {
  milestones: Milestone[]
  done: number
  flags: boolean[]
  next: Milestone | null
}) {
  if (milestones.length === 0) return null
  return (
    <div className="gz-ending">
      <div className="gz-segbar" role="progressbar" aria-valuenow={done} aria-valuemax={milestones.length} aria-label="엔딩까지">
        {milestones.map((milestone, index) => (
          <i key={milestone.title} data-on={flags[index]} title={`${milestone.title} · ${milestone.detail}`} />
        ))}
      </div>
      <p className="gz-ending-line">
        <b>
          보스 {done} / {milestones.length}
        </b>
        {next ? (
          <span>
            {' '}
            · 다음 {next.title} <span className="gz-dim">{next.detail}</span>
          </span>
        ) : (
          <span> · 모든 단계를 마쳤습니다</span>
        )}
      </p>
    </div>
  )
}
