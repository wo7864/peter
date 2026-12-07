import { describe, expect, it } from 'vitest'
import { labelOf, type RouterRoles, withRole } from './model'

const roles: RouterRoles = {
  think: 'claude:claude-opus-5-5',
  code: 'gemini:gemini-4-hydrogen-medium',
  options: [
    { id: 'claude:claude-opus-5-5', label: 'Claude Opus 5.5' },
    { id: 'gemini:gemini-4-neon-medium', label: 'Gemini Neon' },
    { id: 'gemini:gemini-4-hydrogen-medium', label: 'Gemini Hydrogen' },
  ],
}

describe('router roles', () => {
  it('switches one role and keeps the other', () => {
    const next = withRole(roles, 'think', 'gemini:gemini-4-neon-medium')
    expect(next.think).toBe('gemini:gemini-4-neon-medium')
    expect(next.code).toBe(roles.code)
  })

  it('ignores a model that is not offered', () => {
    expect(withRole(roles, 'think', 'nope')).toBe(roles)
  })

  it('shows a friendly label and falls back to the id', () => {
    expect(labelOf(roles, 'gemini:gemini-4-neon-medium')).toBe('Gemini Neon')
    expect(labelOf(roles, 'x')).toBe('x')
  })
})
