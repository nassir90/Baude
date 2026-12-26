// The keyboard of the app's own text boxes (kit/edit). The app draws them; the browser's text input goes to an unseen <textarea> at the caret, which holds
// what's written round it, so a phone's keyboard, its corrections, dictation and the candidates of an input method have what they need. What they change in
// it is told to the app; what the app then has is put back. Fingers get the selection's two handles here, as the page's own know nothing of drawn text.
import { EV as ev, A11Y_ACT } from './abi.js'

const encoder = new TextEncoder(), decoder = new TextDecoder()
const MARK = '\u{10FFFD}'  // kit/edit/keys.blood: text for another's place, or a selection
const KEYS = { Enter: 13, Escape: 27, Tab: 9, Backspace: 127, Delete: 0xF728, Home: 0xF729, End: 0xF72B, PageUp: 0xF72C, PageDown: 0xF72D, ArrowUp: 0xF700, ArrowDown: 0xF701, ArrowLeft: 0xF702, ArrowRight: 0xF703 }
const CMD = 1, SHIFT = 2, OPT = 4, CTRL = 8, RIGHT = 1 << 16, AGAIN = 16
const mac = /Mac|iP(hone|ad|od)/.test(navigator.platform)

const surface = document.getElementById('surface')
const area = document.createElement('textarea')
Object.assign(area, { rows: 1, wrap: 'off', spellcheck: false, autocomplete: 'off', tabIndex: -1 })
area.className = 'typing'
area.hidden = true
const ends = ['from', 'to'].map(which => { const d = document.createElement('div'); d.className = `grip ${which}`; d.hidden = true; return d })
surface.append(area, ...ends)

let app, send, buffer = 0, room = 0
let boxes = new Map()     // id → { rect, door }: a door is what Tab and a screen reader find of a box that hasn't the keys
let now = null            // the box that has them (web/surface.blood's app_typing)
let pad = ''              // the line break before the text round the caret, so a phone can rub it out
let known = '', from = 0, to = 0   // what the app has, as the area should
let composing = false, marked = null
let early = null, held = [], since = 0   // a box given the keys, whose caret comes with the next frame; and what was typed till then, from when
let finger = null, touched = false
const HELD_MS = 5000

const action = (what, id) => send(ev.a11yAction, what, Number(id & 0xffffffffn), Number(id >> 32n))
const bytes = s => encoder.encode(s).length
const byte = unit => unit < pad.length ? now.base - 1 : now.base + bytes(known.slice(pad.length, unit))

export function open(opened, step) {
  app = opened
  send = step
  app.guard(() => app.e.app_mac(app.handle, mac ? 1 : 0))
}

function read() {
  const { e, handle, guard } = app
  let size = guard(() => e.app_typing(handle, buffer, room)) >>> 0
  if (size > room) {
    if (buffer) e.blood_free(buffer, room)
    room = size * 2
    buffer = guard(() => e.blood_alloc(room, 16)) >>> 0
    size = guard(() => e.app_typing(handle, buffer, room)) >>> 0
  }
  const all = new Uint8Array(e.memory.buffer, buffer, size)
  const first = all.indexOf(10), second = all.indexOf(10, first + 1)
  const ids = decoder.decode(all.subarray(0, first)).split(',').filter(Boolean).map(BigInt)
  if (second < 0) return { ids, typing: null }
  const n = decoder.decode(all.subarray(first + 1, second)).split(',')
  const text = all.slice(second + 1), f = i => Number(n[i])
  const unit = at => decoder.decode(text.subarray(0, at)).length
  return { ids, typing: { id: BigInt(n[0]), at: [f(1), f(2), f(3)], other: [f(4), f(5), f(6)], base: f(7), from: unit(f(8)), to: unit(f(9)), marked: f(11) > f(10), masked: !!(f(12) & 2), raw: !!(f(12) & 8), lines: !!(f(12) & 4), text: decoder.decode(text) } }
}

function write(what, text, caret = 0) {
  const b = encoder.encode(text), { e, handle, guard } = app
  guard(() => {
    const at = e.blood_alloc(Math.max(b.length, 1), 16) >>> 0
    try {
      new Uint8Array(e.memory.buffer, at, b.length).set(b)
      e.app_write(handle, what, caret, at, b.length)
    } finally { e.blood_free(at, Math.max(b.length, 1)) }
  })
}

// ---- With every frame

