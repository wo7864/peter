import { authToken } from '../../shared/api/auth'
import { apiUrl } from '../../shared/platform/server'
import type { ImageUpload } from '../../shared/types/ImageUpload'

export const ALLOWED_IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif'] as const
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024
export const MAX_IMAGES_PER_MESSAGE = 10

export interface DraftAttachment {
  id: string
  file: File
  previewUrl: string
  mediaType: string
  name?: string
  size: number
}

const blobUrlCache = new Map<string, Promise<string>>()

function normalizeMime(type: string): string | null {
  const lower = type.trim().toLowerCase()
  if (lower === 'image/jpg') return 'image/jpeg'
  return (ALLOWED_IMAGE_TYPES as readonly string[]).includes(lower) ? lower : null
}

/** 클립보드나 드래그앤드롭에서 이미지 파일만 추려낸다. */
export function extractImageFiles(data: DataTransfer | null): File[] {
  if (!data) return []
  const files: File[] = []
  if (data.items && data.items.length > 0) {
    for (const item of Array.from(data.items)) {
      if (item.kind === 'file' && item.type.startsWith('image/')) {
        const file = item.getAsFile()
        if (file) files.push(file)
      }
    }
  }
  if (files.length === 0 && data.files && data.files.length > 0) {
    for (const file of Array.from(data.files)) {
      if (file.type.startsWith('image/')) files.push(file)
    }
  }
  return files
}

/** 파일 형식·용량·개수를 검사하고 미리보기 URL을 만든다. */
export function prepareDraftAttachments(
  files: File[],
  existingCount: number,
): { drafts: DraftAttachment[]; error: string | null } {
  const drafts: DraftAttachment[] = []
  const errors: string[] = []

  for (const file of files) {
    if (existingCount + drafts.length >= MAX_IMAGES_PER_MESSAGE) {
      errors.push(`이미지는 한 번에 최대 ${MAX_IMAGES_PER_MESSAGE}장까지 첨부할 수 있습니다.`)
      break
    }
    const mediaType = normalizeMime(file.type)
    if (!mediaType) {
      errors.push(`지원하지 않는 이미지 형식입니다(${file.type || '알 수 없음'}). PNG·JPEG·WebP·GIF만 첨부할 수 있습니다.`)
      continue
    }
    if (file.size === 0) {
      errors.push('비어 있는 이미지 파일은 첨부할 수 없습니다.')
      continue
    }
    if (file.size > MAX_IMAGE_BYTES) {
      errors.push(`이미지 크기는 최대 ${MAX_IMAGE_BYTES / (1024 * 1024)}MB까지 지원합니다.`)
      continue
    }
    drafts.push({
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 9)}`,
      file,
      previewUrl: URL.createObjectURL(file),
      mediaType,
      name: file.name || undefined,
      size: file.size,
    })
  }

  return { drafts, error: errors.length > 0 ? errors[0] : null }
}

/** 첨부 초안 목록을 서버 전송용 base64 페이로드로 바꾼다. */
export async function encodeDraftAttachments(drafts: DraftAttachment[]): Promise<ImageUpload[]> {
  return Promise.all(
    drafts.map(async (draft) => ({
      media_type: draft.mediaType,
      data: await fileToBase64(draft.file),
      ...(draft.name ? { name: draft.name } : {}),
    })),
  )
}

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      const result = typeof reader.result === 'string' ? reader.result : ''
      const comma = result.indexOf(',')
      resolve(comma >= 0 ? result.slice(comma + 1) : result)
    }
    reader.onerror = () => reject(reader.error ?? new Error('이미지를 읽지 못했습니다.'))
    reader.readAsDataURL(file)
  })
}

/** 인증 토큰을 붙여 세션 첨부 이미지를 받아와 Object URL로 캐시한다. */
export function fetchAttachmentUrl(sessionId: string, attachmentId: string): Promise<string> {
  const key = `${sessionId}/${attachmentId}`
  const cached = blobUrlCache.get(key)
  if (cached) return cached

  const request = (async () => {
    const response = await fetch(apiUrl(`/api/sessions/${sessionId}/attachments/${attachmentId}`), {
      headers: { Authorization: `Bearer ${authToken()}` },
    })
    if (!response.ok) {
      throw new Error(`이미지를 불러오지 못했습니다 (HTTP ${response.status})`)
    }
    const blob = await response.blob()
    return URL.createObjectURL(blob)
  })()

  // 실패한 요청은 캐시에서 빼서 다음에 다시 시도할 수 있게 한다.
  request.catch(() => {
    blobUrlCache.delete(key)
  })
  blobUrlCache.set(key, request)
  return request
}
