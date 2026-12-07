// A2UI(Agent-to-User Interface) 메시지 형식과 처리. 현행 1.0을 기준으로 하되 0.9 표기(`path`, `call`, `"version":"v0.9"`)도 받는다.
// https://a2ui.org/specification/v1.0-a2ui/
// 화면 상태 계산은 순수 함수라 채팅, 아티팩트 패널 어디서든 같은 메시지 목록으로 같은 화면을 만든다.

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }
export type JsonObject = { [key: string]: Json }

export const A2UI_VERSION = '1.0'

export interface A2uiComponent {
  id: string
  component: string
  [key: string]: unknown
}

export interface Surface {
  id: string
  catalogId?: string
  sendDataModel: boolean
  components: Record<string, A2uiComponent>
  dataModel: Json
  /** 에이전트가 데이터 모델을 바꾼 횟수. 사용자가 입력하던 값은 이보다 오래되면 버린다. */
  dataRev: number
}

export interface SurfaceSet {
  surfaces: Record<string, Surface>
  /** 처리하지 못한 메시지에 대한 설명. 화면에는 개발자용으로만 보인다. */
  errors: string[]
}

export const emptySurfaceSet = (): SurfaceSet => ({ surfaces: {}, errors: [] })

/** 에이전트가 보낸 메시지 하나를 반영한다. 원본은 바꾸지 않는다. */
export function applyMessage(set: SurfaceSet, raw: unknown): SurfaceSet {
  if (!isObject(raw)) return withError(set, '메시지가 JSON 객체가 아닙니다.')
  const create = raw.createSurface
  if (isObject(create)) {
    const id = String(create.surfaceId ?? '')
    if (!id) return withError(set, 'createSurface에 surfaceId가 없습니다.')
    let surface: Surface = {
      id,
      catalogId: typeof create.catalogId === 'string' ? create.catalogId : undefined,
      sendDataModel: create.sendDataModel === true,
      components: {},
      dataModel: (create.dataModel as Json | undefined) ?? {},
      dataRev: (set.surfaces[id]?.dataRev ?? 0) + 1,
    }
    if (Array.isArray(create.components)) surface = withComponents(surface, create.components)
    return { ...set, surfaces: { ...set.surfaces, [id]: surface } }
  }
  const update = raw.updateComponents
  if (isObject(update)) {
    const surface = set.surfaces[String(update.surfaceId)]
    if (!surface) return withError(set, `updateComponents: 없는 화면 ${String(update.surfaceId)}`)
    if (!Array.isArray(update.components)) return withError(set, 'updateComponents에 components 배열이 없습니다.')
    return { ...set, surfaces: { ...set.surfaces, [surface.id]: withComponents(surface, update.components) } }
  }
  const data = raw.updateDataModel
  if (isObject(data)) {
    const surface = set.surfaces[String(data.surfaceId)]
    if (!surface) return withError(set, `updateDataModel: 없는 화면 ${String(data.surfaceId)}`)
    const path = typeof data.path === 'string' ? data.path : '/'
    // 1.0은 value: null이 삭제, 0.9는 value가 없으면 삭제다.
    const value = 'value' in data ? (data.value as Json) : undefined
    const dataModel = value === null || value === undefined ? removePointer(surface.dataModel, path) : setPointer(surface.dataModel, path, value)
    return { ...set, surfaces: { ...set.surfaces, [surface.id]: { ...surface, dataModel, dataRev: surface.dataRev + 1 } } }
  }
  const remove = raw.deleteSurface
  if (isObject(remove)) {
    const surfaces = { ...set.surfaces }
    delete surfaces[String(remove.surfaceId)]
    return { ...set, surfaces }
  }
  return withError(set, `알 수 없는 메시지: ${Object.keys(raw).join(', ')}`)
}

export function applyMessages(messages: unknown[], start: SurfaceSet = emptySurfaceSet()): SurfaceSet {
  return messages.reduce<SurfaceSet>(applyMessage, start)
}

