import type { Point } from './api'

export const HISTORY_SECONDS = 180 * 86_400
export const MIN_SPAN = 5

type Range = { start: number; end: number }

export function localTime(seconds: number) {
  const date = new Date(seconds * 1000)
  return new Date(date.getTime() - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 19)
}

function localSeconds(value: string) {
  const seconds = Date.parse(value) / 1000
  // Browsers omit :00. Reject invalid dates and skipped hours normalized by Date.parse.
  if (Number.isFinite(seconds) && localTime(seconds) === (value.length === 16 ? `${value}:00` : value)) return seconds
}

export function selectedRange(from: string, to: string, now: number) {
  const start = localSeconds(from), end = localSeconds(to)
  if (start === undefined || end === undefined || start < now - HISTORY_SECONDS || end > now || end - start < MIN_SPAN) return
  return { start, end }
}

function boundedRange(start: number, span: number, now: number) {
  start = Math.max(now - HISTORY_SECONDS, Math.min(now - span, Math.round(start)))
  return { start, end: start + span }
}

export function zoomRange({ start, end }: Range, factor: number, anchor: number, now: number) {
  const duration = end - start
  const span = Math.max(MIN_SPAN, Math.min(HISTORY_SECONDS, Math.round(duration * factor)))
  return boundedRange(start + (duration - span) * anchor, span, now)
}

export function panRange({ start, end }: Range, seconds: number, now: number) {
  return boundedRange(start + seconds, end - start, now)
}

// The server compacts only complete minutes. A short window may straddle
// the cutoff and include both minute buckets and fine-grained samples.
function bucketEnd(time: number, step: number, now: number) {
  const cutoff = Math.floor((now - 7 * 86_400) / 60) * 60
  const width = time < cutoff ? Math.max(60, step) : step
  return (Math.floor(time / width) + 1) * width
}

export function splitSamples(points: Point[], step: number, now: number) {
  const groups: Point[][] = []
  for (let i = 0; i < points.length; i++) {
    if (!i || points[i].time > bucketEnd(points[i - 1].time, step, now)) groups.push([])
    groups[groups.length - 1].push(points[i])
  }
  return groups
}

export function sampleNear(points: Point[], time: number, step: number, now: number, tolerance: number) {
  let low = 0, high = points.length
  while (low < high) {
    const mid = Math.floor((low + high) / 2)
    if (points[mid].time <= time) low = mid + 1
    else high = mid
  }
  const before = points[low - 1], after = points[low]
  const withinBucket = before && time < bucketEnd(before.time, step, now)
  if (after && (!before || after.time - time < time - before.time)
    && (withinBucket || after.time - time <= tolerance)) return after
  if (before && (withinBucket || time - before.time <= tolerance)) return before
}
