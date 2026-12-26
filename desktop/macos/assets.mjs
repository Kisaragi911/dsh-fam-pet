import { copyFileSync, mkdirSync, rmSync, existsSync, readFileSync, renameSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'

export function prepareMovies(manifest) {
  const cache = 'target/mac-media'
  mkdirSync(cache, { recursive: true })
  const encoder = cache + '/encode'
  const source = readFileSync('macos/encode.m')
  let compiled = false
  const { w, h } = manifest.canvas
  const pipeline = `
    "$1" -nostdin -loglevel error -c:v libvpx-vp9 -i "$2" -an -fps_mode passthrough -pix_fmt bgra -f rawvideo - |
    "$3" "$4" "$5" "$6" "$7" "$8"
  `
  for (const { file, frames } of Object.values(manifest.clips)) {
    const input = '../assets/pet/' + file
    const params = [w, h, manifest.fps, frames].map(String)
    const hash = createHash('sha256').update(source).update(pipeline).update(params.join(','))
      .update(readFileSync(input)).digest('hex')
    const movie = cache + '/' + hash + '.mov'
    if (!existsSync(movie)) {
      if (!compiled) {
        execFileSync('xcrun', ['clang', '-fobjc-arc', '-O2', '-framework', 'Foundation',
          '-framework', 'AVFoundation', '-framework', 'CoreMedia', '-framework', 'CoreVideo',
          'macos/encode.m', '-o', encoder], { stdio: 'inherit' })
        compiled = true
      }
      console.log('HEVC with Alpha', file)
      const temp = movie + '.' + process.pid + '.mov'
      try {
        execFileSync('/bin/bash', ['-o', 'pipefail', '-c', pipeline, 'encode',
          process.env.FFMPEG || 'ffmpeg', input, encoder, temp, ...params],
        { stdio: 'inherit', timeout: 60000 })
        renameSync(temp, movie)
      } finally { rmSync(temp, { force: true }) }
    }
    copyFileSync(movie, 'web/pet/' + file.replace(/\.webm$/, '.mov'))
  }
}
