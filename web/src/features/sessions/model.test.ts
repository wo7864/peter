import { describe, expect, it } from 'vitest'
import { folderName, sessionTime } from './model'

describe('sessionTime', () => {
  it('shows only the time for today', () => {
    const now = new Date(2026, 10, 17, 15, 0)
    expect(sessionTime(new Date(2026, 10, 17, 9, 5).getTime(), now)).not.toContain('/')
    expect(sessionTime(new Date(2026, 10, 3, 9, 5).getTime(), now)).toMatch(/^11\/3 /)
  })
})

describe('folderName', () => {
  it('shows the last folder of a Windows or POSIX path', () => {
    expect(folderName('C:\\projects\\agent\\')).toBe('agent')
    expect(folderName('/home/me/app')).toBe('app')
    expect(folderName(null)).toBeNull()
  })
})
