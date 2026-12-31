import assert from 'node:assert/strict'
import { test } from 'node:test'
import { validPort, validPanelPassword, validMasquerade, validDomain, validNodePassword, validDeviceName } from '../src/lib/fields.ts'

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
