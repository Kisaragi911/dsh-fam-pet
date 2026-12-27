import { lstat, mkdir } from 'node:fs/promises'
import { homedir } from 'node:os'
import path from 'node:path'

export function macSupport(home = homedir()) {
  return path.join(home, 'Library', 'Application Support')
}

// Only create directories for an explicit send. A heartbeat never creates data.
export async function privateDirectory(dir, create = false) {
  if (create) await mkdir(dir, { recursive: true, mode: 0o700 })
  const stat = await lstat(dir)
  if (!stat.isDirectory() || stat.uid !== process.geteuid() || (stat.mode & 0o077)) {
    throw Error('同步目录必须仅限当前用户访问')
  }
}

export async function macEndpoint(home) {
  let dir = path.join(macSupport(home), 'FemmeSoule')
  const name = 'desktop.sock'
  // Darwin sun_path holds 104 bytes including NUL. Never let Node truncate it.
  if (Buffer.byteLength(path.join(dir, name)) >= 104) dir = '/private/tmp/fam-pet-' + process.geteuid()
  await privateDirectory(dir)
  const file = path.join(dir, name)
  const stat = await lstat(file)
  if (!stat.isSocket() || stat.uid !== process.geteuid() || (stat.mode & 0o077)) return null
  return file
}
