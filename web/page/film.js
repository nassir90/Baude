// Films in the large view, as client/shell.blood's Play asks for them (`film`: the number its frames come under): played, paused, moved, muted and
// stopped, telling how far they are four times a second, as desktop/native/film.m does.
const films = new Map()
let says = () => {}, show = () => {}
/** `draw(n, canvas)`: what's drawn under that number from now on; nothing, once it's over. */
export const open = (say, draw) => { says = say; show = draw }

const length = f => Number.isFinite(f.is.duration) ? f.is.duration : 0
function where(f) {
  const { currentTime: at, buffered: b, paused } = f.is
  let ready = at
  for (let i = 0; i < b.length; i++) if (b.start(i) <= at + 0.1) ready = Math.max(ready, b.end(i))
  says('playing', { id: f.id, at, length: length(f), on: !paused, ready })
}

function done(f) {
  if (films.get(f.id) !== f) return
  films.delete(f.id)
  clearInterval(f.clock)
  f.is.pause()
  f.is.removeAttribute('src')
  f.is.load()
  URL.revokeObjectURL(f.url)
  show(f.film)
}

function drawn(f) {
  if (films.get(f.id) !== f) return
  const { videoWidth: w, videoHeight: h } = f.is, k = Math.min(1, f.wide / Math.max(w, h)), to = f.canvas
  const [cw, ch] = [Math.round(w * k), Math.round(h * k)]
  if (to.width !== cw || to.height !== ch) Object.assign(to, { width: cw, height: ch })
  to.getContext('2d').drawImage(f.is, 0, 0, cw, ch)
  show(f.film, to)
}
function follow(f) {
  if (films.get(f.id) !== f) return
  if (f.is.requestVideoFrameCallback) f.is.requestVideoFrameCallback(() => { drawn(f); follow(f) })
  else setTimeout(() => { if (!f.is.paused || f.is.seeking) drawn(f); follow(f) }, 33)
}

async function begin({ id, film, data, wide = 1920 }) {
  if (films.has(id)) done(films.get(id))
  const url = URL.createObjectURL(new Blob([Uint8Array.from(atob(data), c => c.charCodeAt(0))], { type: 'video/mp4' }))
  const f = { id, film, url, wide, canvas: document.createElement('canvas'), is: Object.assign(document.createElement('video'), { playsInline: true, preload: 'auto' }) }
  films.set(id, f)
  f.is.src = url
  await new Promise((ok, no) => { f.is.onloadeddata = ok; f.is.onerror = () => no(Error("the browser can't play this film")) }).catch(err => { done(f); throw err })
  drawn(f)
  follow(f)
  f.is.onended = () => where(f)
  f.is.onseeked = () => { drawn(f); where(f) }
  f.clock = setInterval(() => { if (!f.is.paused) where(f) }, 250)
  return f
}

export async function play(d) {
  if (d.file || d.far) throw Error("the page can't read that file")
  if (d.stop) { if (films.has(d.id)) done(films.get(d.id)); return {} }
  const f = d.data ? await begin(d) : films.get(d.id)
  if (!f) throw Error('it was stopped')
  if (films.get(d.id) !== f) return {}
  if (d.mute !== undefined) f.is.muted = d.mute
  if (d.at !== undefined) f.is.currentTime = d.at
  if (d.pause) f.is.pause()
  // (a browser that wants a press first leaves it paused, at its first picture)
  else if (d.data || d.pause === false) await f.is.play().catch(err => { if (err.name !== 'AbortError' && err.name !== 'NotAllowedError') throw err })
  where(f)
  return { w: f.is.videoWidth, h: f.is.videoHeight, length: length(f) }
}
