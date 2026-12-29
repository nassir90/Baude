// Carries the app's wire over WebSockets. What's on screen, and when to connect or send, is the app's (../surface.blood).
import { start } from './host.js'
import { faces, ruler, wear } from './ruler.js'
import * as ime from './ime.js'
import * as pointer from './pointer.js'
import * as shell from './shell.js'
import * as place from './place.js'
import * as sound from './sound.js'
import * as film from './film.js'
import { Player } from './scene.js'

const OPENED = 0, CLOSED = 1, LINE = 2, SIGNED_IN = 3, SIGNED_OUT = 4, SIGN_IN = 5, LOOK = 6, ANSWER = 8, REFUSED = 9, SAID = 10
const LISTING = 'hosts'
const encoder = new TextEncoder(), decoder = new TextDecoder()
const sockets = new Map()
const form = document.getElementById('sign-in')
let app = null, frame = null, asked = 0, ruled = null, butterMedia = null

const withBytes = (size, use) => {
  const { e, guard } = app
  return guard(() => {
    const at = e.blood_alloc(Math.max(size, 1), 16) >>> 0
    try { return use(at) } finally { e.blood_free(at, Math.max(size, 1)) }
  })
}

function tell(what, host = '', text = '') {
  const a = encoder.encode(host), b = encoder.encode(text)
  withBytes(a.length + b.length, at => {
    const into = new Uint8Array(app.e.memory.buffer, at, a.length + b.length)
    into.set(a)
    into.set(b, a.length)
    app.e.app_tell(app.handle, what, a.length, at, into.length)
  })
  redraw()
}

const redraw = () => {
  carry()
  if (butterMedia) return // the benchmark already schedules every refresh
  asked ||= requestAnimationFrame(() => { asked = 0; frame() })
}

function next() {
  const { e, handle, guard } = app
  const size = guard(() => e.app_out(handle, 0, 0)) >>> 0
  return size && withBytes(size, at => {
    e.app_out(handle, at, size)
    const got = new Uint8Array(e.memory.buffer, at, size).slice()
    const host = new DataView(got.buffer).getUint32(1, true)
    return { kind: got[0], host: decoder.decode(got.subarray(5, 5 + host)), data: decoder.decode(got.subarray(5 + host)) }
  })
}

function carry() {
  for (let o; (o = next());) act(o)
  const signed = app.e.app_signed(app.handle)
  form.hidden = signed !== 2 && signed !== 3
  form.querySelector('button').textContent = signed === 3 ? 'Signing in…' : 'Sign in'
}

// The kinds by number: views/bridge.blood's `next_out`, then client/shell.blood's `Do.at` from 6 on.
const DOES = { 0: (h, d) => open(h, d), 1: (h, d) => close(h, d), 2: (h, d) => send(h, d), 3: (h, d) => who(h, d), 4: (h, d) => signIn(h, d), 5: (h, d) => signOut(h, d),
  6: (tag, url) => { visit(url); answer(tag, {}) },
  7: (tag, text) => copy(tag, text),
  8: tag => paste(tag),
  9: async (tag, d) => answer(tag, await shell.pick(JSON.parse(d))),
  20: async (tag, d) => { const it = JSON.parse(d); answer(tag, await (it.film === undefined ? sound : film).play(it)) },
  22: (tag, d) => web(tag, JSON.parse(d)),
  10: (tag, d) => save(tag, d),
  11: async (tag, d) => answer(tag, await shell.read(JSON.parse(d), ready)),
  14: async (tag, d) => answer(tag, await shell.notify(JSON.parse(d))),
  15: (tag, d) => answer(tag, shell.unnotify(JSON.parse(d))),
  12: async (tag, d) => { const { name, text } = JSON.parse(d); if (name === LISTS) keepLists(text); else await keep(name, text); if (name === SETTINGS) others.postMessage(text); answer(tag, {}) },
  13: async (tag, d) => answer(tag, { text: await keptOf(JSON.parse(d).name) }),
  24: (tag, d) => clip(tag, d),
  25: tag => shoot(tag),
  26: async (tag, d) => { await wear(JSON.parse(d)); rule(); answer(tag, {}) },
  // (Speech: a page has no recogniser of its own, and views/voice asks for none here)
  28: tag => { tell(REFUSED, tag, "the web app doesn't hear speech") },
  // (Update: a page is whatever its server gives it, and nothing here asks)
  31: tag => { tell(REFUSED, tag, "the web app comes from its server") },
  33: tag => { tell(REFUSED, tag, "the web app isn't a phone") },
  32: tag => { tell(REFUSED, tag, "the web app isn't a phone") },
  // (Folders: a page has none of its own)
  35: tag => answer(tag, {}),
  34: tag => { tell(REFUSED, tag, "the web app has no folders to follow") },
}

// The app's own files. (localStorage has room for 5 MB: not for a few pictures of the window)
let files = null
async function kept(how, use) {
  files ??= new Promise((ok, no) => {
    const r = indexedDB.open('baude', 1)
    r.onupgradeneeded = () => r.result.createObjectStore('files')
    r.onsuccess = () => ok(r.result)
    r.onerror = () => { files = null; no(r.error) }
  })
  const t = (await files).transaction('files', how), asked = use(t.objectStore('files'))
  // (at once: a page that's closed or loaded again takes what isn't with it)
  if (how === 'readwrite') t.commit?.()
  return new Promise((ok, no) => { t.oncomplete = () => ok(asked.result); t.onabort = t.onerror = () => no(t.error ?? Error("the browser wouldn't keep it")) })
}


