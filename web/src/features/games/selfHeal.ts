import { useCallback, useEffect, useState } from 'react'
import { getJson, postJson } from '../../shared/api/http'

export interface BaselineMetricsView {
  sample_runs: number
  latest_run_number?: number
  avg_level: number
  max_level: number
  avg_gold: number
  purchase_runs: number
  nav_timeout_rate: number
}

export interface IncidentHistoryView {
  id: string
  key: string
  category?: string
  tier: string | null
  status: string
  summary: string
  changes?: string[]
  metrics_before?: BaselineMetricsView | null
  metrics_after?: BaselineMetricsView | null
  created_at_ms: number
}

export interface CircuitView {
  attempts: number
  max_attempts: number
  open: boolean
  last_error: string | null
}

export interface SelfHealStatusResponse {
  enabled: boolean
  busy: boolean
  draining: boolean
  state: {
    active_verification: {
      incident_id: string
      incident_key: string
      category?: string
      passed_runs: number
      target_runs: number
      tier: string
    } | null
    circuit_breakers: Record<string, CircuitView>
    history?: IncidentHistoryView[]
  }
}

const POLL_MS = 15_000

/** 셀프힐링 상태. 서비스가 꺼져 있으면 null이다. */
export function useSelfHeal(): { status: SelfHealStatusResponse | null; reload: () => void } {
  const [status, setStatus] = useState<SelfHealStatusResponse | null>(null)
  const reload = useCallback(() => {
    void getJson<SelfHealStatusResponse>('/api/self-heal/status')
      .then(setStatus)
      .catch(() => {})
  }, [])
  useEffect(() => {
    reload()
    const timer = window.setInterval(reload, POLL_MS)
    return () => window.clearInterval(timer)
  }, [reload])
  return { status, reload }
}

export const resetCircuit = (key: string) => postJson('/api/self-heal/reset', { incident_key: key })
