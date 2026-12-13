import { Modal } from '../../shared/ui/Modal'
import { createContext, useContext, useState, type CSSProperties, type ReactNode } from 'react'
import { Markdown } from '../chat/MarkdownView'
import { LedgerChanges, LedgerList, LedgerSummary } from '../ledger/LedgerCards'
import {
  applyMessages,
  bindingPath,
  isObject,
  joinPointer,
  resolve,
  resolveString,
  type A2uiComponent,
  type ActionEvent,
  type Json,
  type JsonObject,
  type Scope,
  type Surface,
} from './protocol'
import { progressModel, stepsModel, tableModel, toneOf } from './catalog'
import { effectiveData, useA2uiInputStore } from './store'
import './a2ui.css'

/** 사용자가 버튼 등을 눌렀을 때 부르는 함수. `label`은 사람이 읽을 요약(버튼 글자 등)이다. */
export type A2uiActionHandler = (event: ActionEvent, label: string, dataModel?: Json) => Promise<void> | void

interface RenderContext {
  surface: Surface
  write: (pointer: string, value: Json) => void
  act: A2uiActionHandler
  disabled: boolean
}

const Ctx = createContext<RenderContext | null>(null)
const MAX_DEPTH = 40

/**
 * A2UI 화면 하나를 그린다. 채팅 밖(아티팩트 패널 등)에서도 화면 상태와 조작 함수만 주면 쓸 수 있다.
 * `inputKey`는 입력 중인 값을 보관할 이름이다. 같은 화면이 여러 곳에 그려져도 입력이 이어지게 한다.
 */
export function A2uiSurfaceView({
  surface,
  inputKey,
  onAction,
  disabled = false,
}: {
  surface: Surface
  inputKey: string
  onAction: A2uiActionHandler
  disabled?: boolean
}) {
  const overlay = useA2uiInputStore((state) => state.overlays[inputKey])
  const writeInput = useA2uiInputStore((state) => state.write)
  const data = effectiveData(surface, overlay)
  const context: RenderContext = {
    surface,
    write: (pointer, value) => writeInput(inputKey, surface.dataRev, pointer, value),
    act: (event, label) => onAction(event, label, surface.sendDataModel ? data : undefined),
    disabled,
  }
  return (
    <Ctx.Provider value={context}>
      <div className="a2ui-surface" data-surface={surface.id}>
        {surface.components.root ? (
          <Node id="root" scope={{ data, base: '/' }} depth={0} />
        ) : (
          <Pending />
        )}
      </div>
    </Ctx.Provider>
  )
}

function useRender(): RenderContext {
  const context = useContext(Ctx)
  if (!context) throw new Error('A2UI 컴포넌트가 화면 밖에서 그려졌습니다.')
  return context
}

function Pending() {
  return <div className="a2ui-pending" aria-label="화면을 그리는 중" />
}

function Node({ id, scope, depth }: { id: string; scope: Scope; depth: number }) {
  const { surface } = useRender()
  const component = surface.components[id]
  if (!component) return <Pending />
  if (depth > MAX_DEPTH) return <span className="a2ui-unsupported">너무 깊게 중첩된 화면</span>
  const weight = typeof component.weight === 'number' ? component.weight : undefined
  const body = renderComponent(component, scope, depth)
  return weight === undefined ? body : <div style={{ flex: `${weight} 1 0`, minWidth: 0 }}>{body}</div>
}

function Child({ id, scope, depth }: { id: unknown; scope: Scope; depth: number }) {
  return typeof id === 'string' ? <Node id={id} scope={scope} depth={depth + 1} /> : null
}

/** `children`: id 배열이나 데이터 배열을 도는 템플릿({ componentId, path }). */
function Children({ value, scope, depth }: { value: unknown; scope: Scope; depth: number }) {
  if (Array.isArray(value)) {
    return value.map((id, index) => <Child key={`${String(id)}-${index}`} id={id} scope={scope} depth={depth} />)
  }
  if (isObject(value) && typeof value.componentId === 'string') {
    const path = bindingPath({ '@path': value['@path'] ?? value.path })
    if (path === null) return null
    const pointer = joinPointer(scope.base, path)
    const items = resolve({ '@path': pointer }, scope)
    const keys = Array.isArray(items) ? items.map((_, index) => String(index)) : isObject(items) ? Object.keys(items) : []
    return keys.map((key, index) => (
      <Node
        key={key}
        id={value.componentId as string}
        scope={{ data: scope.data, base: `${pointer.replace(/\/$/, '')}/${key}`, index }}
        depth={depth + 1}
      />
    ))
  }
  return null
}

