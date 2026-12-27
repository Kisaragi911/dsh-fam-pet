import { createPlayer } from '../assets/src/pet/player.js'
import { createMachine } from '../assets/src/pet/machine.js'
import { createBubble } from '../assets/src/ui/bubble.js'
import { codexUsage, deepseekUsage } from '../assets/src/ui/usage.js'
import { createPanel } from '../assets/src/ui/panel.js'
import { settings, loadSettings, saveSettings } from '../assets/src/core/settings.js'
import { createSfx } from '../assets/src/core/sfx.js'
import { buildHitMask } from '../assets/src/render/hit-test.js'
import { drunkLevel, drunkStage } from '../assets/src/shared/protocol.js'
import { INTERACT_BY_LEVEL } from '../assets/src/pet/lines.js'
import { pick } from '../assets/src/core/env.js'
import { createScoot } from '../assets/src/core/scoot.js'
import manifest from '../assets/src/pet/manifest.json'
import { createDialogueEditor } from './dialogues.js'
import { addLoginSwitch } from './startup.js'
import { macActivity, macCodexUsage } from './macos/codex.js'
import { pollDelay } from './macos/power.js'
import { verifyMac } from './macos/verify.js'
import { verify } from './verify.js'
import { createFollower, sources } from './follow.js'
import { checkRelease } from '../assets/src/shared/updates.js'
import { version } from './tauri.conf.json'

const { invoke } = window.__TAURI__.core
const pet = document.getElementById('pet')
Object.assign(settings, { bubbleScale: 125, sound: false })
loadSettings()
const follow = createFollower()
const sourceKey = 'fam-desktop-source'
const storedSource = localStorage.getItem(sourceKey)
settings.source = Object.hasOwn(sources, storedSource) ? storedSource : 'auto'
const anchorRect = () => pet.getBoundingClientRect()
let summaries = []
const usage = () => summaries
const bubble = createBubble({ anchorRect, settings, usage })
const sfx = createSfx(() => settings)
let percent = null
let status = '等待连接'
if (MAC_PILOT) {
  document.title = '梵·醺儿'
  document.body.classList.add('macos')
  for (const clip of Object.values(manifest.clips)) clip.file = clip.file.replace(/\.webm$/, '.mov')
}
let failure = null
const retried = new WeakSet()
const player = createPlayer({
  stage: pet, manifest, waitForFrame: MAC_PILOT, reuseLoops: MAC_PILOT, baseUrl: './pet/',
  onReuse(v) {
    // Reused layers won't emit a new loadstart or canplay.
    retried.delete(v)
    if (v.paused && !suspended) invoke('play_current')
  },
  onEnd: () => machine.onClipEnd(),
  onFail: () => {
    failure = '动画解码失败，已显示静态图'
    showStatus()
  },
})
if (MAC_PILOT) {
  // WKWebView can reject autoplay in Low Power Mode. Only retry a muted,
  // visible clip, never a layer that has already faded out.
  window.addEventListener('fam-play-current', () => {
    const v = player.targetVideo
    if (!suspended && !hostPaused && !document.hidden && v?.muted && v.paused && !v.ended && v.readyState >= 2) {
      v.play().catch(() => { failure = '请点击角色开始播放'; showStatus() })
    }
  })
  pet.addEventListener('canplay', event => {
    if (event.target === player.targetVideo && event.target.paused && !suspended) invoke('play_current')
  }, true)
  // WebKit can also pause a decoded layer *after* canplay. Retry once
  // per load, only if the same muted clip is still wanted and visible.
  pet.addEventListener('loadstart', ({ target }) => retried.delete(target), true)
  pet.addEventListener('pause', ({ target: v }) => {
    const active = () => !suspended && !hostPaused && !document.hidden && !player.isPaused &&
      v === player.targetVideo && v.muted && v.paused && !v.ended && v.readyState >= 2
    if (!active() || retried.has(v)) return
    const clip = v.__clip
    setTimeout(() => {
      if (v.__clip !== clip || !active() || retried.has(v)) return
      retried.add(v)
      invoke('play_current')
    }, 150)
  }, true)
  window.addEventListener('fam-drag-end', settleAfterDrag)
  window.addEventListener('fam-power', event => { lowPower = event.detail === true })
  window.addEventListener('fam-recover', () => {
    down = null
    clearTimeout(settleTimer)
    if (hostPaused) return
    // Geometry may be unavailable for a moment after a display reconnects.
    const layout = trip ? stopScoot() : arrange(false)
    layout.catch(() => setTimeout(() => {
      if (!hostPaused) arrange(false).catch(() => {})
    }, 900))
    if (!document.hidden) {
      resumeRendering()
      invoke('play_current')
    }
  })
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      down = null
      pauseRendering()
    } else if (!hostPaused) resumeRendering()
  })
}
const machine = createMachine({
  player, manifest, getDrunkLevel: () => drunkLevel(percent), getContextPercent: () => percent,
})

