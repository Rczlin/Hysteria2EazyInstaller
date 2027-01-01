import assert from 'node:assert/strict'
import { test } from 'node:test'
import { panRange, sampleNear, splitSamples, zoomRange } from '../src/lib/plot-window.ts'

const now = 1_800_000_000
const oldest = 1_784_448_000

test('zoom stays anchored at the pointer across successive wheel events', () => {
  const range = { start: now - 900, end: now - 100 }
  const closer = zoomRange(range, 0.5, 0.25, now)
  assert.deepEqual(closer, { start: now - 800, end: now - 400 })
  assert.deepEqual(zoomRange(closer, 0.5, 0.25, now), { start: now - 750, end: now - 550 })
  assert.deepEqual(zoomRange(closer, 2, 0.25, now), range)
})

test('zoom rounds to seconds and can inspect a single five-second sample', () => {
  const range = { start: now - 41, end: now }
  assert.deepEqual(zoomRange(range, 0.4, 1, now), { start: now - 16, end: now })
  assert.deepEqual(zoomRange(range, 0.01, 0, now), { start: now - 41, end: now - 36 })
  assert.deepEqual(zoomRange(range, 0.01, 1, now), { start: now - 5, end: now })
})

test('zoom out shifts the window at either edge and stops at 180 days', () => {
  assert.deepEqual(zoomRange({ start: now - 30, end: now }, 2, 0.5, now), { start: now - 60, end: now })
  assert.deepEqual(zoomRange({ start: oldest, end: oldest + 30 }, 2, 0.5, now), { start: oldest, end: oldest + 60 })
  assert.deepEqual(zoomRange({ start: oldest, end: now - 100 }, 2, 1, now), { start: oldest, end: now })
})

test('a drag can travel multiple chart widths and keeps its span at both limits', () => {
  const range = { start: now - 120, end: now - 90 }
  assert.deepEqual(panRange(range, -65.2, now), { start: now - 185, end: now - 155 })
  assert.deepEqual(panRange(range, 200, now), { start: now - 30, end: now })
  assert.deepEqual(panRange(range, -16_000_000, now), { start: oldest, end: oldest + 30 })
})

function samples(...times) {
  return times.map(time => ({ time, up: 0, down: 0 }))
}

test('a clipped first bucket joins its neighbor, but missing buckets break the line', () => {
  const points = samples(now - 38, now - 35, now - 30, now - 20, now - 15, now - 5)
  assert.deepEqual(splitSamples(points, 5, now), [points.slice(0, 3), points.slice(3, 5), points.slice(5)])
  const wide = samples(now - 1200, now - 900, now - 300)
  assert.deepEqual(splitSamples(wide, 300, now), [wide.slice(0, 2), wide.slice(2)])
  assert.deepEqual(splitSamples([], 5, now), [])
})

test('the seven-day transition connects consecutive minutes then detects five-second gaps', () => {
  const boundary = now - 604_800
  const points = samples(boundary - 240, boundary - 120, boundary - 60, boundary, boundary + 5, boundary + 15)
  assert.deepEqual(splitSamples(points, 5, now + 23), [points.slice(0, 1), points.slice(1, 5), points.slice(5)])
})

test('hovering a gap does not report an unrelated rate, but sparse points remain selectable', () => {
  const points = samples(now - 300, now - 10, now - 5)
  assert.equal(sampleNear(points, now - 150, 5, now, 10), undefined)
  assert.equal(sampleNear(points, now - 309, 5, now, 10), points[0])
  assert.equal(sampleNear(points, now - 7, 5, now, 1), points[2])
  assert.equal(sampleNear(samples(now - 5), now - 1, 5, now, 0.5)?.time, now - 5)
  assert.equal(sampleNear([], now - 1, 5, now, 1), undefined)
})
