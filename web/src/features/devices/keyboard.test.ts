import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { DeviceInput } from '../../shared/types/DeviceInput'
import { InputQueue, deviceKey } from './keyboard'

describe('deviceKey', () => {
  it('maps editing and navigation keys and leaves characters to text input', () => {
    expect(deviceKey('Backspace')).toBe('delete')
    expect(deviceKey('ArrowLeft')).toBe('left')
    expect(deviceKey('a')).toBeNull()
    expect(deviceKey('Enter', 'android', { ctrl: true, alt: false, meta: false, shift: false })).toBeNull()
  })

  it('maps browser keys and shortcut combos', () => {
    const none = { ctrl: false, alt: false, meta: false, shift: false }
    expect(deviceKey('Backspace', 'browser')).toBe('backspace')
    expect(deviceKey('Escape', 'browser')).toBe('escape')
    expect(deviceKey('PageDown', 'browser')).toBe('page_down')
    expect(deviceKey('a', 'browser')).toBeNull()
    expect(deviceKey('a', 'browser', { ...none, ctrl: true })).toBe('ctrl+a')
    expect(deviceKey('Tab', 'browser', { ...none, shift: true })).toBe('shift+tab')
    expect(deviceKey('v', 'browser', { ...none, ctrl: true })).toBeNull()
  })
})

describe('InputQueue', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('batches typed characters and keeps order with keys', async () => {
    const sent: DeviceInput[] = []
    const queue = new InputQueue(async (input) => {
      sent.push(input)
    }, () => {})

    queue.typeText('h')
    queue.typeText('i')
    queue.send({ type: 'key', key: 'enter' })
    queue.typeText('!')
    await vi.runAllTimersAsync()

    expect(sent).toEqual([
      { type: 'text', text: 'hi' },
      { type: 'key', key: 'enter' },
      { type: 'text', text: '!' },
    ])
  })

  it('reports failures and keeps sending later input', async () => {
    const errors: unknown[] = []
    const sent: DeviceInput[] = []
    const queue = new InputQueue(
      async (input) => {
        if (input.type === 'text' && input.text === 'bad') throw new Error('nope')
        sent.push(input)
      },
      (cause) => errors.push(cause),
    )

    queue.typeText('bad')
    await vi.runAllTimersAsync()
    queue.send({ type: 'key', key: 'back' })
    await vi.runAllTimersAsync()

    expect(errors).toHaveLength(1)
    expect(sent).toEqual([{ type: 'key', key: 'back' }])
  })
})