// What's still being written, by name: one write of a file at a time and only the newest text after it. (A write can take a second
// where the disk's busy, and a box being typed in asks for one a word: queued one behind another, a reload lost all but the first)
const keeping = new Map()
const LEFT = 'baude left '
// Settings are one for all the pages of a browser: each hears what another wrote.
const SETTINGS = 'settings.json', others = new BroadcastChannel('baude settings')
others.onmessage = e => { if (app) tell(SAID, 'kept', JSON.stringify({ text: e.data })) }
function keep(name, text) {
  const k = keeping.get(name)
  if (k) { k.text = text; k.fresh = true; return k.done }
  const mine = { text, fresh: true }
  keeping.set(name, mine)
  mine.done = (async () => {
    try { while (mine.fresh) { mine.fresh = false; await kept('readwrite', s => s.put(mine.text, name)) }; localStorage.removeItem(LEFT + name) } finally { keeping.delete(name) }
  })()
  return mine.done
}
// The list of chats is this tab's alone, for when it's loaded again: gone as it's closed or signed out of. (A browser may be anybody's.)
const LISTS = 'hosts.json'
function keepLists(text) { try { sessionStorage.setItem(LISTS, text) } catch { sessionStorage.removeItem(LISTS) } }
// What was read of chats goes as the person signs out; what they wrote and isn't sent stays.
async function letGo() {
  sessionStorage.removeItem(LISTS)
  const read = name => name.startsWith('chats/')
  for (const k of Object.keys(localStorage)) if (k.startsWith(LEFT) && read(k.slice(LEFT.length))) localStorage.removeItem(k)
  await Promise.allSettled([...keeping].filter(([name]) => read(name)).map(([, k]) => k.done))
  await kept('readwrite', s => s.delete(IDBKeyRange.bound('chats/', 'chats0', false, true)))
}
async function keptOf(name) {
  if (name === LISTS) return sessionStorage.getItem(LISTS) ?? ''
  if (keeping.has(name)) return keeping.get(name).text
  const left = localStorage.getItem(LEFT + name)
  if (left === null) return await kept('readonly', s => s.get(name)) ?? ''
  keep(name, left).catch(() => {})
  return left
}
// (gone before it was written: what fits is left where it's kept at once)
addEventListener('pagehide', () => {
  if (app) try { app.guard(() => app.e.app_leaving(app.handle)); carry() } catch {}
  for (const [name, k] of keeping) try { localStorage.setItem(LEFT + name, k.text) } catch {}
})

const answer = (tag, o) => queueMicrotask(() => tell(ANSWER, tag, JSON.stringify(o)))

function copy(tag, text) {
  const refused = err => tell(REFUSED, tag, err.message)
  if (!navigator.clipboard) return byHand({ 'text/plain': text }) ? answer(tag, {}) : refused(Error(NO_CLIPBOARD))
  navigator.clipboard.writeText(text).then(() => answer(tag, {}), err => byHand({ 'text/plain': text }) ? answer(tag, {}) : refused(err))
}

// A page that came over plain http has no clipboard to write to, but the browser's own Copy can be told what it takes.
const NO_CLIPBOARD = 'the browser lets only a page from https use the clipboard here'
function byHand(kinds) {
  if (ime.taking) { for (const k in kinds) ime.taking.clipboardData.setData(k, kinds[k]); return true }
  let took = false
  const give = e => { e.preventDefault(); e.stopImmediatePropagation(); for (const k in kinds) e.clipboardData.setData(k, kinds[k]); took = true }
  addEventListener('copy', give, true)
  try { return document.execCommand('copy') && took } finally { removeEventListener('copy', give, true) }
}

const read64 = data => Uint8Array.from(atob(data), c => c.charCodeAt(0))

// A file goes to the browser's downloads.
function save(tag, asked) {
  const { name, data, text } = JSON.parse(asked)
  const a = document.createElement('a')
  a.href = URL.createObjectURL(new Blob([data ? read64(data) : text ?? ''])); a.download = name || 'file'
  a.click()
  setTimeout(() => URL.revokeObjectURL(a.href), 60000)
  answer(tag, {})
}

// More than text on the clipboard. A picture always goes as a PNG: browsers take no other kind.
function clip(tag, asked) {
  const what = JSON.parse(asked), kinds = {}
  if (!navigator.clipboard?.write) {
    const words = { ...(what.text && { 'text/plain': what.text }), ...(what.html && { 'text/html': what.html }) }
    return Object.keys(words).length && byHand(words) ? answer(tag, {}) : tell(REFUSED, tag, NO_CLIPBOARD)
  }
  const png = async () => {
    const given = read64(what.png)
    if (given[0] === 0x89 && given[1] === 0x50) return new Blob([given], { type: 'image/png' })
    const all = await createImageBitmap(new Blob([given])), c = document.createElement('canvas')
    c.width = all.width; c.height = all.height
    c.getContext('2d').drawImage(all, 0, 0)
    return new Promise((done, not) => c.toBlob(b => b ? done(b) : not(new Error('no picture')), 'image/png'))
  }
  if (what.png) kinds['image/png'] = png()
  if (what.text) kinds['text/plain'] = new Blob([what.text], { type: 'text/plain' })
  if (what.html) kinds['text/html'] = new Blob([what.html], { type: 'text/html' })
  navigator.clipboard.write([new ClipboardItem(kinds)]).then(() => answer(tag, {}), err => tell(REFUSED, tag, err.message))
}

