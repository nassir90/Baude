#!/bin/sh
# Builds web/dist: serve it with `baude-server serve --web web/dist`.
#   sh web/build.sh          as it ships
#   sh web/build.sh --dev    quicker to build, slower to run: for the smoke and while working
# The compiler only runs when something it reads changed since the last build of that kind: a change to web/page takes a second.
set -eu
cd "$(dirname "$0")/.."
. ./tools/package-lock.sh
hold_package . web
JS=${BLOOD_DIR:-$PWD/.toolchain}/src/pkg/ui
KIND=${1:---release}
case $KIND in --dev|--release) ;; *) echo "usage: sh web/build.sh [--dev]" >&2; exit 2 ;; esac
WASM=.tmp/surface$KIND.wasm
mkdir -p .tmp
fingerprint() {
  python3 -I - "$JS" "$JS/../../../toolchain/blood" "$WASM" <<'PY'
import os, sys, pathlib, hashlib
h = hashlib.sha256()
lib, tool, wasm = map(pathlib.Path, sys.argv[1:])
# Hash the workspace, including indirect dependencies such as apps/record.
# Keep the page assets outside this key. They are always copied below.
def inputs():
    yield pathlib.Path('workspace.blood')
    for root in ("wire", "words", "look", "scene", "kit", "term", "termview", "client", "apps/record", "views", "web"):
        for p in pathlib.Path(root).rglob('*'):
            if p.is_file() and 'dist' not in p.parts and p.suffix in ('.blood','.c','.m','.h','.inc','.mm','.cpp','.hpp'):
                yield p
    yield pathlib.Path('package.lock')
    yield pathlib.Path('sandboxed-blood')
    if pathlib.Path('tools/workspace.py').exists(): yield pathlib.Path('tools/workspace.py')
    yield from lib.rglob('*.blood')
    yield tool
for name in ('BLOOD_DIR','BLOOD_UI','REPO','BLOOD_REPO_PATH','BLOOD_CC','WASM_LD','LTO'):
    h.update(os.fsencode(name+'='+os.getenv(name,'')+'\0'))
for p in sorted(inputs()):
    h.update(os.fsencode(p)+b'\0')
    h.update(hashlib.sha256(p.read_bytes()).digest())
def product(p):
    return hashlib.sha256(p.read_bytes()).hexdigest() if p.is_file() else '-'
print(h.hexdigest(), product(wasm), product(wasm.with_suffix('.wasm.gz')))
PY
}
fingerprint > "$WASM.now"
if [ ! -f "$WASM" ] || [ ! -f "$WASM.gz" ] || ! cmp -s "$WASM.now" "$WASM.of"; then
  rm -f "$WASM.of"
  ./sandboxed-blood build web --cdylib --target wasm32-unknown-unknown $KIND -o "$WASM"
  if [ $KIND = --dev ]; then gzip -n -1 -c "$WASM"; else gzip -n -9 -c "$WASM"; fi > "$WASM.gz"
  fingerprint > "$WASM.after"
  [ "$(cut -d' ' -f1 "$WASM.now")" = "$(cut -d' ' -f1 "$WASM.after")" ] || { echo "web sources changed during build" >&2; exit 1; }
  mv "$WASM.after" "$WASM.of"
