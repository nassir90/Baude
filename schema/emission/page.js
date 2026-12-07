
if (!globalThis.__em) globalThis.__em = (() => {
  const ids = new WeakMap(), refs = new Map();
  let n = 0;
  const ref = el => {
    let id = ids.get(el);
    if (!id) { id = 'ref_' + (++n); ids.set(el, id); refs.set(id, new WeakRef(el)); }
    return id;
  };
  const get = id => {
    const r = refs.get(id), el = r && r.deref();
    if (!el || !el.isConnected) throw new Error('no element ' + id + ' on the page now: read_page or find again');
    return el;
  };
  const visible = el => {
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden') return false;
    const b = el.getBoundingClientRect();
    return b.width > 0 && b.height > 0;
  };
  const ROLES = {A: 'link', BUTTON: 'button', SELECT: 'combobox', TEXTAREA: 'textbox', IMG: 'img', NAV: 'navigation',
    MAIN: 'main', FORM: 'form', TABLE: 'table', LI: 'listitem', UL: 'list', OL: 'list', DIALOG: 'dialog',
    OPTION: 'option', SUMMARY: 'button', IFRAME: 'iframe', VIDEO: 'video', HEADER: 'banner', FOOTER: 'contentinfo',
    H1: 'heading', H2: 'heading', H3: 'heading', H4: 'heading', H5: 'heading', H6: 'heading'};
  const ACTS = ['link', 'button', 'textbox', 'searchbox', 'checkbox', 'radio', 'combobox', 'slider', 'option',
    'menuitem', 'tab', 'switch', 'spinbutton'];
  const role = el => {
    const r = el.getAttribute('role');
    if (r) return r;
    if (el.tagName === 'INPUT') {
      const t = (el.type || 'text').toLowerCase();
      if (t === 'hidden') return null;
      return {checkbox: 'checkbox', radio: 'radio', button: 'button', submit: 'button', reset: 'button',
        image: 'button', range: 'slider', search: 'searchbox', number: 'spinbutton', file: 'button'}[t] || 'textbox';
    }
    if (el.tagName === 'A' && !el.hasAttribute('href')) return null;
    return ROLES[el.tagName] || (el.isContentEditable && el.getAttribute('contenteditable') !== null ? 'textbox' : null);
  };
  const NAMED_BY_TEXT = ['link', 'button', 'heading', 'option', 'menuitem', 'tab', 'listitem', 'cell', 'label',
    'switch', 'checkbox', 'radio', 'treeitem', 'row', 'columnheader', 'rowheader', 'tooltip', 'status', 'alert'];
  const acts = el => ACTS.includes(role(el)) || el.hasAttribute('onclick') ||
    (el.hasAttribute('tabindex') && el.tabIndex >= 0);
  const clip = (t, n = 80) => {
    t = (t || '').replace(/\s+/g, ' ').trim();
    return t.length > n ? t.slice(0, n) + '…' : t;
  };
  const name = el => {
    const l = el.getAttribute('aria-label');
    if (l) return clip(l);
    const by = el.getAttribute('aria-labelledby');
    if (by) {
      const t = by.split(/\s+/).map(i => (document.getElementById(i) || {}).innerText || '').join(' ');
      if (t.trim()) return clip(t);
    }
    if (el.labels && el.labels.length) return clip([...el.labels].map(x => x.innerText).join(' '));
    const v = el.tagName === 'INPUT' && ['submit', 'button', 'reset'].includes(el.type) ? el.value : '';
    return clip(el.getAttribute('alt') || el.getAttribute('title') || el.getAttribute('placeholder') || v ||
      (NAMED_BY_TEXT.includes(role(el)) ? el.innerText : '') || '');
  };
  const line = (el, depth) => {
    const r = role(el);
    let s = '  '.repeat(depth) + '- ' + (r || el.tagName.toLowerCase());
    const nm = name(el);
    if (nm) s += ' "' + nm.replace(/"/g, '\\"') + '"';
    s += ' [' + ref(el) + ']';
    if (el.tagName === 'A' && el.getAttribute('href')) s += ' href="' + clip(el.getAttribute('href'), 120) + '"';
    if (r === 'iframe' && el.getAttribute('src')) s += ' src="' + clip(el.getAttribute('src'), 120) + '"';
    if (['textbox', 'searchbox', 'combobox', 'slider', 'spinbutton'].includes(r) && 'value' in el && el.value)
      s += ' value="' + clip(String(el.value), 80) + '"';
    if (el.type === 'checkbox' || el.type === 'radio') s += el.checked ? ' checked' : ' unchecked';
    const aria = k => el.getAttribute('aria-' + k);
    if (aria('expanded')) s += aria('expanded') === 'true' ? ' expanded' : ' collapsed';
    if (aria('selected') === 'true') s += ' selected';
    if (aria('pressed') === 'true') s += ' pressed';
    if (el.disabled) s += ' disabled';
    if (el === document.activeElement) s += ' focused';
    return s;
  };
  const keeps = (el, all) => all ? !!role(el) : (acts(el) || ['heading', 'iframe'].includes(role(el)));
  const LEAVES = ['link', 'button', 'option', 'img', 'iframe'];
  const up = el => el.assignedSlot || el.parentElement || (el.parentNode instanceof ShadowRoot ? el.parentNode.host
    : null);
  const boxes = () => {
    // (the rects of el's ancestors that clip it, a box it's scrolled in: only those its containing blocks are in, so
    // what's fixed is clipped only from an ancestor that holds fixed things (a transform's, a filter's, …) out, and
    // what's absolute only from its positioned ancestor out; shadow roots left through their hosts; looked up once a
    // read)
    const seen = new Map();
    const look = p => {
      if (!seen.has(p)) {
        const st = getComputedStyle(p), wc = st.willChange || '';
        seen.set(p, {pos: st.position, clip: st.overflowX === 'visible' && st.overflowY === 'visible' ? null
          : p.getBoundingClientRect(), holds: st.transform !== 'none' || st.filter !== 'none' ||
          st.perspective !== 'none' || /paint|layout|strict|content/.test(st.contain || '') ||
          /transform|filter|perspective/.test(wc)});
      }
      return seen.get(p);
    };
    return function* (el) {
      let pos = getComputedStyle(el).position;
      for (let p = up(el); p && p !== document.body && p !== document.documentElement; p = up(p)) {
        const box = look(p);
        if (pos === 'fixed' && !box.holds) continue;
        if (pos === 'absolute' && box.pos === 'static' && !box.holds) continue;
        if (box.clip) yield box.clip;
        pos = box.pos;
      }
    };
  };
  const read = (root, all, max, near) => {
    // (near: only what's within that many screens of the viewport, and of any box it's scrolled in; the rest counted,
    // above and below; null: all of root)
    const out = [], H = window.innerHeight, clips = boxes();
    let size = 0, above = 0, below = 0;
    let cut = false;
    const put = l => { if (size + l.length + 1 > max) { cut = true; return; } out.push(l); size += l.length + 1; };
    const where = el => {
      if (near === null) return 0;
      const b = el.getBoundingClientRect();
      if (b.bottom < -near * H) return -1;
      if (b.top > (1 + near) * H) return 1;
      for (const c of clips(el)) {
        if (b.bottom < c.top - near * c.height) return -1;
        if (b.top > c.bottom + near * c.height) return 1;
      }
      return 0;
    };
    const walk = (el, depth) => {
      if (cut || !(el instanceof Element)) return;
      if (el.matches('script, style, noscript, template, head') || !visible(el)) return;
      const r = role(el), keep = keeps(el, all), at = keep || all ? where(el) : 0;
      let d = depth;
      if (keep && at === 0) { put(line(el, all ? depth : 0)); d = depth + 1; }
      else if (keep) at < 0 ? above++ : below++;
      if (all && at === 0) {
        const own = [...el.childNodes].filter(c => c.nodeType === 3).map(c => c.textContent).join(' ');
        if (own.trim() && !(keep && name(el))) put('  '.repeat(d) + '- text "' + clip(own, 300) + '"');
      }
      if (keep && LEAVES.includes(r)) return;
      for (const c of el.children) walk(c, d);
      if (el.shadowRoot) for (const c of el.shadowRoot.children) walk(c, d);
    };
    walk(root, 0);
    return {text: out.join('\n'), above, below, cut};
  };
  const onscreen = () => {
    // (read_page's elements, links, buttons, fields and headings, in the viewport now, and not clipped out of it by a
    // box they're scrolled in: in the page's order)
    const out = [], W = window.innerWidth, H = window.innerHeight, clips = boxes();
    const shown = el => {
      const b = el.getBoundingClientRect();
      let l = Math.max(b.left, 0), t = Math.max(b.top, 0), r = Math.min(b.right, W), bt = Math.min(b.bottom, H);
      for (const c of clips(el)) {
        if (r <= l || bt <= t) break;
        l = Math.max(l, c.left); t = Math.max(t, c.top); r = Math.min(r, c.right); bt = Math.min(bt, c.bottom);
      }
      return r > l && bt > t;
    };
    const walk = el => {
      if (!(el instanceof Element) || el.matches('script, style, noscript, template, head') || !visible(el)) return;
      if (keeps(el, false)) {
        if (shown(el)) out.push(el);
        if (LEAVES.includes(role(el))) return;
      }
      for (const c of el.children) walk(c);
      if (el.shadowRoot) for (const c of el.shadowRoot.children) walk(c);
    };
    walk(document.body);
    return out;
  };
  const LIVE = '[role=alert], [role=alertdialog], [role=dialog], dialog[open], [role=status], [aria-live=assertive]';
  const watched = () => [...new Set([...onscreen(), ...[...document.querySelectorAll(LIVE)].filter(visible)])];
  const state = el => line(el, 0).replace(/ focused$/, '');
  const snaps = new Map();
  const texts = () => ((document.body && document.body.innerText) || '').split('\n').map(t => t.trim()).filter(t => t);
  const snap = () => {
    // (what's on screen now, and what each says, for changes to compare with: its id said back, so a page come back
    // from the history with an old snapshot isn't compared with it)
    const at = {els: new Map(watched().map(el => [el, state(el)])), focus: document.activeElement, text: texts(),
      id: Math.random().toString(36).slice(2), quiet: performance.now()};
    at.obs = new MutationObserver(rs => {
      if (rs.some(r => r.type !== 'attributes' || r.attributeName !== 'style')) at.quiet = performance.now();
    });
    at.obs.observe(document, {subtree: true, childList: true, attributes: true, characterData: true});
    for (const [k, old] of snaps) if (snaps.size > 8) { old.obs.disconnect(); snaps.delete(k); }
    snaps.set(at.id, at);
    return at.id;
  };
  const changes = async (id, most, max, came) => {
    // (what changed on screen since snap id, once the page has been still for a moment (a second at most), said in
    // at most most lines, max characters: what appeared, changed and went, text the page has that it hadn't, and
    // where focus went; a page other than
    // the one snapped, its headings; came: only what came into view, as a scroll says it)
    const b = snaps.get(id);
    snaps.delete(id);
    let size = 0, left = 0;
    const out = [];
    const put = (head, els) => {
      const lines = [];
      for (const el of els) {
        const l = line(el, 0);
        if (out.length + lines.length >= most || size + l.length + head.length > max) { left++; continue; }
        lines.push(l);
        size += l.length + 1;
      }
      if (lines.length) { out.push(head); out.push(...lines); size += head.length + 1; }
    };
    if (!b) {
      const els = onscreen(), heads = els.filter(el => role(el) === 'heading');
      put('Headings:', heads);
      const n = els.length - heads.length;
      return ['A new page: ' + n + ' links, buttons and fields on screen (read_page lists them).', ...out].join('\n') +
        (left ? '\n(… and ' + left + ' more headings)' : '');
    }
    const t0 = performance.now();
    while (performance.now() - t0 < 1000 && performance.now() - b.quiet < 250) await sleep(50);
    b.obs.disconnect();
    const now = watched(), still = new Set(now);
    const appeared = now.filter(el => !b.els.has(el));
    if (came) {
      put('Came into view:', appeared);
      return out.length ? out.join('\n') + (left ? '\n(… and ' + left + ' more: read_page lists them)' : '')
        : 'Nothing new came into view.';
    }
    put('Appeared:', appeared);
    put('Changed:', now.filter(el => b.els.has(el) && b.els.get(el) !== state(el)));
    put('Gone:', [...b.els.keys()].filter(el => !still.has(el)));
    const had = new Map();  // (the page's text lines then, counted: those it has more of now are new)
    for (const t of b.text) had.set(t, (had.get(t) || 0) + 1);
    const said = out.join('\n'), fresh = [];
    for (const t of texts()) {
      if (had.get(t)) { had.set(t, had.get(t) - 1); continue; }
      if (!said.includes(clip(t))) fresh.push(t);
    }
    const lines = [];
    for (const t of fresh) {
      const l = '- "' + clip(t, 160) + '"';
      if (out.length + lines.length + 1 >= most || size + l.length + 6 > max) { left++; continue; }
      lines.push(l);
      size += l.length + 1;
    }
    if (lines.length) out.push('Text:', ...lines);
    const f = document.activeElement;
    if (f !== b.focus && f && f !== document.body && f !== document.documentElement) {
      out.push('Focused: ' + state(f).slice(2));
    }
    if (!out.length) return 'Nothing on screen changed yet. (wait waits for text or an element to show.)';
    return out.join('\n') + (left ? '\n(… and ' + left + ' more: read_page lists them)' : '');
  };
  const met = w => {
    // (wait's condition: ref's element, a selector's, or text, shown on the page)
    if (w.ref) { const r = refs.get(w.ref), el = r && r.deref(); return !!el && el.isConnected && visible(el); }
    if (w.selector) {
      let found;
      try { found = document.querySelectorAll(w.selector); } catch (e) { return 'not a CSS selector: ' + w.selector; }
      return [...found].some(visible);
    }
    return ((document.body && document.body.innerText) || '').toLowerCase().includes(String(w.text).toLowerCase());
  };
  const ROLE_WORDS = {textbox: ['textbox', 'searchbox', 'combobox', 'spinbutton'], field: ['textbox', 'searchbox',
    'combobox', 'spinbutton'], input: ['textbox', 'searchbox', 'combobox', 'spinbutton', 'checkbox', 'radio'],
    box: ['textbox', 'searchbox', 'combobox', 'checkbox'], text: ['textbox', 'searchbox'], textarea: ['textbox'],
    search: ['searchbox'], searchbox: ['searchbox'], button: ['button'], btn: ['button'], link: ['link'],
    checkbox: ['checkbox', 'switch'], check: ['checkbox', 'switch'], toggle: ['switch', 'checkbox'],
    switch: ['switch', 'checkbox'], radio: ['radio'], dropdown: ['combobox', 'listbox'], select: ['combobox', 'listbox'],
    combobox: ['combobox'], menu: ['menu', 'menuitem', 'button'], option: ['option', 'menuitem'], tab: ['tab'],
    slider: ['slider'], heading: ['heading'], title: ['heading'], image: ['img'], picture: ['img'], img: ['img']};
  const ONLY_ROLE = new Set(['textbox', 'field', 'input', 'box', 'textarea', 'searchbox', 'button', 'btn', 'link',
    'checkbox', 'check', 'toggle', 'switch', 'radio', 'dropdown', 'select', 'combobox', 'slider']);  // (the rest of
  // ROLE_WORDS name things too: search, menu, tab, title, …)
  const FILLER = new Set(['the', 'a', 'an', 'to', 'of', 'for', 'in', 'on', 'at', 'with', 'and', 'or', 'my', 'your',
    'this', 'that', 'element', 'labelled', 'labeled', 'named', 'called']);
  const words = t => (t || '').toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(w => w);
  const near = (a, b) => {
    // (a typo apart: one letter changed, added or taken out; long words only)
    if (a.length < 5 || Math.abs(a.length - b.length) > 1) return false;
    let i = 0, j = 0, miss = 0;
    while (i < a.length && j < b.length) {
      if (a[i] === b[j]) { i++; j++; continue; }
      if (++miss > 1) return false;
      if (a.length > b.length) i++; else if (b.length > a.length) j++; else { i++; j++; }
    }
    return miss + (a.length - i) + (b.length - j) <= 1;
  };
  const find = (q, limit) => {
    // (elements ranked by how well they answer q, words in any order: each word found in an element's name, label,
    // placeholder, id, name or link (whole, as a prefix, or a typo apart), its role named (textbox, field, button,
    // link, …), the whole of q in its name; those on screen first among equals. Nothing matching every word: those
    // matching most, so there's always something to try; a role named, only that role's if any match)
    const ws = words(q).filter(w => !FILLER.has(w));
    const roles = new Set(ws.flatMap(w => ROLE_WORDS[w] || []));
    const terms = ws.filter(w => !ONLY_ROLE.has(w) || ws.every(x => ONLY_ROLE.has(x)));
    const phrase = terms.join(' '), H = innerHeight, got = [];
    for (const el of document.querySelectorAll('*')) {
      const r = role(el);
      if (!(r || acts(el)) || !visible(el)) continue;
      const nm = name(el).toLowerCase();
      const hay = words([nm, el.getAttribute('placeholder'), el.getAttribute('aria-label'), el.getAttribute('title'),
        el.id, el.getAttribute('name'),
        el.tagName === 'A' ? el.getAttribute('href') : r === 'iframe' ? el.getAttribute('src') : ''].join(' '));
      let score = 0, hit = 0;
      for (const w of terms) {
        const s = hay.includes(w) || (ROLE_WORDS[w] || []).includes(r) ? 3
          : hay.some(h => h.startsWith(w) || (w.length > 3 && h.includes(w))) ? 2 : hay.some(h => near(w, h)) ? 1 : 0;
        if (s) hit++;
        score += s;
      }
      if (roles.size) score += roles.has(r) ? 2 : terms.length ? -1 : -99;
      if (phrase && nm.includes(phrase)) score += 2;
      if (score <= 0 || (terms.length && !hit)) continue;
      const b = el.getBoundingClientRect();
      got.push({el, score, all: hit === terms.length && (!roles.size || roles.has(r)), on: b.bottom > 0 && b.top < H});
    }
    got.sort((a, b) => (b.all - a.all) || (b.score - a.score) || (b.on - a.on));
    const all = got.filter(g => g.all);
    return {found: (all.length ? all : got).slice(0, limit).map(g => line(g.el, 0)), partly: !all.length && !!got.length};
  };
  const aim = (ref, q) => {
    // (type's field: ref's, else find's best editable one for q, else the focused one, else the only one on screen;
    // focused. None: an error naming those it could be)
    let el = ref ? get(ref) : null;
    if (el && !editable(el)) throw new Error('not a field to type into: ' + line(el, 0).slice(2));
    if (!el && q) {
      const r = find(q, 50).found.map(l => get(l.match(/\[(ref_[^\]]+)\]/)[1])).find(editable);
      if (!r) throw new Error('no field for ' + JSON.stringify(q) + ': ' + (fields().map(f => line(f, 0)).join('; ') || 'none on the page'));
      el = r;
    }
    let focused = document.activeElement;
    while (focused && /^I?FRAME$/.test(focused.tagName)) {
      let d = null;
      try { d = focused.contentDocument; } catch (e) { d = null; }
      if (!d || !d.activeElement || d.activeElement === d.body) break;
      focused = d.activeElement;
    }
    if (!el && editable(focused)) el = focused;
    if (!el) {
      const on = fields().filter(f => { const b = f.getBoundingClientRect(); return b.bottom > 0 && b.top < window.innerHeight; });
      if (on.length === 1) el = on[0];
      else throw new Error((on.length ? 'which field? ' : 'nothing to type into is focused, and no field is on screen') +
        (on.length ? on.slice(0, 8).map(f => line(f, 0)).join('; ') : '') + ' (give its ref, or query)');
    }
    if (el !== el.ownerDocument.activeElement) el.focus();
    return el;
  };
  const fields = () => [...document.querySelectorAll('input, textarea, [contenteditable]')].filter(f => editable(f) &&
    visible(f) && !f.disabled && !f.readOnly);
  const sleep = ms => new Promise(r => setTimeout(r, ms));
  const centre = async el => {
    el.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'});
    await sleep(60);
    const b = el.getBoundingClientRect(), x = b.left + b.width / 2, y = b.top + b.height / 2;
    const hit = document.elementFromPoint(x, y);
    return {x, y, covered: hit && hit !== el && !el.contains(hit) && !hit.contains(el) ? line(hit, 0) : null};
  };
  const editable = el => el && (el.isContentEditable ||
    (el.tagName === 'TEXTAREA') || (el.tagName === 'INPUT' && !['checkbox', 'radio', 'button', 'submit', 'reset',
      'file', 'image', 'range', 'color', 'hidden'].includes((el.type || 'text').toLowerCase())));
  const setValue = (el, v) => {
    const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : el.tagName === 'SELECT'
      ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, v);
    el.dispatchEvent(new Event('input', {bubbles: true}));
    el.dispatchEvent(new Event('change', {bubbles: true}));
  };
  return {ref, get, read, onscreen, snap, changes, met, find, aim, centre, line, editable, setValue, sleep, visible};
})();
const em = globalThis.__em;