// Before the page's own controls are laid: which of them are ours.
export function stepped(frame) {
  if (!app) return
  const { ids, typing } = read()
  now = typing
  const mine = new Set(ids), left = new Map(boxes)
  boxes = new Map()
  for (const c of frame.controls) {
    if (!mine.has(c.id)) continue
    const door = left.get(c.id)?.door ?? makeDoor(c.id)
    left.delete(c.id)
    const [x, y, w, h] = c.rect
    Object.assign(door.style, { transform: `translate(${x}px,${y}px)`, width: `${w}px`, height: `${h}px` })
    if (door.ariaLabel !== c.name) door.ariaLabel = c.name
    if (now?.id === c.id && area.ariaLabel !== c.name) area.ariaLabel = c.name
    if (door.value !== c.value && c.value.length < 5000) door.value = c.value
    boxes.set(c.id, { rect: c.rect, door, overlay: !!(c.flags & 128) })
  }
  for (const { door } of left.values()) door.remove()
  early = now ? null : boxes.get(frame.focus) ?? null
}

function makeDoor(id) {
  const door = document.createElement('textarea')
  door.className = 'door'
  door.readOnly = true
  door.onfocus = () => action(A11Y_ACT.focus, id)
  surface.append(door)
  return door
}

// What's behind a menu is a button as large as the page, and a dialog's card one round all that's in it: no ring round either, whatever gave it the keys.
function unringed() {
  const at = document.activeElement
  if (at?.tagName === 'BUTTON' && at.dataset.id) at.classList.toggle('whole', globalThis.bloodStill?.has(at.dataset.id) || parseFloat(at.style.width) >= innerWidth && parseFloat(at.style.height) >= innerHeight)
}

const free = el => !el || el === document.body || surface.contains(el)

// After them: the area is where the caret is and says what the app has.
function synced() {
  if (!app) return
  if (early) {
    const [x, y, , h] = early.rect
    // (what the box before had would go into this one with the next letter)
    if (!composing && area.value) area.value = ''
    area.hidden = false
    Object.assign(area.style, { left: `${x}px`, top: `${y}px`, height: `${h}px`, lineHeight: `${h}px` })
    if (document.activeElement !== area && document.hasFocus() && free(document.activeElement)) { area.value = ''; area.focus({ preventScroll: true }) }
    return
  }
  if (!now) {
    held = []
    if (composing) { composing = false; marked = null }
    ends.forEach(d => { d.hidden = true })
    if (!area.hidden) {
      const had = document.activeElement === area
      area.hidden = true
      if (had) surface.focus({ preventScroll: true })
    }
    return
  }
  area.hidden = false
  const [x, y, h] = now.at
  Object.assign(area.style, { left: `${x}px`, top: `${y}px`, height: `${h}px`, lineHeight: `${h}px` })
  area.enterKeyHint = now.lines ? 'enter' : 'done'
  area.autocapitalize = now.lines ? 'sentences' : 'off'
  // (focus given while a finger's still down would be taken back when it lifts)
  if (document.activeElement !== area && document.hasFocus() && free(document.activeElement)) area.focus({ preventScroll: true })
  // (one that took no writing then, a page whose host was away, doesn't get it once it does)
  if (held.length && performance.now() - since > HELD_MS) held = []
  if (held.length && !composing) {
    // (in the order they came: ⌘↩ right after the words sends them, not the empty box from before)
    const all = held
    held = []
    for (const x of all) if (typeof x === 'string') { write(0, x); if (now) put(); send() } else send(...x)
    return
  }
  if (!composing) put()
  grips()
}

function put() {
  pad = now.base > 0 && !now.masked ? '\n' : ''
  known = pad + now.text
  from = pad.length + now.from
  to = pad.length + now.to
  if (area.value !== known) area.value = known
  if (area.selectionStart !== from || area.selectionEnd !== to) area.setSelectionRange(from, to)
}

// Host.js asks these (see build.sh).
globalThis.bloodOwn = { has: id => boxes.has(id), mine: el => el === area || el?.className === 'door', typing: () => !!now, doors: () => [...boxes.values()].filter(b => b.overlay).map(b => b.door) }
globalThis.bloodSynced = () => { unringed(); synced() }

// ---- What the browser changed