// What a paste into one of our boxes brought, or, asked for from a menu, what the browser lets us read.
async function paste(tag) {
  try {
    const got = ime.pasted() ?? await clipboard(), picture = got.files.find(f => f.type.startsWith('image/'))
    // (one picture by itself is what a screenshot or a browser's Copy Image gives; anything else is files somebody copied)
    const alone = picture && got.files.length === 1
    const preview = alone ? await ready(picture).catch(() => null) : null
    answer(tag, { text: got.text, html: got.html, files: preview ? [] : got.files.map(shell.take), ...(preview ? { ...preview, original_path: shell.take(picture).path, size: picture.size } : {}) })
  } catch (err) { tell(REFUSED, tag, err.message) }
}

async function clipboard() {
  const got = { text: '', html: '', files: [] }
  if (!navigator.clipboard) throw Error(NO_CLIPBOARD)
  if (!navigator.clipboard.read) return { ...got, text: await navigator.clipboard.readText() }
  for (const item of await navigator.clipboard.read()) for (const type of item.types) {
    const it = await item.getType(type)
    if (type === 'text/plain') got.text = await it.text()
    else if (type === 'text/html') got.html = await it.text()
    else if (type.startsWith('image/')) got.files.push(it)
  }
  return got
}

// A picture as Claude takes it (client/shell.blood's Read, `attach`): at most 1568 across, and one of 144 to show.
let previews = Promise.resolve()
function ready(file) {
  const next = previews.then(() => preview(file))
  previews = next.then(() => {}, () => {})
  return next
}

async function preview(file) {
  const all = await createImageBitmap(file)
  const drawn = (most, type, quality = 0.9) => {
    const by = Math.min(1, most / Math.max(all.width, all.height)), c = document.createElement('canvas')
    c.width = Math.max(1, Math.round(all.width * by)); c.height = Math.max(1, Math.round(all.height * by))
    c.getContext('2d').drawImage(all, 0, 0, c.width, c.height)
    return { data: c.toDataURL(type, quality).split(',')[1], w: c.width, h: c.height }
  }
  let big = drawn(1568, 'image/png'), media = 'image/png'
  // (several of them go in a chat's queue at once)
  for (const q of [0.9, 0.8, 0.7, 0.55, 0.4]) if (big.data.length > 750000) { big = drawn(1568, 'image/jpeg', q); media = 'image/jpeg' }
  const small = drawn(144, 'image/png').data
  all.close()
  return { picture: big.data, media, small, w: big.w, h: big.h }
}

// Only addresses that lead out of the page: never one that would run in it.
function visit(url) {
  const to = new URL(url, location.href)
  if (!['http:', 'https:', 'mailto:'].includes(to.protocol)) throw Error(`can't open ${to.protocol} here`)
  window.open(to.href, '_blank', 'noopener')
}

// Nothing the app asks for may stop the page: what it can't do is said in the console, and answered as an error.
function act({ kind, host, data }) {
  const refuse = why => {
    console.warn(`baude: kind ${kind}: ${why}`)
    if (kind > 5) queueMicrotask(() => tell(REFUSED, host, why))
  }
  const does = DOES[kind]
  if (!does) return refuse("the web page can't do this")
  try { does(host, data)?.catch?.(err => refuse(err.message)) } catch (err) { refuse(err.message) }
}

// A picture of the window, made as it's next painted: what WebGPU drew is only there till the page is shown.
let wanted = []
function shoot(id) {
  wanted.push(id)
  // (a kind the app doesn't know only has it drawn again)
  queueMicrotask(() => tell(255))
}
function picture() {
  const ids = wanted
  wanted = []
  const layers = [...document.querySelectorAll('#surface canvas')].filter(c => c.width > 0 && getComputedStyle(c).display !== 'none')
  const all = document.createElement('canvas')
  all.width = layers[0].width; all.height = layers[0].height
  const ink = all.getContext('2d')
  for (const c of layers) ink.drawImage(c, 0, 0, all.width, all.height)
  all.toBlob(async blob => {
    try {
      const url = await new Promise((ok, no) => { const r = new FileReader(); r.onload = () => ok(r.result); r.onerror = () => no(r.error); r.readAsDataURL(blob) })
      for (const id of ids) tell(ANSWER, id, JSON.stringify({ data: url.slice(url.indexOf(',') + 1) }))
    } catch (err) { for (const id of ids) tell(REFUSED, id, err.message) }
  }, 'image/png')
}

// Each connection's life is said in the console: who ended it and why, when its host was last heard, and whether the page itself had been held up.
let late = { ms: 0, at: 0 }, ticked = 0
const age = at => `${((performance.now() - at) / 1000).toFixed(1)} s`
function over(host, ws, who) {
  const { asked, opened, heard, lines } = ws.life
  console.info(`baude: ${host}: ${who}, ${age(asked)} after it was asked for, ${opened ? `open for ${age(opened)}` : 'never open'}, ${lines ? `${lines} lines, the last ${age(heard)} ago` : 'nothing heard'}${late.ms ? `; the page was held up ${(late.ms / 1000).toFixed(1)} s, ${age(late.at)} ago` : ''}`)
}

function open(host) {
  close(host, 'asked for again')
  const path = host === LISTING ? '/api/hosts' : `/api/hosts/${encodeURIComponent(host.split(' ')[0])}/connect` // ("HOST N": a connection of its own to HOST, client/alone.blood)
  const ws = new WebSocket(location.origin.replace(/^http/, 'ws') + path)
  ws.life = { asked: performance.now(), opened: 0, heard: 0, lines: 0 }
  sockets.set(host, ws)
  const mine = f => e => { if (sockets.get(host) === ws) f(e) }
  ws.onopen = mine(() => { ws.life.opened = performance.now(); tell(OPENED, host) })
  ws.onmessage = mine(e => { ws.life.heard = performance.now(); ws.life.lines++; tell(LINE, host, e.data) })
  ws.onclose = mine(e => {
    sockets.delete(host)
    over(host, ws, `ended by the server or the network (${e.code}${e.reason ? ` ${e.reason}` : ''})`)
    tell(CLOSED, host, e.reason || 'the connection ended')
    if (host === LISTING || e.code === 4000) stillIn()
  })
}

