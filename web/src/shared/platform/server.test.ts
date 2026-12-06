import { afterEach, describe, expect, it } from 'vitest'
import { apiUrl, getServerUrl, normalizeServerUrl, setServerUrl, wsUrl } from './server'

describe('platform/server', () => {
  afterEach(() => {
    setServerUrl('')
  })

  it('normalizes trailing slashes and whitespace', () => {
    expect(normalizeServerUrl('  http://127.0.0.1:7878/// ')).toBe('http://127.0.0.1:7878')
    expect(normalizeServerUrl('')).toBe('')
  })

  it('builds relative api paths when server url is empty', () => {
    expect(apiUrl('/api/health', '')).toBe('/api/health')
    expect(apiUrl('api/health', '')).toBe('/api/health')
  })

  it('builds absolute http and ws urls for desktop or remote server', () => {
    expect(apiUrl('/api/token', 'http://127.0.0.1:7878/')).toBe('http://127.0.0.1:7878/api/token')
    expect(wsUrl('/ws/calendar', 'http://127.0.0.1:7878')).toBe('ws://127.0.0.1:7878/ws/calendar')
    expect(wsUrl('/ws/events?session=1', 'https://peter.example.com/')).toBe(
      'wss://peter.example.com/ws/events?session=1',
    )
  })

  it('stores and clears current server url', () => {
    setServerUrl('http://127.0.0.1:7878/')
    expect(getServerUrl()).toBe('http://127.0.0.1:7878')
    expect(apiUrl('/api/health')).toBe('http://127.0.0.1:7878/api/health')
    setServerUrl('')
    expect(getServerUrl()).toBe('')
  })
})
