import assert from 'node:assert/strict'
import { test } from 'node:test'
import { nodeSettings, validPort, validPanelPassword, validMasquerade, validDomain, validNodePassword, validDeviceName } from '../src/lib/fields.ts'

test('rejects reversed, partial or out-of-range UDP ports', () => {
  for (const port of ['0', '65536', '1-65536', '40000-30000', '443-443', '443-', '-1', '1.5']) {
    assert.equal(validPort(port), false, port)
  }
  assert.equal(validPort('65535'), true)
  assert.equal(validPort('30000-40000'), true)
})

test('panel password bounds use UTF-8 byte count', () => {
  assert.equal(validPanelPassword('中文密码'), true)
  assert.equal(validPanelPassword('文'.repeat(43)), false)
  assert.equal(validPanelPassword('文'.repeat(3)), false)
  assert.equal(validPanelPassword('a'.repeat(128)), true)
})

test('node passwords allow only the shared server and device alphabet', () => {
  assert.equal(validNodePassword('ab._~@+=-'), true)
  assert.equal(validNodePassword('x'.repeat(128)), true)
  for (const password of ['', 'short', 'x'.repeat(129), 'long pass', '不可用的中文密码', 'unsafe\n12', 'password"']) {
    assert.equal(validNodePassword(password), false)
  }
})

test('device names count Unicode characters after trimming', () => {
  assert.equal(validDeviceName('   '), false)
  assert.equal(validDeviceName('平板电脑'), true)
  assert.equal(validDeviceName(' A\x00B '), false)
  assert.equal(validDeviceName(' \u{1F4F1}'.trim().repeat(32) + ' '), true)
  assert.equal(validDeviceName('手机'.repeat(17)), false)
})

test('SNI rejects empty labels and URL syntax; proxy permits HTTPS paths and ports', () => {
  assert.equal(validDomain('example..org'), false)
  assert.equal(validDomain('example.org:443'), false)
  assert.equal(validDomain('https://example.org'), false)
  assert.equal(validDomain('e-x.example.org'), true)
  assert.equal(validMasquerade('example.org:8080/welcome/index.html'), true)
  assert.equal(validMasquerade('example.org:65536'), false)
  assert.equal(validMasquerade('admin@example.org'), false)
  assert.equal(validMasquerade(''), true)
})

function form(changes = {}) {
  const input = new FormData()
  const fields = { port: '443', sni: 'www.bing.com', bandwidth: '0', ...changes }
  for (const [name, value] of Object.entries(fields)) input.set(name, value)
  return input
}

test('installation defaults request one generated password and a fresh certificate', () => {
  assert.deepEqual(nodeSettings(form()).body, {
    port: '443', hop: 25, sni: 'www.bing.com', masquerade: '', bandwidth: 0, password: '', reissue: false,
  })
  const input = form({ port: ' 4000~4300 ', hop: '12', masquerade: 'https://example.org/path/', password: '1234abcd' })
  assert.deepEqual(nodeSettings(input).body, {
    port: '4000-4300', hop: 12, sni: 'www.bing.com', masquerade: 'example.org/path', bandwidth: 0, password: '1234abcd', reissue: false,
  })
  assert.equal(nodeSettings(form(), 15, true).body.reissue, true)
  assert.equal(nodeSettings(form(), 15, true).body.hop, 15)
})

test('installation and edits reject invalid settings before submission and identify the field', () => {
  for (const [name, value] of [['port','65537'], ['hop','4'], ['bandwidth',''], ['bandwidth','4294967296'], ['sni','a/b'], ['password','short'], ['masquerade','bad.example:0']]) {
    const result = nodeSettings(form({ port: '21000-22000', hop: '5', [name]: value }))
    assert.equal(result.error.field, name)
    assert.equal(result.body, undefined)
  }
})
