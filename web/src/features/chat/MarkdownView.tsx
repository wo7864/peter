import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { enter } from '../../shared/ui/motion'
import { parseMarkdown, type Block, type Inline } from './markdown'

export function Markdown({ text }: { text: string }) {
  const blocks = parseMarkdown(text)
  const root = useRef<HTMLDivElement>(null)
  const shown = useRef<number | null>(null)
  // 답이 이어지며 문단이 하나씩 늘 때만 새 문단을 흐리게 시작한다. 글자와 종류가 바뀐 문단은 그대로 둔다.
  useLayoutEffect(() => {
    const before = shown.current
    shown.current = blocks.length
    if (before === null || blocks.length <= before || blocks.length - before > 2) return
    for (const block of [...(root.current?.children ?? [])].slice(before)) enter(block as HTMLElement, { opacity: 0 }, 'fast')
  }, [blocks.length])
  return (
    <div className="markdown" ref={root}>
      {blocks.map(renderBlock)}
    </div>
  )
}

/** 코드 블록. 마우스를 올리면 오른쪽 위에 복사 버튼이 뜬다. */
function CodeBlock({ text }: { text: string }) {
  const [copied, setCopied] = useState(false)
  const copy = () => {
    void navigator.clipboard.writeText(text).then(() => {
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1500)
    })
  }
  return (
    <div className="md-code">
      <pre>{text}</pre>
      <button type="button" className="md-copy" onClick={copy}>
        {copied ? '복사됨' : '복사'}
      </button>
    </div>
  )
}

function renderBlock(block: Block, key: number): ReactNode {
  switch (block.type) {
    case 'paragraph':
      return <p key={key}>{block.children.map(renderInline)}</p>
    case 'heading': {
      const Tag = `h${block.level + 2}` as 'h3' | 'h4' | 'h5'
      return <Tag key={key}>{block.children.map(renderInline)}</Tag>
    }
    case 'list': {
      const Tag = block.ordered ? 'ol' : 'ul'
      return (
        <Tag key={key} start={block.ordered && block.start !== 1 ? block.start : undefined}>
          {block.items.map((item, index) => (
            <li key={index}>
              {item.children.map(renderInline)}
              {item.blocks.length > 0 && <div className="md-sub">{item.blocks.map(renderBlock)}</div>}
            </li>
          ))}
        </Tag>
      )
    }
    case 'rule':
      return <hr key={key} />
    case 'quote':
      return <blockquote key={key}>{block.children.map(renderInline)}</blockquote>
    case 'code':
      return <CodeBlock key={key} text={block.text} />
    case 'table':
      return (
        <div key={key} className="md-table">
          <table>
            <thead>
              <tr>
                {block.header.map((cell, column) => (
                  <th key={column} style={{ textAlign: block.align[column] ?? undefined }}>
                    {cell.map(renderInline)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, index) => (
                <tr key={index}>
                  {row.map((cell, column) => (
                    <td key={column} style={{ textAlign: block.align[column] ?? undefined }}>
                      {cell.map(renderInline)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )
  }
}

function renderInline(node: Inline, key: number): ReactNode {
  switch (node.type) {
    case 'text':
      return node.text
    case 'code':
      return <code key={key}>{node.text}</code>
    case 'strong':
      return <strong key={key}>{node.children.map(renderInline)}</strong>
    case 'em':
      return <em key={key}>{node.children.map(renderInline)}</em>
    case 'link':
      // `file:`·`artifact:` 링크는 대화 화면이 오른쪽 패널에 연다(`openLocalLink`).
      return (
        <a key={key} href={node.href} target="_blank" rel="noreferrer noopener" data-local={/^(file|artifact):/.test(node.href) || undefined}>
          {node.children.map(renderInline)}
        </a>
      )
  }
}