function close(host, why) {
  const ws = sockets.get(host)
  sockets.delete(host)
  if (ws) over(host, ws, `closed by the app (${why || 'no longer wanted'})`)
  ws?.close()
}

const send = (host, line) => {
  const ws = sockets.get(host)
  if (ws?.readyState === WebSocket.OPEN) ws.send(line)
}

const signedOut = why => {
  tell(SIGNED_OUT, '', why)
  document.getElementById('wrong').textContent = why
}

// The server ends a connection for many reasons: it's asked if the sign-in is one.
async function stillIn() {
  const r = await fetch('/api/me').catch(() => null)
  if (r?.status === 204 && app.e.app_signed(app.handle) === 4) signedOut('The sign-in to the server ran out. Sign in again')
}

async function who() {
  try {
    const r = await fetch('/api/me')
    // (No Content: nobody is signed in)
    // (a chat is best laid out once, with every width known: worth a moment, not more)
    if (r.status === 200) { const { name } = await r.json(); await ruled; tell(SIGNED_IN, '', name); shell.mayNotify() }
    else signedOut(r.ok ? '' : (await r.text()) || `The server answered ${r.status}`)
  } catch (err) { signedOut(`Can't reach the server at the moment: ${err.message}`) }
}

async function signIn(_, body) {
  try {
    const r = await fetch('/api/login', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body })
    if (r.ok) { document.getElementById('wrong').textContent = ''; form.reset(); who() }
    else signedOut(r.status === 401 ? "That name and password don't match an account on this server" : (await r.text()) || `The server answered ${r.status}`)
  } catch (err) { signedOut(`Can't reach the server at the moment: ${err.message}`) }
}

const signOut = () => (place.forget(), letGo().catch(err => console.warn(`baude: what was read couldn't be let go of: ${err.message}`)), fetch('/api/logout', { method: 'POST' }).catch(() => {}))

form.addEventListener('submit', e => {
  e.preventDefault()
  tell(SIGN_IN, form.elements.name.value.trim(), form.elements.password.value)
})

const tick = () => {
  // (it's due each half second; out of sight the browser itself makes it wait)
  const now = performance.now(), gap = ticked && !document.hidden ? now - ticked : 0
  if (gap > 1500) late = { ms: gap, at: now }
  if (gap > 3000) console.info(`baude: the page was held up ${(gap / 1000).toFixed(1)} s`)
  ticked = now
  const seed = new BigUint64Array(crypto.getRandomValues(new Uint8Array(8)).buffer)[0]
  if (app.guard(() => app.e.app_tick(app.handle, BigInt(Date.now()), seed))) redraw()
  shell.count(String(app.guard(() => app.e.app_waiting(app.handle)) || ''))
  soon()
}
// What the app wants to do sooner than the next tick, a pointer's glide or letters to be sent, is done then.
let sooner = 0
function soon() {
  clearTimeout(sooner)
  const ms = app.guard(() => app.e.app_next(app.handle, BigInt(Date.now())))
  if (ms) sooner = setTimeout(tick, ms)
}

// The page's fonts are measured, for the app to break lines by.
function rule() {
  const measured = ruler(ours => {
    withBytes(ours.byteLength, at => {
      new Float32Array(app.e.memory.buffer, at, ours.length).set(ours)
      if (!app.e.app_measured(app.handle, at, ours.length)) console.warn("baude: the ruler isn't as look/ruler.blood reads it")
    })
    redraw()
  }).catch(err => console.warn(`baude: the fonts couldn't be measured: ${err.message}`))
  ruled = Promise.race([measured, new Promise(r => setTimeout(r, 1500))])
}

const byte = c => Math.round(255 * Math.min(1, c < 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055))

// Blood's page host paints boxes and text; pictures, triangles and lines are drawn here, each in its place among them (build.sh).
globalThis.bloodPainted = shown => {
  if (wanted.length) queueMicrotask(picture)
  if (app) queueMicrotask(() => app.guard(() => app.e.app_drawn(app.handle, BigInt(Math.round(performance.now())))))
  words = shown.runs.filter(r => r.text)
  pointer.painted(shown)
}

const ink4 = ([r, g, b, a]) => `rgba(${byte(r / a)},${byte(g / a)},${byte(b / a)},${a})`

// A line, a curve or an arc, as Blood's own shader has it: 0 a line, 1 a curve, 2 an arc (its middle, the angles it goes between, how far out it is); `from`
// and `to` are the part of it shown.
globalThis.bloodStroke = (ink, { stroke, pts: [x0, y0, x1, y1, x2, y2], half, len, from, to, dash, duty, round, rgba }) => {
  ink.beginPath()
  if (stroke === 2) ink.arc(x0, y0, x2, x1 + (y1 - x1) * from, x1 + (y1 - x1) * to, y1 < x1)
  else { ink.moveTo(x0, y0); if (stroke === 1) ink.quadraticCurveTo(x1, y1, x2, y2); else ink.lineTo(x2, y2) }
  if (dash > 0.01) ink.setLineDash([dash * duty, dash * (1 - duty)])
  else if (stroke !== 2 && (from > 0 || to < 1)) { ink.setLineDash([Math.max(0, to - from) * len, len * 2]); ink.lineDashOffset = -from * len }
  ink.lineCap = round ? 'round' : 'butt'
  ink.strokeStyle = ink4(rgba)
  ink.lineWidth = 2 * half
  ink.stroke()
}

