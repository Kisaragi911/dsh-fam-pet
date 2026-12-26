import { verifyScoot, verifyUpdates } from '../verify.js'

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))

export async function verifyMac({ player, machine, manifest, mask, panel, settings, samplePair, bubble, interact, apply, toggleMenu }) {
  const invoke = window.__TAURI__.core.invoke
  settings.source = 'auto'
  settings.scoot = true
  settings.bubblePersist = false
  const [initial] = await invoke('sample')
  const pet = document.getElementById('pet')
  const videos = [...pet.querySelectorAll('video')]
  const wait = async (check, label, timeout = 3500) => {
    const deadline = performance.now() + timeout
    while (!check()) {
      const v = videos.find(v => v.error)
      if (v) throw Error(v.__clip + ': ' + v.error.code + ' ' + v.error.message)
      if (performance.now() > deadline) {
        const v = player.video
        throw Error([label, v.__clip, v.readyState, v.currentTime, v.paused, document.visibilityState].join(' '))
      }
      await sleep(20)
    }
  }
  const playing = name => player.video.__clip === name && !player.video.paused &&
    player.video.readyState >= 2 && player.video.currentTime > 0.05
  await wait(() => playing('lean'), 'idle')
  const canvas = document.createElement('canvas')
  canvas.width = 80
  canvas.height = 66
  const g = canvas.getContext('2d', { willReadFrequently: true })
  const pixels = v => {
    g.clearRect(0, 0, 80, 66)
    g.drawImage(v, 0, 0, 80, 66)
    const rgba = g.getImageData(0, 0, 80, 66).data
    let clear = 0, opaque = 0
    for (let i = 3; i < rgba.length; i += 4) {
      if (!rgba[i]) clear++
      if (rgba[i] > 245) opaque++
    }
    return { clear, opaque }
  }
  const problems = [], gaps = []
  const layers = new Set()
  let samples = 0, blanks = 0, crossfades = 0, watching = true
  function sample() {
    if (!watching) return
    const weights = videos.map(v => v.readyState >= 2 ? Number(getComputedStyle(v).opacity) : 0)
    if (Math.max(...weights) < 0.2) {
      blanks++
      if (gaps.length < 5) gaps.push(videos.map(v => [v.__clip, v.readyState, v.currentTime, getComputedStyle(v).opacity]))
    }
    if (Math.min(...weights) > 0.1) crossfades++
    samples++
    requestAnimationFrame(sample)
  }
  sample()
  const idle = player.video
  const alpha = pixels(idle)
  let frames = 0, loops = 0, last = -1
  function count(_, info) {
    if (info.mediaTime < last) loops++
    last = info.mediaTime
    frames++
    if (watching && player.video === idle) idle.requestVideoFrameCallback(count)
  }
  idle.requestVideoFrameCallback(count)
  const start = performance.now()
  await sleep(3100)
  const fps = +(1000 * frames / (performance.now() - start)).toFixed(1)
  const ended = []
  for (const v of videos) v.addEventListener('ended', () => ended.push(v.__clip))
  settings.sound = false
  pet.dispatchEvent(new PointerEvent('pointerdown', { button: 0, buttons: 1 }))
  pet.dispatchEvent(new PointerEvent('pointerup', { button: 0 }))
  const action = machine.overlayClip
  await wait(() => playing(action), 'interaction')
  await wait(() => !machine.overlay && playing('lean'), 'return')
  for (const name of Object.keys(manifest.clips)) {
    player.play(name, { loop: true })
    await wait(() => playing(name), name)
    await sleep(110)
    layers.add(player.video)
    const { clear, opaque } = pixels(player.video)
    if (clear < 50 || opaque < 50) problems.push({ name, clear, opaque })
  }
  // Deliberately replace the fading layer before its 110 ms transition
  // completes. The previous decoded frame must carry the next load.
  for (const name of ['lean', 'deal_b', 'idle_a', 'deal', 'idle_b2']) {
    player.play(name, { loop: true })
    await wait(() => player.video.__clip === name && !player.video.paused, 'rapid ' + name)
    await sleep(25)
  }
  player.play('lean')
  await wait(() => playing('lean'), 'idle after clips')
  // Returning to a decoded loop should not reload the movie. Count actual
  // WebKit resource loads, and confirm the resumed layer advances each time.
  let reloads = 0
  const countLoad = () => { reloads++ }
  pet.addEventListener('loadstart', countLoad, true)
  for (let i = 0; i < 6; i++) {
    const name = i % 2 ? 'lean' : 'deal'
    player.play(name, { loop: true })
    await wait(() => playing(name), 'reuse ' + name)
    const v = player.video
    const t = v.currentTime
    await sleep(210)
    await wait(() => !v.paused && v.currentTime !== t && videos.every(layer => layer === v || layer.paused), 'resumed loop')
  }
  pet.removeEventListener('loadstart', countLoad, true)
  watching = false
  if (reloads > 1) problems.push({ reloads })
  const center = async () => {
    const [x, y] = await invoke('verify_origin')
    const r = pet.getBoundingClientRect()
    return [x + r.left + r.width / 2, y + innerHeight - r.bottom, innerWidth, innerHeight]
  }
  // Keep real session data out of screenshots, reports and test fixtures.
  const [live, backend] = await invoke('sample')
  const codex = { connected: !!live, hasTitle: !!live?.title, hasContext: live?.used != null && live.capacity > 0,
    hasWeek: !!live?.week, hasFiveHour: !!live?.fiveHour, running: !!live?.running,
    usageChanged: initial?.total != null && !live?.switched && live?.total > initial.total,
    newAction: !!live?.action }
  const mock = { title: '测试会话', used: 72, capacity: 100, running: true,
    phase: 'thinking', week: { used_percent: 12 } }
  samplePair([mock, null])
  await wait(() => playing('deal_b'), 'Codex thinking')
  const before = (await center()).join(',')
  pet.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, button: 2 }))
  await sleep(200)
  const usage = () => panel.element.querySelector('.fam-usage').textContent
  const note = () => panel.element.querySelector('h4 em').textContent
  const weekOnly = usage().includes('测试会话') && usage().includes('12%') &&
    !usage().includes('5 小时') && note().includes('思考中') && note().includes('72%')
  samplePair([{ ...mock, phase: 'tool', fiveHour: { used_percent: 37 }, action: 'victory' }, null])
  const both = usage().includes('5 小时已用 37%') && usage().includes('每周已用 12%') && note().includes('调用工具') &&
    machine.overlay === 'victory'
  samplePair([{ ...mock, switched: true, running: false, used: 0, action: 'cheer' }, null])
  await wait(() => !machine.overlay && playing('lean'), 'Codex switch')
  const dsh = { title: '联动测试', percent: 42, tokens: 1000, running: true, ok: 0, fail: 0,
    errors: 0, end: 0, compact: 0, period: 'valley', today: 2, balance: 3, currency: 'CNY' }
  samplePair([{ ...mock, running: false }, dsh])
  const auto = note().includes('DSH') && note().includes('42%') && usage().includes(dsh.title) &&
    usage().includes(mock.title) && usage().includes('谷时')
  panel.element.querySelector('[data-value=deepseek]').click()
  samplePair([{ ...mock, switched: true }, { ...dsh, fail: 1 }])
  const followDSH = auto && settings.source === 'deepseek' && machine.overlay === 'puke'
  panel.element.querySelector('[data-value=auto]').click()
  samplePair([{ ...mock, running: false, used: 0 }, null])
  await wait(() => playing('lean'), 'Codex fallback')
  panel.element.querySelector('.acts button').click()
  const editor = panel.element.querySelector('.line-editor')
  const canEdit = await invoke('edit_focus', { enabled: true })
  const library = canEdit && editor.offsetHeight > 0 && editor.querySelector('select').options.length === 21 &&
    editor.querySelector('textarea').value.length > 0 && editor.querySelector('[data-do=receive]').offsetHeight > 0
  editor.querySelector('[data-do=back]').click()
  await sleep(120)
  const box = panel.element.getBoundingClientRect()
  const open = (await center()).join(',')
  const menu = panel.isOpen && box.width > 0 && box.left >= 0 && box.right <= innerWidth &&
    box.top >= 0 && box.bottom <= innerHeight
  panel.element.querySelector('.acts button.primary').click()
  await sleep(200)
  const stationary = !panel.isOpen && before === open && before === (await center()).join(',')
  settings.bubble = settings.bubbleTitle = settings.bubbleUsage = true
  samplePair([{ ...mock, running: false, action: 'compaction', used: null }, null])
  const compact = machine.overlay === 'compaction' && bubble.visible &&
    document.querySelector('#dshfam-bubble .fam-usage').textContent.includes('测试会话')
  // The old and incoming layers can both be named lean if we cancel the
  // transition in the same tick. Confirm the actual compaction frame first.
  const compactClip = machine.overlayClip
  await wait(() => playing(compactClip), 'compaction frame')
  samplePair([null, null])
  await wait(() => playing('lean'), 'Codex offline')
  // Simulate a WebKit pause with no user hide request. The following
  // menu tests exercise intentional pauses across the retry interval.
  const testVideo = player.video
  testVideo.pause()
  await wait(() => playing('lean'), 'unexpected pause recovery')
  const recovered = testVideo === player.video
  const input = await invoke('verify_input')
  const visibility = {}
  for (const via of ['toggle', 'settings', 'home', 'sleep', 'launch', 'reopen']) {
    let stopped = false, restored = false
    const pause = () => { stopped = player.isPaused && videos.every(v => v.paused) }
    const resume = () => { restored = true }
    window.addEventListener('fam-pause', pause)
    window.addEventListener('fam-resume', resume)
    const hidden = await invoke('verify_menu', { via })
    if (hidden !== null) {
      await wait(() => restored && !player.isPaused && playing('lean'), 'resume via ' + via, 5500)
      if (via === 'settings') await wait(() => panel.isOpen, 'show settings')
      visibility[via] = hidden && stopped && (via === 'settings' || !panel.isOpen)
    }
    window.removeEventListener('fam-pause', pause)
    window.removeEventListener('fam-resume', resume)
  }
  const wakeInput = await invoke('verify_input')
  const paused = wakeInput && visibility.sleep && visibility.toggle && visibility.settings && visibility.home && Object.values(visibility).every(Boolean)
  await toggleMenu(true)
  const switcher = panel.element.querySelector('[aria-label="移动彩蛋"]')
  switcher.click()
  await toggleMenu(false)
  const origin = await center()
  apply({ used: 85, capacity: 100, running: false })
  await interact()
  await sleep(350)
  const disabled = !settings.scoot && origin[0] === (await center())[0]
  machine.clearActions()
  await toggleMenu(true)
  switcher.click()
  await toggleMenu(false)
  const scoot = await verifyScoot({ machine, interact, apply, samplePair, settings, anchor: center, toggleMenu, bubble })
  const updates = await verifyUpdates(panel, toggleMenu)
  await invoke('open_release') // In verification mode only resolve the system browser.
  let liveUpdate = null
  // The panel opens before the asynchronous hit-region update finishes.
  // Discard the previous mock error and wait for a new, completed result.
  const message = panel.element.querySelector('.updates output')
  message.textContent = ''
  if (await invoke('verify_menu', { via: 'updates' })) {
    await wait(() => panel.isOpen && message.textContent && !panel.element.querySelector('.updates button').disabled, 'release check', 10000)
    liveUpdate = message.textContent
    await toggleMenu(false)
  }
  const checked = liveUpdate === null || /^(已是最新版|发现新版 |当前版本高于正式版 )/.test(liveUpdate)
  const lowered = await invoke('topmost', { enabled: false })
  const raised = await invoke('topmost', { enabled: true })
  const ok = disabled && scoot.ok && updates && checked && recovered && followDSH && library && weekOnly && both && compact && input && paused && menu && stationary && !lowered && raised && ended.includes(action) && loops > 0 &&
    layers.size === 2 && !blanks && crossfades > 0 && !problems.length && mask.includes(0) && mask.includes(1)
  return { ok, disabled, scoot, updates, liveUpdate, visibility, wakeInput, recovered, codex, liveDSH: !!backend, followDSH, library, weekOnly, both, compact, input, paused, alpha, decoded: Object.keys(manifest.clips).length, problems, layers: layers.size,
    samples, blanks, gaps, crossfades, fps, loops, reloads, action, ended, menu, stationary, before, lowered, raised,
    scale: devicePixelRatio, runtime: navigator.userAgent }
}