function renderComponent(c: A2uiComponent, scope: Scope, depth: number): ReactNode {
  const aria = ariaLabel(c, scope)
  switch (c.component) {
    case 'Text':
      return <TextView c={c} scope={scope} />
    case 'Image':
      return <ImageView c={c} scope={scope} aria={aria} />
    case 'Icon':
      return <IconView name={resolveString(c.name, scope)} aria={aria} />
    case 'Video': {
      const url = safeUrl(resolveString(c.url, scope))
      return url ? <video className="a2ui-media" src={url} poster={safeUrl(resolveString(c.posterUrl, scope)) ?? undefined} controls aria-label={aria} /> : null
    }
    case 'AudioPlayer': {
      const url = safeUrl(resolveString(c.url, scope))
      const description = resolveString(c.description, scope)
      return url ? (
        <div className="a2ui-audio">
          {description && <span>{description}</span>}
          <audio src={url} controls aria-label={aria ?? description} />
        </div>
      ) : null
    }
    case 'Row':
    case 'Column':
      return (
        <div className={`a2ui-${c.component.toLowerCase()}`} style={flexStyle(c, scope)} aria-label={aria}>
          <Children value={c.children} scope={scope} depth={depth} />
        </div>
      )
    case 'List':
      return (
        <div className={`a2ui-list ${resolveString(c.direction, scope) === 'horizontal' ? 'horizontal' : ''}`} style={flexStyle(c, scope)} aria-label={aria}>
          <Children value={c.children} scope={scope} depth={depth} />
        </div>
      )
    case 'Card':
      return (
        <div className="a2ui-card" aria-label={aria}>
          {c.child !== undefined ? <Child id={c.child} scope={scope} depth={depth} /> : <Children value={c.children} scope={scope} depth={depth} />}
        </div>
      )
    case 'Divider':
      return <hr className={`a2ui-divider ${resolveString(c.axis, scope) === 'vertical' ? 'vertical' : ''}`} />
    case 'Tabs':
      return <TabsView c={c} scope={scope} depth={depth} />
    case 'Modal':
      return <ModalView c={c} scope={scope} depth={depth} />
    case 'Button':
      return <ButtonView c={c} scope={scope} depth={depth} aria={aria} />
    case 'CheckBox':
      return <CheckBoxView c={c} scope={scope} />
    case 'TextField':
      return <TextFieldView c={c} scope={scope} />
    case 'DateTimeInput':
      return <DateTimeView c={c} scope={scope} />
    case 'ChoicePicker':
    case 'MultipleChoice':
      return <ChoiceView c={c} scope={scope} />
    case 'Slider':
      return <SliderView c={c} scope={scope} />
    case 'Chart':
      return <ChartView c={c} scope={scope} aria={aria} />
    case 'Stat':
      return <StatView c={c} scope={scope} aria={aria} />
    case 'Badge':
      return <span className={`a2ui-badge ${toneOf(resolve(c.tone, scope))}`}>{resolveString(c.text, scope)}</span>
    case 'Progress':
      return <ProgressView c={c} scope={scope} aria={aria} />
    case 'Table':
      return <TableView c={c} scope={scope} aria={aria} />
    case 'Steps':
      return <StepsView c={c} scope={scope} aria={aria} />
    case 'Callout':
      return <CalloutView c={c} scope={scope} depth={depth} aria={aria} />
    case 'LedgerChanges':
      return <LedgerChanges batch={resolveString(c.batch, scope)} />
    case 'LedgerSummary':
      return <LedgerSummary month={resolveString(c.month, scope)} />
    case 'LedgerList': {
      const ids = resolve(c.ids, scope)
      return <LedgerList title={resolveString(c.title, scope)} ids={Array.isArray(ids) ? ids.map(String) : []} />
    }
    default:
      return <span className="a2ui-unsupported">지원하지 않는 컴포넌트: {c.component}</span>
  }
}