// A triangle of one colour, or of one that changes from an edge to the corner across from it.
globalThis.bloodTriangle = (ink, { corners: p, inks }) => {
  const some = inks.find(c => c[3] > 0)
  if (!some) return
  const c = inks.map(x => x[3] > 0 ? ink4(x) : ink4(some).replace(/,[^,]*\)$/, ',0)'))
  if (c[0] === c[1] && c[1] === c[2]) ink.fillStyle = c[0]
  else {
    const tip = c[0] === c[1] ? 2 : c[1] === c[2] ? 0 : 1, [a, b] = [(tip + 1) % 3, (tip + 2) % 3]
    const dx = p[b][0] - p[a][0], dy = p[b][1] - p[a][1], away = ((p[tip][0] - p[a][0]) * -dy + (p[tip][1] - p[a][1]) * dx) / (dx * dx + dy * dy || 1)
    const g = ink.createLinearGradient(p[a][0], p[a][1], p[a][0] - dy * away, p[a][1] + dx * away)
    g.addColorStop(0, c[a]); g.addColorStop(1, c[tip])
    ink.fillStyle = g
  }
  ink.beginPath(); ink.moveTo(...p[0]); ink.lineTo(...p[1]); ink.lineTo(...p[2]); ink.closePath(); ink.fill()
}

// Pictures: the app says a number and hands over the bytes once; they're read here, and drawn at any size.
const pictures = new Map()

function takePictures() {
  const { e, handle, guard } = app
  for (let size; (size = guard(() => e.app_picture(handle, 0, 0)) >>> 0);) {
    withBytes(size, at => {
      e.app_picture(handle, at, size)
      const got = new Uint8Array(e.memory.buffer, at, size).slice(), head = new DataView(got.buffer)
      keepPicture(head.getUint32(0, true), head.getUint32(4, true), head.getUint32(8, true), got[12] === 1, got.subarray(13))
    })
  }
}

async function keepPicture(id, w, h, cut, bytes) {
  if (!bytes.length) { pictures.get(id)?.image?.close(); pictures.delete(id); return }
  const mine = { cut, image: null, seen: 0 }
  pictures.set(id, mine)
  try { mine.image = (w ? null : await moving(mine, bytes)) ?? await createImageBitmap(w ? new ImageData(new Uint8ClampedArray(bytes), w, h) : new Blob([bytes])) }
  catch { if (pictures.get(id) === mine) { pictures.delete(id); app.guard(() => app.e.app_picture_unread(app.handle, id)) } }
  // (let go of while it was read)
  if (pictures.get(id) !== mine) mine.image?.close()
  redraw()
}

// One that moves by itself, an ask's film or a GIF: a canvas that each of its pictures is drawn in, for as long as it's in sight. Null: it doesn't.
const calm = matchMedia('(prefers-reduced-motion: reduce)')
const begins = (bytes, at, text) => [...text].every((c, i) => bytes[at + i] === c.charCodeAt(0))
async function moving(mine, bytes) {
  const canvas = document.createElement('canvas'), ink = canvas.getContext('2d')
  const gone = () => canvas.over, away = () => document.hidden || performance.now() - mine.seen > 1500
  const drawn = (from, w, h) => { if (canvas.width !== w || canvas.height !== h) Object.assign(canvas, { width: w, height: h }); ink.clearRect(0, 0, w, h); ink.drawImage(from, 0, 0, w, h); redraw() }
  const rest = ms => new Promise(done => setTimeout(done, ms))
  if (begins(bytes, 4, 'ftyp')) {
    const film = Object.assign(document.createElement('video'), { muted: true, loop: true, playsInline: true, preload: 'auto', src: URL.createObjectURL(new Blob([bytes], { type: 'video/mp4' })) })
    canvas.close = () => { canvas.over = true; film.pause(); URL.revokeObjectURL(film.src); film.removeAttribute('src') }
    try { await new Promise((yes, no) => { film.onloadeddata = yes; film.onerror = no }) } catch (e) { canvas.close(); throw e }
    drawn(film, film.videoWidth, film.videoHeight)
    mine.seen = performance.now()
    if (!calm.matches) (async () => {
      for (; !gone(); await rest(33)) {
        if (away()) {
          if (!film.paused && butterMedia) butterMedia.stopped++
          film.pause()
          continue
        }
        if (film.paused) await film.play().catch(() => rest(1000))
        if (!gone() && film.readyState > 1 && mine.time !== film.currentTime) {
          mine.time = film.currentTime
          if (butterMedia) butterMedia.film++
          drawn(film, film.videoWidth, film.videoHeight)
        }
      }
    })()
    return canvas
  }
  if (calm.matches || !begins(bytes, 0, 'GIF8') || !globalThis.ImageDecoder) return null
  const gif = new ImageDecoder({ type: 'image/gif', data: bytes })
  await gif.tracks.ready
  await gif.completed
  const many = gif.tracks.selectedTrack.frameCount
  if (many < 2) { gif.close(); return null }
  canvas.close = () => { canvas.over = true; gif.close() }
  const show = async n => { const { image } = await gif.decode({ frameIndex: n }), ms = image.duration / 1000; if (!gone()) drawn(image, image.displayWidth, image.displayHeight); image.close(); return ms > 11 ? ms : 100 }
  let ms = await show(0)
  mine.seen = performance.now()
  ;(async () => {
    for (let n = 1; !gone();) {
      await rest(ms)
      if (gone()) return
      if (away()) { ms = 250; continue }
      ms = await show(n)
      if (butterMedia) butterMedia.gif++
      n = (n + 1) % many
    }
  })().catch(() => {})
  return canvas
}

