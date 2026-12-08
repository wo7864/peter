/** 새 창(새 탭)으로 열 수 있는 종류면 그 문서의 MIME 형식. */
export function openableType(kind: string): string | null {
  switch (kind.toLowerCase()) {
    case 'html':
      return 'text/html'
    case 'svg':
      return 'image/svg+xml'
    case 'pdf':
      return 'application/pdf'
    default:
      return null
  }
}

/** 새 창으로 열 문서 파일. PDF는 base64를 풀고, 읽을 수 없거나 열 수 없는 종류면 `null`. */
export function artifactBlob(content: string, kind: string): Blob | null {
  const type = openableType(kind)
  if (!type) return null
  if (type !== 'application/pdf') return new Blob([content], { type })
  try {
    const bytes = Uint8Array.from(atob(content), (char) => char.charCodeAt(0))
    return new Blob([bytes], { type })
  } catch {
    return null
  }
}
