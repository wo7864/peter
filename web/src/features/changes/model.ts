/** 통합 diff에서 파일 하나의 부분. */
export interface FilePatch {
  path: string
  lines: PatchLine[]
}

export type PatchLineKind = 'add' | 'del' | 'hunk' | 'meta' | 'context'

export interface PatchLine {
  kind: PatchLineKind
  text: string
}

/** `git diff` 출력을 파일별로 나눈다. 경로는 `+++ b/…`(삭제면 `--- a/…`)에서 읽는다. */
export function splitPatch(patch: string): FilePatch[] {
  const files: FilePatch[] = []
  let current: FilePatch | null = null
  let inHunk = false
  for (const text of patch.split('\n')) {
    if (text.startsWith('diff --git ')) {
      current = { path: pathFromHeader(text), lines: [] }
      files.push(current)
      inHunk = false
      continue
    }
    if (!current) continue
    if (!inHunk) {
      if (text.startsWith('+++ ') && text !== '+++ /dev/null') current.path = text.slice(6)
      else if (text.startsWith('--- ') && text !== '--- /dev/null' && !current.path) current.path = text.slice(6)
    }
    if (text.startsWith('@@')) {
      inHunk = true
      current.lines.push({ kind: 'hunk', text })
    } else if (!inHunk) {
      if (text.startsWith('Binary files')) current.lines.push({ kind: 'meta', text: '바이너리 파일' })
    } else if (text.startsWith('+')) current.lines.push({ kind: 'add', text })
    else if (text.startsWith('-')) current.lines.push({ kind: 'del', text })
    else if (text.startsWith('\\')) current.lines.push({ kind: 'meta', text })
    else if (text !== '' || current.lines.length > 0) current.lines.push({ kind: 'context', text })
  }
  for (const file of files) {
    while (file.lines.at(-1)?.kind === 'context' && file.lines.at(-1)?.text === '') file.lines.pop()
  }
  return files
}

/** `diff --git a/x b/x`의 b 쪽 경로. 공백이 있는 경로는 `+++` 줄이 바로잡는다. */
function pathFromHeader(header: string): string {
  const at = header.lastIndexOf(' b/')
  return at >= 0 ? header.slice(at + 3) : ''
}

export const STATUS_LABEL: Record<string, string> = {
  A: '추가',
  M: '수정',
  D: '삭제',
  R: '이름 바꿈',
  C: '복사',
  T: '형식 바뀜',
}