// The least that makes `was` into the area's text, ending at the caret: typing an a after an a adds the second.
function change(was) {
  const v = area.value, room = Math.min(v.length, was.length)
  let end = 0, start = 0
  while (end < Math.min(room, v.length - area.selectionEnd) && v[v.length - 1 - end] === was[was.length - 1 - end]) end++
  while (start < room - end && v[start] === was[start]) start++
  if (start && /[\uD800-\uDBFF]/.test(v[start - 1])) start--
  if (end && /[\uDC00-\uDFFF]/.test(v[v.length - end])) end--
  return { from: start, to: was.length - end, text: v.slice(start, v.length - end) }
}

function changed() {
  if (early && !composing) { if (area.value) { if (!held.length) since = performance.now(); held.push(area.value) } area.value = '' }
  if (!now) return
  if (now.raw && composing) { write(1, area.value, bytes(area.value)); return void send() }
  if (now.masked) {
    const text = area.value
    area.value = ''
    if (text) write(0, text)
    return void send()
  }
  const c = change(known)
  if (composing && marked !== false) {
    // Shown as composed while it adds to the text; a keyboard that takes a written word up again changes it in its place.
    marked ??= c.from === from && c.to === to
    if (marked) {
      write(1, c.text, bytes(area.value.slice(c.from, area.selectionEnd)))
      return void send()
    }
  }
  if (c.from === c.to && !c.text) return
  if (c.from === from && c.to === to && c.text) write(0, c.text)
  else write(0, `${MARK}${byte(c.from)},${byte(c.to)}${MARK}${c.text}`)
  known = area.value
  from = to = area.selectionEnd
  send()
}

area.addEventListener('compositionstart', () => { composing = true; marked = null })
area.addEventListener('compositionend', () => {
  const was = marked
  composing = false
  if (now?.raw) { const text = area.value; area.value = ''; write(1, ''); if (text) write(0, text); return void send() }
  marked = null
  if (!now || !was) return void send()
  const c = change(known)
  if (c.text) write(0, c.text)
  else write(1, '')
  send()
})
area.addEventListener('input', changed)
area.addEventListener('beforeinput', e => {
  if (composing) return
  if (now?.raw && e.inputType === 'deleteContentBackward') { e.preventDefault(); return void send(ev.key, 0, 127) }
  const key = { insertLineBreak: [0, 13], insertParagraph: [0, 13], historyUndo: [CMD, 122], historyRedo: [CMD | SHIFT, 122] }[e.inputType]
  if (!key) return
  e.preventDefault()
  send(ev.key, ...key)
})
// The caret moved from the keyboard itself (a slide along its space bar).
document.addEventListener('selectionchange', () => {
  if (!now || composing || document.activeElement !== area || area.value !== known) return
  const a = area.selectionStart, b = area.selectionEnd
  if (a === from && b === to) return
  write(0, `${MARK}=${byte(a)},${byte(b)}${MARK}`)
  send()
})
area.addEventListener('blur', e => {
  if (composing) area.dispatchEvent(new CompositionEvent('compositionend'))
  if (surface.contains(e.relatedTarget)) return
  // The phone's keyboard was put away, or the page's own form has the keys: a window that's only behind another keeps them.
  setTimeout(() => { if (now && document.hasFocus() && document.activeElement !== area) action(A11Y_ACT.focus, 0n) })
})

