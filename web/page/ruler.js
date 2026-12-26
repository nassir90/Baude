// How wide every letter is in the page's fonts, laid out as look/ruler.blood's `Ruler.learn` lays it: the app breaks lines by it.
import { FACES } from './render.js'

// look/look.blood's faces, from SANS on, as build.sh gives them to render.js.
const ours = () => [...Array(10).keys()].map(i => FACES[16 + i])
// A theme's font for replies in SANS to SANS_BOLD_ITALIC's place, if it has one: faces 32 to 37.
const replies = () => FACES[32] && ours().map((f, i) => i < 6 ? FACES[32 + i] : f)

const SIZES = [8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 48, 64, 100]
const PAIRED = [0x2018, 0x2019, 0x201c, 0x201d, 0x2013, 0x2014, 0x2026, 0xb7, 0x2022, 0xa0, 0xe9]
const SAMPLE = 'The quick brown fox jumps over the lazy dog 0123456789'
const AT = 14, SINGLES = 1296, SIGNS = 1584, RULED = 9, KERNED = 6

/** The page's fonts, there before anything is measured or drawn. One that can't be had is done without. */
export const faces = () => Promise.all([6, 7, 8, 9].map(i => document.fonts.load(FACES[16 + i].replace('{s}', '16'), '\ue000a').catch(() => {})))

const OWN = {}
for (const i of [16, 17, 18, 19, 20, 21, 22, 23, 24, 31]) OWN[i] = FACES[i]
let given = [], worn = 0, asked = 0

/** The code font picked in Settings and a theme's own fonts, before the page's: `{family, theme: [{for, weight, files}]}`, a file as
    base64: the regular one, then bold, slanted, and both, '' for one that isn't there. */
