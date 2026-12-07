import { describe, expect, it } from 'vitest'
import { actionText, parseActionText, parseJsonValues, splitA2ui } from './extract'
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
