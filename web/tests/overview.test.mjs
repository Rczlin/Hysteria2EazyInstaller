import assert from 'node:assert/strict'
import { test } from 'node:test'
import { uptime, splitSamples, rateScale, summarizeDays } from '../src/lib/traffic.ts'

test('service uptime uses the server clock, never the browser timezone', () => {
  const now = Date.parse('2027-01-01T03:25:40Z')
  assert.equal(uptime('Sun 2026-12-20 04:05:00 UTC', now), '11 天 23 小时')
  assert.equal(uptime('Fri 2027-01-01 10:00:00 +08', now), '1 小时 25 分钟')
  assert.equal(uptime('Fri 2027-01-01 08:30:00 +0530', now), '25 分钟')
  assert.equal(uptime('2027-01-01T03:25:00Z', now), '不到 1 分钟')
  for (const time of ['', 'n/a', 'Fri 2027-01-01 11:00:00 CST', '2027-01-02T10:00:00Z']) {
    assert.equal(uptime(time, now), undefined)
  }
})

test('charts do not connect across missing samples', () => {
  const points = [3, 6, 15, 25, 28, 44].map(time => ({ time, up: 0, down: 0 }))
  assert.deepEqual(splitSamples(points), [points.slice(0, 3), points.slice(3, 5), points.slice(5)])
  assert.deepEqual(splitSamples([]), [])
})

test('a traffic selection only includes the requested records, newest first', () => {
  const days = [
    { date: '2027-01-02', down: 5, up: 3 },
    { date: '2026-12-29', down: 12, up: 4 },
    { date: '2027-01-01', down: 1, up: 4 },
  ]
  assert.deepEqual(summarizeDays(days, 2), { days: [days[0], days[2]], down: 6, up: 7, max: 8 })
  assert.deepEqual(summarizeDays(days, 0), { days: [days[0], days[2], days[1]], down: 18, up: 11, max: 16 })
  assert.deepEqual(summarizeDays([], 7), { days: [], up: 0, down: 0, max: 1 })
})

test('rate axes cover the largest sample even when changing units', () => {
  for (const peak of [0, 0.1, 19, 1023, 1024, 99000, 1.5 * 2 ** 20, 4.1 * 2 ** 40]) {
    const { max, labels } = rateScale(peak)
    assert.ok(max > 0 && max >= peak)
    assert.equal(new Set(labels).size, 5)
    assert.equal(labels.at(-1), '0')
  }
})
