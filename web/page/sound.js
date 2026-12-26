// Sounds, as client/shell.blood's Play asks for them: a whole one by its id, played, paused, moved and stopped, telling how far it is four times a second.
const playing = new Map()
// Safari plays only through a player that was first started in a press, and a sound comes some time after its press: a player is used again once it's
// free, and one that was refused is started for a moment in the next press, so the press after that is heard.
const spare = []
let says = () => {}
export const open = say => { says = say }

const where = p => says('playing', { id: p.id, at: p.is.currentTime, length: length(p), on: !p.is.paused })
const length = p => Number.isFinite(p.is.duration) ? p.is.duration : 0

function done(p) {
  if (playing.get(p.id) !== p) return
  playing.delete(p.id)
  clearInterval(p.clock)
  p.is.onended = null
  p.is.pause()
  p.is.removeAttribute('src')
  p.is.load()
  URL.revokeObjectURL(p.url)
  spare.push(p.is)
}

async function begin(id, sound) {
  if (playing.has(id)) done(playing.get(id))
  const bytes = Uint8Array.from(atob(sound), c => c.charCodeAt(0))
  const p = { id, is: spare.pop() ?? new Audio(), url: URL.createObjectURL(new Blob([bytes], { type: sort(bytes) })) }
  playing.set(id, p)
  p.is.preservesPitch = true
  p.is.src = p.url
  await new Promise((ok, no) => {
    p.is.onloadedmetadata = ok
    p.is.onerror = () => no(Error("the browser can't play this sound"))
    p.is.load()
  }).catch(err => { done(p); throw err })
  p.is.onended = () => { where(p); done(p); says('played', { id }) }
  p.clock = setInterval(() => { if (!p.is.paused) where(p) }, 250)
  return p
}

// (Safari wants to be told what it is; the others look for themselves)
function sort(b) {
  const at = (i, s) => [...s].every((c, n) => b[i + n] === c.charCodeAt(0))
  if (at(0, 'RIFF')) return 'audio/wav'
  if (at(0, 'OggS')) return 'audio/ogg'
  if (at(0, 'fLaC')) return 'audio/flac'
  if (b[0] === 0x1a && b[1] === 0x45) return 'audio/webm'
  if (at(4, 'ftyp')) return 'audio/mp4'
  if (at(0, 'FORM')) return 'audio/aiff'
  if (b[0] === 0xff && (b[1] & 0xf6) === 0xf0) return 'audio/aac'
  return 'audio/mpeg'
}

export async function play({ id, stop, sound, file, at, pause, speed }) {
  if (file) throw Error("the page can't read that file")
  if (stop) { if (playing.has(id)) done(playing.get(id)); return {} }
  const p = sound ? await begin(id, sound) : playing.get(id)
  if (!p) throw Error('it was stopped')
  if (playing.get(id) !== p) return {}
  if (speed) p.is.playbackRate = speed
  if (at !== undefined) p.is.currentTime = at
  p.wanted = !pause
  if (pause) p.is.pause()
  else await p.is.play().catch(err => {
    if (err.name === 'AbortError') return
    if (err.name !== 'NotAllowedError') throw err
    p.wanted = false
    addEventListener('pointerup', () => { if (playing.get(id) === p && p.is.paused) p.is.play().then(() => { if (!p.wanted) p.is.pause() }, () => {}) }, { once: true, capture: true })
  })
  where(p)
  return { length: length(p) }
}
