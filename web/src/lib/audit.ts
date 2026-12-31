import type { LoginAudit, LoginEvent } from './api'

export type LoginResult = LoginEvent['result'] | 'all'

export function auditSummary({ events, now }: LoginAudit) {
  const totals = { success: 0, failed: 0, limited: 0, error: 0 }
  let latest: LoginEvent | undefined
  for (const event of events) {
    if (event.time > now) continue
    if (event.result === 'success' && (!latest || event.time > latest.time)) latest = event
    if (event.time >= now - 86400000) totals[event.result] += event.count
  }
  return { latest, totals }
}

export function filterLogins({ events, now }: LoginAudit, hours: number, result: LoginResult, ip: string) {
  const since = now - hours * 3600000
  const search = ip.trim().toLowerCase()
  return events.filter(event => event.time >= since && event.time <= now &&
    (result === 'all' || event.result === result) && event.ip.toLowerCase().includes(search))
}
