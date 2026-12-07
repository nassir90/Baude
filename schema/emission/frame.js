const __names = [], __root = __ROOT__;
for (const p of __SPEC__) {
  if (!/^ref_[\w.]+$/.test(p)) { __names.push(p); continue; }
  __names.length = 0;
  const bits = p.split('.');
  for (let i = 1; i <= bits.length; i++) {
    const r = bits.slice(0, i).join('.');
    if (!__root || r.startsWith(__root + '.')) __names.push(r);
  }
}
const __mk = (__w, __fr) => ((globalThis, window, document, getComputedStyle, ShadowRoot, Element, HTMLInputElement,
    HTMLTextAreaElement, HTMLSelectElement, Event) => {
__PAGE__
return em;
})(__w, __w, __w.document, __w.getComputedStyle.bind(__w), __w.ShadowRoot, __w.Element, __w.HTMLInputElement,
  __w.HTMLTextAreaElement, __w.HTMLSelectElement, __w.Event);
let __fem = em, __w = window;
const __path = [], __fs = [];
const __off = () => {
  let x = 0, y = 0, sx = 1, sy = 1;
  for (const [f, w] of __fs) {
    const b = f.getBoundingClientRect(), st = w.getComputedStyle(f);
    const kx = f.offsetWidth ? b.width / f.offsetWidth : 1, ky = f.offsetHeight ? b.height / f.offsetHeight : 1;
    x += sx * (b.left + (f.clientLeft + (parseFloat(st.paddingLeft) || 0)) * kx);
    y += sy * (b.top + (f.clientTop + (parseFloat(st.paddingTop) || 0)) * ky);
    sx *= kx;
    sy *= ky;
  }
  return [x, y, sx, sy];
};
for (let k = 0; k < __names.length; k++) {
  const p = __names[k], d = __w.document;
  let f = null;
  if (/^ref_[\w.]+$/.test(p)) f = __fem.get(p);
  else try { f = d.querySelector(p); } catch (e) { throw new Error(JSON.stringify(p) + " isn't a CSS selector or a ref"); }
  if (!f) throw new Error('no frame ' + p + ' on the page now: read_page lists the frames');
  if (!/^I?FRAME$/.test(f.tagName)) throw new Error(p + ' is a ' + f.tagName.toLowerCase() + ', not a frame (an iframe)');
  __fs.push([f, __w]);
  let i = 0;
  while (i < __w.frames.length && __w.frames[i] !== f.contentWindow) i++;
  __path.push(i);
  const r = __fem.ref(f);
  let inner = null;
  try { inner = f.contentDocument; } catch (e) { inner = null; }
  if (!inner) {
    let origin = 'null';
    try { origin = new URL(f.getAttribute('src') || 'about:blank', d.baseURI).origin; } catch (e) { origin = 'null'; }
    if (f.hasAttribute('sandbox') && !/allow-same-origin/.test(f.getAttribute('sandbox') || '')) origin = 'null';
    return {"\u2063cross": {frame: p, ref: r, origin, path: __path, off: __off(), rest: __names.slice(k + 1)}};
  }
  __w = f.contentWindow;
  __fem = __mk(__w, r);
}
if (__PATHONLY__) return {"\u2063at": __path};
const __g = k => { try { const v = __w[k]; return typeof v === 'function' ? v.bind(__w) : v; } catch (e) { return undefined; } };
const __got = await (async (em, window, self, document, location, history, localStorage, sessionStorage, frames, parent,
    performance, getComputedStyle, getSelection, scrollTo, scrollBy, innerWidth, innerHeight, scrollX, scrollY) => {
__BODY__
})(__fem, __w, __w, __w.document, __g('location'), __g('history'), __g('localStorage'), __g('sessionStorage'),
  __g('frames'), __g('parent'), __g('performance'), __g('getComputedStyle'), __g('getSelection'), __g('scrollTo'),
  __g('scrollBy'), __w.innerWidth, __w.innerHeight, __w.scrollX, __w.scrollY);
return {"\u2063in": __got === undefined ? null : __got, off: __off()};