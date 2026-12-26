// The wheel and fingers: what Blood's own page host leaves out. A mouse's presses and moves still go through it; these are taken here, before it. Text boxes
// have ime.js, a mouse's other buttons and the keys baude.js.
import { EV as ev } from './abi.js'

const CMD = 1, SHIFT = 2, OPT = 4, CTRL = 8, RIGHT = 1 << 16
// EV_SCROLL's phases (pkg/ui/window/core.blood): a finger's, then the glide after it.
const PRECISE = 0x400000, PHASE = { began: 2 << 16, moved: 3 << 16, ended: 5 << 16 }, GLIDE = { began: 2 << 19, moved: 3 << 19, ended: 5 << 19 }
const mac = /Mac|iP(hone|ad|od)/.test(navigator.platform)
const surface = document.getElementById('surface')
const still = matchMedia('(prefers-reduced-motion: reduce)')
let app, send, go

const held = e => ((mac ? e.metaKey : e.ctrlKey) ? CMD : 0) | (e.shiftKey ? SHIFT : 0) | (e.altKey ? OPT : 0) | ((mac ? e.ctrlKey : e.metaKey) ? CTRL : 0)

const place = e => { const r = surface.getBoundingClientRect(); return [Math.round((e.clientX - r.left) * 16), Math.round((e.clientY - r.top) * 16)] }
const ours = e => surface.contains(e.target)

export function open(opened, step, travel) {
  app = opened; send = step; go = travel
  // Fingers: said to be there, or seen to be.
  const coarse = matchMedia('(pointer: coarse)')
  let was = null
  const touch = yes => { if (yes !== was) { was = yes; app.guard(() => app.e.app_touch(app.handle, yes ? 1 : 0)) } }
  coarse.addEventListener('change', () => touch(coarse.matches))
  // (once it's lifted: rows that grow as they're pressed put another one under it)
  const lifted = e => { if (e.isPrimary) setTimeout(() => touch(e.pointerType === 'touch')) }
  addEventListener('pointerup', lifted, true)
  addEventListener('pointercancel', lifted, true)
  touch(coarse.matches)
}

// ---- The browser's own ways with a press

// (a middle press would start the browser's own scrolling, or paste)
surface.addEventListener('mousedown', e => { if (e.button === 1) e.preventDefault() })
surface.addEventListener('dragstart', e => e.preventDefault())
// Back and Forward on the mouse are the app's, not the page's history.
addEventListener('mouseup', e => { if (e.button === 3 || e.button === 4) { e.preventDefault(); go(e.button === 4) } })
addEventListener('mousedown', e => { if (e.button === 3 || e.button === 4) e.preventDefault() })

// ---- The wheel: a trackpad's as it comes, a mouse's notches eased as the browser's own scrolling is

let notch = null
const scroll = (at, mods, dx, dy) => { send(ev.move, mods & 15, ...at); send(ev.scroll, mods, Math.round(dx * 16), Math.round(dy * 16)) }
surface.addEventListener('wheel', e => {
  e.preventDefault()
  e.stopPropagation()
  glide = null
  const line = e.deltaMode === 1 ? 24 : e.deltaMode === 2 ? surface.clientHeight : 1
  // (⇧ turns a mouse's wheel sideways; browsers on a Mac do it themselves)
  const [dx, dy] = e.shiftKey && !e.deltaX && !mac ? [-e.deltaY * line, 0] : [-e.deltaX * line, -e.deltaY * line]
  const at = place(e), mods = held(e)
  const wheel = e.deltaMode !== 0 || (e.deltaX === 0 && Math.abs(e.deltaY) >= 50 && Math.abs(e.wheelDeltaY) % 120 === 0)
  // (a pinch comes as a wheel with Ctrl)
  if (!wheel || still.matches || e.ctrlKey || e.metaKey) { notch = null; return scroll(at, mods | (wheel ? 0 : PRECISE), dx, dy) }
  const now = performance.now(), had = notch && now < notch.until ? notch : null
  notch = { at, mods, dx: dx + (had?.dx ?? 0), dy: dy + (had?.dy ?? 0), last: had?.last ?? now, until: now + 140 }
  if (!had) requestAnimationFrame(ease)
}, { capture: true, passive: false })

