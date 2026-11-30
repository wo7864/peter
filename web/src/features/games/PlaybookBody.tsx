import { Markdown } from '../chat/MarkdownView'

type Segment = { type: 'text'; text: string } | { type: 'table'; rows: string[][] }

/** 마크다운을 표(`|`로 시작하는 줄 묶음)와 나머지로 나눈다. 플레이북에는 표가 많다. */
function splitTables(text: string): Segment[] {
  const segments: Segment[] = []
  let buffer: string[] = []
  let table: string[] = []
  const flushText = () => {
    if (buffer.some((line) => line.trim())) segments.push({ type: 'text', text: buffer.join('\n') })
    buffer = []
  }
  const flushTable = () => {
    const rows = table
      .filter((line) => !/^\|[\s|:-]+\|?$/.test(line.trim()))
      .map((line) =>
        line
          .trim()
          .replace(/^\|/, '')
          .replace(/\|$/, '')
          .split('|')
          .map((cell) => cell.trim()),
      )
    if (rows.length) segments.push({ type: 'table', rows })
    table = []
  }
  for (const line of text.split(/\r?\n/)) {
    if (line.trim().startsWith('|')) {
      if (!table.length) flushText()
      table.push(line)
    } else {
      if (table.length) flushTable()
      buffer.push(line)
    }
  }
  if (table.length) flushTable()
  flushText()
  return segments
}

/** 표 칸의 `**굵게**`, `` `코드` `` 표시만 걷어 낸다. */
function cellText(cell: string): string {
  return cell.replace(/\*\*(.+?)\*\*/g, '$1').replace(/`([^`]+)`/g, '$1')
}

export function PlaybookBody({ text }: { text: string }) {
  return (
    <div className="playbook-body">
      {splitTables(text).map((segment, index) =>
        segment.type === 'text' ? (
          <Markdown key={index} text={segment.text} />
        ) : (
          <div key={index} className="playbook-table">
            <table>
              <thead>
                <tr>
                  {segment.rows[0].map((cell, column) => (
                    <th key={column}>{cellText(cell)}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {segment.rows.slice(1).map((row, rowIndex) => (
                  <tr key={rowIndex}>
                    {row.map((cell, column) => (
                      <td key={column}>{cellText(cell)}</td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ),
      )}
    </div>
  )
}