area.addEventListener('keydown', e => {
  if (composing || e.isComposing || e.keyCode === 229) return
  touched = false
  if (now?.raw) return raw(e)
  const cmd = mac ? e.metaKey : e.ctrlKey, ctrl = mac && e.ctrlKey
  const mods = (cmd ? CMD : 0) | (e.shiftKey ? SHIFT : 0) | (e.altKey ? OPT : 0) | (ctrl ? CTRL : 0) | (e.repeat ? AGAIN : 0)
  let code = KEYS[e.key]
  if (!code && e.key.length === 1) {
    const c = e.key.toLowerCase()
    if (cmd && !e.altKey && !ctrl && 'azy'.includes(c) || ctrl && !cmd && !e.altKey && 'aefbnpdhkyto'.includes(c)) code = c.charCodeAt(0)
  }
  if (!code) return
  e.preventDefault()
  e.stopPropagation()
  if (early && held.length) return void held.push([ev.key, mods, code])
  send(ev.key, mods, code)
})
// What's held is let go: ⌘↩ sends when it comes up (views/composer). A Mac's browser says nothing of a key that comes up under ⌘, only of ⌘ itself.
const KEY_UP = 18
area.addEventListener('keyup', e => {
  if (now?.raw) return
  const mods = ((mac ? e.metaKey : e.ctrlKey) ? CMD : 0) | (e.shiftKey ? SHIFT : 0) | (e.altKey ? OPT : 0) | (mac && e.ctrlKey ? CTRL : 0)
  if (early && held.length) { if (e.key === 'Enter') held.push([KEY_UP, mods, 13]); else if (e.key === 'Meta' || e.key === 'Control') held.push([ev.mods, mods, 0]) }
  else if (e.key === 'Enter') send(KEY_UP, mods, 13)
  else if (e.key === 'Meta' || e.key === 'Control') send(ev.mods, mods, 0)
})
// A terminal's: every key that types nothing is told as it is, with all that's held. Letters come as the area's text, an Alt or AltGr one's too where it types.
function raw(e) {
  const plain = e.key.length === 1, other = e.getModifierState('AltGraph') || mac && e.altKey && !e.ctrlKey && !e.metaKey
  const paste = plain && e.key.toLowerCase() === 'v' && (mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey) && !e.altKey
  // (the browser gives what's copied with its own paste)
  if (paste || plain && other || plain && !e.ctrlKey && !e.altKey && !e.metaKey || ['Dead', 'Process', 'Unidentified'].includes(e.key)) return
  // A Mac's ⌘ with a letter the terminal hasn't is the browser's (⌘T, ⌘R). A web page has more of them (kit.raw_typing's `edits`).
  if (e.metaKey && !(plain && (now.lines ? 'acxz' : 'c').includes(e.key.toLowerCase()))) return
  let code = KEYS[e.key] ?? (e.key === 'Insert' ? 0xF727 : /^F([1-9]|1[0-9])$/.test(e.key) ? 0xF703 + Number(e.key.slice(1)) : 0)
  // (the letter the key has, not what Alt makes of it)
  if (!code && plain) code = (e.altKey && /^Key[A-Z]$/.test(e.code) && e.key.charCodeAt(0) > 126 ? e.code[3].toLowerCase() : e.key.toLowerCase()).codePointAt(0)
  if (!code) return
  e.preventDefault()
  e.stopPropagation()
  send(ev.key, (e.metaKey ? CMD : 0) | (e.shiftKey ? SHIFT : 0) | (e.altKey ? OPT : 0) | (e.ctrlKey ? CTRL : 0) | (e.repeat ? AGAIN : 0), code)
}
// The browser gives the clipboard only here, so what's pasted is kept for when the app asks (`pasted`).
let clip = null
const chord = c => e => {
  e.preventDefault()
  if (c !== 'v') taking = e
  try { send(ev.key, CMD, c.charCodeAt(0)) } finally { taking = null }
}
/// The browser's own copy or cut while the app answers it: what's to be copied can be put straight in it, and no other can be started.
export let taking = null
area.addEventListener('copy', chord('c'))
area.addEventListener('cut', chord('x'))
area.addEventListener('paste', e => {
  clip = { at: performance.now(), text: e.clipboardData.getData('text/plain'), html: e.clipboardData.getData('text/html'), files: [...e.clipboardData.files] }
  chord('v')(e)
})
/// What a paste in one of our boxes just brought: { text, html, files }, once.
export function pasted() {
  const c = clip
  clip = null
  return c && performance.now() - c.at < 1000 ? c : null
}

// ---- Fingers: a tap puts the caret, a drag scrolls, a long press takes a word, and the handles change what's taken

const place = e => { const r = surface.getBoundingClientRect(); return [Math.round((e.clientX - r.left) * 16), Math.round((e.clientY - r.top) * 16)] }
const boxAt = e => {
  const [x, y] = place(e).map(v => v / 16)
  for (const [id, b] of [...boxes].reverse()) { const [bx, by, w, h] = b.rect; if (x >= bx && x < bx + w && y >= by && y < by + h) return id }
}

// A watched browser's page takes what's typed as a box does, but a finger held on it is the page's own right press: a word's two presses would be clicks there.
const onPage = e => { const b = boxes.get(boxAt(e)); return !!b && b.rect[3] > 100 && !!app.guard(() => app.e.app_no_glide(app.handle)) }

