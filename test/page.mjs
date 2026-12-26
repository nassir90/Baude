// The web page for person.py: a line of JSON in for each thing to do, a line out for each frame drawn and each thing done.
import { createInterface } from 'node:readline'
import { browser, sleep } from './browser.mjs'

const say = o => process.stdout.write((typeof o === 'string' ? o : JSON.stringify(o)) + '\n')
const BUTTONS = ['left', 'right', 'middle', 'back', 'forward'], HELD = [1, 2, 4, 8, 16]
// person.py's modifiers (cmd 1, shift 2, opt 4, ctrl 8) as Chrome's (alt 1, ctrl 2, meta 4, shift 8)
// ⌘ is Ctrl where there's no ⌘, as it is for whoever types there.
const CMD = process.platform === 'darwin' ? 4 : 2
const mods = m => (m & 4 ? 1 : 0) | (m & 8 ? 2 : 0) | (m & 1 ? CMD : 0) | (m & 2 ? 8 : 0)
// The key a character's on (a US keyboard's): its own code would be another key's, `"` PageDown's and `.` Delete's.
const SIGNS = { ')': 48, '!': 49, '@': 50, '#': 51, '$': 52, '%': 53, '^': 54, '&': 55, '*': 56, '(': 57, ';': 186, ':': 186, '=': 187, '+': 187, ',': 188, '<': 188, '-': 189, _: 189,
  '.': 190, '>': 190, '/': 191, '?': 191, '`': 192, '~': 192, '[': 219, '{': 219, '\\': 220, '|': 220, ']': 221, '}': 221, "'": 222, '"': 222 }
const keyOf = c => SIGNS[c] ?? c.toUpperCase().charCodeAt(0)
const KEYS = { enter: ['Enter', 13], esc: ['Escape', 27], tab: ['Tab', 9], space: [' ', 32], backspace: ['Backspace', 8], delete: ['Delete', 46], up: ['ArrowUp', 38], down: ['ArrowDown', 40],
  left: ['ArrowLeft', 37], right: ['ArrowRight', 39], home: ['Home', 36], end: ['End', 35], pageup: ['PageUp', 33], pagedown: ['PageDown', 34] }
// What a Mac's keys do in a text box, which Chrome only does itself for keys that come from the system.
const EDITS = { ['a' + CMD]: 'selectAll', ['z' + CMD]: 'undo', ['z' + (CMD | 8)]: 'redo', ['c' + CMD]: 'copy', ['x' + CMD]: 'cut', ['v' + CMD]: 'paste' }
// Before the page's own code: each frame painted is said, with the pointer's shape.
const WATCH = `(() => {
  const shapes = { pointer: 'hand', text: 'text', 'ew-resize': 'sideways', 'col-resize': 'sideways', 'ns-resize': 'upways', 'row-resize': 'upways' }
  let at = [0, 0], painted
  addEventListener('mousemove', e => { at = [e.clientX, e.clientY] }, true)
  const dump = () => {
    const line = globalThis.bloodDump?.()
    const under = document.elementFromPoint(...at)
    if (line) personFrame(line.replace('"cursor":""', '"cursor":"' + (shapes[under && getComputedStyle(under).cursor] ?? 'arrow') + '"'))
  }
  Object.defineProperty(globalThis, 'bloodPainted', { configurable: true, get: () => (...a) => { painted?.(...a); queueMicrotask(dump) }, set: f => { painted = f } })
})()`

let t, url, down = 0, frame = 0, scale = 2, touch = false
const signedIn = () => t.until('document.getElementById("sign-in")?.hidden === false || (globalThis.bloodText?.() ?? "") !== ""', 'the page', 20000)

let fingers = false
const fingered = async () => { if (!fingers) { fingers = true; await t.call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 }) } }

