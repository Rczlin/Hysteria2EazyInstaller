import assert from 'node:assert/strict'
import { test } from 'node:test'
import { candidateAddress, joinCommand, memberLabels, summarizeCluster } from '../src/lib/cluster.ts'

const now = Date.UTC(2027, 0, 2, 12) / 1000
const traffic = { now, available: true, down: 8, up: 3, online: 2, today: 40, month: 70, total: 125, days: [], live: [] }
const leader = {
  id: '1', name: '香港', group: '', addr: '10.0.0.1:9443', connected: true, lastSeen: now,
  status: { active: true }, traffic,
}
const node = { ...leader, id: '2', addr: null }
const cluster = { id: '1', leader: '1', auto: false }

test('absolute counters use only the latest report per id, even for duplicate names and out-of-order reports', () => {
  const newer = { ...node, traffic: { ...traffic, total: 5, month: 5, today: 5, down: 0, online: 0 } }
  const snapshot = { ...cluster, nodes: [leader, newer, { ...node, lastSeen: now - 1 }] }
  const summary = summarizeCluster(snapshot)
  assert.deepEqual(summary.usage, { count: 2, today: 45, month: 75, total: 130 })
  assert.deepEqual(summary.live, { count: 2, up: 6, down: 8, online: 2 })
  assert.deepEqual(summarizeCluster(snapshot).usage, summary.usage)
  assert.deepEqual(summary.nodes.map(member => member.id), ['1', '2'])
})

test('offline, old and missing reports never contribute to live rates or current usage coverage', () => {
  const summary = summarizeCluster({
    ...cluster, nodes: [
      leader, { ...node, connected: false },
      { ...node, id: '3', traffic: { ...traffic, now: now - 90 } },
      { ...node, id: '4', lastSeen: now - 120 },
      { ...node, id: '5', traffic: null, status: null },
    ]
  })
  assert.deepEqual(summary.live, { count: 1, down: 8, up: 3, online: 2 })
  assert.deepEqual(summary.usage, { count: 1, today: 40, month: 70, total: 125 })
  assert.equal(summary.nodes.find(member => member.id === '4').connected, false)
})

test('saved usage survives a stopped service or unavailable sampler, without reporting live zeroes', () => {
  const summary = summarizeCluster({
    ...cluster, nodes: [
      { ...leader, status: { active: false } },
      { ...node, traffic: { ...traffic, available: false } },
      { ...node, id: '3', traffic: { ...traffic, available: false, today: 0, month: 0, total: 0 } },
    ]
  })
  assert.equal(summary.live.count, 0)
  assert.deepEqual(summary.usage, { count: 2, today: 80, month: 140, total: 250 })
})

test('a fresh sample from the previous UTC day cannot inflate today’s usage', () => {
  const midnight = Date.UTC(2027, 1, 1) / 1000
  const summary = summarizeCluster({
    ...cluster, nodes: [
      { ...leader, lastSeen: midnight, traffic: null },
      { ...node, lastSeen: midnight, traffic: { ...traffic, now: midnight - 1 } },
    ]
  })
  assert.equal(summary.usage.count, 0)
  assert.equal(summary.live.count, 1)
})

test('HTTPS candidates use one canonical origin for the address and quoted join argument', () => {
  assert.equal(candidateAddress('HTTPS://HK-2.Example.COM:00443/'), 'https://hk-2.example.com')
  assert.equal(candidateAddress('https://2.a1:00001'), 'https://2.a1:1')
  assert.equal(candidateAddress('https://a.b:65535/'), 'https://a.b:65535')
  const command = joinCommand("北'区", 'https://HK.Example.com:8443/', 'A_b-12')
  assert.ok(command.endsWith(" cluster join '北'\\''区' 'https://hk.example.com:8443' <<< 'A_b-12'"))
})

test('join rejects ambiguous or unsafe origins before building a command', () => {
  for (const addr of [
    'hk.example.org', 'hk.example.org:443', 'http://hk.example.org', 'wss://hk.example.org',
    'https://user:pass@hk.example.org', 'https://@hk.example.org', 'https://hk.example.org/cluster/v1',
    'https://hk.example.org/.', 'https://hk.example.org//', 'https://hk.example.org?', 'https://hk.example.org/#',
    'https://hk.example.org\\', 'https://hk.%65xample.org', 'https://hk.example.org;id', "https://hk.example.org'$(id)",
    'https://hk.example.org ', ' https://hk.example.org', 'https://hk.\texample.org', 'https://hk.example.org\n',
    'https://hk.example.org\0', 'https://hk.\u202eexample.org', 'https://例子.org',
    'https://127.0.0.1', 'https://[::1]:443', 'https://127.1', 'https://a.0xff', 'https://a.0x', 'https://a.123',
    'https://localhost', 'https://hk..org', 'https://hk.org.', 'https://-hk.org', 'https://hk-.org', 'https://h_k.org',
    'https://hk.org:', 'https://hk.org:0', 'https://hk.org:+443', 'https://hk.org:000443', 'https://hk.org:65536',
  ]) assert.throws(() => joinCommand('南', addr, 'abc'), addr)
})

test('HTTPS voter names respect both label and full DNS length limits', () => {
  const label = 'a'.repeat(63)
  const host = `${label}.${label}.${label}.${'b'.repeat(61)}`
  assert.equal(candidateAddress(`https://${host}`), `https://${host}`)
  assert.throws(() => candidateAddress(`https://${host}b`))
  assert.throws(() => candidateAddress(`https://${label}b.org`))
})

test('join keeps shell metacharacters inside a single argument and sends the secret via stdin', () => {
  const command = joinCommand("北'区 $(id); $HOME!", null, 'A_b-12')
  assert.ok(command.endsWith(" cluster join '北'\\''区 $(id); $HOME!' <<< 'A_b-12'"))
  assert.ok(joinCommand('华东', '[fd00::2]:9443', 'abc').endsWith(" cluster join '华东' '[fd00::2]:9443' <<< 'abc'"))
  assert.ok(joinCommand('南', '10.0.1.2:9443', 'abc').endsWith(" cluster join '南' '10.0.1.2:9443' <<< 'abc'"))
  for (const addr of ['', 'host:9443', '1.2.3.4:65536', '256.0.0.1:123', '[::]:0', '10.0.0.1:22;id', '10.0.0.1:1\nid']) {
    assert.throws(() => joinCommand('南', addr, 'abc'))
  }
  for (const token of ['', "secret' ; id", 'abc\nmore']) assert.throws(() => joinCommand('南', null, token))
})

test('member labels enforce UTF-8 byte bounds and cannot introduce control characters or hidden newlines', () => {
  const max = '港'.repeat(21) + '1'
  assert.deepEqual(memberLabels(` ${max} `, '  '), { name: max, group: '' })
  assert.throws(() => memberLabels('  ', '华南'))
  for (const value of [max + '2', '北\n南', 'x\0', 'x\u2028y', 'a\u202eb']) {
    assert.throws(() => joinCommand(value, null, 'abc'))
    assert.throws(() => memberLabels('南', value))
  }
})
