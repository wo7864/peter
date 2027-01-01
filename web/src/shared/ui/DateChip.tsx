const WEEKDAYS = ['일', '월', '화', '수', '목', '금', '토']

function dateLabel(value: string) {
  const [y, m, d] = value.split('-').map(Number)
  if (!y || !m || !d) return '날짜'
  const day = new Date(y, m - 1, d)
  const year = y === new Date().getFullYear() ? '' : `${y}년 `
  return `${year}${m}월 ${d}일 (${WEEKDAYS[day.getDay()]})`
}

function timeLabel(value: string) {
  const [h, min] = value.split(':').map(Number)
  if (Number.isNaN(h) || Number.isNaN(min)) return '시각'
  return `${h < 12 ? '오전' : '오후'} ${h % 12 || 12}:${String(min).padStart(2, '0')}`
}

/**
 * 날짜·시각 칩. 브라우저 기본 칸 대신 "12월 15일 (화)", "오후 2:00"처럼 보이고,
 * 누르면 기기의 날짜·시각 고르기가 열린다(투명한 기본 입력칸을 칩 위에 덮는다).
 */
export function DateChip({ type, value, onChange, label }: { type: 'date' | 'time'; value: string; onChange: (value: string) => void; label: string }) {
  return (
    <span className="date-chip">
      <span aria-hidden="true">{type === 'date' ? dateLabel(value) : timeLabel(value)}</span>
      <input
        type={type}
        value={value}
        aria-label={label}
        onClick={(event) => {
          try {
            event.currentTarget.showPicker?.()
          } catch {
            // 이미 열렸거나 지원하지 않으면 그대로 입력받는다.
          }
        }}
        onChange={(event) => event.target.value && onChange(event.target.value)}
      />
    </span>
  )
}

/** `YYYY-MM-DDTHH:mm` 값을 날짜 칩과 시각 칩 둘로 나눠 고른다. */
export function DateTimeChips({ value, onChange, label }: { value: string; onChange: (value: string) => void; label: string }) {
  const [day = '', time = ''] = value.split('T')
  return (
    <span className="date-chips">
      <DateChip type="date" value={day} label={`${label} 날짜`} onChange={(next) => onChange(`${next}T${time || '09:00'}`)} />
      <DateChip type="time" value={time.slice(0, 5)} label={`${label} 시각`} onChange={(next) => onChange(`${day}T${next}`)} />
    </span>
  )
}
