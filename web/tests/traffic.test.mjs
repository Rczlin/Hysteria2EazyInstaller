import assert from 'node:assert/strict'
import { test } from 'node:test'
import { recentUsage } from '../src/lib/traffic.ts'
import { localTime, selectedRange } from '../src/lib/plot-window.ts'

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

test('local time filtering preserves seconds across midnight and respects the server window', () => {
  const end = new Date(2027, 0, 1, 0, 0, 2).getTime() / 1000
  const start = end - 5
  assert.equal(localTime(start), '2026-12-31T23:59:57')
  assert.deepEqual(selectedRange(localTime(start), localTime(end), end), { start, end })
  assert.deepEqual(selectedRange(localTime(end - 15552000), localTime(end), end), { start: end - 15552000, end })
  for (const [a, b] of [[end, start], [end - 4, end], [end - 15552001, end], [start, end + 1]]) {
    assert.equal(selectedRange(localTime(a), localTime(b), end), undefined)
  }
  assert.equal(selectedRange('', localTime(end), end), undefined)
})
