import { describe, expect, it } from 'vitest'
import { milestoneDone, parseJournal } from './journal'

const JOURNAL = `# Inflation RPG 진행 기록

목표: 맵 74 보스 28 처치(엔딩). 판마다 한 항목.

판 1 (캐릭터 0): 최종 Lv 470. 보스 처치 없음.
- 산 것: Bowie Knife
- 다음 판: 보스 0을 노린다.

판 2 종료: Lv 537, 보스 0 격파.
`

describe('parseJournal', () => {
  it('reads entries newest first and skips the header', () => {
    const entries = parseJournal(JOURNAL)
    expect(entries.map((entry) => entry.title)).toEqual(['판 2 종료', '판 1 (캐릭터 0)'])
    expect(entries[0].run).toBe(2)
    expect(entries[1].lines).toEqual(['최종 Lv 470. 보스 처치 없음.', '산 것: Bowie Knife', '다음 판: 보스 0을 노린다.'])
  })
})

describe('milestoneDone', () => {
  const boss = (n: number) => ({ title: `보스 ${n}`, detail: '', marks: [`보스${n}격파`] })

  it('matches marks ignoring spaces', () => {
    expect(milestoneDone(JOURNAL, boss(0))).toBe(true)
  })

  it('does not match other bosses or "보스 처치 없음"', () => {
    expect(milestoneDone(JOURNAL, boss(1))).toBe(false)
    expect(milestoneDone('보스 28 격파', boss(2))).toBe(false)
  })

  it('ignores the goal header', () => {
    expect(milestoneDone('목표: 맵 74 보스 28 격파(엔딩).\n\n판 1: 보스 없음', boss(28))).toBe(false)
  })
})