fi
# (made aside and put in place whole: a server may be giving the one that's there)
D=.tmp/dist
rm -rf $D; mkdir -p $D
cp web/page/* $D/
cp "$WASM" $D/surface.wasm
# (the server sends files as they are: a phone gets a third as much this way, and page/load.js unpacks it as it comes)
cp "$WASM.gz" $D/surface.wasm.gz
mkdir $D/fonts
cp look/icons.ttf $D/fonts/
cp "desktop/fonts/JetBrainsMono/JetBrainsMono[wght].ttf" $D/fonts/mono.ttf
cp "desktop/fonts/JetBrainsMono/JetBrainsMono-Italic[wght].ttf" $D/fonts/mono-italic.ttf
cp desktop/fonts/NerdFontsSymbols/SymbolsNerdFontMono-Regular.ttf $D/fonts/signs.ttf
cp "$JS"/web/js/abi.js "$JS"/web/js/trap.js "$JS"/web/js/editor.js $D/
# Blood's own page module, with a way in for baude.js to the module it opens.
python3 -I - "$JS/web/js" $D <<'PY'
import sys, pathlib
src, out = map(pathlib.Path, sys.argv[1:])
def put(name, pairs):
    text = (src / name).read_text()
    for old, new in pairs:
        if text.count(old) != 1: raise SystemExit(f"{name} changed: {old!r} is there {text.count(old)} times")
        text = text.replace(old, new)
    (out / name).write_text(text)
put("window.js", [("  const { module, instance: { exports: e } } = await WebAssembly.instantiate(bytes, {})\n", "  const module = bytes, { exports: e } = await WebAssembly.instantiate(module, {})\n"),
                  ("    get dead() { return dead },\n", "    get dead() { return dead },\n    host: { e, handle, guard },\n"),
                  # (a random number for the names it goes by: web/surface.blood)
                  ("e.open_surface(width, height, reduced ? 1 : 0)", "e.open_surface(width, height, reduced ? 1 : 0, new BigUint64Array(crypto.getRandomValues(new Uint8Array(8)).buffer)[0])"),
                  ("        const runs = readRuns(buffer, planes.runs.ptr, nr, planes.text.ptr, ntext, clips, nc)\n", "        const runs = [...readTriangles(viewBytes(planes.tris, nt), nt, clips, nc), ...readPictures(viewBytes(planes.images, nim), nim, clips, nc), ...readStrokes(viewBytes(planes.strokes, ns), ns, clips, nc), ...readRuns(buffer, planes.runs.ptr, nr, planes.text.ptr, ntext, clips, nc)]\n"),
                  ("import { readRuns }", "import { readRuns, readTriangles, readPictures, readStrokes }")])
# The app's own faces (look/look.blood) beside Blood's.
WORDS, CODE = "'Adwaita Sans',Inter,Cantarell,system-ui,-apple-system,'Segoe UI',sans-serif", "'Baude Mono',ui-monospace,monospace"
FACES = [f"400 {{s}}px {WORDS}", f"500 {{s}}px {WORDS}", f"600 {{s}}px {WORDS}", f"700 {{s}}px {WORDS}", f"italic 400 {{s}}px {WORDS}", f"italic 700 {{s}}px {WORDS}",
         f"400 {{s}}px {CODE}", f"700 {{s}}px {CODE}", f"italic 400 {{s}}px {CODE}", "400 {s}px 'Baude Icons'"]
# A terminal's: each cell 0.60205 em, whichever of these the computer has (page/baude.css).
TERM = "Menlo,'DejaVu Sans Mono','Baude Term','Baude Signs',monospace"
FACES += [f"400 {{s}}px {TERM}", f"700 {{s}}px {TERM}", f"italic 400 {{s}}px {TERM}", f"italic 700 {{s}}px {TERM}", f"400 {{s}}px {TERM}", f"600 {{s}}px {WORDS}"]
# WebGPU mixes see-through colours as the page's canvases do, each shown over the next: mixed in linear light and kept multiplied, a shade above the text was far too bright.
src, js = src.parent.parent / "linux", src
put("shaders.wgsl.inc", [("@fragment\nfn quad_fs(in: QuadVOut) -> @location(0) vec4<f32> {\n", "fn quad_linear(in: QuadVOut) -> vec4<f32> {\n")])
(out / "shaders.wgsl.inc").rename(out / "ui.wgsl")
with open(out / "ui.wgsl", "a") as f: f.write("""
@fragment
fn quad_fs(in: QuadVOut) -> @location(0) vec4<f32> {
    let c = quad_linear(in);
    let own = clamp(c.rgb / max(c.a, 1e-6), vec3<f32>(0.0), vec3<f32>(1.0));
    let shown = select(1.055 * pow(own, vec3<f32>(1.0 / 2.4)) - 0.055, own * 12.92, own < vec3<f32>(0.0031308));
    return vec4<f32>(shown * c.a, c.a);
}
""")
src = js
put("render.js", [("      const target = format + '-srgb'\n", "      const target = format\n"),
                  ("const FACES = {\n", "export const FACES = {\n" + "".join(f'  {16 + i}: "{f}",\n' for i, f in enumerate(FACES))),
                  # Triangles, pictures, and lines and curves, are drawn among the text of their layer and band, under it.
                  ("function paintRun(ink, r, scale) {\n", "function paintRun(ink, r, scale) {\n  if (r.picture) { ink.save(); try { reset2dPaintState(ink); clip(ink, r.bounds, r.radii); globalThis.bloodPicture?.(ink, r) } finally { ink.restore() } return }\n"
                   "  if (r.stroke !== undefined) { ink.save(); try { reset2dPaintState(ink); clip(ink, r.bounds, r.radii); globalThis.bloodStroke?.(ink, r) } finally { ink.restore() } return }\n"
                   "  if (r.corners) { ink.save(); try { reset2dPaintState(ink); clip(ink, r.bounds, r.radii); globalThis.bloodTriangle?.(ink, r) } finally { ink.restore() } return }\n"),
                  # Without WebGPU: a gradient to nothing fades by its other end's colour, not through black (a canvas mixes them unmultiplied).
                  ("        g.addColorStop(0, color(p + QUAD.fill))\n        g.addColorStop(1, color(p + QUAD.secondInk))\n",
                   "        const ends = [color(p + QUAD.fill), color(p + QUAD.secondInk)], clear = (a, b) => a === 'transparent' ? b.replace(/,[^,]*\\)$/, ',0)') : a\n"
                   "        g.addColorStop(0, clear(ends[0], ends[1]))\n        g.addColorStop(1, clear(ends[1], ends[0]))\n"),
                  ("export function readRuns(", '''export function readPictures(images, count, clips = null, clipCount = 0) {
  if (!count) return []
  const at = new DataView(images.buffer, images.byteOffset, images.byteLength), out = []
  const valid = validCount(clips, clipCount, STRIDE.clip)
  for (let i = 0; i < count; i++) {
    const p = i * STRIDE.image, f = k => at.getFloat32(p + k * 4, true), flags = at.getUint32(p + 60, true)
    const c = flags & 32 ? readClipSlot(clips, valid, flags >>> 16) : { rect: [f(4), f(5), f(6), f(7)], radii: null }
    out.push({ picture: at.getUint32(p + 56, true), x: f(0), y: f(1), w: f(2), h: f(3), alpha: decodeHalf(at.getUint16(p + 54, true)), bounds: c.rect, radii: c.radii,
      band: flags >>> 8 & 255, overlay: (flags & 4) !== 0, size: 0, face: 0, align: 0, ink: '', text: '' })
  }
  return out
}

export function readTriangles(tris, count, clips = null, clipCount = 0) {
  if (!count) return []
  const at = new DataView(tris.buffer, tris.byteOffset, tris.byteLength), out = []
  const valid = validCount(clips, clipCount, STRIDE.clip)
  for (let i = 0; i < count; i++) {
    const p = i * STRIDE.tri, f = k => at.getFloat32(p + k * 4, true), h = k => decodeHalf(at.getUint16(p + 24 + k * 2, true)), slot = at.getUint32(p + 48, true), flags = at.getUint32(p + 52, true)
    const c = slot !== NO_CLIP && slot < valid ? readClipSlot(clips, valid, slot) : null
    out.push({ corners: [[f(0), f(1)], [f(2), f(3)], [f(4), f(5)]], inks: [0, 4, 8].map(k => [h(k), h(k + 1), h(k + 2), h(k + 3)]),
      w: 1, h: 1, bounds: c ? c.rect : [0, 0, 0, 0], radii: c && c.radii, band: flags >>> 8 & 255, overlay: (flags & 4) !== 0, size: 0, face: 0, align: 0, ink: '', text: '' })
  }
  return out
}

export function readStrokes(strokes, count, clips = null, clipCount = 0) {
  if (!count) return []
  const at = new DataView(strokes.buffer, strokes.byteOffset, strokes.byteLength), out = []
  const valid = validCount(clips, clipCount, STRIDE.clip)
  for (let i = 0; i < count; i++) {
    const p = i * STRIDE.stroke, f = k => at.getFloat32(p + k * 4, true), h = k => decodeHalf(at.getUint16(p + k * 2, true)), u = k => at.getUint32(p + 48 + k * 4, true)
    if (!(h(23) > 0)) continue
    const c = u(0) !== NO_CLIP && u(0) < valid ? readClipSlot(clips, valid, u(0)) : null, flags = u(2)
    out.push({ stroke: u(3), pts: [f(0), f(1), f(2), f(3), f(4), f(5)], half: f(6), len: f(7), from: h(16), to: h(17), dash: flags & 16 ? h(19) : 0, duty: u(1) / 255, round: (flags & 1) !== 0,
      rgba: [h(20), h(21), h(22), h(23)], w: 1, h: 1, bounds: c ? c.rect : [0, 0, 0, 0], radii: c && c.radii, band: flags >>> 8 & 255, overlay: (flags & 4) !== 0, size: 0, face: 0, align: 0, ink: '', text: '' })
  }
  return out
}

export function readRuns('''),
                  ])
put("host.js", [("    load('surface.wasm').then(r => r.arrayBuffer()),\n", "    program(load),\n"),
                ("import { openWindow } from './window.js'\n", "import { openWindow } from './window.js'\nimport { program } from './load.js'\n"),
                ("if (b.ariaLabel !== c.name) b.ariaLabel = c.name\n", "if (b.ariaLabel !== c.name) b.ariaLabel = c.name\n        if (input && b.placeholder !== c.name) b.placeholder = c.name\n"),
                ("{ baseInk: ink, overlayInk, showShapes, showLabels })\n", "{ baseInk: ink, overlayInk, showShapes, showLabels })\n    globalThis.bloodPainted?.(frame, ink, scale)\n"),
                # Enter in a text field goes to the app, which sends what was typed.
                ("      if (e.key === 'Tab') {\n        setClass", "      if (e.key === 'Enter' && !e.shiftKey && inAccess(e.target)) { e.preventDefault(); if (!e.repeat) send(ev.key, 0, 13); return }\n      if (e.key === 'Tab') {\n        setClass"),
                ("    resize()\n    return teardown\n", "    resize()\n    globalThis.bloodOpened?.(ui.host, send)\n    return teardown\n"),
                ("      lastFrame = frame\n      frame.pointerFocus", "      lastFrame = frame\n      globalThis.bloodStepped?.(frame)\n      frame.pointerFocus"),
                # A press with Shift held goes on with what's marked.
                ("const frame = send(ev.down, 0, pt[0], pt[1])", "const frame = send(ev.down, globalThis.bloodMods?.(e) ?? 0, pt[0], pt[1])"),
                # Our own text boxes have a keyboard of their own (page/ime.js).
                ("        live.add(c.id)\n", "        if (globalThis.bloodOwn?.has(c.id)) continue\n        live.add(c.id)\n"),
                ("      sync(frame, type === ev.down)\n", "      sync(frame, type === ev.down)\n      globalThis.bloodSynced?.()\n"),
                ("    const emitClear = !syncing &&", "    const emitClear = !syncing && !globalThis.bloodOwn?.mine(e.relatedTarget) && e.relatedTarget !== access.parentNode &&"),
                ("          && document.activeElement !== surface) {\n        surface.focus", "          && document.activeElement !== surface && !globalThis.bloodOwn?.typing()) {\n        surface.focus"),
                # Which keys are held goes with every move, too.
                ("    send(type, 0, pt[0], pt[1])\n", "    send(type, globalThis.bloodMods?.(e) ?? 0, pt[0], pt[1])\n"),
                ("  function repaintIfInterleaved() {", "  globalThis.bloodPointed = () => { lastInputWasPointer = true }\n\n  function repaintIfInterleaved() {"),
                # (a box of ours that has the keys in a dialog isn't one of the page's own elements)
                ("      const focusOverlayFallback = () => {\n        if (!accessOverlay) return\n", "      const focusOverlayFallback = () => {\n        if (!accessOverlay || globalThis.bloodOwn?.has(nextFocus)) return\n"),
                # (nor is what has no name, as the shade round a dialog)
                ("find(ch => !ch.disabled && !ch.dataset?.offscreen && typeof ch.focus === 'function')\n        if (firstOv)", "find(ch => !ch.disabled && !ch.dataset?.offscreen && (ch.ariaLabel || ch.textContent) && typeof ch.focus === 'function')\n        if (firstOv)"),
                ("if (typeof document !== 'undefined' && document.getElementById('surface')) {\n  start().catch(fail)\n}\n", "")])
PY
rm -rf web/dist; mv $D web/dist
ls -l web/dist/surface.wasm
