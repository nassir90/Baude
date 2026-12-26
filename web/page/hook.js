// A package's hook (GLSL, as Baude's themes have them) said in WGSL: what a surface's shader takes in web/page/scene.js. Of GLSL it knows what such
// functions are written with; what it doesn't is thrown, and the thing's drawn without its hook.
const TYPES = { float: 'f32', int: 'i32', uint: 'u32', bool: 'bool', vec2: 'vec2f', vec3: 'vec3f', vec4: 'vec4f', ivec2: 'vec2i', ivec3: 'vec3i', ivec4: 'vec4i', mat2: 'mat2x2f', mat3: 'mat3x3f', mat4: 'mat4x4f', void: '', Vertex: 'Vertex', Surface: 'Surface', Frag: 'Frag' }
const FIELDS = { position: 'vec3', normal: 'vec3', local: 'vec3', view: 'vec3', albedo: 'vec3', emissive: 'vec3', uv: 'vec2', screen: 'vec2', color: 'vec4', custom: 'vec4', alpha: 'float', metallic: 'float', roughness: 'float', occlusion: 'float' }
const GIVEN = { uTime: ['F.camPos.w', 'float'], uParams: ['O.params', 'vec4'], uCamPos: ['F.camPos.xyz', 'vec3'], uCamRight: ['F.camRight.xyz', 'vec3'], uCamUp: ['F.camUp.xyz', 'vec3'], uView: ['F.view', 'mat4'], uViewProj: ['F.viewProj', 'mat4'], uProj: ['F.proj', 'mat4'], uViewport: ['F.size.xy', 'vec2'], uLight: ['F.light.xyz', 'vec3'], gl_FragCoord: ['fragCoord', 'vec4'], true: ['true', 'bool'], false: ['false', 'bool'] }
const PICTURES = { uBaseTex: 0, uMrTex: 1, uNormalTex: 2, uEmissiveTex: 3, uSceneColor: 4 }
// (ours: what each gives; the rest give what they take)
const OURS = { hash11: 'float', hash21: 'float', srgbToLinear: 'vec3', sceneColor: 'vec3' }
const GIVES = { length: 'float', distance: 'float', dot: 'float', cross: 'vec3', any: 'bool', all: 'bool' }
const NAMED = { inversesqrt: 'inverseSqrt', dFdx: 'dpdx', fwidth: 'fwidth' }
const SAME = new Set(['radians', 'degrees', 'sin', 'cos', 'tan', 'asin', 'acos', 'sinh', 'cosh', 'tanh', 'pow', 'exp', 'log', 'exp2', 'log2', 'sqrt', 'inversesqrt', 'abs', 'sign', 'floor', 'ceil', 'round', 'trunc', 'fract', 'min', 'max', 'clamp', 'mix', 'step', 'smoothstep', 'normalize', 'faceforward', 'reflect', 'refract', 'dFdx', 'fwidth', 'transpose', 'length', 'distance', 'dot', 'cross', 'any', 'all'])
const COMPARE = { lessThan: '<', lessThanEqual: '<=', greaterThan: '>', greaterThanEqual: '>=', equal: '==', notEqual: '!=' }
const RANK = [['||'], ['^^'], ['&&'], ['|'], ['^'], ['&'], ['==', '!='], ['<', '>', '<=', '>='], ['<<', '>>'], ['+', '-'], ['*', '/', '%']]
const wide = t => +(/^i?vec(\d)$/.exec(t)?.[1] ?? 0)
const bare = t => t.startsWith('i') ? 'int' : 'float'

