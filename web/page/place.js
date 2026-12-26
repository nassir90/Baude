// Where the person is: the browser's Back and Forward go through what the app showed, and a page that's loaded again opens where it was.
const KEPT = 'baude/window'
// (each load's steps are its own: an entry of an earlier one is a page to open, not a step to go to)
const run = Math.random().toString(36).slice(2)
let app, bytes, redraw, escape, at = null, popped = false, due = 0, was = '', shown = ''

const text = from => {
  const n = app.guard(() => from(app.handle, 0, 0)) >>> 0
  return n ? bytes(n, p => { from(app.handle, p, n); return new TextDecoder().decode(new Uint8Array(app.e.memory.buffer, p, n).slice()) }) : ''
}
const give = (to, words) => {
  const b = new TextEncoder().encode(words)
  return bytes(b.length, p => { new Uint8Array(app.e.memory.buffer, p, b.length).set(b); return app.guard(() => to(app.handle, p, b.length)) })
}

function keep() {
  clearTimeout(due)
  due = 0
  const now = text(app.e.app_kept)
  if (!now || now === was) return
  was = now
  // This tab's own, and the last one's for a tab that's new.
  try { sessionStorage.setItem(KEPT, now); localStorage.setItem(KEPT, now) } catch {}
}

// (put here as this is read: Blood's own listener, put on the window as the app opens, closes the app, and after it there's nothing to ask)
addEventListener('pagehide', () => { if (app) keep() })

/** Back, or Forward, in the app: the browser's, and a mouse's own buttons. */
export function go(on, page) {
  const left = app.guard(() => app.e.app_go(app.handle, on ? 1 : 0))
  if (left === 1) escape()
  if (left === 2 && page) give(app.e.app_show, page)
  redraw()
}

export function open(opened, withBytes, again, esc) {
  app = opened; bytes = withBytes; redraw = again; escape = esc
  let kept = null
  try { kept = sessionStorage.getItem(KEPT) ?? localStorage.getItem(KEPT) } catch {}
  if (kept) give(app.e.app_kept_back, kept)
  addEventListener('popstate', e => {
    const to = e.state
    // (there already: the browser has only caught up with a step of the app's own)
    if (!to || to.run === run && to.step === at) return
    popped = true
    if (to.run === run || to.narrow) go(to.step > at, to.page)
    else { give(app.e.app_show, to.page); redraw() }
  })
  document.addEventListener('visibilitychange', () => { if (document.hidden) keep() })
}

/** After each step of the app: its steps are the browser's too. */
export function stepped() {
  if (app.e.app_signed(app.handle) !== 4) return
  due ||= setTimeout(keep, 1500)
  const step = app.guard(() => app.e.app_step(app.handle)), page = text(app.e.app_page), narrow = !!app.guard(() => app.e.app_narrow(app.handle)), gone = popped, other = page !== shown
  popped = false
  shown = page
  if (step === at && !gone && !other) return
  const state = { run, step, page, narrow }
  if (at === null) {
    // (a narrow window opened on a chat has its list behind it)
    const fresh = !history.state?.run
    if (narrow && fresh) for (let i = 0; i < step; i++) history[i ? 'pushState' : 'replaceState']({ ...state, step: i }, '')
    history[narrow && fresh && step > 0 ? 'pushState' : 'replaceState'](state, '')
  } else if (step === at ? other : gone) history.replaceState(state, '')
  // (what was open took the Back: the browser's place is put right again)
  else if (step >= at) history.pushState(state, '')
  else history.go(step - at)
  at = step
  if (other) keep()
}

export function forget() { try { sessionStorage.removeItem(KEPT); localStorage.removeItem(KEPT) } catch {} }
