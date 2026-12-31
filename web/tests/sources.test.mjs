import assert from 'node:assert/strict'
import { test } from 'node:test'
import { sourceGroups } from '../src/lib/sources.ts'

const now = Date.parse('2026-12-31T14:00Z')
const hour = 3600000
const snapshot = {
  now, known: ['192.0.2.7', '192.0.2.8'],
  events: [
    { ip: '192.0.2.7', port: 1000, time: now - hour, local: false },
    { ip: '2001:db8::1', port: 5000, time: now - 24 * hour, local: false },
    { ip: '127.0.0.1', port: 443, time: now - 300, local: true },
    { ip: '192.0.2.7', port: 1010, time: now, local: false },
    { ip: '203.0.113.9', port: 1010, time: now - 168 * hour - 1, local: false },
    { ip: '203.0.113.9', port: 1010, time: now + hour, local: false },
  ],
}

test('groups reconnections by IP, preserving source ports newest first', () => {
  const rows = sourceGroups(snapshot, 168)
  assert.deepEqual(rows.map(row => [row.ip, row.state]), [
    ['192.0.2.7', 'known'], ['127.0.0.1', 'local'], ['2001:db8::1', 'unknown'],
  ])
  assert.deepEqual(rows[0].events.map(e => e.port), [1010, 1000])
  assert.equal(snapshot.events[0].port, 1000)
})

test('rolling ranges use the server clock and include exact boundaries', () => {
  assert.equal(sourceGroups(snapshot, 1).length, 2)
  assert.equal(sourceGroups(snapshot, 1)[0].events.length, 2)
  assert.equal(sourceGroups(snapshot, 24).length, 3)
  assert.deepEqual(sourceGroups({ ...snapshot, events: [] }, 168), [])
})

test('local checks never count as unknown and changing marks does not affect event counts', () => {
  const unmarked = sourceGroups({ ...snapshot, known: [] }, 168)
  assert.deepEqual(unmarked.map(row => row.state), ['unknown', 'local', 'unknown'])
  assert.equal(unmarked[0].events.length, 2)
})
