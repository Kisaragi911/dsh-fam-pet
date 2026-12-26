import assert from 'node:assert/strict'
import test from 'node:test'
import { macActivity, macCodexUsage } from '../desktop/macos/codex.js'

test('Mac shows whichever Codex quota windows are present including zero', () => {
  const fiveHour = { used_percent: 0 }
  const week = { used_percent: 17.36 }
  const short = ['5 小时已用', '0%']
  const weekly = ['每周已用', '17.4%']
  assert.deepEqual(macCodexUsage({ fiveHour, week }).metrics, [short, weekly])
  assert.deepEqual(macCodexUsage({ week }).metrics, [weekly])
  assert.deepEqual(macCodexUsage({ fiveHour }).metrics, [short])
  assert.deepEqual(macCodexUsage({}).metrics, [])
  assert.equal(macCodexUsage(null).online, false)
})

test('Mac hides each quota window independently at its reset time', () => {
  const s = { fiveHour: { used_percent: 39, resets_at: 50 }, week: { used_percent: 4, resets_at: 100 } }
  assert.equal(macCodexUsage(s, 49999).metrics.length, 2)
  assert.deepEqual(macCodexUsage(s, 50000).metrics, [['每周已用', '4%']])
  assert.deepEqual(macCodexUsage(s, 100000).metrics, [])
})

test('Mac distinguishes Codex reasoning, tools, work and idle', () => {
  assert.equal(macActivity({ running: true, phase: 'thinking' }), '思考中')
  assert.equal(macActivity({ running: true, phase: 'tool' }), '调用工具')
  assert.equal(macActivity({ running: true }), '工作中')
  assert.equal(macActivity({ running: false, phase: 'tool' }), '待机')
})