export async function wear({ family = '', theme = [] }) {
  const mine = ++worn, before = {}, found = []
  for (const { for: what, weight, files } of theme) {
    const name = `Baude theme ${what}`
    const kinds = [['100 900', 'normal'], ['700', 'normal'], ['100 900', 'italic'], ['700', 'italic']]
    for (const [i, [w, style]] of kinds.entries()) {
      if (!files[i]) continue
      try {
        const f = new FontFace(name, Uint8Array.from(atob(files[i]), c => c.charCodeAt(0)), { weight: w, style })
        await f.load()
        found.push(f)
      } catch (err) { console.warn(`baude: a font of the theme's couldn't be read: ${err.message}`) }
    }
    if (what === 'ui') for (let i = 16; i < 22; i++) before[i] = f => f.replace('{s}px ', `{s}px '${name}',`)
    if (what === 'reply') for (let i = 16; i < 22; i++) before[i + 16] = () => OWN[i].replace('{s}px ', `{s}px '${name}',`)
    if (what === 'title') before[38] = () => OWN[16].replace('{s}px ', `{s}px '${name}',`)
    if (what === 'heading') before[31] = f => f.replace(/^\d+/, weight).replace('{s}px ', `{s}px '${name}',`)
  }
  if (family && !/['"\\,;]/.test(family)) for (const i of [22, 23, 24]) before[i] = f => f.replace('{s}px ', `{s}px '${family}',`)
  // (others were asked for while these were read: theirs are the ones worn)
  if (mine !== worn) return
  for (const f of given) document.fonts.delete(f)
  for (const f of found) document.fonts.add(f)
  given = found
  for (const i in OWN) FACES[i] = before[i]?.(OWN[i]) ?? OWN[i]
  for (let i = 32; i < 39; i++) if (before[i]) FACES[i] = before[i](); else delete FACES[i]
}

const KEY = 'baude/ruler'

/** Gives `use` the numbers: the last visit's if the fonts still measure the same, else each letter's at once and, a second or
    more later, those of letters side by side too. Asked again meanwhile, for other fonts, it stops: only the last asked is given. */
export async function ruler(use) {
  const OURS = ours(), REPLY = replies(), mine = ++asked, over = () => mine !== asked
  const ink = document.createElement('canvas').getContext('2d')
  const now = [navigator.userAgent, devicePixelRatio, ...[...OURS, ...REPLY || []].flatMap(f => [AT, 21].map(s => { ink.font = f.replace('{s}', s); return ink.measureText(s === AT ? SAMPLE + 'AVéжλ国👍→' : SAMPLE).width.toFixed(3) }))].join(' ')
  try {
    const kept = JSON.parse(localStorage.getItem(KEY))
    if (kept?.of === now) return use(new Float32Array(Uint8Array.from(atob(kept.n), c => c.charCodeAt(0)).buffer))
  } catch {}
  // (a second ruler, for a theme's replies, comes after the page's: look/ruler.blood's REPLY)
  const both = (a, b) => { const n = new Float32Array(a.length + b.length); n.set(a); n.set(b, a.length); return n }
  const first = await measure(use, OURS, over)
  if (!first) return
  const second = REPLY && await measure(n => use(both(first, n)), REPLY, over)
  if (over()) return
  const n = second ? both(first, second) : first
  const b = new Uint8Array(n.buffer)
  let text = ''
  for (let i = 0; i < b.length; i += 8192) text += String.fromCharCode(...b.subarray(i, i + 8192))
  try { localStorage.setItem(KEY, JSON.stringify({ of: now, n: btoa(text) })) } catch {}
  use(n)
}

// It takes a second or so: in slices, so the page goes on meanwhile.
async function measure(use, OURS, over) {
  let began = performance.now()
  const rest = () => performance.now() - began > 12
  const turn = () => new Promise(r => setTimeout(() => { began = performance.now(); r() }))
  const ink = document.createElement('canvas').getContext('2d')
  const set = (face, size) => { ink.font = OURS[face].replace('{s}', size) }
  const wide = s => ink.measureText(s).width
  const out = [], own = []
  for (let f = 0; f < RULED; f++) {
    set(f, 100)
    ink.textBaseline = 'middle'; const up = ink.measureText('x').fontBoundingBoxAscent
    ink.textBaseline = 'alphabetic'; out.push((ink.measureText('x').fontBoundingBoxAscent - up) / 100)
    set(f, AT)
    const base = wide(SAMPLE) / AT
    // (a browser spaces a system font's Latin by size, never these, and each new size of their fonts takes it 10 ms)
    const others = [0x56fd, 0x306e, 0xd55c, 0x1f44d].map(c => wide(String.fromCodePoint(c)) / AT)
    for (const s of SIZES) {
      set(f, s)
      out.push((wide(SAMPLE) / s - base) / SAMPLE.length, ...others)
    }
    set(f, AT)
    const one = c => wide(String.fromCodePoint(c)) / AT, mine = new Map()
    for (let c = 32; c < 32 + SINGLES; c++) { const w = c >= 127 && c < 160 ? 0 : one(c); out.push(w); if (c < 127) mine.set(c, w) }
    for (const c of PAIRED) { const w = one(c); out.push(w); mine.set(c, w) }
    own.push(mine)
    await turn()
    if (over()) return
  }
  const pairs = own[0].size ** 2, at = out.length, n = new Float32Array(at + KERNED * pairs + 2 * SIGNS)
  n.set(out)
  let k = at + KERNED * pairs
  for (const f of [0, 6]) { set(f, AT); for (let i = 0; i < SIGNS; i++) n[k++] = wide(String.fromCharCode(i < 112 ? 0x2000 + i : i < 880 ? 0x2100 + i - 112 : 0x2500 + i - 880)) / AT }
  use(n)
  // (fonts with fewer weights give the same letters for two of ours)
  const seen = new Map()
  for (let f = 0; f < KERNED; f++) {
    const to = at + f * pairs, same = [...own[f].values()].join(), had = seen.get(same)
    if (had !== undefined) { n.copyWithin(to, had, had + pairs); continue }
    seen.set(same, to)
    set(f, AT)
    const all = [...own[f]].map(([c, w]) => [String.fromCodePoint(c), w])
    let i = to
    for (const [a, x] of all) {
      for (const [b, y] of all) n[i++] = wide(a + b) / AT - x - y
      if (rest()) { await turn(); if (over()) return; set(f, AT) }
    }
  }
  return n
}
