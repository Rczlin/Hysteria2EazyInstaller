import assert from 'node:assert/strict'
import { test } from 'node:test'
import { post, session } from '../src/lib/api.ts'
import { panelConnection } from '../src/lib/connection.ts'
import { auditSummary, filterLogins } from '../src/lib/audit.ts'

const now = Date.parse('2026-12-31T14:00Z')

test('browser URL distinguishes TLS, local HTTP and exposed HTTP including private networks', () => {
  for (const hostname of ['localhost', '127.0.0.1', '[::1]', 'panel.example', '192.168.1.1', '[2001:db8::1]']) {
    const local = ['localhost', '127.0.0.1', '[::1]'].includes(hostname)
    const plain = panelConnection(new URL('http://' + hostname + ':8080'))
    assert.equal(plain.exposed, !local)
    assert.equal(plain.label, local ? '本地 HTTP' : '明文 HTTP')
    const tls = panelConnection(new URL('https://' + hostname + ':8080'))
    assert.equal(tls.label, 'HTTPS')
    assert.equal(tls.exposed, false)
  }
})

const hour = 3600000
const snapshot = {
  now, days: 30,
  events: [
    { time: now + 1, result: 'success', ip: '192.0.2.1', count: 1 },
    { time: now, result: 'limited', ip: '2001:db8::1', count: 15 },
    { time: now - hour, result: 'error', ip: '127.0.0.1', count: 1 },
    { time: now - 24 * hour, result: 'failed', ip: '2001:db8::1', count: 1 },
    { time: now - 24 * hour - 1, result: 'success', ip: '192.0.2.2', count: 1 },
    { time: now - 48 * hour, result: 'success', ip: '192.0.2.3', count: 1 },
  ],
}

test('last successful login may predate the day, totals include all attempts in merged records', () => {
  assert.deepEqual(auditSummary(snapshot), {
    latest: snapshot.events[4], totals: { success: 0, failed: 1, limited: 15, error: 1 },
  })
  const empty = { now, events: [] }
  assert.deepEqual(auditSummary(empty), { latest: undefined, totals: { success: 0, failed: 0, limited: 0, error: 0 } })
})

test('time windows use server time and combine with result and partial IPv6 filters', () => {
  assert.deepEqual(filterLogins(snapshot, 1, 'all', ''), snapshot.events.slice(1, 3))
  assert.deepEqual(filterLogins(snapshot, 24, 'failed', ' 2001:DB8 '), [snapshot.events[3]])
  assert.deepEqual(filterLogins(snapshot, 24, 'success', '192.0.2'), [])
  assert.deepEqual(filterLogins(snapshot, 168, 'success', '192.0.2'), snapshot.events.slice(4))
})

test('login errors distinguish credentials, proxy rejection and a missing session cookie', async t => {
  globalThis.window = { setTimeout, clearTimeout }
  t.after(() => { delete globalThis.window })
  let status = 401
  let error = '密码错误或登录已过期'
  t.mock.method(globalThis, 'fetch', async () => Response.json({ error }, { status }))
  const login = () => post('login', { password: 'placeholder' })
  await assert.rejects(session(), { status: 401, message: /会话未生效.*Cookie/ })
  await assert.rejects(login(), { status: 401, message: /面板密码错误/ })
  status = 403
  error = '面板地址或来源不匹配，请检查代理配置。'
  await assert.rejects(login(), { status, message: error })
  status = 429
  error = '正在验证密码，请稍后再试'
  await assert.rejects(login(), { status, message: error })
})