function ariaLabel(c: A2uiComponent, scope: Scope): string | undefined {
  const accessibility = c['@accessibility'] ?? c.accessibility
  if (!isObject(accessibility)) return undefined
  return resolveString(accessibility.label, scope) || undefined
}

const JUSTIFY: Record<string, CSSProperties['justifyContent']> = {
  start: 'flex-start',
  center: 'center',
  end: 'flex-end',
  spaceBetween: 'space-between',
  spaceAround: 'space-around',
  spaceEvenly: 'space-evenly',
  stretch: 'stretch',
}
const ALIGN: Record<string, CSSProperties['alignItems']> = {
  start: 'flex-start',
  center: 'center',
  end: 'flex-end',
  stretch: 'stretch',
  baseline: 'baseline',
}

function flexStyle(c: A2uiComponent, scope: Scope): CSSProperties {
  const justify = JUSTIFY[resolveString(c.justify ?? c.distribution, scope)]
  const align = ALIGN[resolveString(c.align ?? c.alignment, scope)]
  return { justifyContent: justify, alignItems: align }
}

function safeUrl(url: string): string | null {
  return /^(https?:|data:image\/|blob:)/i.test(url.trim()) ? url.trim() : null
}

// ── 표시 ──

function TextView({ c, scope }: { c: A2uiComponent; scope: Scope }) {
  const text = resolveString(c.text, scope)
  const variant = resolveString(c.variant ?? c.usageHint, scope)
  const heading = /^h[1-5]$/.exec(variant)
  if (heading) return <div className={`a2ui-text a2ui-${variant}`} role="heading">{text}</div>
  return (
    <div className={`a2ui-text ${variant === 'caption' ? 'a2ui-caption' : ''}`}>
      <Markdown text={text} />
    </div>
  )
}

function ImageView({ c, scope, aria }: { c: A2uiComponent; scope: Scope; aria?: string }) {
  const url = safeUrl(resolveString(c.url, scope))
  if (!url) return null
  const fit = resolveString(c.fit, scope) || 'cover'
  const variant = resolveString(c.variant ?? c.usageHint, scope) || 'mediumFeature'
  return (
    <img
      className={`a2ui-image ${variant}`}
      src={url}
      alt={aria ?? resolveString(c.altText ?? c.description, scope)}
      style={{ objectFit: fit as CSSProperties['objectFit'] }}
      loading="lazy"
    />
  )
}

const ICONS: Record<string, string> = {
  check: '✓', done: '✓', close: '✕', clear: '✕', add: '+', remove: '−', delete: '🗑', edit: '✎', search: '🔍',
  star: '★', starOff: '☆', favorite: '♥', favoriteOff: '♡', home: '⌂', settings: '⚙', info: 'ℹ', help: '?',
  warning: '⚠', error: '⛔', calendarToday: '📅', calendar: '📅', event: '📅', mail: '✉', email: '✉', send: '➤',
  phone: '☎', call: '☎', person: '👤', accountCircle: '👤', locationOn: '📍', place: '📍', schedule: '🕒', time: '🕒',
  arrowForward: '→', arrowBack: '←', arrowUpward: '↑', arrowDownward: '↓', share: '⤴', download: '⬇', upload: '⬆',
  shoppingCart: '🛒', payment: '💳', attachFile: '📎', photo: '🖼', camera: '📷', lock: '🔒', lockOpen: '🔓',
  notifications: '🔔', refresh: '↻', menu: '☰', moreVert: '⋮', moreHoriz: '⋯', visibility: '👁', print: '🖨',
}

function IconView({ name, aria }: { name: string; aria?: string }) {
  const key = name.replace(/[_-](\w)/g, (_, letter: string) => letter.toUpperCase())
  return (
    <span className="a2ui-icon" role="img" aria-label={aria ?? name} title={name}>
      {ICONS[key] ?? ICONS[name] ?? '•'}
    </span>
  )
}

