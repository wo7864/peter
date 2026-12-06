import { describe, expect, it } from 'vitest'
import { decodeBase64Url, deviceLabel, hashOf, isIosUserAgent } from './push'

const IPHONE =
  'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1'
const MAC = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15'
const WINDOWS = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36'

describe('push platform helpers', () => {
  it('recognizes iOS devices, including iPadOS that looks like a Mac', () => {
    expect(isIosUserAgent(IPHONE)).toBe(true)
    expect(isIosUserAgent(MAC, 5)).toBe(true)
    expect(isIosUserAgent(MAC, 0)).toBe(false)
    expect(isIosUserAgent(WINDOWS)).toBe(false)
  })

  it('labels devices for the subscription list', () => {
    expect(deviceLabel(IPHONE)).toBe('iPhone')
    expect(deviceLabel(MAC, 5)).toBe('iPad')
    expect(deviceLabel(MAC)).toBe('Mac')
    expect(deviceLabel(WINDOWS)).toBe('Windows')
  })

  it('decodes URL-safe base64 VAPID keys without padding', () => {
    expect(Array.from(decodeBase64Url('AQID'))).toEqual([1, 2, 3])
    expect(Array.from(decodeBase64Url('_-8'))).toEqual([255, 239])
    expect(decodeBase64Url('B'.repeat(87)).length).toBe(65)
  })

  it('extracts the in-app hash from a notification url', () => {
    expect(hashOf('/#calendar/week/2026-12-06/ev%201')).toBe('#calendar/week/2026-12-06/ev%201')
    expect(hashOf('/')).toBe('')
  })
})