const OPS = {
  open: async o => {
    url = o.url
    scale = o.scale ?? 2
    touch = !!o.touch
    t = await browser({ width: o.width, height: o.height, dark: o.dark, scale: o.scale, touch: o.touch })
    t.on('Runtime.bindingCalled', p => { frame++; say(p.payload) })
    await t.call('Runtime.addBinding', { name: 'personFrame' })
    await t.call('Page.addScriptToEvaluateOnNewDocument', { source: WATCH })
    // (an address it would open in a tab of its own is written down, and nothing is asked for it)
    await t.call('Page.addScriptToEvaluateOnNewDocument', { source: 'globalThis.visited = []; window.open = u => { visited.push(String(u)); return null }' })
    // (its settings, as if left by a page before this one: baude.js, `keptOf`)
    if (o.settings) await t.call('Page.addScriptToEvaluateOnNewDocument', { source: `if (top === self && location.protocol.startsWith('http') && !sessionStorage.getItem('rig')) { sessionStorage.setItem('rig', 1); localStorage.setItem('baude left settings.json', ${JSON.stringify(o.settings)}) }` })
    // (what was copied is read back)
    await t.call('Browser.grantPermissions', { origin: new URL(url).origin, permissions: ['clipboardReadWrite', 'clipboardSanitizedWrite'] })
    // (the page as a phone's shell round it: `Do.Phone` is answered, with what it was asked in phoneAsked, and globalThis.shell says things unasked)
    if (o.phone) {
      t.on('Fetch.requestPaused', async p => {
        const r = await t.call('Fetch.getResponseBody', { requestId: p.requestId }), was = r.base64Encoded ? Buffer.from(r.body, 'base64').toString() : r.body
        const now = was.replace('const DOES = {', 'globalThis.shell = (op, o) => tell(SAID, op, JSON.stringify(o))\nglobalThis.phoneAsked = []\nconst DOES = {').replace(/^  32: .*$/m, '  32: (tag, d) => { phoneAsked.push(JSON.parse(d)); answer(tag, {}) },')
        await t.call('Fetch.fulfillRequest', { requestId: p.requestId, responseCode: 200, responseHeaders: [{ name: 'Content-Type', value: 'text/javascript' }], body: Buffer.from(now).toString('base64') })
      })
      await t.call('Fetch.enable', { patterns: [{ urlPattern: '*/baude.js*', requestStage: 'Response' }] })
    }
    await t.go(url)
    await signedIn()
  },
  sign_in: async o => {
    await t.until('document.getElementById("sign-in")?.hidden === false', 'the sign-in form', 20000)
    await t.js(`(() => { const f = document.getElementById('sign-in'); f.elements.name.value = ${JSON.stringify(o.name)}; f.elements.password.value = ${JSON.stringify(o.password)}; f.requestSubmit() })()`)
    await t.until('document.getElementById("sign-in")?.hidden === true', 'signing in', 20000)
  },
  again: async () => { await t.call('Page.reload'); await sleep(200); await signedIn() },
  js: o => t.js(o.code),
  // A screen that's touched, from here on: the page's rows are a finger's size then.
  fingers: fingered,
  // The computer's asleep: nothing of the page runs.
  sleep: o => t.call('Page.setWebLifecycleState', { state: o.on ? 'frozen' : 'active' }),
  mouse: async o => {
    const b = o.button ?? 0
    if (o.type === 'mousePressed') down |= HELD[b]
    if (o.type === 'mouseReleased') down &= ~HELD[b]
    const shown = o.type === 'mouseMoved' ? (down ? BUTTONS[HELD.findIndex(x => down & x)] : 'none') : BUTTONS[b]
    await t.call('Input.dispatchMouseEvent', { type: o.type, x: o.x, y: o.y, button: shown, buttons: down, clickCount: o.count ?? 0, modifiers: mods(o.mods) })
    say({ did: o.type, n: frame, ms: Date.now() })
  },
  // (Chrome's protocol takes a wheel's turn in the screen's own pixels)
  wheel: o => t.call('Input.dispatchMouseEvent', { type: 'mouseWheel', x: o.x, y: o.y, deltaX: o.dx * scale, deltaY: o.dy * scale, modifiers: mods(o.mods) }),
  // As a key that's pressed: some boxes read the key, some what it puts in. (a sign's own code is another key's: "!" is Page Up's)
  text: o => (o.text.length === 1 && o.text >= ' ' && o.text <= '~'
    ? t.call('Input.dispatchKeyEvent', { type: 'keyDown', key: o.text, text: o.text, windowsVirtualKeyCode: keyOf(o.text) }).then(() => t.call('Input.dispatchKeyEvent', { type: 'keyUp', key: o.text }))
    : t.call('Input.insertText', { text: o.text })).then(() => say({ did: 'text', n: frame, ms: Date.now() })),
  key: async o => {
    const f = /^f(\d+)$/.exec(o.key), [key, code] = KEYS[o.key] ?? (f ? ['F' + f[1], 111 + Number(f[1])] : [o.key, keyOf(o.key)]), m = mods(o.mods)
    const text = m & 7 ? undefined : key === 'Enter' ? '\r' : key.length === 1 ? key : undefined
    const edit = EDITS[o.key + m]
    await t.call('Input.dispatchKeyEvent', { type: o.down ? (text ? 'keyDown' : 'rawKeyDown') : 'keyUp', key, code: key.length === 1 ? (/[a-z]/i.test(key) ? 'Key' + key.toUpperCase() : '') : key, windowsVirtualKeyCode: code,
      modifiers: m, autoRepeat: !!o.again, ...(o.down && text ? { text } : {}), ...(o.down && edit ? { commands: [edit] } : {}) })
    say({ did: 'key', n: frame, ms: Date.now() })
  },
  // An input method's: composed text with its caret (and what it takes the place of), and text put in whole.
  compose: o => t.call('Input.imeSetComposition', { text: o.text, selectionStart: o.caret ?? o.text.length, selectionEnd: o.caret ?? o.text.length, ...(o.instead ? { replacementStart: o.instead[0], replacementEnd: o.instead[1] } : {}) }),
  insert: o => t.call('Input.insertText', { text: o.text }),
  // One finger: down, moved or up.
  finger: async o => { await fingered(); return t.call('Input.dispatchTouchEvent', { type: o.type, touchPoints: o.type === 'touchEnd' ? [] : [{ x: o.x, y: o.y }] }) },
  // Two fingers, from as far apart as `from` to `to`, about a point.
  pinch: async o => {
    await fingered()
    const n = 20, at = d => [{ x: o.x - d / 2, y: o.y, id: 0 }, { x: o.x + d / 2, y: o.y, id: 1 }]
    await t.call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: at(o.from).slice(0, 1) })
    await t.call('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: at(o.from) })
    for (let i = 1; i <= n; i++) { await new Promise(r => setTimeout(r, 16)); await t.call('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: at(o.from + (o.to - o.from) * i / n) }) }
    await t.call('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
  },
  // One finger drawn across at a person's pace, whatever this machine's: `ms` long, let go as it moves.
  swipe: async o => {
    await fingered()
    const n = Math.max(2, Math.round(o.ms / 16)), sent = [], put = (type, i) => sent.push(t.call('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: o.x + o.dx * i / n, y: o.y + o.dy * i / n }] }))
    put('touchStart', 0)
    for (let i = 1; i <= n; i++) { await new Promise(r => setTimeout(r, 16)); put('touchMove', i) }
    put('touchEnd')
    await Promise.all(sent)
  },
  // The network as slow as this (ms there and back, kB a second), or none of it; {} is as it was. (Chrome holds a page's requests to it, not its sockets.)
  net: async o => { await t.call('Network.enable'); return t.call('Network.emulateNetworkConditions', { offline: !!o.off, latency: o.latency ?? 0, downloadThroughput: o.down ? o.down * 1024 : -1, uploadThroughput: o.up ? o.up * 1024 : -1 }) },
  // Loaded from here on as on a first visit: nothing's taken from the browser's cache.
  uncached: async o => { await t.call('Network.enable'); return t.call('Network.setCacheDisabled', { cacheDisabled: o.on ?? true }) },
  // The computer goes from light to dark or back.
  dark: o => t.call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: o.on ? 'dark' : 'light' }] }),
  // Files held over a place, and let go there or carried off again.
  drag_files: async o => {
    const data = { items: [], files: o.files, dragOperationsMask: 1 }
    for (const type of o.types ?? ['dragEnter', 'dragOver', 'drop']) await t.call('Input.dispatchDragEvent', { type, x: o.x, y: o.y, data })
  },
  resize: o => t.call('Emulation.setDeviceMetricsOverride', { width: o.width, height: o.height, deviceScaleFactor: scale, mobile: touch }),
  shot: o => t.shot(o.path),
  // Where the page's time goes, for so many seconds: [ms, what], the most first.
  profile: async o => {
    await t.call('Profiler.enable'); await t.call('Profiler.start'); await new Promise(f => setTimeout(f, o.s * 1000))
    const { profile: { nodes, samples, timeDeltas } } = await t.call('Profiler.stop'), own = {}, by = new Map(nodes.map(n => [n.id, n]))
    samples.forEach((id, i) => { const c = by.get(id).callFrame, k = `${c.functionName || '?'} ${c.url.split('/').pop()}:${c.lineNumber + 1}`; own[k] = (own[k] ?? 0) + timeDeltas[i] / 1000 })
    return Object.entries(own).map(([k, v]) => [Math.round(v), k]).sort((a, b) => b[0] - a[0]).slice(0, 40)
  },
  said: () => t.said,
}

let last = Promise.resolve()
for await (const line of createInterface({ input: process.stdin })) {
  const o = JSON.parse(line)
  last = last.then(async () => {
    try { say({ id: o.id, value: (await OPS[o.op](o)) ?? null }) }
    catch (e) { say({ id: o.id, error: e.message }) }
  })
}
await Promise.race([last, sleep(3000)])
await t?.done()
process.exit(0)
