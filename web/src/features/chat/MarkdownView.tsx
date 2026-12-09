import type { ReactNode } from 'react'
import { parseMarkdown, type Block, type Inline } from './markdown'

export function Markdown({ text }: { text: string }) {
  return <div className="markdown">{parseMarkdown(text).map(renderBlock)}</div>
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
        <Tag key={key}>
          {block.items.map((item, index) => (
            <li key={index}>{item.map(renderInline)}</li>
          ))}
        </Tag>
      )
    }
    case 'quote':
      return <blockquote key={key}>{block.children.map(renderInline)}</blockquote>
    case 'code':
      return <pre key={key}>{block.text}</pre>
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
