import type { ComponentType } from 'react'
import {
  HtmlRenderer,
  MarkdownRenderer,
  PdfRenderer,
  SvgRenderer,
  TextRenderer,
} from './ArtifactRenderers'

/** 아티팩트 렌더러가 받는 것. `content`는 한 버전의 원문이다. */
export interface ArtifactRendererProps {
  content: string
  kind: string
  title: string
}

/**
 * 종류(`kind`)별 아티팩트 렌더러. 새 종류(예: A2UI)는 `registerArtifactRenderer`로 끼운다.
 * 등록되지 않은 종류는 원문을 그대로 보여 준다.
 */
const renderers = new Map<string, ComponentType<ArtifactRendererProps>>()

export function registerArtifactRenderer(kind: string, renderer: ComponentType<ArtifactRendererProps>): void {
  renderers.set(kind.toLowerCase(), renderer)
}

export function artifactRenderer(kind: string): ComponentType<ArtifactRendererProps> {
  return renderers.get(kind.toLowerCase()) ?? TextRenderer
}

registerArtifactRenderer('html', HtmlRenderer)
registerArtifactRenderer('svg', SvgRenderer)
registerArtifactRenderer('markdown', MarkdownRenderer)
registerArtifactRenderer('md', MarkdownRenderer)
registerArtifactRenderer('pdf', PdfRenderer)
registerArtifactRenderer('text', TextRenderer)