function TabsView({ c, scope, depth }: { c: A2uiComponent; scope: Scope; depth: number }) {
  const [active, setActive] = useState(0)
  const raw = c.tabs ?? c.tabItems
  const tabs = Array.isArray(raw) ? raw.filter(isObject) : []
  if (tabs.length === 0) return null
  const current = tabs[Math.min(active, tabs.length - 1)]
  return (
    <div className="a2ui-tabs">
      <div className="a2ui-tab-bar" role="tablist">
        {tabs.map((tab, index) => (
          <button key={index} type="button" role="tab" aria-selected={index === active} onClick={() => setActive(index)}>
            {resolveString(tab.title, scope)}
          </button>
        ))}
      </div>
      <div role="tabpanel">
        <Child id={current.child} scope={scope} depth={depth} />
      </div>
    </div>
  )
}

function ModalView({ c, scope, depth }: { c: A2uiComponent; scope: Scope; depth: number }) {
  const [open, setOpen] = useState(false)
  const trigger = c.trigger ?? c.entryPointChild
  const content = c.content ?? c.contentChild
  return (
    <>
      <div className="a2ui-modal-trigger" onClickCapture={() => setOpen(true)}>
        <Child id={trigger} scope={scope} depth={depth} />
      </div>
      {open && (
        <Modal title="상세" className="a2ui-modal" header={false} onClose={() => setOpen(false)}>
          <button type="button" className="a2ui-modal-close" aria-label="닫기" onClick={() => setOpen(false)}>
            ✕
          </button>
          <Child id={content} scope={scope} depth={depth} />
        </Modal>
      )}
    </>
  )
}

// ── Peter 표시 컴포넌트 ──

function StatView({ c, scope, aria }: { c: A2uiComponent; scope: Scope; aria?: string }) {
  const sub = resolveString(c.sub ?? c.caption, scope)
  return (
    <div className="a2ui-stat" aria-label={aria}>
      <div className="a2ui-stat-label">{resolveString(c.label, scope)}</div>
      <div className="a2ui-stat-value">{resolveString(c.value, scope)}</div>
      {sub && <div className="a2ui-stat-sub">{sub}</div>}
    </div>
  )
}

function ProgressView({ c, scope, aria }: { c: A2uiComponent; scope: Scope; aria?: string }) {
  const model = progressModel(resolve(c.value, scope), resolve(c.total ?? c.max, scope), resolve(c.segmented, scope))
  const label = resolveString(c.label, scope)
  return (
    <div className="a2ui-progress" aria-label={aria}>
      {label && (
        <div className="a2ui-progress-label">
          <span>{label}</span>
          <span>
            {model.value} / {model.total}
          </span>
        </div>
      )}
      {model.segments ? (
        <div className="a2ui-progress-segments" role="progressbar" aria-valuenow={model.value} aria-valuemax={model.total}>
          {model.segments.map((on, index) => (
            <i key={index} data-on={on} />
          ))}
        </div>
      ) : (
        <div className="a2ui-progress-track" role="progressbar" aria-valuenow={model.value} aria-valuemax={model.total}>
          <i style={{ width: `${model.percent}%` }} />
        </div>
      )}
    </div>
  )
}