// A page's picture from another computer (client/shell.blood, Web's frame): drawn where the last was (kit.lively), which stays till this one's read.
const FRAMES = 1e9
async function web(tag, { do: what, id, data }) {
  if (what === 'close') { pictures.get(FRAMES + id)?.image?.close(); pictures.delete(FRAMES + id); return answer(tag, {}) }
  if (what !== 'frame') throw Error("the web page can't do this")
  const image = await createImageBitmap(new Blob([Uint8Array.from(atob(data), x => x.charCodeAt(0))], { type: 'image/jpeg' }))
  pictures.get(FRAMES + id)?.image?.close()
  pictures.set(FRAMES + id, { cut: false, image })
  redraw()
  answer(tag, {})
}

globalThis.bloodPicture = (ink, r) => {
  const p = pictures.get(r.picture)
  if (!p?.image || !(r.w > 0 && r.h > 0)) return
  p.seen = performance.now()
  let { width: w, height: h } = p.image, x = 0, y = 0
  if (p.cut) {
    const cw = Math.min(w, h * r.w / r.h), ch = Math.min(h, w * r.h / r.w)
    x = (w - cw) / 2; y = (h - ch) / 2; w = cw; h = ch
  }
  ink.globalAlpha = r.alpha
  // (its own pixels far in, as the desktop draws them)
  ink.imageSmoothingEnabled = r.w * ink.getTransform().a < w * 4
  ink.imageSmoothingQuality = 'high'
  ink.drawImage(p.image, x, y, w, h, r.x, r.y, r.w, r.h)
}

// What is on the screen as text, for the tests.
let words = []
globalThis.bloodText = () => words.map(r => r.text).join('\n')

let shown = 0
// The theme's scene, on its own canvas behind the rest: asked for as each picture's due, thirty a second at most (views/scene.blood says when), none
// while the page can't be seen.
let player = null, playing = false, beat = 0
async function play() {
  if (playing || !app || document.hidden) return
  playing = true
  try {
    const { e, handle, guard } = app, now = performance.now()
    const size = guard(() => e.app_scene(handle, BigInt(Math.round(now * 1e6)), devicePixelRatio || 1)) >>> 0
    if (size === 1) { player?.end(); player = null; stage(true) }
    if (size > 1) {
      const list = withBytes(size, at => { e.app_scene_take(handle, at, size); return new Uint8Array(e.memory.buffer, at, size).slice() })
      let how = 0
      try {
        player ??= await Player.on(stage(false))
        await player.run(list)
        how = +player.byHand
      } catch (err) { console.warn("baude: the theme's scene can't be drawn:", err.message); how = 2; player = null; stage(true) }
      if (guard(() => e.app_scene_shown(handle, BigInt(Math.round((performance.now() - now) * 1000)), how))) redraw()
    }
  } finally { playing = false }
  if (player && !beat) beat = requestAnimationFrame(() => { beat = 0; play() })
}
// A canvas is one context's for good: each scene has a new one.
function stage(off) {
  const old = document.getElementById('scene'), c = old.cloneNode()
  c.hidden = off
  old.replaceWith(c)
  return c
}
document.addEventListener('visibilitychange', play)
// (what the app takes, for the checks)
globalThis.bloodButter = profile => new Promise((resolve, reject) => {
  const { e, handle } = app
  const ns = ms => BigInt(Math.round(ms * 1e6))
  const began = performance.now()
  if (!/^(list-)?(slow|steady|fast|varying|fling|wheel)$/.test(profile)) return reject(new Error('Unknown profile'))
  if (butterMedia) return reject(new Error("ButterBench already running"))
  butterMedia = { film: 0, gif: 0, stopped: 0 }
  tell(110, '', profile)
  const step = time => {
    try {
      if (time - began > 30000) throw new Error('No chat rows')
      const scale = devicePixelRatio
      e.app_butter(handle, ns(time), false, scale, 0, 0)
      frame()
      const now = ns(performance.now())
      const size = e.app_butter(handle, now, true, scale, 0, 0)
      if (!size) return requestAnimationFrame(step)
      resolve(withBytes(size, at => {
        e.app_butter(handle, now, true, scale, at, size)
        const csv = decoder.decode(new Uint8Array(e.memory.buffer, at, size).slice())
        const { film, gif, stopped } = butterMedia
        butterMedia = null
        return csv + `# web film=${film} gif=${gif} stopped=${stopped}\n`
      }))
    } catch (error) { butterMedia = null; reject(error) }
  }
  requestAnimationFrame(step)
})
globalThis.bloodMemory = () => app?.e.memory.buffer.byteLength ?? 0
globalThis.bloodDump = () => {
  const { e, handle, guard } = app
  const size = guard(() => e.app_dump(handle, ++shown, BigInt(Date.now()))) >>> 0
  return size && withBytes(size, at => { e.app_dumped(handle, at, size); return decoder.decode(new Uint8Array(e.memory.buffer, at, size).slice()) })
}