// The same part of what's left in each frame's time, all of it by the end.
function ease() {
  const n = notch, now = performance.now()
  if (!n) return
  const part = now >= n.until ? 1 : Math.min(1, 1 - (1 - (now - n.last) / Math.max(1, n.until - n.last)) ** 2)
  const x = Math.round(n.dx * part * 16) / 16, y = Math.round(n.dy * part * 16) / 16
  n.dx -= x; n.dy -= y; n.last = now
  if (part >= 1) notch = null
  scroll(n.at, n.mods, x, y)
  if (notch) requestAnimationFrame(ease)
}

// ---- Fingers off the text boxes: a tap presses, a drag scrolls and glides on, a long press is a right press that goes on as long as it's held (words
// taken, and more of them as it moves). A picture open large is moved by hand, and two fingers make it larger.

let finger = null, glide = null

/** What the page shows now, as it's painted: a glide goes on only while that moves. */
export function painted(shown) {
  if (!glide) return
  let at = 0
  for (const r of shown.runs) if (r.text) at = (at * 31 + (r.x || 0) + (r.y || 0) * 7) % 1e9
  if (at !== glide.seen) { glide.seen = at; glide.moved = performance.now(); glide.still = 0 }
}
const HOLD = 500, SLOP = 8
surface.addEventListener('pointerdown', e => {
  if (e.pointerType !== 'touch') return
  // (ime.js has taken it: it's on a text box or a selection's end)
  if (e.defaultPrevented || !ours(e) || e.target.closest('.grip')) return
  e.stopPropagation()
  if (!e.isPrimary) {
    const f = finger
    if (!f || f.how === 'pinch') return
    clearTimeout(f.timer)
    if (f.how === 'held') send(ev.up, RIGHT, ...f.at)
    const hand = f.how === 'hand'
    f.how = 'none'
    if (hand) { send(ev.blur, 0, 0, 0); surface.setPointerCapture(e.pointerId); Object.assign(f, { how: 'pinch', two: { id: e.pointerId, x: e.clientX, y: e.clientY } }) }
    return
  }
  e.preventDefault()
  globalThis.bloodPointed?.()
  const at = place(e), stopped = !!glide
  glide = null
  // A press on what's gliding only stops it.
  const f = finger = { id: e.pointerId, at, x: e.clientX, y: e.clientY, how: stopped ? 'none' : 'tap', begun: false, trail: [[e.timeStamp, e.clientX, e.clientY]] }
  surface.setPointerCapture(e.pointerId)
  if (app.guard(() => app.e.app_by_hand(app.handle))) { f.how = 'hand'; send(ev.move, 0, ...at); send(ev.down, 0, ...at); return }
  if (!stopped) {
    f.timer = setTimeout(() => {
      f.how = 'held'
      navigator.vibrate?.(10)
      send(ev.move, 0, ...at); send(ev.down, RIGHT, ...at)
    }, HOLD)
  }
}, true)

surface.addEventListener('pointermove', e => {
  const f = finger
  if (f?.how === 'pinch' && (e.pointerId === f.id || e.pointerId === f.two.id)) { e.stopPropagation(); return pinch(f, e) }
  if (f?.id !== e.pointerId) return
  e.stopPropagation()
  if (f.how === 'none') return
  if (f.how === 'hand' || f.how === 'held') {
    // (a hand held still trembles: till it goes somewhere it's where it was)
    if (f.how === 'held' && !f.moved && Math.hypot(e.clientX - f.x, e.clientY - f.y) <= SLOP) return
    f.moved = true
    f.at = place(e)
    return send(ev.move, 0, ...f.at)
  }
  if (f.how !== 'scroll') {
    if (Math.hypot(e.clientX - f.x, e.clientY - f.y) <= SLOP) return
    clearTimeout(f.timer)
    // One way or the other, for as long as it's down: a list doesn't wander sideways.
    f.across = Math.abs(e.clientX - f.x) > Math.abs(e.clientY - f.y)
    f.how = 'scroll'
    send(ev.move, 0, ...f.at)
  }
  const dx = f.across ? e.clientX - f.x : 0, dy = f.across ? 0 : e.clientY - f.y
  send(ev.scroll, PRECISE | (f.begun ? PHASE.moved : PHASE.began), Math.round(dx * 16), Math.round(dy * 16))
  f.begun = true
  f.x = e.clientX; f.y = e.clientY
  f.trail.push([e.timeStamp, e.clientX, e.clientY])
  while (f.trail.length > 2 && e.timeStamp - f.trail[0][0] > 100) f.trail.shift()
}, true)