// Its words, with #ifdef and #define done; `on`: what's defined to begin with, and all that is after.
function words(text, on) {
  const out = [], keep = [true], had = [true]
  for (const line of text.replace(/\/\*[^]*?\*\//g, ' ').replace(/\/\/.*/g, '').replace(/\\\n/g, ' ').split('\n')) {
    const d = /^\s*#\s*(\w+)\s*(.*)$/.exec(line)
    if (d) {
      const [, what, rest] = d, name = rest.trim().split(/\W/)[0]
      if (/^(ifdef|ifndef|if)$/.test(what)) {
        const defined = what === 'if' ? truth(rest, on) : on.has(name) === (what === 'ifdef')
        had.push(defined); keep.push(keep.at(-1) && defined)
      } else if (what === 'else' || what === 'elif') { const now = !had.at(-1) && (what === 'else' || truth(rest, on)); keep[keep.length - 1] = keep.at(-2) && now; if (now) had[had.length - 1] = true }
      else if (what === 'endif') { keep.pop(); had.pop() }
      else if (what === 'define' && keep.at(-1)) { const m = /^(\w+)(\(([^)]*)\))?\s*(.*)$/.exec(rest); on.set(m[1], { takes: m[2] ? m[3].split(',').map(s => s.trim()).filter(Boolean) : null, is: cut(m[4]) }) }
      else if (what === 'undef' && keep.at(-1)) on.delete(name)
    } else if (keep.at(-1)) out.push(...cut(line))
  }
  return put(out, on, 0)
}
const truth = (s, on) => { const t = s.replace(/defined\s*\(?\s*(\w+)\s*\)?/g, (_, n) => on.has(n) ? '1' : '0').replace(/[A-Za-z_]\w*/g, n => on.get(n)?.is.join('') || '0'); if (!/^[\d\s()!&|<>=+\-*.]*$/.test(t)) throw Error(`#if ${s}`); return !!Function(`return (${t})`)() }
const cut = s => s.match(/(?:\d+\.\d*|\.\d+|\d+)(?:[eE][+-]?\d+)?[uUfF]?|0[xX][\da-fA-F]+[uU]?|\w+|<<=|>>=|<<|>>|[<>=!+\-*/%&|^]=|&&|\|\||\^\^|\+\+|--|[^\s\w]/g) ?? []
function put(all, on, deep) {
  if (deep > 16) throw Error('a #define of itself')
  const out = []
  for (let i = 0; i < all.length; i++) {
    const m = on.get(all[i])
    if (!m || (m.takes && all[i + 1] !== '(')) { out.push(all[i]); continue }
    if (!m.takes) { out.push(...put(m.is, on, deep + 1)); continue }
    const given = [[]]
    let depth = 1
    for (i += 2; i < all.length; i++) {
      if (all[i] === '(') depth++
      if (all[i] === ')' && !--depth) break
      if (all[i] === ',' && depth === 1) given.push([]); else given.at(-1).push(all[i])
    }
    out.push(...put(m.is.flatMap(w => { const k = m.takes.indexOf(w); return k < 0 ? [w] : given[k] ?? [] }), on, deep + 1))
  }
  return out
}