function say(pool) {
  if (!panel.isOpen && settings.bubble) bubble.show({
    text: failure || pick(dialogues.pool(pool)), tag: status, meter: percent,
  })
}
function showStatus() {
  panel.setTitleNote(failure || status)
}
function apply(snapshot, source = null) {
  const before = percent
  percent = snapshot?.capacity && snapshot.used != null
    ? Math.min(100, Math.round(100 * snapshot.used / snapshot.capacity)) : null
  if (MAC_PILOT) {
    const context = percent === null ? '上下文未知' : '上下文 ' + percent + '% · ' + drunkStage(percent).label
    const name = source === 'deepseek' ? 'DSH' : 'Codex'
    status = snapshot ? name + ' · ' + macActivity(snapshot) + ' · ' + context :
      (source ? '等待 ' + name : '等待连接')
  } else status = snapshot ? (source ? sources[source] + ' · ' : '') + (snapshot.running ? '工作中' : '待机') + ' · ' +
    (percent === null ? '用量未知' : drunkStage(percent).label + ' ' + percent + '%') :
    (source ? '等待 ' + sources[source] : '等待连接')
  showStatus()
  if (trip && (snapshot?.running || !(percent > 60))) stopScoot()
  machine.setBase(snapshot?.running ? 'think' : 'idle')
  if (before !== percent) machine.refreshContextLook()
  if (snapshot?.action && machine.fire(snapshot.action)) {
    stopScoot()
    if (['drink', 'cheer'].includes(snapshot.action)) sfx.play('clink')
    const pool = { cheer: 'turnEnd', interrupt: 'turnInterrupted', compaction: 'compaction', victory: 'toolSuccess', puke: 'toolFail' }[snapshot.action]
    if (pool) say(pool)
  }
}
let lowPower = false
let pollTimer, revision = 0, suspended = false, resumed = false, hostPaused = false
function samplePair(pair) {
  const [codex, dsh] = pair
  summaries = [MAC_PILOT ? macCodexUsage(codex) : codexUsage(codex), deepseekUsage(dsh)]
  if (panel.isOpen) panel.refreshUsage()
  const result = follow(settings.source, codex, dsh)
  if (MAC_PILOT && result.source === 'codex' && codex?.switched) result.switched = true
  if ((resumed || result.switched) && result.snapshot) result.snapshot.action = null
  if (result.switched || resumed) {
    stopScoot()
    machine.clearActions()
    bubble.hide()
  }
  apply(result.snapshot, result.source)
  if (result.switched || resumed) machine.refreshContextLook()
  if (bubble.visible) {
    bubble.setTag(status, percent)
    bubble.follow()
  }
  resumed = false
}
async function poll() {
  if (suspended) return
  clearTimeout(pollTimer)
  const id = ++revision
  const pair = await invoke('sample').catch(() => [null, null])
  if (id !== revision) return
  samplePair(pair)
  pollTimer = setTimeout(poll, MAC_PILOT ? pollDelay(pair, lowPower) : 1000)
}

function pauseRendering() {
  if (suspended) return
  suspended = true
  revision++
  clearTimeout(pollTimer)
  clearTimeout(settleTimer)
  stopScoot()
  bubble.hide()
  panel.close()
  machine.clearActions()
  player.pause()
}
function resumeRendering() {
  if (!suspended) return
  suspended = false
  resumed = true
  if (testing) machine.refreshContextLook()
  else poll()
  player.resume()
  if (MAC_PILOT) invoke('play_current')
}
window.addEventListener('fam-pause', () => {
  hostPaused = true
  down = null
  pauseRendering()
})
window.addEventListener('fam-resume', () => {
  hostPaused = false
  resumeRendering()
})
window.addEventListener('fam-settings', () => toggleMenu(true))
window.addEventListener('fam-tray-unavailable', () => {
  panel.element.querySelector('.hint').textContent = '系统托盘不可用，可右键醺儿设置或退出'
})
window.addEventListener('fam-home', async () => {
  clearTimeout(settleTimer)
  if (trip) await stopScoot()
  panel.close()
  await arrange(true)
})

