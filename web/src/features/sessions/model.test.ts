import { describe, expect, it } from 'vitest'
import type { SessionInfo } from '../../shared/types/SessionInfo'
import { afterDelete, folderName, pickSession, placeLabel, sessionTime, sessionTitle } from './model'

function session(id: string, title: string | null = null): SessionInfo {
  return { id, title, created_at: 0, backend: 'codex', model: 'm', work_dir: null, repo: null, branch: null, running: false, project: null, role: null }
}

const list = [session('b', '두 번째'), session('a')]

describe('pickSession', () => {
  it('keeps the stored session when the server still has it', () => {
    expect(pickSession(list, 'a')).toBe('a')
  })

  it('falls back to the newest session, or none', () => {
    expect(pickSession(list, 'gone')).toBe('b')
    expect(pickSession(list, null)).toBe('b')
    expect(pickSession([], 'a')).toBeNull()
  })
})

describe('afterDelete', () => {
  it('moves to the next session when the open one is deleted', () => {
    expect(afterDelete(list, 'b', 'b')).toEqual({ list: [list[1]], current: 'a' })
    expect(afterDelete([list[0]], 'b', 'b')).toEqual({ list: [], current: null })
  })

  it('keeps the open session when another one is deleted', () => {
    expect(afterDelete(list, 'a', 'b').current).toBe('b')
  })
})

describe('labels', () => {
  it('uses a placeholder title before the first message', () => {
    expect(sessionTitle(list[0])).toBe('두 번째')
    expect(sessionTitle(list[1])).toBe('새 대화')
  })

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

describe('placeLabel', () => {
  it('shows the repo and branch of a worktree session', () => {
    expect(placeLabel({ work_dir: 'C:\\Users\\me\\.agent\\worktrees\\app-1', repo: 'C:/projects/app', branch: 'peter/1' })).toBe('📁 app · peter/1')
    expect(placeLabel({ work_dir: 'C:\\projects\\app', repo: null, branch: null })).toBe('📁 app')
    expect(placeLabel({ work_dir: null, repo: null, branch: null })).toBeNull()
  })
})
