import { describe, expect, it } from 'vitest'
import { actionText, parseActionText, parseJsonValues, splitA2ui } from './extract'
import { arcPath, chartKindOf, chartModel, chartSlices, niceTicks, progressModel, stepsModel, tableModel, toneOf } from './catalog'
import { applyMessages, getPointer, resolve, setPointer, removePointer } from './protocol'

describe('splitA2ui', () => {
  it('글과 a2ui 블록을 나누고 JSONL을 읽는다', () => {
    const text = [
      '안내입니다.',
      '```a2ui',
      '{"version":"1.0","createSurface":{"surfaceId":"s1"}}',
      '{"version":"1.0","updateComponents":{"surfaceId":"s1","components":[{"id":"root","component":"Text","text":"Hi"}]}}',
      '```',
      '끝.',
    ].join('\n')
    const segments = splitA2ui(text)
    expect(segments.map((segment) => segment.type)).toEqual(['text', 'a2ui', 'text'])
    const block = segments[1]
    expect(block.type === 'a2ui' && block.messages.length).toBe(2)
  })

  it('스트리밍 중 닫히지 않은 블록은 다 받은 메시지까지만 꺼낸다', () => {
    const text = '```a2ui\n{"createSurface":{"surfaceId":"s"}}\n{"updateComponents":{"surf'
    const [block] = splitA2ui(text)
    expect(block).toMatchObject({ type: 'a2ui', complete: false, errors: [] })
    expect(block.type === 'a2ui' && block.messages).toHaveLength(1)
  })

  it('다른 코드 블록 안의 예시는 글로 둔다', () => {
    const text = '````md\n```a2ui\n{}\n```\n````'
    expect(splitA2ui(text).every((segment) => segment.type === 'text')).toBe(true)
  })

  it('여러 줄 객체와 배열도 읽는다', () => {
    const { values } = parseJsonValues('[{"a":1},{"b":"}"}]\n{\n  "c": 2\n}')
    expect(values).toEqual([[{ a: 1 }, { b: '}' }], { c: 2 }])
  })
})

describe('applyMessages', () => {
  it('화면을 만들고 컴포넌트·데이터를 갱신하고 지운다', () => {
    const set = applyMessages([
      { createSurface: { surfaceId: 's', dataModel: { user: { name: 'Ada' } } } },
      { updateComponents: { surfaceId: 's', components: [{ id: 'root', component: 'Text', text: { '@path': '/user/name' } }] } },
      { updateDataModel: { surfaceId: 's', path: '/user/age', value: 36 } },
      { updateDataModel: { surfaceId: 's', path: '/user/name', value: null } },
    ])
    const surface = set.surfaces.s
    expect(surface.components.root.component).toBe('Text')
    expect(surface.dataModel).toEqual({ user: { age: 36 } })
    expect(surface.dataRev).toBe(3)
    expect(applyMessages([{ deleteSurface: { surfaceId: 's' } }], set).surfaces.s).toBeUndefined()
  })

  it('없는 화면에 대한 갱신은 오류로 남긴다', () => {
    expect(applyMessages([{ updateComponents: { surfaceId: 'x', components: [] } }]).errors).toHaveLength(1)
  })
})

describe('resolve', () => {
  const data = { items: [{ name: 'a' }, { name: 'b' }], form: { email: 'x@y.io' } }
  it('@path와 0.9의 path, 목록 안 상대 경로를 푼다', () => {
    expect(resolve({ '@path': '/items/1/name' }, { data, base: '/' })).toBe('b')
    expect(resolve({ path: '/form/email' }, { data, base: '/' })).toBe('x@y.io')
    expect(resolve({ '@path': 'name' }, { data, base: '/items/0' })).toBe('a')
  })
  it('검사 함수와 formatString', () => {
    const scope = { data, base: '/' }
    expect(resolve({ '@call': 'email', args: { value: { '@path': '/form/email' } } }, scope)).toBe(true)
    expect(resolve({ '@call': 'required', args: { value: '' } }, scope)).toBe(false)
    expect(resolve({ call: 'formatString', args: { value: '이메일: ${/form/email}' } }, scope)).toBe('이메일: x@y.io')
  })
})

describe('JSON Pointer', () => {
  it('쓰고 지운다', () => {
    const data = setPointer({}, '/a/b', 1)
    expect(getPointer(data, '/a/b')).toBe(1)
    expect(removePointer(setPointer(data, '/a/c', 2), '/a/b')).toEqual({ a: { c: 2 } })
  })
})

