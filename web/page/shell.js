// What the app asks of a browser that isn't the wire, the clipboard or its own files (client/shell.blood says what each takes and gives), and what the browser
// says unasked: awake again, on or off the network, in front, files dragged over it.
const surface = document.getElementById('surface')
let says = () => {}

const base64 = async blob => { const u = new Uint8Array(await blob.arrayBuffer()); let s = ''; for (let i = 0; i < u.length; i += 32768) s += String.fromCharCode(...u.subarray(i, i + 32768)); return btoa(s) }

// ---- Files. A page is never told a file's path, so its bytes go with it, and it's kept here under a name of its own for `Read`.

const held = new Map()
const MOST = 50_000_000
// A larger paper goes to its chat's host as any file does (desktop/native/picture.m has the same).
const PDF_MOST = 10 << 20
export function take(file) {
  const name = file.name || 'paste.' + file.type.split('/').pop()
  const path = `dropped:${crypto.getRandomValues(new Uint32Array(4)).join('-')}/${name}`
  held.set(path, file)
  return { path, name, size: file.size, folder: false }
}

export function pick({ many, types = [] }) {
  return new Promise(done => {
    const i = document.createElement('input')
    i.type = 'file'
    i.multiple = !!many
    i.accept = types.map(t => `.${t}`).join()
    i.onchange = () => done({ files: [...i.files].map(take) })
    i.oncancel = () => done({ files: [] })
    i.click()
  })
}

export async function read({ path, at = 0, most = MOST, attach }, ready) {
  const file = held.get(path)
  if (!file) throw Error("the page can't read that file")
  if (!attach) return { data: await base64(file.slice(at, at + most)), size: file.size }
  const it = { name: file.name, size: file.size, media: '', pieces: true }
  if (file.type.startsWith('image/') && file.type !== 'image/svg+xml') {
    try {
      const { picture, ...rest } = await ready(file)
      return { ...it, ...rest, data: picture }
    } catch { return it } // The browser may not have a decoder for this format.
  }
  if (file.type === 'application/pdf' && file.size <= PDF_MOST) return { ...it, media: file.type, data: await base64(file) }
  // Text goes with what's written, as a block of code under its name.
  if (file.size <= 200000) {
    const bytes = new Uint8Array(await file.arrayBuffer())
    if (!bytes.includes(0)) try {
      const text = new TextDecoder('utf-8', { fatal: true }).decode(bytes).replace(/\r\n?/g, '\n').replace(/\n+$/, '')
      const fence = '`'.repeat(Math.max(3, ...[...text.matchAll(/`+/g)].map(m => m[0].length + 1)))
      return { ...it, words: `${file.name}:\n${fence}${/\.(\w+)$/.exec(file.name)?.[1] ?? ''}\n${text}\n${fence}\n` }
    } catch {}
  }
  return it
}

const listed = t => [...t.items].filter(i => i.kind === 'file').map(() => ({ path: '', name: '', size: 0, folder: false }))
const where = e => { const r = surface.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top } }
const has = e => e.dataTransfer?.types.includes('Files')
for (const [type, what] of [['dragover', 'over'], ['drop', 'drop']]) addEventListener(type, e => {
  if (!has(e)) return
  // (left to the browser, a dropped file would open in the app's place)
  e.preventDefault()
  if (what === 'over') e.dataTransfer.dropEffect = 'copy'
  says('files', { do: what, ...where(e), files: what === 'drop' ? [...e.dataTransfer.files].map(take) : listed(e.dataTransfer) })
})
addEventListener('dragleave', e => { if (has(e) && !e.relatedTarget) says('files', { do: 'leave', ...where(e), files: [] }) })

// ---- Notifications

const shown = new Map()
export async function notify({ id, title, body, picture, open }) {
  if (!('Notification' in globalThis)) throw Error('this browser has no notifications')
  if (Notification.permission !== 'granted') throw Error("notifications aren't allowed for this page")
  const about = { body, tag: id, icon: picture ? `data:image/png;base64,${picture}` : 'icon.png' }
  let n
  try { n = new Notification(title, about) } catch {
    // (a phone's browser has them shown by a worker, which tells the page what's pressed)
    const by = await worker()
    await by.showNotification(title, { ...about, data: open ?? {} })
    shown.set(id, { close: async () => { shown.delete(id); for (const n of await by.getNotifications({ tag: id })) n.close() } })
    return {}
  }
  shown.set(id, n)
  n.onclick = () => { window.focus(); n.close(); says('opened', open ?? {}) }
  n.onclose = () => { if (shown.get(id) === n) shown.delete(id) }
  return {}
}
export const unnotify = ({ id }) => { shown.get(id)?.close(); return {} }

async function worker() {
  if (!navigator.serviceWorker) throw Error('this browser has no notifications')
  await navigator.serviceWorker.register('worker.js')
  return navigator.serviceWorker.ready
}
navigator.serviceWorker?.addEventListener('message', e => { if (e.data?.opened) says('opened', e.data.opened) })

// (a browser only asks while something's being pressed: once, at the first press after signing in)
export function mayNotify() {
  if (!('Notification' in globalThis) || Notification.permission !== 'default') return
  addEventListener('pointerup', () => Notification.requestPermission().catch(() => {}), { once: true })
}

// ---- The tab: its title, and how many wait on its icon

let called = 'Baude', badge = ''
const icon = document.querySelector('link[rel=icon]')
const plain = new Image()
plain.src = icon.href
export function title(text) {
  if (text === called) return
  called = text
  name()
}
const name = () => { const t = badge ? `(${badge}) ${called}` : called; if (document.title !== t) document.title = t }

export async function count(text) {
  if (text === badge) return {}
  badge = text
  name()
  await plain.decode().catch(() => {})
  const c = document.createElement('canvas'), ink = c.getContext('2d')
  c.width = c.height = 64
  ink.drawImage(plain, 0, 0, 64, 64)
  if (badge) {
    ink.font = '700 34px system-ui, sans-serif'
    ink.textAlign = 'center'; ink.textBaseline = 'middle'
    const w = Math.max(40, ink.measureText(badge).width + 18)
    ink.fillStyle = '#e01b24'
    ink.beginPath(); ink.roundRect(64 - w, 24, w, 40, 20); ink.fill()
    ink.fillStyle = '#fff'
    ink.fillText(badge, 64 - w / 2, 45)
  }
  icon.href = badge ? c.toDataURL() : plain.src
  return {}
}

// ---- What the browser says unasked

export function open(say) {
  says = say
  const front = () => says('front', { on: document.visibilityState === 'visible' && document.hasFocus() })
  addEventListener('focus', front)
  addEventListener('blur', front)
  document.addEventListener('visibilitychange', () => { says('seen', { on: document.visibilityState === 'visible' }); front() })
  addEventListener('online', () => says('net', { up: true }))
  addEventListener('offline', () => says('net', { up: false }))
  // Asleep: a clock that beats each 2 s has missed many. (A tab out of sight beats once a minute, and is no sleeper.)
  let last = Date.now()
  setInterval(() => { const now = Date.now(), gone = now - last; last = now; if (gone > (document.hidden ? 90000 : 10000)) says('woke', {}) }, 2000)
  addEventListener('pageshow', e => { if (e.persisted) says('woke', {}) })
  document.addEventListener('resume', () => says('woke', {}))
  front()
}
