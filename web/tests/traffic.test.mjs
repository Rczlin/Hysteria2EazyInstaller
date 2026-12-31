import assert from 'node:assert/strict'
import { test } from 'node:test'
import { recentSamples, recentUsage } from '../src/lib/traffic.ts'

test('the week ends on the server UTC date and preserves missing dates across years', () => {
  const week = recentUsage({
    serverTime: Date.parse('2027-01-01T00:00:01Z'),
    available: true, today: 0,
    live: [{ time: Date.parse('2026-12-31T23:59:59Z') / 1000 }],
    days: [
      { date: '2026-12-25', down: 13, up: 2 },
      { date: '2026-12-27', down: 20, up: 4 },
      { date: '2026-12-31', down: 10, up: 5 },
    ],
  })
  assert.equal(week[0].date, '2026-12-26')
  assert.deepEqual(week.map(day => day.bytes), [undefined, 24, undefined, undefined, undefined, 15, 0])
  assert.deepEqual(week[6], { date: '2027-01-01', bytes: 0, today: true })
})

test('a missing Date header can use a fresh sample and unavailable data is not zero', () => {
  const data = { available: true, today: 30, days: [], live: [{ time: Date.UTC(2026, 2, 1) / 1000 }] }
  assert.deepEqual(recentUsage(data)[6], { date: '2026-03-01', bytes: 30, today: true })
  assert.equal(recentUsage({ ...data, available: false, today: 0 })[6].bytes, undefined)
})

test('chart windows use timestamps, including the start boundary, without filling outages', () => {
  const samples = [4, 186, 300, 305, 306, 345, 366].map(time => ({ time, up: 0, down: 0 }))
  assert.deepEqual(recentSamples(samples, 1), samples.slice(4))
  assert.deepEqual(recentSamples(samples, 3), samples.slice(1))
  assert.deepEqual(recentSamples(samples, 6), samples.slice(1))
  assert.deepEqual(recentSamples([], 1), [])
})