surface.addEventListener('pointerdown', e => {
  if (e.pointerType !== 'touch') { touched = false; area.inputMode = ''; return }
  // (a chat opened with a finger gives its box the keys, but no keyboard comes up over it till the box is tapped)
  if (boxAt(e) === undefined && document.activeElement !== area) area.inputMode = 'none'
  if (!e.isPrimary || !surface.contains(e.target) || e.target.closest('.grip, #access-overlay > *') || boxAt(e) === undefined) return
  e.preventDefault()
  e.stopPropagation()
  touched = true
  const f = finger = { id: e.pointerId, x: e.clientX, y: e.clientY, at: place(e), how: 'tap' }
  surface.setPointerCapture(e.pointerId)
  const page = onPage(e)
  f.timer = setTimeout(() => {
    if (page) { f.how = 'held'; navigator.vibrate?.(10); send(ev.move, 0, ...f.at); return send(ev.down, RIGHT, ...f.at) }
    f.how = 'word'
    send(ev.move, 0, ...f.at)
    send(ev.down, 0, ...f.at)
    send(ev.up, 0, ...f.at)
    send(ev.down, 0, ...f.at)
  }, 450)
}, true)
surface.addEventListener('pointermove', e => {
  const f = finger
  if (f?.id !== e.pointerId) return
  e.stopPropagation()
  if (f.how === 'tap' && Math.hypot(e.clientX - f.x, e.clientY - f.y) > 8) { clearTimeout(f.timer); f.how = 'scroll'; send(ev.move, 0, ...f.at) }
  if (f.how === 'scroll') { send(ev.scroll, 0, Math.round((e.clientX - f.x) * 16), Math.round((e.clientY - f.y) * 16)); f.x = e.clientX; f.y = e.clientY }
  if (f.how === 'word') send(ev.move, 0, ...place(e))
}, true)
const lifted = e => {
  const f = finger
  if (f?.id !== e.pointerId) return
  e.stopPropagation()
  finger = null
  clearTimeout(f.timer)
  if (f.how === 'tap' && e.type === 'pointerup') {
    send(ev.move, 0, ...f.at); send(ev.down, 0, ...f.at); send(ev.up, 0, ...f.at)
    if (area.inputMode === 'none') {
      area.inputMode = ''
      // (a browser asks for the keyboard as a box gets the keys)
      if (document.activeElement === area) { boxes.get(boxAt(e))?.door.focus({ preventScroll: true }); area.focus({ preventScroll: true }) }
    }
  }
  if (f.how === 'held') send(ev.up, RIGHT, ...f.at)
  if (f.how === 'word') {
    const at = place(e)
    send(ev.up, 0, ...at)
    // (its menu, as a right press would open it)
    if (e.type === 'pointerup') { send(ev.down, RIGHT, ...at); send(ev.up, RIGHT, ...at) }
  }
}
surface.addEventListener('pointerup', lifted, true)
surface.addEventListener('pointercancel', lifted, true)

function grips() {
  const on = touched && now.from !== now.to && !composing
  const [first, last] = now.at[1] < now.other[1] || now.at[1] === now.other[1] && now.at[0] < now.other[0] ? [now.at, now.other] : [now.other, now.at]
  ends.forEach((d, i) => {
    const [x, y, h] = i ? last : first, box = boxes.get(now.id)?.rect
    // (an end that's scrolled out of the box has none)
    d.hidden = !on || !box || y + h < box[1] || y > box[1] + box[3]
    d.ends = [first, last]
    if (!d.hidden) Object.assign(d.style, { left: `${x}px`, top: `${y + h}px` })
  })
}
ends.forEach((d, i) => {
  let off = null
  d.addEventListener('pointerdown', e => {
    e.preventDefault()
    e.stopPropagation()
    d.setPointerCapture(e.pointerId)
    const mid = ([x, y, h]) => [Math.round(x * 16), Math.round((y + h / 2) * 16)]
    const at = place(e), mine = mid(d.ends[i]), other = mid(d.ends[1 - i])
    off = [mine[0] - at[0], mine[1] - at[1]]
    // As if the other end had been pressed and pulled to here.
    send(ev.move, 0, ...other)
    send(ev.down, 0, ...other)
    send(ev.move, 0, ...mine)
  })
  const moved = e => { const at = place(e); return [at[0] + off[0], at[1] + off[1]] }
  d.addEventListener('pointermove', e => { e.stopPropagation(); if (off) send(ev.move, 0, ...moved(e)) })
  const done = e => { e.stopPropagation(); if (!off) return; const at = moved(e); off = null; send(ev.up, 0, ...at) }
  d.addEventListener('pointerup', done)
  d.addEventListener('pointercancel', done)
})
