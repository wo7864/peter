import type { ComponentType } from 'react'
import {
  HtmlRenderer,
  MarkdownRenderer,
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
registerArtifactRenderer('text', TextRenderer)

/** 새 창(새 탭)으로 열 수 있는 종류면 그 문서의 MIME 형식. */
export function openableType(kind: string): string | null {
  switch (kind.toLowerCase()) {
    case 'html':
      return 'text/html'
    case 'svg':
      return 'image/svg+xml'
    default:
      return null
  }
}
