import assert from 'node:assert/strict'
import { test } from 'node:test'
import { updateTarget } from '../src/lib/updates.ts'

const current = '111111111111'
const latest = '222222222222'
const checked = { current, latest, main: '333333333333', available: true, building: true }

test('the panel can request only an available published revision', () => {
  assert.equal(updateTarget(checked, current), latest)
  assert.equal(updateTarget({ ...checked, main: null, building: false }, current), latest)
  assert.equal(updateTarget({ ...checked, latest: current }, current), undefined)
  assert.equal(updateTarget({ ...checked, available: false }, current), undefined)
  assert.equal(updateTarget({ ...checked, main: current }, current), undefined)
  assert.equal(updateTarget({ ...checked, current: '本地构建' }, '本地构建'), latest)
})

test('mismatched sessions and invalid revisions cannot authorize upgrades', () => {
  assert.throws(() => updateTarget(checked, '本地构建'))
  for (const latest of ['', 'main', 'dist', '000', null, 123456789012, '123456789abc;']) {
    assert.throws(() => updateTarget({ ...checked, latest }, current))
  }
})