// The keys the app declares for its windows (views/frame/parts.blood, `keys`; an area's own beside them), wherever the focus is: Blood's page passes over
// every key pressed with Ctrl, Alt or ⌘. What isn't here stays the browser's, or the text box's (Ctrl+C, Ctrl+Enter, an AltGr letter).
const mac = /Mac|iP(hone|ad|od)/.test(navigator.platform), LETTERS = 'bmofk,/.=+-_0[]'
const FAR = { ArrowUp: 0xf700, ArrowDown: 0xf701, ArrowLeft: 0xf702, ArrowRight: 0xf703 }
function chord(e) {
  if (e.key === 'F2' || e.key === 'F9') return e.key === 'F2' ? 0xf705 : 0xf70c
  if (!e.ctrlKey && !e.metaKey) return !mac && e.altKey && FAR[e.key] || 0
  if (e.key === 'Enter') return e.shiftKey ? 13 : 0
  if (e.altKey && FAR[e.key]) return FAR[e.key]
  // (Alt with a letter types another on a Mac: which key it is says its code)
  if (e.altKey) return e.code === 'KeyB' ? 98 : 0
  const c = e.key.toLowerCase()
  if (mac && !e.metaKey && 'k[]'.includes(c)) return 0  // (⌃K on a Mac cuts to the line's end)
  return c.length === 1 && LETTERS.includes(c) ? c.codePointAt(0) : 0
}
// Keys of a dialog, a menu or a list, when no text box has them: Blood's page gives the app letters only while nothing at all has them.
const PLAIN = { Enter: 13, Backspace: 127, Delete: 0xf728, Home: 0xf729, End: 0xf72b, PageUp: 0xf72c, PageDown: 0xf72d, ...FAR }
function plain(e) {
  if (e.ctrlKey || e.metaKey || e.altKey) return 0
  const on = e.target, page = document.getElementById('surface')
  return on === document.body || on === page || page.contains(on) && on.tagName === 'BUTTON' ? PLAIN[e.key] || (e.key.length === 1 && e.key > ' ' && (on.tagName === 'BUTTON' || !/[a-z]/i.test(e.key)) ? e.key.charCodeAt(0) : 0) : 0
}
// Copy and select all go to the page shown (code, a diff, a chat) when no text box has the keys, and nothing of the browser's own is marked.
function picked(e) {
  if (!(mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) || e.altKey || e.shiftKey || String(getSelection())) return 0
  const on = e.target, c = e.key.toLowerCase()
  return (c === 'c' || c === 'a') && (on === document.body || on.tagName !== 'TEXTAREA' && on.tagName !== 'INPUT' && document.getElementById('surface').contains(on)) ? c.charCodeAt(0) : 0
}
function keys(send) {
  addEventListener('keydown', e => {
    if (e.isComposing || e.keyCode === 229 || e.getModifierState('AltGraph')) return
    const asked = chord(e) || picked(e), code = asked || plain(e)
    if (!code) return
    e.preventDefault()
    e.stopImmediatePropagation()
    const types = !asked && e.key.length === 1
    send(7, (e.metaKey ? 1 : 0) | (e.shiftKey ? 2 : 0) | (e.altKey ? 4 : 0) | (e.ctrlKey ? 8 : 0) | (e.repeat ? 16 : 0), code)
    if (types) send(8, 0, 0, code)   // (what it types besides, as on a Mac: a menu's letters)
  }, true)
}

// Tab in a dialog is asked of the app first, which may have an order of its own, and stays in the dialog: from its last button to its first box or button,
// and back with Shift. The browser would leave the page there, or go to what's behind.
let last = null
const still = id => globalThis.bloodStill?.has(id)
const hex = id => (id ?? 0n).toString(16).padStart(16, '0')
addEventListener('keydown', e => {
  const over = document.getElementById('access-overlay'), at = document.activeElement
  if (e.key !== 'Tab' || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey || over?.getAttribute('aria-modal') !== 'true') return
  // (a box that's just lost the keys leaves them with the page itself, till what has them now is in it)
  if (at && at !== document.body && at.id !== 'surface' && !(at.tagName === 'BUTTON' && over.contains(at))) return
  e.preventDefault()
  const from = hex(last?.focus)
  frame(7, e.shiftKey ? 2 : 0, 9)
  const to = hex(last?.focus)
  if (to !== from && !still(to) && last.controls.some(c => hex(c.id) === to)) return
  const stops = [...bloodOwn.doors(), ...[...over.querySelectorAll('button')].filter(b => !b.disabled && !still(b.dataset.id))]
  if (!stops.length) return
  const n = stops.length, i = stops.includes(at) ? stops.indexOf(at) : stops.findIndex(b => b.dataset.id === from)
  stops[i < 0 ? e.shiftKey ? n - 1 : 0 : (i + (e.shiftKey ? n - 1 : 1)) % n].focus()
})

