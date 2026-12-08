import { useEffect, useMemo } from 'react'
import { Markdown } from '../chat/MarkdownView'
import { artifactBlob } from './files'
import type { ArtifactRendererProps } from './renderers'

/** HTML 문서를 격리된 iframe에서 실행한다(스크립트는 되지만 Peter의 토큰·저장소에는 닿지 못한다). */
export function HtmlRenderer({ content, title }: ArtifactRendererProps) {
  return (
    <iframe
      className="artifact-frame"
      title={title}
      sandbox="allow-scripts allow-forms allow-popups allow-modals"
      srcDoc={content}
    />
  )
}

/** SVG는 스크립트 없이 격리해 보여 준다. */
export function SvgRenderer({ content, title }: ArtifactRendererProps) {
  const doc = `<!doctype html><meta charset="utf-8"><style>html,body{margin:0;height:100%;display:grid;place-items:center;background:#fff}svg{max-width:100%;max-height:100vh;height:auto}</style>${content}`
  return <iframe className="artifact-frame" title={title} sandbox="" srcDoc={doc} />
}

/** PDF(base64)는 브라우저 내장 PDF 보기로 연다. */
export function PdfRenderer({ content, kind, title }: ArtifactRendererProps) {
  const url = useMemo(() => {
    const blob = artifactBlob(content, kind)
    return blob ? URL.createObjectURL(blob) : null
  }, [content, kind])
  useEffect(() => () => {
    if (url) URL.revokeObjectURL(url)
  }, [url])
  if (!url) return <p className="hint error">PDF를 읽을 수 없습니다.</p>
  return <iframe className="artifact-frame pdf" title={title} src={url} />
}

export function MarkdownRenderer({ content }: ArtifactRendererProps) {
  return (
    <div className="artifact-doc">
      <Markdown text={content} />
    </div>
  )
}

export function TextRenderer({ content }: ArtifactRendererProps) {
  return <pre className="artifact-text">{content}</pre>
}
