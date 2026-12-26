// Two pictures of one size (raw RGBA) and places in the first: where each of them is in the second.
//   node test/match.mjs OURS.rgba THEIRS.rgba WIDTH HEIGHT < [[x, y, w, h], …]  (pixels)   ->  [{dx, dy, like, ink, theirs}, …]
import { readFileSync } from 'node:fs'
const [, , a, b, W, H] = process.argv
const w = +W, h = +H, A = readFileSync(a), B = readFileSync(b)
const grey = p => { const g = new Float32Array(w * h); for (let i = 0; i < g.length; i++) g[i] = 0.3 * p[i * 4] + 0.59 * p[i * 4 + 1] + 0.11 * p[i * 4 + 2]; return g }
const ga = grey(A), gb = grey(B)
const hex = (p, i) => '#' + [0, 1, 2].map(k => p[i * 4 + k].toString(16).padStart(2, '0')).join('')

// The commonest colour there: what's behind it.
const back = (g, x, y, ww, hh) => { const n = new Map(); for (let j = y; j < y + hh; j++) for (let i = x; i < x + ww; i++) { const v = Math.round(g[j * w + i]); n.set(v, (n.get(v) ?? 0) + 1) } let best = 0, at = 0; for (const [v, c] of n) if (c > best) { best = c; at = v } return at }
// The colour furthest from what's behind it: the ink.
const ink = (p, g, x, y, ww, hh) => { const bg = back(g, x, y, ww, hh); let best = -1, at = 0; for (let j = y; j < y + hh; j++) for (let i = x; i < x + ww; i++) { const d = Math.abs(g[j * w + i] - bg); if (d > best) { best = d; at = j * w + i } } return { ink: hex(p, at), strong: best } }

// How alike the two are there, 1 for the same whatever the colours: normalised correlation.
function like(x, y, ww, hh, dx, dy, step) {
  let sa = 0, sb = 0, n = 0, aa = 0, bb = 0, ab = 0
  for (let j = 0; j < hh; j += step) for (let i = 0; i < ww; i += step) { const p = ga[(y + j) * w + x + i], q = gb[(y + dy + j) * w + x + dx + i]; sa += p; sb += q; aa += p * p; bb += q * q; ab += p * q; n++ }
  const va = aa - sa * sa / n, vb = bb - sb * sb / n
  return va < 1 || vb < 1 ? 0 : (ab - sa * sb / n) / Math.sqrt(va * vb)
}

const places = JSON.parse(readFileSync(0, 'utf8')), out = []
for (let [x, y, ww, hh] of places) {
  x = Math.max(0, Math.round(x)); y = Math.max(0, Math.round(y)); ww = Math.min(Math.round(ww), w - x, 400); hh = Math.min(Math.round(hh), h - y, 80)
  // (only where there's ink: a line's rect may be as wide as its column)
  if (ww > 2 && hh > 2) {
    const bg = back(ga, x, y, ww, hh); let x0 = ww, x1 = -1, y0 = hh, y1 = -1
    for (let j = 0; j < hh; j++) for (let i = 0; i < ww; i++) if (Math.abs(ga[(y + j) * w + x + i] - bg) > 40) { x0 = Math.min(x0, i); x1 = Math.max(x1, i); y0 = Math.min(y0, j); y1 = Math.max(y1, j) }
    if (x1 >= 0) { x0 = Math.max(0, x0 - 2); y0 = Math.max(0, y0 - 2); x1 = Math.min(ww - 1, x1 + 2); y1 = Math.min(hh - 1, y1 + 2); x += x0; y += y0; ww = x1 - x0 + 1; hh = y1 - y0 + 1 }
  }
  if (ww < 3 || hh < 3 || ink(A, ga, x, y, ww, hh).strong < 12) { out.push(null); continue }
  let best = { like: -1, dx: 0, dy: 0 }
  const look = (dx, dy, step) => { if (x + dx < 0 || y + dy < 0 || x + dx + ww > w || y + dy + hh > h) return; const l = like(x, y, ww, hh, dx, dy, step) - (Math.abs(dx) + Math.abs(dy)) * 1e-4; if (l > best.like) best = { like: l, dx, dy } }
  for (let dy = -12; dy <= 12; dy++) for (let dx = -12; dx <= 12; dx++) look(dx, dy, 2)
  if (best.like < 0.8) for (let dy = -160; dy <= 160; dy += 2) for (let dx = -90; dx <= 90; dx += 2) look(dx, dy, 3)
  const { dx: cx, dy: cy } = best
  best = { like: -1, dx: 0, dy: 0 }
  for (let dy = cy - 2; dy <= cy + 2; dy++) for (let dx = cx - 2; dx <= cx + 2; dx++) look(dx, dy, 1)
  out.push({ dx: best.dx, dy: best.dy, like: +best.like.toFixed(3), ink: ink(A, ga, x, y, ww, hh).ink, theirs: ink(B, gb, Math.max(0, x + best.dx), Math.max(0, y + best.dy), ww, hh).ink })
}
console.log(JSON.stringify(out))
