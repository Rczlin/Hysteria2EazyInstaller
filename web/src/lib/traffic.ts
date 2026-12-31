import type { Point, Traffic } from './api'

// Sparse UTC history contains only dates with recorded transfers. Keep gaps at
// their calendar positions and distinguish missing records from a measured zero.
export function recentUsage(data: Traffic) {
  const now = data.serverTime ?? (data.available && data.live.length ? data.live[data.live.length - 1].time * 1000 : Date.now())
  const totals = new Map(data.days.map(day => [day.date, day.down + day.up]))
  const hasTotals = data.available || data.days.length > 0
  return Array.from({ length: 7 }, (_, i) => {
    const date = new Date(now - (6 - i) * 86_400_000).toISOString().slice(0, 10)
    const today = i === 6
    const bytes = today && hasTotals ? data.today : totals.get(date)
    return { date, today, bytes }
  })
}

export function recentSamples(points: Point[], minutes: number) {
  const end = points.at(-1)?.time
  return end === undefined ? [] : points.filter(point => point.time >= end - minutes * 60)
}

export function summarizeDays(history: Traffic['days'], limit: number) {
  const days = [...history].sort((a, b) => b.date.localeCompare(a.date)).slice(0, limit || undefined)
  let down = 0, up = 0, max = 1
  for (const day of days) {
    down += day.down
    up += day.up
    max = Math.max(max, day.down + day.up)
  }
  return { days, down, up, max }
}

const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB']
function unitIndex(bytes: number) {
  let index = 0
  while (index < units.length - 1 && bytes >= 1024 ** (index + 1)) index++
  return index
}

export function quantity(bytes: number, rate = false) {
  const index = unitIndex(bytes)
  const value = bytes / 1024 ** index
  const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2
  return [String(Number(value.toFixed(digits))), units[index] + (rate ? '/s' : '')] as const
}

export function format(bytes: number, rate = false) {
  return quantity(bytes, rate).join(' ')
}

// Pick one unit for the whole axis and round the interval up in that unit.
export function rateScale(peak: number) {
  const index = unitIndex(peak)
  const factor = 1024 ** index
  const interval = Math.max(1, peak / 4) / factor
  const power = 10 ** Math.floor(Math.log10(interval))
  const step = ([1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find(n => n * power >= interval) ?? 10) * power
  return {
    max: 4 * step * factor,
    labels: [4, 3, 2, 1, 0].map(i => i ? Number((step * i).toFixed(2)) + ' ' + units[index] + '/s' : '0'),
  }
}

export function splitSamples(points: Point[]) {
  const groups: Point[][] = []
  points.forEach((point, i) => {
    if (!i || point.time - points[i - 1].time > 9) groups.push([])
    groups[groups.length - 1].push(point)
  })
  return groups
}

// systemd prints a local timestamp. Only use zones with an unambiguous offset.
// In other cases the panel still shows the original start time in node details.
export function uptime(since: string, now = Date.now()) {
  const match = /^(?:\w{3} )?(\d{4}-\d\d-\d\d)[ T](\d\d:\d\d:\d\d) ?(UTC|GMT|Z|[+-]\d\d(?::?\d\d)?)$/.exec(since)
  if (!match) return
  const [, date, time, zone] = match
  const offset = zone.replace(/^(UTC|GMT)$/, 'Z').replace(/^([+-]\d\d)$/, '$1:00').replace(/^([+-]\d\d)(\d\d)$/, '$1:$2')
  const minutes = Math.floor((now - Date.parse(date + 'T' + time + offset)) / 60000)
  if (!Number.isFinite(minutes) || minutes < 0) return
  const hours = Math.floor(minutes / 60)
  const days = Math.floor(hours / 24)
  if (days) return days + ' 天' + (hours % 24 ? ' ' + hours % 24 + ' 小时' : '')
  if (hours) return hours + ' 小时' + (minutes % 60 ? ' ' + minutes % 60 + ' 分钟' : '')
  return minutes ? minutes + ' 分钟' : '不到 1 分钟'
}
