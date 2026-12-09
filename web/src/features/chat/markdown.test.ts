import { describe, expect, it } from 'vitest'
import { parseInline, parseMarkdown } from './markdown'

describe('parseMarkdown', () => {
  it('splits headings, lists, quotes, code fences and paragraphs', () => {
    const blocks = parseMarkdown(
      '## 오늘 메일\n오늘 받은 메일은 **1통**입니다.\n둘째 줄\n\n- 첫째\n- 둘째\n1. 하나\n> 인용\n```\nlet x = 1\n```',
    )
    expect(blocks.map((block) => block.type)).toEqual(['heading', 'paragraph', 'list', 'list', 'quote', 'code'])
    expect(blocks[1]).toEqual({
      type: 'paragraph',
      children: [
        { type: 'text', text: '오늘 받은 메일은 ' },
        { type: 'strong', children: [{ type: 'text', text: '1통' }] },
        { type: 'text', text: '입니다.\n둘째 줄' },
      ],
    })
    expect(blocks[2]).toMatchObject({ ordered: false, items: [[{ text: '첫째' }], [{ text: '둘째' }]] })
    expect(blocks[3]).toMatchObject({ ordered: true })
    expect(blocks[5]).toEqual({ type: 'code', text: 'let x = 1' })
  })

  it('reads a pipe table with alignment, even right after a paragraph', () => {
    const blocks = parseMarkdown('비교:\n| 이름 | 값 |\n|:---|---:|\n| a \\| b | **1** |\n| c |\n\n끝')
    expect(blocks.map((block) => block.type)).toEqual(['paragraph', 'table', 'paragraph'])
    expect(blocks[1]).toEqual({
      type: 'table',
      align: ['left', 'right'],
      header: [[{ type: 'text', text: '이름' }], [{ type: 'text', text: '값' }]],
      rows: [
        [[{ type: 'text', text: 'a | b' }], [{ type: 'strong', children: [{ type: 'text', text: '1' }] }]],
        [[{ type: 'text', text: 'c' }], []],
      ],
    })
  })
})

describe('parseInline', () => {
  it('handles code, emphasis and safe links', () => {
    expect(parseInline('`a*b*` *기울임* [링크](https://example.com) [나쁨](javascript:alert(1))')).toEqual([
      { type: 'code', text: 'a*b*' },
      { type: 'text', text: ' ' },
      { type: 'em', children: [{ type: 'text', text: '기울임' }] },
      { type: 'text', text: ' ' },
      { type: 'link', href: 'https://example.com', children: [{ type: 'text', text: '링크' }] },
      { type: 'text', text: ' [나쁨](javascript:alert(1))' },
    ])
  })

  it('keeps local file and artifact links', () => {
    expect(parseInline('[게임](file:///C:/work/index.html) · [보고서](artifact:a1-b2)')).toEqual([
      { type: 'link', href: 'file:///C:/work/index.html', children: [{ type: 'text', text: '게임' }] },
      { type: 'text', text: ' · ' },
      { type: 'link', href: 'artifact:a1-b2', children: [{ type: 'text', text: '보고서' }] },
    ])
  })

  it('leaves unclosed markers from a streaming answer as text', () => {
    expect(parseInline('**진행 중')).toEqual([{ type: 'text', text: '**진행 중' }])
  })
})