// Presses of the other buttons, which Blood's page passes over: a right press opens a menu as it goes down, a middle one shuts a tab. With Shift held the
// browser's own menu comes instead. (Ctrl with a press is a right press on a Mac.)
const RIGHT = 1 << 16, MIDDLE = 2 << 16
const held = e => ((mac ? e.metaKey : e.ctrlKey) ? 1 : 0) | (e.shiftKey ? 2 : 0) | (e.altKey ? 4 : 0) | (mac && e.ctrlKey ? 8 : 0)
globalThis.bloodMods = held
function presses(send) {
  const surface = document.getElementById('surface')
  let down = null
  const at = e => { const r = surface.getBoundingClientRect(); return [Math.round((e.clientX - r.left) * 16), Math.round((e.clientY - r.top) * 16)] }
  const which = e => e.button === 2 || mac && e.button === 0 && e.ctrlKey ? RIGHT : e.button === 1 ? MIDDLE : 0
  surface.addEventListener('pointerdown', e => {
    const button = e.pointerType === 'mouse' && which(e)
    if (!button || down || button === RIGHT && e.shiftKey) return
    e.preventDefault()
    e.stopImmediatePropagation()
    down = { button, id: e.pointerId }
    for (const id of ['access', 'access-overlay']) document.getElementById(id).classList.add('pointer-focus')
    surface.setPointerCapture(e.pointerId)
    send(3, 0, ...at(e))
    send(4, held(e) & 7 | button, ...at(e))
  }, true)
  const up = e => {
    if (down?.id !== e.pointerId) return
    e.stopImmediatePropagation()
    const { button } = down
    down = null
    send(5, held(e) & 7 | button, ...at(e))
  }
  surface.addEventListener('pointerup', up, true)
  surface.addEventListener('pointercancel', up, true)
  surface.addEventListener('contextmenu', e => { if (!e.shiftKey) e.preventDefault() })
  surface.addEventListener('auxclick', e => e.preventDefault())
}

globalThis.bloodOpened = (opened, step) => {
  app = opened
  frame = step
  const says = (op, body) => tell(SAID, op, JSON.stringify(body))
  ime.open(opened, step)
  // A hold starts now, not at the last periodic tick up to half a second ago.
  addEventListener('pointerdown', e => {
    tick()
    app.guard(() => app.e.app_pressed(app.handle, BigInt(Math.round(e.timeStamp))))
  }, true)
  place.open(opened, withBytes, redraw, () => step(7, 0, 27))
  pointer.open(opened, step, place.go)
  shell.open(says)
  sound.open(says)
  film.open(says, (n, image) => { if (image) pictures.set(FRAMES + n, { cut: false, image }); else pictures.delete(FRAMES + n); redraw() })
  keys(step)
  presses(step)
  const dark = matchMedia('(prefers-color-scheme: dark)')
  const look = () => tell(LOOK, '', dark.matches ? 'dark' : 'light')
  dark.addEventListener('change', look)
  rule()
  // A face that came late (a terminal's signs) is drawn with once it's there.
  document.fonts.addEventListener('loadingdone', redraw)
  tick()
  look()
  setInterval(tick, 500)
}
// A press or a key may have asked for something to be sent.
const SHAPES = ['default', 'pointer', 'text', 'ew-resize', 'ns-resize']
let shape = 0
function shapes() {
  const now = app.guard(() => app.e.app_shape(app.handle))
  if (now !== shape) document.getElementById('surface').style.cursor = SHAPES[shape = now]
}
function titled() {
  const { e, handle, guard } = app
  const size = guard(() => e.app_title(handle, 0, 0)) >>> 0
  if (size) shell.title(withBytes(size, at => { e.app_title(handle, at, size); return decoder.decode(new Uint8Array(e.memory.buffer, at, size).slice()) }))
}
// For screen readers (views/spoken.blood): what each control is called and what its tip says, and the words that are no control's, in the order they're read.
let called = new Map(), reading = 0
const said = document.getElementById('said')
function read() {
  reading = 0
  const { e, handle, guard } = app, all = []
  // (what's written may have changed by the second asking: then the next time has it)
  const size = guard(() => e.app_spoken(handle, 0, 0)) >>> 0
  if (size) try { all.push(...JSON.parse(withBytes(size, at => { e.app_spoken(handle, at, size); return decoder.decode(new Uint8Array(e.memory.buffer, at, size).slice()) }))) } catch { return all }
  called = new Map(all.map(x => [x[0], x]))
  const words = all.filter(x => (x[1] === 4 || x[1] === 5 || x[1] === 6) && !controls.has(x[0]))
  while (said.children.length > words.length) said.lastChild.remove()
  while (said.children.length < words.length) said.append(document.createElement('p'))
  words.forEach(([, role, x, y, w, h, name], i) => {
    const p = said.children[i]
    if (p.textContent !== name) p.textContent = name
    const style = `left:${x}px;top:${y}px;width:${w}px;height:${h}px`
    if (p.getAttribute('style') !== style) p.setAttribute('style', style)
    if (role === 5) p.setAttribute('role', 'heading'); else p.removeAttribute('role')
  })
  return all
}
let controls = new Set()
function named(shown) {
  // (what's no stop for Tab, kit.no_stop and kit.cover, gets no ring either: ime.js, unringed)
  globalThis.bloodStill = new Set(shown.filter(c => /^\u2063[xo]/.test(c.value ?? '')).map(c => c.id.toString(16).padStart(16, '0')))
  controls = new Set(shown.map(c => String(c.id)))
  if (shown.some(c => !c.name && c.value && !called.has(String(c.id)))) read()
  // (once things are still: reading is no part of a frame)
  reading ||= setTimeout(read, 400)
  for (const c of shown) {
    const is = called.get(String(c.id))
    if (is && !c.name) { c.name = is[6]; c.value = is[7] }
    // (kit marks what it notes for itself: kit.motion)
    else if (c.value?.[0] === '\u2063') c.value = is ? is[7] : ''
  }
}
globalThis.bloodStepped = shown => { last = shown; if (app) named(shown.controls); ime.stepped(shown); if (app) takePictures(), queueMicrotask(() => { carry(); shapes(); titled(); place.stepped(); soon(); if (!player) play() }) }

// (the first says why: those after it only that the app has stopped)
addEventListener('error', e => { const p = document.getElementById('error'); if (!p.hidden) return; p.hidden = false; p.textContent = e.message })
await faces()
await start({ captureScroll: true })