// Two fingers on a picture: larger or smaller about their middle, and along with them. (It's zoomed by a two-hundredth for each point: views/files/large.blood.)
function pinch(f, e) {
  const one = { x: f.x, y: f.y }, two = { x: f.two.x, y: f.two.y }, by = e.pointerId === f.id ? f : f.two
  by.x = e.clientX; by.y = e.clientY
  const k = Math.hypot(f.x - f.two.x, f.y - f.two.y) / Math.max(1, Math.hypot(one.x - two.x, one.y - two.y))
  const x = (f.x + f.two.x) / 2, y = (f.y + f.two.y) / 2
  send(ev.move, 0, ...place({ clientX: x, clientY: y }))
  if (k !== 1) send(ev.scroll, PRECISE | CMD, 0, Math.round((k - 1) * 3200))
  send(ev.scroll, PRECISE, Math.round((x - (one.x + two.x) / 2) * 16), Math.round((y - (one.y + two.y) / 2) * 16))
}

const lifted = e => {
  const f = finger
  if (f?.how === 'pinch' && e.pointerId === f.two.id) f.how = 'none'
  if (f?.id !== e.pointerId) return
  e.stopPropagation()
  finger = null
  clearTimeout(f.timer)
  if (f.how === 'pinch') return
  if (f.how === 'hand') return void (e.type === 'pointerup' ? send(ev.up, 0, ...place(e)) : send(ev.blur, 0, 0, 0))
  if (f.how === 'held') return void send(ev.up, RIGHT, ...f.at)
  if (f.how === 'tap' && e.type === 'pointerup') { send(ev.move, 0, ...f.at); send(ev.down, 0, ...f.at); send(ev.up, 0, ...f.at) }
  if (f.how === 'scroll') {
    send(ev.scroll, PRECISE | PHASE.ended, 0, 0)
    const [t0, x0, y0] = f.trail[0], [t1, x1, y1] = f.trail.at(-1), ms = t1 - t0
    // (held still before it lifted: it was put down there)
    if (e.type === 'pointerup' && ms > 0 && e.timeStamp - t1 < 60) {
      const v = f.across ? [(x1 - x0) / ms, 0] : [0, (y1 - y0) / ms]
      if (Math.hypot(...v) > 0.15 && !app.guard(() => app.e.app_no_glide(app.handle))) { glide = { at: f.at, v, last: performance.now(), x: 0, y: 0, begun: false, seen: NaN, moved: performance.now(), still: 0 }; return void requestAnimationFrame(on) }
    }
  }
  // (nothing's under a finger that has gone)
  send(ev.move, 0, -16, -16)
}
surface.addEventListener('pointerup', lifted, true)
surface.addEventListener('pointercancel', lifted, true)

// Slows as a phone's own lists do: by 0.2 % each millisecond.
function on() {
  const g = glide, now = performance.now()
  if (!g) return
  const ms = Math.min(64, now - g.last), kept = 0.998 ** ms, far = (1 - kept) / 0.002
  g.x += g.v[0] * far; g.y += g.v[1] * far
  const x = Math.round(g.x * 16), y = Math.round(g.y * 16)
  g.x -= x / 16; g.y -= y / 16
  g.v = g.v.map(v => v * kept); g.last = now
  // (at the end of what it's on it's over, as a phone's is: a tap there is a tap, not the stopping of something that stands)
  const done = Math.hypot(...g.v) < 0.02 || ++g.still > 8 && now - g.moved > 150
  // (the browser says the finger has left the page, and what it was over is forgotten)
  if (!g.begun) send(ev.move, 0, ...g.at)
  send(ev.scroll, PRECISE | (done ? GLIDE.ended : g.begun ? GLIDE.moved : GLIDE.began), x, y)
  g.begun = true
  if (done) { glide = null; send(ev.move, 0, -16, -16) } else requestAnimationFrame(on)
}

// ---- A phone's keyboard: where the page isn't made smaller for it, the app is

const seen = globalThis.visualViewport
const fit = () => {
  const covered = innerHeight - seen.height * seen.scale > 60
  surface.style.height = covered ? `${seen.height}px` : ''
  surface.style.top = covered ? `${seen.offsetTop}px` : ''
}
seen?.addEventListener('resize', fit)
seen?.addEventListener('scroll', fit)
