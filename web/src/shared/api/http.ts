import { apiUrl } from '../platform/server'
import { authToken, reportUnauthorized } from './auth'

export class HttpError extends Error {
  readonly status: number

  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function request(path: string, init: RequestInit = {}): Promise<Response> {
  const response = await fetch(apiUrl(path), {
    ...init,
    headers: {
      Authorization: `Bearer ${authToken()}`,
      ...(init.body
        ? { 'Content-Type': init.body instanceof Blob ? init.body.type || 'application/octet-stream' : 'application/json' }
        : {}),
    },
  })
  if (!response.ok) {
    if (response.status === 401) reportUnauthorized()
    // 서버가 꺼져 개발 프록시가 빈 본문으로 답하면 상태 코드로 알린다.
    const text = await response.text()
    throw new HttpError(
      response.status,
      text || (response.status >= 500 ? `서버에 연결할 수 없습니다 (HTTP ${response.status})` : `HTTP ${response.status}`),
    )
  }
  return response
}

export async function getJson<T>(path: string): Promise<T> {
  return (await (await request(path)).json()) as T
}

/** 본문이 없는 응답(202 등)이면 `null`을 돌려준다. */
export async function postJson<T>(path: string, body?: unknown): Promise<T | null> {
  const response = await request(path, {
    method: 'POST',
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const text = await response.text()
  return text ? (JSON.parse(text) as T) : null
}

/** 파일(녹음 등)을 본문 그대로 보낸다. */
export async function postBlob<T>(path: string, body: Blob): Promise<T> {
  return (await (await request(path, { method: 'POST', body })).json()) as T
}

export async function patchJson<T>(path: string, body: unknown): Promise<T> {
  const response = await request(path, { method: 'PATCH', body: JSON.stringify(body) })
  return (await response.json()) as T
}

export async function putJson<T>(path: string, body: unknown): Promise<T> {
  const response = await request(path, { method: 'PUT', body: JSON.stringify(body) })
  return (await response.json()) as T
}

export async function deleteRequest(path: string): Promise<void> {
  await request(path, { method: 'DELETE' })
}
