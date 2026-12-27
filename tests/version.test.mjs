import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8')

test('DSH、Tauri 和 Rust 桌面版使用同一项目版本', () => {
  const { version } = JSON.parse(read('package.json'))
  assert.match(version, /^\d+\.\d+\.\d+$/)
  assert.equal(JSON.parse(read('desktop/tauri.conf.json')).version, version, 'tauri.conf.json')
  const mac = JSON.parse(read('desktop/tauri.macos.conf.json'))
  if ('version' in mac) assert.equal(mac.version, version, 'tauri.macos.conf.json')

  const manifest = read('desktop/Cargo.toml').split(/^\[/m).find(s => s.startsWith('package]'))
  const locked = read('desktop/Cargo.lock').split(/^\[\[package\]\]/m)
    .find(s => /^name = "femme-soule"$/m.test(s))
  for (const [file, section] of [['Cargo.toml', manifest], ['Cargo.lock', locked]]) {
    assert.equal(section?.match(/^version = "([^"]+)"$/m)?.[1], version, file)
  }
})