let mask, flippedMask, offset = 0, onRight = true, flipped = false
let testing = false, resetting = false
const panel = createPanel({
  getSettings: () => settings, anchorRect, usage, desktop: true,
  titleNote: status,
  sourceLabels: sources,
  hint: '自动跟随正在工作的应用 · 设置自动保存',
  onLines: () => dialogues.open(),
  onChange(patch) {
    Object.assign(settings, patch)
    if (patch.source) {
      if (!testing) {
        localStorage.setItem(sourceKey, patch.source)
        poll()
      }
      return
    }
    if (patch.size != null || patch.bubbleScale != null) dimensionsChanged = true
    if (patch.topmost != null) invoke('topmost', { enabled: patch.topmost }).catch(() => {
      settings.topmost = !patch.topmost
      panel.sync()
      if (!testing) saveSettings()
    })
    if (patch.bubblePersist != null || patch.bubbleDwell != null) bubble.retime()
    if (!testing) saveSettings()
    paint()
    if (patch.sound || patch.volume != null) sfx.play('pop')
  },
  onAction(action) {
    if (action !== 'resetPosition') return
    resetting = true
    panel.close()
  },
  onExit: () => invoke('quit'),
  onClose() {
    dialogues.hide?.()
    if (resetting || dimensionsChanged) arrange(resetting)
    else updateRegions()
    dimensionsChanged = false
    resetting = false
  },
})

const dialogues = createDialogueEditor(panel.element, invoke, MAC_PILOT ? {
  folder: '「~/Library/Application Support/FemmeSoule」内',
  focus: enabled => invoke('edit_focus', { enabled }),
} : {})
const refreshStartup = MAC_PILOT ? () => {} : addLoginSwitch(panel.element, invoke)
function addUpdates() {
  const updates = document.createElement('div')
  updates.className = 'updates'
  updates.innerHTML = '<span></span><button>检查更新</button><button>发布页</button><output aria-live="polite"></output>'
  updates.querySelector('span').textContent = 'v' + version
  panel.element.append(updates)
  const [check, release] = updates.querySelectorAll('button')
  const message = updates.querySelector('output')
  async function checkUpdates() {
    updates.scrollIntoView({ block: 'nearest' })
    if (check.disabled) return
    check.disabled = true
    message.textContent = '正在查询 GitHub…'
    try {
      message.textContent = await checkRelease(version)
    } catch {
      message.textContent = '检查失败，请稍后重试或查看发布页'
    } finally {
      check.disabled = false
      if (panel.isOpen) updates.scrollIntoView({ block: 'nearest' })
    }
  }
  check.onclick = checkUpdates
  release.onclick = () => invoke('open_release').catch(() => { message.textContent = '无法打开浏览器' })
  window.addEventListener('fam-updates', async () => {
    await toggleMenu(true)
    checkUpdates()
  })
}

addUpdates()

function paint() {
  flipped = settings.mirror === 'always' || (settings.mirror === 'auto' && onRight)
  pet.style.transform = 'translateX(-50%)' + (flipped ? ' scaleX(-1)' : '')
  pet.style.left = 'calc(50% + ' + offset + 'px)'
  pet.style.width = Math.round(268 * settings.size) + 'px'
  pet.style.opacity = String(settings.opacity)
  if (panel.isOpen) {
    panel.element.style.left = onRight ? '14px' : 'auto'
    panel.element.style.right = onRight ? 'auto' : '14px'
    panel.element.style.top = '50%'
  }
  bubble.follow()
  return updateRegions()
}

let pending = Promise.resolve(), dimensionsChanged = false
function arrange(reset = false, snap = 0) {
  pending = pending.catch(console.error).then(async () => {
    const width = 330 + Math.max(360, Math.round(268 * settings.size) + 20)
    const height = Math.max(672, Math.round(220 * settings.size + 312 + Math.max(0, settings.bubbleScale - 125) * 2))
    const position = await invoke('arrange', { width, height, offset, reset, snap })
    offset = position[0]
    onRight = position[1]
    await paint()
  })
  return pending
}

function rect(element, pixels = []) {
  const { x, y, width, height } = element.getBoundingClientRect()
  return { x, y, width, height, mask: pixels }
}
function updateRegions() {
  const areas = [rect(pet, flipped ? flippedMask : mask)]
  if (panel.isOpen) areas.push(rect(panel.element))
  return invoke('regions', { areas })
}
// A source can connect or disconnect while the menu stays open.
new ResizeObserver(() => {
  if (panel.isOpen) updateRegions()
}).observe(panel.element)
async function toggleMenu(open) {
  if (!open) {
    panel.close()
    return pending
  }
  if (trip) await stopScoot()
  if (suspended) return
  // 常驻气泡时菜单不把她的话盖掉
  if (!settings.bubblePersist) bubble.hide()
  clearTimeout(settleTimer)
  panel.show()
  refreshStartup()
  return paint()
}
let trip = null
function stopScoot() {
  if (!trip) return
  cancelAnimationFrame(trip.raf)
  trip = null
  if (machine.overlayClip === 'idle_c1') machine.onClipEnd()
  // Restore the menu reserve on the appropriate side, keeping the pet anchored.
  return arrange()
}