/** 메시지가 새로 만드는 화면 id. 채팅에서는 이 메시지가 나온 자리에 화면을 그린다. */
export function createdSurfaceId(raw: unknown): string | null {
  if (!isObject(raw) || !isObject(raw.createSurface)) return null
  const id = raw.createSurface.surfaceId
  return typeof id === 'string' && id ? id : null
}

function withComponents(surface: Surface, list: unknown[]): Surface {
  const components = { ...surface.components }
  for (const item of list) {
    if (isObject(item) && typeof item.id === 'string' && typeof item.component === 'string') {
      components[item.id] = item as A2uiComponent
    }
  }
  return { ...surface, components }
}

function withError(set: SurfaceSet, message: string): SurfaceSet {
  return { ...set, errors: [...set.errors, message] }
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

// ── JSON Pointer (RFC 6901) ──

export function pointerParts(pointer: string): string[] {
  if (pointer === '' || pointer === '/') return []
  return pointer
    .replace(/^\//, '')
    .split('/')
    .map((part) => part.replace(/~1/g, '/').replace(/~0/g, '~'))
}

export function joinPointer(base: string, relative: string): string {
  if (relative.startsWith('/')) return relative
  const trimmed = base.replace(/\/$/, '')
  return relative === '' || relative === '.' ? trimmed || '/' : `${trimmed}/${relative}`
}

export function getPointer(data: Json, pointer: string): Json | undefined {
  let current: Json | undefined = data
  for (const part of pointerParts(pointer)) {
    if (Array.isArray(current)) current = current[Number(part)]
    else if (current !== null && typeof current === 'object') current = current[part]
    else return undefined
  }
  return current
}

export function setPointer(data: Json, pointer: string, value: Json): Json {
  const parts = pointerParts(pointer)
  if (parts.length === 0) return value
  const [head, ...rest] = parts
  const restPointer = rest.length ? `/${rest.map(escapePart).join('/')}` : '/'
  if (Array.isArray(data)) {
    const copy = [...data]
    const index = head === '-' ? copy.length : Number(head)
    copy[index] = rest.length ? setPointer(copy[index] ?? {}, restPointer, value) : value
    return copy
  }
  const base: JsonObject = data !== null && typeof data === 'object' ? { ...data } : {}
  base[head] = rest.length ? setPointer(base[head] ?? {}, restPointer, value) : value
  return base
}

export function removePointer(data: Json, pointer: string): Json {
  const parts = pointerParts(pointer)
  if (parts.length === 0) return {}
  const parentPointer = parts.length > 1 ? `/${parts.slice(0, -1).map(escapePart).join('/')}` : '/'
  const parent = getPointer(data, parentPointer)
  const last = parts[parts.length - 1]
  if (Array.isArray(parent)) return setPointer(data, parentPointer, parent.filter((_, index) => index !== Number(last)))
  if (parent !== null && typeof parent === 'object') {
    const copy = { ...parent }
    delete copy[last]
    return parts.length > 1 ? setPointer(data, parentPointer, copy) : copy
  }
  return data
}

function escapePart(part: string): string {
  return part.replace(/~/g, '~0').replace(/\//g, '~1')
}

// ── 동적 값: 리터럴, {"@path"}, {"@call", "args"} ──

export interface Scope {
  data: Json
  /** List 템플릿 안에서 상대 경로의 기준이 되는 포인터. 밖에서는 '/'. */
  base: string
  index?: number
}

export function bindingPath(value: unknown): string | null {
  if (!isObject(value)) return null
  if (typeof value['@path'] === 'string') return value['@path']
  const keys = Object.keys(value)
  if (typeof value.path === 'string' && keys.length === 1) return value.path
  return null
}

function callName(value: unknown): string | null {
  if (!isObject(value)) return null
  if (typeof value['@call'] === 'string') return value['@call']
  if (typeof value.call === 'string' && Object.keys(value).every((key) => key === 'call' || key === 'args' || key === 'returnType'))
    return value.call
  return null
}

/** 동적 값을 지금 데이터로 푼다. 객체·배열 안쪽도 풀어서 돌려준다. */
export function resolve(value: unknown, scope: Scope): Json | undefined {
  const path = bindingPath(value)
  if (path !== null) return getPointer(scope.data, joinPointer(scope.base, path))
  const call = callName(value)
  if (call !== null) {
    const args = isObject(value) && isObject(value.args) ? value.args : {}
    const resolved: Record<string, Json | undefined> = {}
    for (const [key, arg] of Object.entries(args)) resolved[key] = resolve(arg, scope)
    return callFunction(call, resolved, scope)
  }
  if (Array.isArray(value)) return value.map((item) => resolve(item, scope) ?? null)
  if (isObject(value)) {
    const out: JsonObject = {}
    for (const [key, item] of Object.entries(value)) out[key] = resolve(item, scope) ?? null
    return out
  }
  return value as Json | undefined
}

export function resolveString(value: unknown, scope: Scope): string {
  const resolved = resolve(value, scope)
  if (resolved === undefined || resolved === null) return ''
  return typeof resolved === 'object' ? JSON.stringify(resolved) : String(resolved)
}

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/

function callFunction(name: string, args: Record<string, Json | undefined>, scope: Scope): Json | undefined {
  const value = args.value ?? Object.values(args)[0]
  const text = value === undefined || value === null ? '' : String(value)
  switch (name) {
    case '@index':
    case 'index':
      return scope.index ?? 0
    case 'required':
      return Array.isArray(value) ? value.length > 0 : text.trim() !== '' && value !== false
    case 'email':
      return text === '' || EMAIL.test(text)
    case 'regex':
      try {
        return text === '' || new RegExp(String(args.pattern ?? '')).test(text)
      } catch {
        return false
      }
    case 'length': {
      const length = Array.isArray(value) ? value.length : text.length
      return length >= Number(args.min ?? 0) && length <= Number(args.max ?? Infinity)
    }
    case 'numeric': {
      const number = Number(value)
      return !Number.isNaN(number) && number >= Number(args.min ?? -Infinity) && number <= Number(args.max ?? Infinity)
    }
    case 'not':
      return !value
    case 'and':
      return Object.values(args).flat().every(Boolean)
    case 'or':
      return Object.values(args).flat().some(Boolean)
    case 'formatString':
      return text.replace(/\$\{([^}]+)\}/g, (_, pointer: string) => {
        const found = getPointer(scope.data, joinPointer(scope.base, pointer.trim()))
        return found === undefined || found === null ? '' : typeof found === 'object' ? JSON.stringify(found) : String(found)
      })
    case 'formatNumber': {
      const digits = args.decimals ?? args.maximumFractionDigits
      return Number(value).toLocaleString(undefined, digits === undefined ? undefined : { maximumFractionDigits: Number(digits) })
    }
    case 'formatCurrency':
      try {
        return Number(value).toLocaleString(undefined, { style: 'currency', currency: String(args.currency ?? 'KRW') })
      } catch {
        return String(value)
      }
    case 'formatDate': {
      const date = new Date(text)
      return Number.isNaN(date.getTime()) ? text : date.toLocaleString()
    }
    default:
      return undefined
  }
}

// ── 사용자 → 에이전트 ──

export interface ActionEvent {
  name: string
  surfaceId: string
  sourceComponentId: string
  context: JsonObject
  userMessage?: string
}

export function actionMessage(event: ActionEvent, dataModel?: Json): JsonObject {
  const action: JsonObject = {
    name: event.name,
    surfaceId: event.surfaceId,
    sourceComponentId: event.sourceComponentId,
    timestamp: new Date().toISOString(),
    context: event.context,
  }
  if (event.userMessage) action.userMessage = event.userMessage
  const message: JsonObject = { version: A2UI_VERSION, action }
  if (dataModel !== undefined) message.metadata = { a2uiRendererDataModel: { surfaces: { [event.surfaceId]: dataModel } } }
  return message
}