describe('action 메시지', () => {
  it('요약과 JSON을 주고받는다', () => {
    const text = actionText('‘보내기’ 선택', { action: { name: 'submit' } })
    expect(parseActionText(text)).toEqual({ summary: '‘보내기’ 선택', message: { action: { name: 'submit' } } })
    expect(parseActionText('그냥 글')).toBeNull()
  })
})

describe('Peter 표시 컴포넌트 값 정리', () => {
  it('톤 별칭을 받고 모르는 값은 neutral', () => {
    expect([toneOf('ok'), toneOf('Warning'), toneOf('error'), toneOf('info'), toneOf('???'), toneOf(undefined)]).toEqual([
      'ok',
      'wait',
      'err',
      'run',
      'neutral',
      'neutral',
    ])
  })

  it('진행 막대는 범위를 맞추고 정수 합계일 때만 칸으로 나눈다', () => {
    expect(progressModel(3, 8, true)).toMatchObject({ value: 3, total: 8, percent: 37.5, segments: [true, true, true, false, false, false, false, false] })
    expect(progressModel(12, 8, false)).toMatchObject({ value: 8, percent: 100, segments: null })
    expect(progressModel('x', 0, true)).toMatchObject({ value: 0, total: 100, segments: Array(40).fill(false) })
    expect(progressModel(1, 2.5, true).segments).toBeNull()
  })

  it('표는 배열 행과 객체 행을 모두 읽고 칸 수를 맞춘다', () => {
    expect(tableModel(['시각', '결과'], [['10:00', '롤백'], ['10:05']])).toEqual({
      head: ['시각', '결과'],
      body: [
        ['10:00', '롤백'],
        ['10:05', ''],
      ],
    })
    expect(tableModel([{ key: 'at', label: '시각' }, { key: 'ok', label: '성공' }], [{ at: '10:00', ok: true }])).toEqual({
      head: ['시각', '성공'],
      body: [['10:00', 'true']],
    })
    expect(tableModel(undefined, 'x')).toEqual({ head: [], body: [] })
  })

  it('단계 목록은 글자와 객체를 모두 받는다', () => {
    expect(stepsModel(['a', { title: 'b', detail: 'c', done: true }, { text: 'd' }])).toEqual([
      { title: 'a', detail: '', done: false },
      { title: 'b', detail: 'c', done: true },
      { title: 'd', detail: '', done: false },
    ])
    expect(stepsModel(null)).toEqual([])
  })

  it('새 컴포넌트를 담은 화면을 만든다', () => {
    const set = applyMessages([
      { createSurface: { surfaceId: 'r' } },
      {
        updateComponents: {
          surfaceId: 'r',
          components: [
            { id: 'root', component: 'Callout', tone: 'warn', title: '멈춤', children: ['s'] },
            { id: 's', component: 'Stat', label: '레벨', value: { '@path': '/lv' } },
          ],
        },
      },
      { updateDataModel: { surfaceId: 'r', path: '/lv', value: 829 } },
    ])
    const surface = set.surfaces.r
    expect(surface.components.root.component).toBe('Callout')
    expect(resolve(surface.components.s.value, { data: surface.dataModel, base: '/' })).toBe(829)
  })
})

describe('차트 모델', () => {
  it('종류 별칭과 stacked 옵션을 읽는다', () => {
    expect(chartKindOf('Doughnut')).toBe('donut')
    expect(chartKindOf('stacked-bar')).toBe('stacked')
    expect(chartKindOf('bar', true)).toBe('stacked')
    expect(chartKindOf('모름')).toBe('bar')
  })

  it('파이는 첫 계열을 비중으로 바꾸고 8개를 넘으면 기타로 묶는다', () => {
    const model = chartModel({ type: 'pie', labels: ['a', 'b', 'c'], series: [{ name: '지출', values: [30, 0, '70'] }] })
    expect(chartSlices(model).map((slice) => [slice.label, slice.percent])).toEqual([['a', 30], ['c', 70]])
    const many = chartModel({ type: 'donut', labels: 'abcdefghij'.split(''), series: [{ name: '', values: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] }] })
    const slices = chartSlices(many)
    expect(slices).toHaveLength(8)
    expect(slices[7]).toMatchObject({ label: '기타', value: 1 + 2 + 3 })
  })

  it('눈금은 최대값을 덮고, 호는 한 바퀴를 넘지 않는다', () => {
    const ticks = niceTicks(87_000)
    expect(ticks[0]).toBe(0)
    expect(ticks[ticks.length - 1]).toBeGreaterThanOrEqual(87_000)
    expect(niceTicks(0)).toEqual([0, 1])
    expect(arcPath(80, 80, 78, 48, 0, 1)).toContain('Z')
  })
})
