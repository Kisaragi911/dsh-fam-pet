import { build } from 'esbuild'
import { readFileSync, writeFileSync, mkdirSync, copyFileSync, rmSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { BUBBLE_CSS } from '../assets/src/ui/bubble.js'
import { PANEL_CSS } from '../assets/src/ui/panel.js'

process.chdir(fileURLToPath(new URL('.', import.meta.url)))
const mac = process.platform === 'darwin'
// Never bundle stale video formats from an earlier platform build.
rmSync('web/pet', { recursive: true, force: true })
mkdirSync('web/pet', { recursive: true })
mkdirSync('icons', { recursive: true })
const manifest = JSON.parse(readFileSync('../assets/src/pet/manifest.json', 'utf8'))
copyFileSync('../assets/pet/' + manifest.poster, 'web/pet/' + manifest.poster)
if (mac) {
  const { prepareMovies } = await import('./macos/assets.mjs')
  prepareMovies(manifest)
  copyFileSync('../icon.png', 'icons/icon.png')
} else {
  for (const { file } of Object.values(manifest.clips)) {
    copyFileSync('../assets/pet/' + file, 'web/pet/' + file)
  }
}
copyFileSync('index.html', 'web/index.html')
// WebView2's CSP only allows the Tauri-nonced inline styles or same-origin files.
writeFileSync('web/bubble.css', BUBBLE_CSS + readFileSync('bubble.css', 'utf8'))
writeFileSync('web/panel.css', PANEL_CSS + readFileSync('panel.css', 'utf8'))
await build({
  absWorkingDir: process.cwd(), entryPoints: ['./app.js'], bundle: true, outfile: 'web/app.js',
  target: mac ? 'safari16' : 'chrome105', define: { MAC_PILOT: JSON.stringify(mac) },
})
if (mac) process.exit(0)

// Windows ICO：优先用 tools/build-icon.py 生成 16/24/32/48/64/128/256 多尺寸，
// 任务栏才不会被 256 单档平滑成糊图；没有 Python 时退回单尺寸容器。
const png = readFileSync('../icon.png')
if (png.readUInt32BE(16) !== 256 || png.readUInt32BE(20) !== 256) throw Error('Expected 256px icon')
let mult = false
for (const py of ['python', 'python3', 'py']) {
  const r = spawnSync(py, ['../tools/build-icon.py', '../icon.png', 'icons/icon.ico'], { stdio: 'ignore' })
  if (r.status === 0) { mult = true; break }
}
if (!mult) {
  const header = Buffer.alloc(22)
  header.writeUInt16LE(1, 2)
  header.writeUInt16LE(1, 4)
  header.writeUInt16LE(1, 10)
  header.writeUInt16LE(32, 12)
  header.writeUInt32LE(png.length, 14)
  header.writeUInt32LE(header.length, 18)
  writeFileSync('icons/icon.ico', Buffer.concat([header, png]))
  console.log('icon.ico: fallback single-size (no python found)')
} else {
  console.log('icon.ico: multi-size 16..256')
}
