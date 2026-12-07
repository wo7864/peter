import { describe, expect, it } from 'vitest'
import { splitPatch } from './model'

const PATCH = `diff --git a/a.txt b/a.txt
index 5626abf..814f4a4 100644
--- a/a.txt
+++ b/a.txt
@@ -1 +1,2 @@
 one
+two
diff --git a/src/new file.txt b/src/new file.txt
new file mode 100644
index 0000000..45b983b
--- /dev/null
+++ b/src/new file.txt
@@ -0,0 +1 @@
+hi
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-bye
diff --git a/img.png b/img.png
Binary files a/img.png and b/img.png differ
`

describe('splitPatch', () => {
  it('splits a patch per file with line kinds', () => {
    const files = splitPatch(PATCH)
    expect(files.map((file) => file.path)).toEqual(['a.txt', 'src/new file.txt', 'gone.txt', 'img.png'])
    expect(files[0].lines.map((line) => line.kind)).toEqual(['hunk', 'context', 'add'])
    expect(files[2].lines.at(-1)).toEqual({ kind: 'del', text: '-bye' })
    expect(files[3].lines).toEqual([{ kind: 'meta', text: '바이너리 파일' }])
  })

  it('treats --- and +++ inside a hunk as content', () => {
    const files = splitPatch('diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n--- old\n+++ new\n')
    expect(files[0].path).toBe('x')
    expect(files[0].lines.map((line) => line.kind)).toEqual(['hunk', 'del', 'add'])
  })

  it('returns nothing for an empty patch', () => {
    expect(splitPatch('')).toEqual([])
  })
})