async function scootAcrossScreen() {
  clearTimeout(settleTimer)
  const active = trip = { raf: 0 }
  await pending
  if (trip !== active) return
  const route = await invoke('scoot_path', { offset })
  if (trip !== active) return
  if (!route) return stopScoot()
  const [start, y, end, scale, toRight] = route
  const from = offset
  const to = (toRight ? 1 : -1) * Math.abs(from)
  const motion = createScoot((end - start) / scale + to - from)
  machine.fire('interact', { force: true, durationMs: motion.duration + 120 })
  flipped = toRight
  await updateRegions()
  if (trip !== active) return
  if (bubble.visible) bubble.extend(motion.duration + 2500)
  const began = performance.now()
  async function step(now) {
    if (trip !== active) return
    const { progress, transform, done } = motion.frame(now - began)
    offset = from + (to - from) * progress
    pet.style.left = 'calc(50% + ' + offset + 'px)'
    pet.style.transform = 'translateX(-50%) ' + transform
    bubble.follow()
    const box = anchorRect()
    const x = Math.round(start + (end - start) * progress)
    await invoke('scoot_frame', { x, y, bounds: [box.x, box.y, box.width, box.height] })
    if (trip !== active) return
    if (done) {
      trip = null
      onRight = toRight
      await paint()
    } else schedule()
  }
  function schedule() {
    active.raf = requestAnimationFrame(now => step(now).catch(() => {
      if (trip === active) stopScoot()
    }))
  }
  schedule()
}

function interact() {
  if (panel.isOpen) return toggleMenu(false)
  if (suspended || trip) return
  sfx.play('pop')
  say(INTERACT_BY_LEVEL[drunkLevel(percent)])
  if (machine.base === 'idle' && settings.scoot !== false && percent > 60) return scootAcrossScreen().catch(stopScoot)
  machine.fire('interact')
}

let down, settleTimer
function settleAfterDrag() {
  clearTimeout(settleTimer)
  const x = window.screenX, y = window.screenY
  settleTimer = setTimeout(() => {
    if (x !== window.screenX || y !== window.screenY) return settleAfterDrag()
    if (!panel.isOpen) arrange(false, settings.snapStrength)
  }, 450)
}
pet.onpointerdown = event => {
  if (event.button !== 0) return
  down = { x: event.screenX, y: event.screenY }
  if (!MAC_PILOT || event.isTrusted) pet.setPointerCapture(event.pointerId)
}
pet.onpointermove = async event => {
  if (!down || !(event.buttons & 1)) return
  if (Math.hypot(event.screenX - down.x, event.screenY - down.y) < 3) return
  down = null
  pet.releasePointerCapture(event.pointerId)
  // Finish re-anchoring before the native drag starts.
  if (trip) await stopScoot()
  if (!suspended) {
    clearTimeout(settleTimer)
    await invoke('drag')
    if (!MAC_PILOT) settleAfterDrag()
  }
}
pet.onpointercancel = pet.onlostpointercapture = () => { down = null }
pet.onpointerup = event => {
  if (down && event.button === 0) interact()
  down = null
}
document.oncontextmenu = event => {
  if (event.target.closest?.('.line-editor')) return
  event.preventDefault()
  toggleMenu(!panel.isOpen)
}
document.onkeydown = event => {
  if (event.key === 'Escape' && !event.isComposing && !dialogues.back?.()) toggleMenu(false)
}

async function start() {
  await dialogues.load()
  const shape = await buildHitMask('./pet/' + manifest.poster)
  mask = Array.from({ length: 64 * 52 }, (_, i) =>
    Number(shape.hit((i % 64 + 0.5) / 64, (Math.floor(i / 64) + 0.5) / 52)))
  flippedMask = mask.map((_, i) => mask[i - (i % 64) + 63 - (i % 64)])
  await arrange(true)
  window.addEventListener('resize', () => trip ? stopScoot() : paint())
  await invoke('topmost', { enabled: settings.topmost })
  let snapshot
  if (!MAC_PILOT) {
    const pair = await invoke('sample')
    snapshot = pair[0]
    samplePair(pair)
  }
  machine.start()
  testing = await invoke('ready')
  if (testing) {
    const result = await (MAC_PILOT ? verifyMac : verify)({ player, machine, manifest, apply, snapshot, mask, toggleMenu, bubble, panel, samplePair, settings, interact })
    await invoke('report', { result })
    return
  }
  if (MAC_PILOT) await poll()
  else pollTimer = setTimeout(poll, 1000)
  if (suspended) return
  machine.fire('bow')
  say('idle')
}
start().catch(async error => {
  console.error(error)
  await invoke('report', { result: { ok: false, error: String(error) } })
  await invoke('quit')
})
