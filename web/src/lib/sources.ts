import type { SourceEvent, Sources } from './api'

export type SourceGroup = {
  ip: string
  state: 'unknown' | 'known' | 'local'
  events: SourceEvent[]
}

// A reconnect often has a different source port. Count sessions, not devices.
export function sourceGroups(data: Sources, hours: number) {
  const since = data.now - hours * 3600000
  const known = new Set(data.known)
  const groups = new Map<string, SourceGroup>()
  for (const event of data.events) {
    if (event.time < since || event.time > data.now) continue
    const { ip, local } = event
    let group = groups.get(ip)
    if (!group) {
      group = { ip, state: local ? 'local' : known.has(ip) ? 'known' : 'unknown', events: [] }
      groups.set(ip, group)
    }
    group.events.push(event)
  }
  const rows = [...groups.values()]
  for (const row of rows) row.events.sort((a, b) => b.time - a.time)
  return rows.sort((a, b) => b.events[0].time - a.events[0].time)
}