function TableView({ c, scope, aria }: { c: A2uiComponent; scope: Scope; aria?: string }) {
  const { head, body } = tableModel(resolve(c.columns, scope), resolve(c.rows, scope))
  if (head.length === 0) return null
  return (
    <div className="a2ui-table-wrap" aria-label={aria}>
      <table className="a2ui-table">
        <thead>
          <tr>
            {head.map((label, index) => (
              <th key={index}>{label}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {body.map((row, index) => (
            <tr key={index}>
              {row.map((cell, cellIndex) => (
                <td key={cellIndex}>{cell}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

function StepsView({ c, scope, aria }: { c: A2uiComponent; scope: Scope; aria?: string }) {
  const items = stepsModel(resolve(c.items, scope))
  return (
    <ol className="a2ui-steps" aria-label={aria}>
      {items.map((item, index) => (
        <li key={index} data-done={item.done}>
          <span className="a2ui-step-dot" aria-hidden="true">
            {item.done ? '✓' : ''}
          </span>
          <span>
            <b>{item.title}</b>
            {item.detail && <small> {item.detail}</small>}
          </span>
        </li>
      ))}
    </ol>
  )
}

function CalloutView({ c, scope, depth, aria }: { c: A2uiComponent; scope: Scope; depth: number; aria?: string }) {
  const title = resolveString(c.title, scope)
  const body = resolveString(c.body ?? c.text, scope)
  return (
    <div className={`a2ui-callout ${toneOf(resolve(c.tone, scope))}`} role="note" aria-label={aria}>
      {title && <div className="a2ui-callout-title">{title}</div>}
      {body && <div className="a2ui-callout-body">{body}</div>}
      {c.child !== undefined ? <Child id={c.child} scope={scope} depth={depth} /> : <Children value={c.children} scope={scope} depth={depth} />}
    </div>
  )
}

// ── 입력 ──

/** 검사(`checks`) 중 처음 실패한 것의 안내 글. 다 통과하면 null. */
function failedCheck(c: A2uiComponent, scope: Scope): string | null {
  const checks = c['@checks'] ?? c.checks
  if (!Array.isArray(checks)) return null
  for (const check of checks) {
    if (!isObject(check)) continue
    const condition = 'condition' in check ? check.condition : check
    if (!resolve(condition, scope)) return resolveString(check.message, scope) || '입력값을 확인해 주세요.'
  }
  return null
}

function useBinding(value: unknown, scope: Scope): [Json | undefined, (next: Json) => void] {
  const { write } = useRender()
  const path = bindingPath(value)
  const current = resolve(value, scope)
  const set = (next: Json) => {
    if (path !== null) write(joinPointer(scope.base, path), next)
  }
  return [current, set]
}

function ButtonView({ c, scope, depth, aria }: { c: A2uiComponent; scope: Scope; depth: number; aria?: string }) {
  const { surface, act, disabled } = useRender()
  const [busy, setBusy] = useState(false)
  const problem = failedCheck(c, scope)
  const variant = resolveString(c.variant, scope) || (c.primary === true ? 'primary' : 'default')
  const label = buttonLabel(c, scope)
  const click = async () => {
    const action = isObject(c.action) ? c.action : null
    if (!action) return
    const call = isObject(action.functionCall) ? action.functionCall : null
    if (call) {
      const name = call['@call'] ?? call.call
      const args = resolve(call.args ?? {}, scope)
      if (name === 'openUrl' && isObject(args)) {
        const url = safeUrl(String(args.url ?? ''))
        if (url) window.open(url, '_blank', 'noopener,noreferrer')
      }
      return
    }
    const event = isObject(action.event) ? action.event : action
    const name = typeof event.name === 'string' ? event.name : ''
    if (!name) return
    setBusy(true)
    try {
      await act(
        {
          name,
          surfaceId: surface.id,
          sourceComponentId: c.id,
          context: resolveContext(event.context, scope),
          userMessage: resolveString(event.userMessage, scope) || undefined,
        },
        label,
      )
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="a2ui-button-wrap">
      <button
        type="button"
        className={`a2ui-button ${variant}`}
        disabled={disabled || busy || problem !== null}
        aria-label={aria}
        title={problem ?? undefined}
        onClick={() => void click()}
      >
        {c.child !== undefined ? <Child id={c.child} scope={scope} depth={depth} /> : label}
      </button>
    </div>
  )
}

function buttonLabel(c: A2uiComponent, scope: Scope): string {
  if (c.label !== undefined || c.text !== undefined) return resolveString(c.label ?? c.text, scope)
  return ''
}

/** 1.0·0.9의 객체 형태와 0.8의 [{ key, value }] 형태를 모두 받는다. */
function resolveContext(raw: unknown, scope: Scope): JsonObject {
  if (Array.isArray(raw)) {
    const out: JsonObject = {}
    for (const entry of raw) if (isObject(entry) && typeof entry.key === 'string') out[entry.key] = resolve(entry.value, scope) ?? null
    return out
  }
  const resolved = resolve(raw ?? {}, scope)
  return isObject(resolved) ? (resolved as JsonObject) : {}
}

function Field({ label, problem, children }: { label: string; problem?: string | null; children: ReactNode }) {
  return (
    <label className="a2ui-field">
      {label && <span className="a2ui-label">{label}</span>}
      {children}
      {problem && <span className="a2ui-problem">{problem}</span>}
    </label>
  )
}

function CheckBoxView({ c, scope }: { c: A2uiComponent; scope: Scope }) {
  const { disabled } = useRender()
  const [value, set] = useBinding(c.value, scope)
  return (
    <label className="a2ui-check">
      <input type="checkbox" checked={value === true} disabled={disabled} onChange={(event) => set(event.target.checked)} />
      <span>{resolveString(c.label, scope)}</span>
    </label>
  )
}

function TextFieldView({ c, scope }: { c: A2uiComponent; scope: Scope }) {
  const { disabled } = useRender()
  const [value, set] = useBinding(c.value ?? c.text, scope)
  const [touched, setTouched] = useState(false)
  const variant = resolveString(c.variant ?? c.textFieldType, scope)
  const problem = touched ? failedCheck(c, scope) : null
  const text = value === undefined || value === null ? '' : String(value)
  const common = {
    value: text,
    disabled,
    placeholder: resolveString(c.placeholder, scope) || undefined,
    onBlur: () => setTouched(true),
  }
  return (
    <Field label={resolveString(c.label, scope)} problem={problem}>
      {variant === 'longText' ? (
        <textarea {...common} rows={3} onChange={(event) => set(event.target.value)} />
      ) : (
        <input
          {...common}
          type={variant === 'number' ? 'number' : variant === 'obscured' ? 'password' : 'text'}
          onChange={(event) => set(variant === 'number' && event.target.value !== '' ? Number(event.target.value) : event.target.value)}
        />
      )}
    </Field>
  )
}

function DateTimeView({ c, scope }: { c: A2uiComponent; scope: Scope }) {
  const { disabled } = useRender()
  const [value, set] = useBinding(c.value, scope)
  const date = c.enableDate !== false
  const time = c.enableTime === true
  const type = date && time ? 'datetime-local' : time ? 'time' : 'date'
  const text = value === undefined || value === null ? '' : String(value)
  const shown = type === 'datetime-local' ? text.slice(0, 16) : type === 'date' ? text.slice(0, 10) : text
  return (
    <Field label={resolveString(c.label, scope)}>
      <input
        type={type}
        value={shown}
        disabled={disabled}
        min={resolveString(c.min, scope) || undefined}
        max={resolveString(c.max, scope) || undefined}
        onChange={(event) => set(event.target.value)}
      />
    </Field>
  )
}

function ChoiceView({ c, scope }: { c: A2uiComponent; scope: Scope }) {
  const { disabled } = useRender()
  const [value, set] = useBinding(c.value ?? c.selections, scope)
  const options = resolve(c.options, scope)
  const list = Array.isArray(options) ? (options as unknown[]).filter(isObject) : []
  const single = resolveString(c.variant, scope) === 'mutuallyExclusive' || c.maxAllowedSelections === 1
  const selected = Array.isArray(value) ? value.map(String) : value === undefined || value === null ? [] : [String(value)]
  const toggle = (option: string) => {
    if (single) set([option])
    else set(selected.includes(option) ? selected.filter((item) => item !== option) : [...selected, option])
  }
  return (
    <Field label={resolveString(c.label ?? c.description, scope)}>
      <div className="a2ui-choices" role={single ? 'radiogroup' : 'group'}>
        {list.map((option) => {
          const optionValue = String(option.value ?? option.label)
          const on = selected.includes(optionValue)
          return (
            <button
              key={optionValue}
              type="button"
              role={single ? 'radio' : 'checkbox'}
              aria-checked={on}
              className={`a2ui-chip ${on ? 'on' : ''}`}
              disabled={disabled}
              onClick={() => toggle(optionValue)}
            >
              {String(option.label ?? option.value)}
            </button>
          )
        })}
      </div>
    </Field>
  )
}

function SliderView({ c, scope }: { c: A2uiComponent; scope: Scope }) {
  const { disabled } = useRender()
  const [value, set] = useBinding(c.value, scope)
  const min = Number(resolve(c.min ?? c.minValue, scope) ?? 0)
  const max = Number(resolve(c.max ?? c.maxValue, scope) ?? 100)
  const steps = Number(resolve(c.steps, scope) ?? 0)
  const step = steps > 0 ? (max - min) / steps : Number(resolve(c.step, scope) ?? 1)
  const number = typeof value === 'number' ? value : Number(value ?? min)
  return (
    <Field label={resolveString(c.label, scope)}>
      <div className="a2ui-slider">
        <input type="range" min={min} max={max} step={step} value={number} disabled={disabled} onChange={(event) => set(Number(event.target.value))} />
        <output>{number}</output>
      </div>
    </Field>
  )
}

// ── Peter 확장: 차트 ──

const CHART_COLORS = ['var(--accent)', '#f59e0b', '#10b981', '#ef4444', '#8b5cf6', '#06b6d4']

function ChartView({ c, scope, aria }: { c: A2uiComponent; scope: Scope; aria?: string }) {
  const kind = resolveString(c.type ?? c.chartType, scope) === 'line' ? 'line' : 'bar'
  const labelsRaw = resolve(c.labels, scope)
  const seriesRaw = resolve(c.series, scope)
  const labels = Array.isArray(labelsRaw) ? labelsRaw.map((label) => String(label)) : []
  const series = (Array.isArray(seriesRaw) ? (seriesRaw as unknown[]).filter(isObject) : []).map((item) => ({
    name: String(item.name ?? ''),
    values: Array.isArray(item.values) ? item.values.map(Number) : [],
  }))
  const title = resolveString(c.title, scope)
  const count = Math.max(labels.length, ...series.map((item) => item.values.length), 1)
  const peak = Math.max(1e-9, ...series.flatMap((item) => item.values.filter(Number.isFinite)))
  const width = 320
  const height = 160
  const left = 8
  const bottom = 18
  const plot = height - bottom - 6
  const slot = (width - left * 2) / count
  const y = (value: number) => 6 + plot - (Math.max(0, value) / peak) * plot
  return (
    <figure className="a2ui-chart" aria-label={aria ?? title}>
      {title && <figcaption>{title}</figcaption>}
      <svg viewBox={`0 0 ${width} ${height}`} role="img">
        <line x1={left} x2={width - left} y1={6 + plot} y2={6 + plot} stroke="var(--border-strong)" />
        {series.map((item, s) =>
          kind === 'bar' ? (
            item.values.map((value, i) => {
              const barWidth = (slot * 0.7) / series.length
              const x = left + i * slot + slot * 0.15 + s * barWidth
              return (
                <rect key={`${s}-${i}`} x={x} y={y(value)} width={barWidth} height={6 + plot - y(value)} rx={2} fill={CHART_COLORS[s % CHART_COLORS.length]}>
                  <title>{`${item.name ? `${item.name} · ` : ''}${labels[i] ?? i}: ${value}`}</title>
                </rect>
              )
            })
          ) : (
            <polyline
              key={s}
              fill="none"
              stroke={CHART_COLORS[s % CHART_COLORS.length]}
              strokeWidth={2}
              points={item.values.map((value, i) => `${left + i * slot + slot / 2},${y(value)}`).join(' ')}
            />
          ),
        )}
        {labels.map((label, i) => (
          <text key={i} x={left + i * slot + slot / 2} y={height - 4} textAnchor="middle" fontSize={10} fill="var(--muted)">
            {label}
          </text>
        ))}
      </svg>
      {series.length > 1 && (
        <div className="a2ui-legend">
          {series.map((item, s) => (
            <span key={s}>
              <i style={{ background: CHART_COLORS[s % CHART_COLORS.length] }} />
              {item.name}
            </span>
          ))}
        </div>
      )}
    </figure>
  )
}

/** 메시지 목록만으로 화면들을 그린다. 아티팩트 패널처럼 채팅 밖에서 A2UI를 띄울 때 쓴다. */
export function A2uiMessagesView({ messages, inputKey, onAction }: { messages: unknown[]; inputKey: string; onAction: A2uiActionHandler }) {
  const set = applyMessages(messages)
  return (
    <>
      {Object.values(set.surfaces).map((surface) => (
        <A2uiSurfaceView key={surface.id} surface={surface} inputKey={`${inputKey}:${surface.id}`} onAction={onAction} />
      ))}
    </>
  )
}
