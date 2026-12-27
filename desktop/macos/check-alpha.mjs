// Run after the macOS build. Counting transparent pixels alone can't detect
// stray RGB in the HEVC color layer. Compare edge colors to the VP9 source.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

process.chdir(fileURLToPath(new URL('..', import.meta.url)))
const { canvas, clips } = JSON.parse(readFileSync('../assets/src/pet/manifest.json'))
const bytes = canvas.w * canvas.h * 4

function firstFrame(file, decoder) {
  const data = execFileSync(process.env.FFMPEG || 'ffmpeg', [
    '-nostdin', '-loglevel', 'error', '-c:v', decoder, '-i', file,
    '-frames:v', '1', '-pix_fmt', 'bgra', '-f', 'rawvideo', '-',
  ], { maxBuffer: bytes + 65536 })
  assert.equal(data.length, bytes, file)
  return data
}

let samples = 0
for (const { file } of Object.values(clips)) {
  const source = firstFrame('../assets/pet/' + file, 'libvpx-vp9')
  // FFmpeg's native HEVC decoder exposes the base color layer alone.
  const color = firstFrame('web/pet/' + file.replace(/\.webm$/, '.mov'), 'hevc')
  let count = 0, error = 0
  for (let i = 0; i < bytes; i += 4) {
    const alpha = source[i + 3]
    // Bright, nearly transparent pixels give the largest signal if the
    // encoder receives straight RGB. Allow for lossy chroma subsampling.
    if (!alpha || alpha > 35 || source[i + 1] < 120) continue
    for (let c = 0; c < 3; c++) {
      error += Math.abs(color[i + c] - source[i + c] * alpha / 255)
    }
    count++
  }
  assert.ok(count > 0, file + ' has no edge samples')
  const mean = error / (3 * count)
  assert.ok(mean < 25, file + ' edge RGB error: ' + mean.toFixed(1))
  samples += count
}
console.log('Alpha edges OK:', Object.keys(clips).length, 'clips,', samples, 'pixels')
