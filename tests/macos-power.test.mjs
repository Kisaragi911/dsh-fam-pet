import test from 'node:test'
import assert from 'node:assert/strict'
import { pollDelay } from '../desktop/macos/power.js'

test('Mac polling backs off while offline and keeps either working source responsive', () => {
  const idle = { running: false }, work = { running: true }
  for (const low of [false, true]) {
    assert.equal(pollDelay([idle, work], low), 1000)
    assert.equal(pollDelay([work, null], low), 1000)
    assert.ok(pollDelay([idle, idle], low) > 1000)
    assert.ok(pollDelay([null, null], low) > pollDelay([null, idle], low))
  }
  assert.ok(pollDelay([idle, null], true) > pollDelay([idle, null], false))
})