/// The hook in WGSL, for the corners ('VERTEX_STAGE') or the pixels ('FRAGMENT_STAGE'): { text, has: whether it has a hook there }.
export function hook(source, stage, shadow) {
  const on = new Map([[stage, { takes: null, is: [] }]])
  if (shadow) on.set('SHADOW_PASS', { takes: null, is: [] })
  const all = words(source, on), out = []
  let i = 0, spare = 0
  const seen = [new Map()], known = new Map()
  const is = w => all[i] === w, take = w => { if (all[i] !== w) throw Error(`${w} was due, not ${all.slice(i, i + 4).join(' ')}`); i++ }, may = w => is(w) && !!++i
  const find = n => { for (let k = seen.length - 1; k >= 0; k--) if (seen[k].has(n)) return seen[k].get(n) }
  const skip = () => { while (/^(const|highp|mediump|lowp|in)$/.test(all[i])) i++ }
  const typed = t => { const a = /^(\w+)\[(\d+)\]$/.exec(t); if (a) return `array<${typed(a[1])}, ${a[2]}>`; if (!(t in TYPES)) throw Error(`a type ${t}`); return TYPES[t] }
  const many = () => { if (!may('[')) return null; if (may(']')) return 0; const n = value(); take(']'); return +n.s.replace(/\D/g, '') }
  const conv = (e, t) => e.t === t || !['int', 'uint', 'float'].includes(e.t) ? e.s : e.plain && t === 'float' && !/[.eE]/.test(e.s) ? e.s + '.0' : `${TYPES[t]}(${e.s})`
  const spread = (e, t) => wide(t) && !wide(e.t) && !e.t.startsWith('mat') ? `${TYPES[t]}(${conv(e, bare(t))})` : e.s

  function prime() {
    const w = all[i++]
    if (w === '(') { const e = value(); take(')'); return { s: `(${e.s})`, t: e.t } }
    if (/^[\d.]/.test(w)) {
      if (/^0[xX]/.test(w) || /^\d+[uU]?$/.test(w)) return { s: w.replace(/U$/, 'u'), t: /[uU]$/.test(w) ? 'uint' : 'int', plain: true }
      let s = w.replace(/[fF]$/, ''); if (s[0] === '.') s = '0' + s
      return { s: s.replace(/\.(?!\d)/, '.0'), t: 'float', plain: true }
    }
    if (w in TYPES && (is('(') || is('['))) return made(w)
    if (is('(')) return call(w)
    const own = find(w)
    if (own) return { s: own.s, t: own.t, place: true }
    if (w in GIVEN) return { s: GIVEN[w][0], t: GIVEN[w][1] }
    throw Error(`${w} isn't known`)
  }
  const given = () => { take('('); const a = []; if (!is(')')) do a.push(value()); while (may(',')); take(')'); return a }
  function made(t) {
    const n = many(), a = given()
    if (n !== null) return { s: `array<${TYPES[t]}, ${a.length}>(${a.map(e => conv(e, t)).join(', ')})`, t: `${t}[${a.length}]` }
    if (!wide(t) && !t.startsWith('mat')) return { s: a[0].t === 'bool' && t !== 'bool' ? `select(${t === 'float' ? '0.0, 1.0' : '0, 1'}, ${a[0].s})` : `${TYPES[t]}(${a[0].s})`, t }
    const by = t.startsWith('mat') ? 'float' : bare(t)
    if (t.startsWith('mat') && a.length === 1) {
      const n = +t[3]
      if (a[0].t.startsWith('mat')) return { s: `${TYPES[t]}(${Array.from({ length: n }, (_, k) => `(${a[0].s})[${k}]${+a[0].t[3] > n ? '.' + 'xyzw'.slice(0, n) : ''}`).join(', ')})`, t }
      return { s: `${TYPES[t]}(${Array.from({ length: n * n }, (_, k) => k % (n + 1) ? '0.0' : conv(a[0], 'float')).join(', ')})`, t }
    }
    if (a.length === 1 && wide(a[0].t) > wide(t)) return { s: `${TYPES[t]}(${a[0].s}.${'xyzw'.slice(0, wide(t))})`, t }
    return { s: `${TYPES[t]}(${a.map(e => wide(e.t) && bare(e.t) !== by ? `vec${wide(e.t)}${by === 'float' ? 'f' : 'i'}(${e.s})` : wide(e.t) ? e.s : conv(e, by)).join(', ')})`, t }
  }
  function call(name) {
    if (/^texture(Lod)?$/.test(name)) {
      take('('); const k = PICTURES[all[i++]]
      if (k === undefined) throw Error('a picture that isn\'t there')
      take(','); const at = value(), more = may(',') ? value() : null; take(')')
      return { s: name === 'textureLod' ? `textureSampleLevel(t${k}, s${k}, ${at.s}, ${more.s})` : `textureSample(t${k}, s${k}, ${at.s})`, t: 'vec4' }
    }
    const a = given(), own = known.get(name)
    if (own) {
      const f = own.find(f => f.takes.length === a.length && f.takes.every((p, k) => p.t === a[k].t)) ?? own.find(f => f.takes.length === a.length)
      if (!f) throw Error(`${name} with ${a.length}`)
      return { s: `${f.as}(${a.map((e, k) => f.takes[k].back ? (e.s.startsWith('(*') && e.s.endsWith(')') && !e.s.includes('.') ? e.s.slice(2, -1) : `&${e.s}`) : conv(e, f.takes[k].t)).join(', ')})`, t: f.t }
    }
    if (name in OURS) return { s: `${name}(${a.map(e => e.s).join(', ')})`, t: OURS[name] }
    if (name in COMPARE) return { s: `(${a[0].s} ${COMPARE[name]} ${a[1].s})`, t: 'bvec' }
    if (name === 'not') return { s: `!${a[0].s}`, t: a[0].t }
    const t = a.find(e => wide(e.t))?.t ?? a[0].t
    if (name === 'mod') return { s: `(${a[0].s} - ${a[1].s} * floor(${a[0].s} / ${a[1].s}))`, t }
    if (name === 'atan') return { s: a.length > 1 ? `atan2(${a[0].s}, ${spread(a[1], t)})` : `atan(${a[0].s})`, t }
    if (name === 'dFdy') return { s: `(-dpdy(${a[0].s}))`, t }
    if (name === 'floatBitsToUint') return { s: `bitcast<u32>(${a[0].s})`, t: 'uint' }
    if (!SAME.has(name)) throw Error(`${name}() isn't known`)
    const alike = name === 'refract' ? (e, k) => k < 2 ? spread(e, t) : e.s : e => spread(e, t)
    return { s: `${NAMED[name] ?? name}(${a.map(alike).join(', ')})`, t: GIVES[name] ?? t }
  }
  function after() {
    let e = prime()
    for (;;) {
      if (may('.')) {
        const f = all[i++]
        if (wide(e.t)) { const s = [...f].map(c => 'xyzw'['xyzwrgbastpq'.indexOf(c) % 4]).join(''); e = { s: `${e.s}.${s}`, t: s.length > 1 ? (bare(e.t) === 'int' ? 'ivec' : 'vec') + s.length : bare(e.t), place: e.place, of: e.s, only: s } }
        else if (f in FIELDS) e = { s: `${e.s}.${f}`, t: FIELDS[f], place: e.place }
        else throw Error(`.${f}`)
      } else if (may('[')) { const k = value(); take(']'); e = { s: `${e.s}[${k.s}]`, t: e.t.includes('[') ? e.t.slice(0, e.t.indexOf('[')) : e.t.startsWith('mat') ? 'vec' + e.t[3] : bare(e.t), place: e.place } }
      else return e
    }
  }
  function sign() { for (const w of ['-', '!', '+', '~']) if (may(w)) { const e = sign(); return { s: w === '+' ? e.s : `${w}${e.s.startsWith('-') ? `(${e.s})` : e.s}`, t: e.t, plain: e.plain } } return after() }
  function two(rank) {
    if (rank === RANK.length) return sign()
    let a = two(rank + 1)
    while (RANK[rank].includes(all[i])) { const w = all[i++]; a = join(a, w, two(rank + 1)) }
    return a
  }
  function join(a, w, b) {
    if (w === '^^') return { s: `(${a.s} != ${b.s})`, t: 'bool' }
    if ('&& || < > <= >='.split(' ').includes(w)) return { s: `(${a.s} ${w} ${b.s})`, t: 'bool' }
    if (w === '==' || w === '!=') return { s: wide(a.t) ? `${w === '==' ? 'all' : 'any'}(${a.s} ${w} ${b.s})` : `(${a.s} ${w} ${b.s})`, t: 'bool' }
    const mat = [a.t, b.t].find(t => t.startsWith('mat')), vec = [a.t, b.t].find(wide)
    const t = mat ? (w === '*' && vec ? vec : mat) : vec ?? (a.t === 'int' && a.plain ? b.t : a.t)
    return { s: `(${a.s} ${w} ${w === '<<' || w === '>>' ? `u32(${b.s})` : b.s})`, t }
  }
  function value() {
    const c = two(0)
    if (!may('?')) return c
    const a = value(); take(':'); const b = value()
    return { s: `select(${b.s}, ${a.s}, ${c.s})`, t: a.t }
  }

  function told(end) {                                             // (a thing said, without its ;)
    const from = i
    skip()
    if (all[i] in TYPES && !['(', '['].includes(all[i + 1]) || (all[i] in TYPES && all[i + 1] === '[' && all[i + 3] !== '(' && all[i + 2] !== ']')) return names(all[i++], from !== i - 1 && all.slice(from, i).includes('const')).join(' ')
    if (is('++') || is('--')) { const w = all[i++], e = after(); return `${e.s}${w}` + end }
    const to = after()
    if (is('++') || is('--')) return `${to.s}${all[i++]}` + end
    if (/^([+\-*/%&|^]|<<|>>)?=$/.test(all[i] ?? '')) {
      const w = all[i++], e = value(), by = w === '=' ? { ...e, s: wide(to.t) ? spread(e, to.t) : conv(e, to.t) } : join(to, w.slice(0, -1), e)
      if (to.only?.length > 1) { const v = `x${spare++}_`; return `{ let ${v} = ${wide(by.t) ? by.s : spread(by, to.t)}; ${[...to.only].map((c, k) => `${to.of}.${c} = ${v}.${'xyzw'[k]};`).join(' ')} }` }
      return `${to.s} = ${by.s}` + end
    }
    return (/^\w+\(/.test(to.s) && known.size && [...known.values()].flat().some(f => to.s.startsWith(f.as + '(')) ? to.s : `_ = ${to.s}`) + end
  }
  function names(t, fixed, top = false) {
    const list = [], base = many()
    do {
      const n = all[i++], own = many() ?? base
      let e = null
      if (may('=')) {
        if (own !== null && is('{')) { take('{'); const a = []; do a.push(value()); while (may(',') && !is('}')); take('}'); e = { s: `array<${typed(t)}, ${a.length}>(${a.map(x => x.s).join(', ')})`, t: `${t}[${a.length}]` } }
        else e = value()
      }
      const full = own !== null ? e?.t ?? `${t}[${own}]` : t, as = `${n}_${top ? '' : spare++}`
      list.push(`${!top ? 'var' : full.includes('[') ? 'var<private>' : 'const'} ${as}: ${typed(full)}${e ? ` = ${wide(full) ? spread(e, full) : own === null ? conv(e, t) : e.s}` : ''};`)
      seen.at(-1).set(n, { s: as, t: full })
    } while (may(','))
    return list
  }
  function block() { seen.push(new Map()); const s = may('{') ? (() => { let s = ''; while (!may('}')) s += said() + '\n'; return s })() : said(); seen.pop(); return `{ ${s} }` }
  function said() {
    if (is('{')) return block()
    if (may(';')) return ''
    if (may('if')) { take('('); const c = value(); take(')'); const a = block(); return `if (${c.s}) ${a}${may('else') ? ` else ${is('if') ? said() : block()}` : ''}` }
    if (may('for')) {
      take('('); seen.push(new Map())
      const a = is(';') ? '' : told(';'); take(';'); const c = is(';') ? 'true' : value().s; take(';')
      const b = is(')') ? '' : told(';'); take(')')
      const s = block(); seen.pop()
      return `{ ${a} loop { if (!(${c})) { break; } ${s} continuing { ${b} } } }`
    }
    if (may('while')) { take('('); const c = value(); take(')'); return `while (${c.s}) ${block()}` }
    if (may('return')) { if (may(';')) return 'return;'; const e = value(); take(';'); return `return ${conv(e, gives)};` }
    if (may('break')) { take(';'); return 'break;' }
    if (may('continue')) { take(';'); return 'continue;' }
    if (may('discard')) { take(';'); return 'discard;' }
    const s = told(';'); take(';'); return s
  }
  let gives = 'void'
  while (i < all.length) {
    if (may(';')) continue
    if (may('precision')) { while (!may(';')) i++; continue }
    const fixed = is('const'); skip()
    const t = all[i++]
    if (!(t in TYPES)) throw Error(`${t} isn't known`)
    if (all[i + 1] !== '(') { out.push(...names(t, fixed, true)); take(';'); continue }
    const name = all[i++], takes = []
    take('(')
    while (!may(')')) {
      let back = false
      while (/^(const|in|out|inout|highp|mediump|lowp)$/.test(all[i])) { back ||= /out/.test(all[i]); i++ }
      const t = all[i++]
      if (t !== 'void') { const n = /^\w+$/.test(all[i]) ? all[i++] : `none${takes.length}`, k = many(); takes.push({ n, t: k === null ? t : `${t}[${k}]`, back }) }
      may(',')
    }
    const had = known.get(name) ?? [], hooked = /^(vertex|surface)Hook$/.test(name), old = had.find(f => f.takes.map(p => p.t).join() === takes.map(p => p.t).join())
    const f = old ?? { as: hooked ? name : `${name}_${had.length}`, takes, t }
    if (!old) known.set(name, [...had, f])
    if (may(';')) continue
    seen.push(new Map())
    gives = t
    let copies = ''
    for (const p of takes) { seen.at(-1).set(p.n, { s: p.back ? `(*${p.n}_)` : `${p.n}_`, t: p.t }); if (!p.back) copies += `var ${p.n}_ = ${p.n}_in; ` }
    out.push(`fn ${f.as}(${takes.map(p => p.back ? `${p.n}_: ptr<function, ${typed(p.t)}>` : `${p.n}_in: ${typed(p.t)}`).join(', ')})${t === 'void' ? '' : ` -> ${typed(t)}`} { ${copies}${block()} }`)
    seen.pop()
  }
  return { text: out.join('\n'), has: known.has(stage === 'VERTEX_STAGE' ? 'vertexHook' : 'surfaceHook') }
}
