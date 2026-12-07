let __w = window;
for (const i of __PATH__) __w = __w.frames[i];
const __g = k => { try { const v = __w[k]; return typeof v === 'function' ? v.bind(__w) : v; } catch (e) { return undefined; } };
return await (async (window, self, document, location, history, localStorage, sessionStorage, frames, parent,
    performance, getComputedStyle, getSelection, scrollTo, scrollBy, innerWidth, innerHeight, scrollX, scrollY) => {
__BODY__
})(__w, __w, __w.document, __g('location'), __g('history'), __g('localStorage'), __g('sessionStorage'),
  __g('frames'), __g('parent'), __g('performance'), __g('getComputedStyle'), __g('getSelection'), __g('scrollTo'),
  __g('scrollBy'), __w.innerWidth, __w.innerHeight, __w.scrollX, __w.scrollY);