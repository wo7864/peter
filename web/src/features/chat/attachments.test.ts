import { describe, expect, it, vi } from 'vitest'
import { MAX_IMAGE_BYTES, MAX_IMAGES_PER_MESSAGE, prepareDraftAttachments } from './attachments'

describe('prepareDraftAttachments', () => {
  it('accepts valid image files and creates preview URLs', () => {
    const createSpy = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:mock')
    const png = new File([new Uint8Array([1, 2, 3])], 'clip.png', { type: 'image/png' })
    const { drafts, error } = prepareDraftAttachments([png], 0)
    expect(error).toBeNull()
    expect(drafts).toHaveLength(1)
    expect(drafts[0]).toMatchObject({
      mediaType: 'image/png',
      name: 'clip.png',
      size: 3,
      previewUrl: 'blob:mock',
    })
    createSpy.mockRestore()
  })

  it('rejects unsupported types, oversized files, and excess count', () => {
    const createSpy = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:mock')
    const svg = new File(['<svg/>'], 'bad.svg', { type: 'image/svg+xml' })
    expect(prepareDraftAttachments([svg], 0).error).toContain('지원하지 않는 이미지 형식')

    const huge = new File([new Uint8Array(MAX_IMAGE_BYTES + 1)], 'huge.png', { type: 'image/png' })
    expect(prepareDraftAttachments([huge], 0).error).toContain('최대')

    const valid = new File([new Uint8Array([1])], 'ok.png', { type: 'image/png' })
    expect(prepareDraftAttachments([valid], MAX_IMAGES_PER_MESSAGE).error).toContain('최대')
    createSpy.mockRestore()
  })
})
