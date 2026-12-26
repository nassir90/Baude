// A theme's scene drawn: scene/list.blood's passes, with WebGPU on a canvas behind the page's own. It knows nothing of scenes: what a command is
// stands there, and desktop/native/scene.m does the same with Metal on a Mac.
import { hook } from './hook.js'

const decoder = new TextDecoder(), STEP = 256
const COMMON = `diagnostic(off, derivative_uniformity);
struct Frame { view: mat4x4f, viewProj: mat4x4f, proj: mat4x4f, lightVP: mat4x4f,
  camPos: vec4f, camRight: vec4f, camUp: vec4f, light: vec4f, sun: vec4f, sky: vec4f, ground: vec4f, zenith: vec4f, horizon: vec4f, envGround: vec4f, fog: vec4f, size: vec4f, lamps: vec4f,
  lampAt: array<vec4f, 8>, lampIn: array<vec4f, 8> }
struct Object { model: mat4x4f, params: vec4f, base: vec4f, emissive: vec4f, metal: vec4f, how: vec4f }
@group(0) @binding(0) var<uniform> F: Frame;
@group(0) @binding(1) var<uniform> O: Object;
struct Out { @builtin(position) at: vec4f, @location(0) world: vec3f, @location(1) normal: vec3f, @location(2) uv: vec2f, @location(3) color: vec4f, @location(4) custom: vec4f, @location(5) shadow: vec4f }
struct Vertex { position: vec3f, normal: vec3f, local: vec3f, uv: vec2f, color: vec4f, custom: vec4f }
struct Surface { albedo: vec3f, alpha: f32, metallic: f32, roughness: f32, normal: vec3f, emissive: vec3f, occlusion: f32 }
struct Frag { position: vec3f, normal: vec3f, uv: vec2f, color: vec4f, custom: vec4f, view: vec3f, screen: vec2f }
fn hash11(a: f32) -> f32 { var p = fract(a * .1031); p *= p + 33.33; p *= p + p; return fract(p); }
fn hash21(p: vec2f) -> f32 { var p3 = fract(vec3f(p.xyx) * .1031); p3 += dot(p3, p3.yzx + 33.33); return fract((p3.x + p3.y) * p3.z); }
fn srgbToLinear(c: vec3f) -> vec3f { return pow(c, vec3f(2.2)); }
`
const CORNERS = (own, shadow) => `${COMMON}${own.text}
struct In { @location(0) pos: vec3f, @location(1) normal: vec3f, @location(2) uv: vec2f, @location(3) color: vec4f, @location(4) custom: vec4f,
  @location(5) i0: vec4f, @location(6) i1: vec4f, @location(7) i2: vec4f, @location(8) i3: vec4f, @location(9) iCustom: vec4f }
@vertex fn corners(in: In) -> Out {
  let m = O.model * mat4x4f(in.i0, in.i1, in.i2, in.i3);
  var v: Vertex;
  v.position = (m * vec4f(in.pos, 1.0)).xyz;
  v.normal = normalize(mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz) * in.normal);
  v.local = in.pos; v.uv = in.uv; v.color = in.color; v.custom = in.custom + in.iCustom;
  ${own.has ? 'vertexHook(&v);' : ''}
  var o: Out;
  o.world = v.position; o.normal = v.normal; o.uv = v.uv; o.color = v.color; o.custom = v.custom;
  ${shadow ? 'o.at = F.lightVP * vec4f(v.position, 1.0);' : 'o.shadow = F.lightVP * vec4f(v.position + v.normal * 0.02, 1.0); o.at = F.viewProj * vec4f(v.position, 1.0);'}
  // (depth here goes from 0 to 1)
  o.at.z = (o.at.z + o.at.w) * 0.5;
  return o;
}`
const PIXELS = (own, shadow) => `${COMMON}
${(shadow ? [0] : [0, 1, 2, 3, 4]).map(k => `@group(1) @binding(${k * 2}) var t${k}: texture_2d<f32>; @group(1) @binding(${k * 2 + 1}) var s${k}: sampler;`).join('\n')}
${shadow ? '' : '@group(1) @binding(10) var map: texture_depth_2d; @group(1) @binding(11) var near: sampler_comparison;'}
var<private> fragCoord: vec4f;
fn sceneColor(at: vec2f) -> vec3f { ${shadow ? 'return vec3f(0.0);' : 'let p = clamp(at, vec2f(0.001), vec2f(0.999)); return textureSampleLevel(t4, s4, vec2f(p.x, 1.0 - p.y), 0.0).rgb;'} }
${own.text}
${shadow ? `@fragment fn pixels(in: Out, @builtin(front_facing) front: bool) {
  fragCoord = vec4f(in.at.x, F.size.y - in.at.y, in.at.zw);
  var a = O.base.a * textureSample(t0, s0, in.uv).a * in.color.a;
  ${own.has ? `var s: Surface; s.albedo = vec3f(1.0); s.alpha = a; s.roughness = 1.0; s.normal = normalize(in.normal); s.occlusion = 1.0;
  surfaceHook(&s, Frag(in.world, s.normal, in.uv, in.color, in.custom, normalize(F.camPos.xyz - in.world), fragCoord.xy / F.size.xy));
  a = s.alpha;` : ''}
  if (a < O.emissive.w) { discard; }
}` : `fn perturb(n: vec3f, p: vec3f, uv: vec2f, m: vec3f) -> vec3f {
  let dp1 = dpdx(p); let dp2 = -dpdy(p); let du1 = dpdx(uv); let du2 = -dpdy(uv);
  let a = cross(dp2, n); let b = cross(n, dp1);
  let t = a * du1.x + b * du2.x; let u = a * du1.y + b * du2.y;
  let most = inverseSqrt(max(dot(t, t), dot(u, u)) + 1e-12);
  return normalize(mat3x3f(t * most, u * most, n) * m);
}
const AROUND = array<vec2f, 12>(vec2f(-0.326,-0.406), vec2f(-0.840,-0.074), vec2f(-0.696,0.457), vec2f(-0.203,0.621), vec2f(0.962,-0.195), vec2f(0.473,-0.480),
  vec2f(0.519,0.767), vec2f(0.185,-0.893), vec2f(0.507,0.064), vec2f(0.896,0.412), vec2f(-0.322,-0.933), vec2f(-0.792,-0.598));
fn shadowAt(sp: vec4f) -> f32 {
  var c = sp.xyz / sp.w * 0.5 + 0.5;
  if (c.x <= 0.0 || c.x >= 1.0 || c.y <= 0.0 || c.y >= 1.0 || c.z >= 1.0) { return 1.0; }
  c.y = 1.0 - c.y; c.z -= 0.0015;
  let a = hash21(fragCoord.xy) * 6.2831; let r = mat2x2f(cos(a), sin(a), -sin(a), cos(a));
  var k = AROUND; var s = 0.0;
  for (var i = 0; i < 12; i++) { s += textureSampleCompareLevel(map, near, c.xy + r * k[i] * F.size.zw * 2.2, c.z); }
  return s / 12.0;
}
fn envAt(d: vec3f, rough: f32) -> vec3f {
  let up = mix(F.horizon.xyz, F.zenith.xyz, pow(clamp(d.y, 0.0, 1.0), mix(0.45, 1.0, rough)));
  let down = mix(F.horizon.xyz, F.envGround.xyz, 1.0 - smoothstep(-0.4, 0.0, d.y));
  return select(down, up, d.y >= 0.0) * F.envGround.w;
}
fn lit(L: vec3f, radiance: vec3f, N: vec3f, V: vec3f, albedo: vec3f, metallic: f32, a: f32, F0: vec3f) -> vec3f {
  let nl = max(dot(N, L), 0.0);
  if (nl <= 0.0) { return vec3f(0.0); }
  let H = normalize(L + V); let nv = max(dot(N, V), 1e-3); let nh = max(dot(N, H), 0.0); let vh = max(dot(V, H), 0.0);
  let fr = F0 + (1.0 - F0) * pow(max(1.0 - vh, 0.0), 5.0);
  let a2 = a * a; let d = nh * nh * (a2 - 1.0) + 1.0; let k = a * 0.5;
  let spec = a2 / (3.14159 * d * d) * 0.25 / ((nv * (1.0 - k) + k) * (nl * (1.0 - k) + k)) * fr;
  return ((1.0 - fr) * (1.0 - metallic) * albedo / 3.14159 + spec) * radiance * nl;
}
@fragment fn pixels(in: Out, @builtin(front_facing) front: bool) -> @location(0) vec4f {
  fragCoord = vec4f(in.at.x, F.size.y - in.at.y, in.at.zw);
  let base = O.base * textureSample(t0, s0, in.uv) * in.color;
  let mr = textureSample(t1, s1, in.uv);
  var s: Surface;
  s.albedo = base.rgb; s.alpha = base.a; s.metallic = O.metal.x * mr.b; s.roughness = O.metal.y * mr.g;
  var n = normalize(in.normal) * select(-1.0, 1.0, front);
  let bumped = (textureSample(t2, s2, in.uv).xyz * 2.0 - 1.0) * vec3f(O.metal.zz, 1.0);
  let pushed = perturb(n, in.world, in.uv, normalize(bumped));
  if (O.metal.w > 0.5) { n = pushed; }
  s.normal = n; s.emissive = O.emissive.xyz * textureSample(t3, s3, in.uv).rgb; s.occlusion = 1.0;
  let V = normalize(F.camPos.xyz - in.world);
  ${own.has ? 'surfaceHook(&s, Frag(in.world, n, in.uv, in.color, in.custom, V, fragCoord.xy / F.size.xy));' : ''}
  if (s.alpha < O.emissive.w) { discard; }
  var col = s.albedo + s.emissive;
  if (O.how.x <= 0.5) {
    let N = normalize(s.normal); let a = max(s.roughness * s.roughness, 0.003); let F0 = mix(vec3f(0.04), s.albedo, s.metallic);
    var sh = 1.0; if (F.light.w > 0.5) { sh = shadowAt(in.shadow); }
    col = lit(F.light.xyz, F.sun.xyz * sh, N, V, s.albedo, s.metallic, a, F0);
    for (var i = 0; i < 8 && f32(i) < F.lamps.x; i++) {
      let d = F.lampAt[i].xyz - in.world; let dist = length(d);
      let fall = pow(clamp(1.0 - pow(dist / F.lampAt[i].w, 4.0), 0.0, 1.0), 2.0) / (dist * dist + 1.0);
      col += lit(d / dist, F.lampIn[i].rgb * fall, N, V, s.albedo, s.metallic, a, F0);
    }
    let hemi = mix(F.ground.xyz, F.sky.xyz, N.y * 0.5 + 0.5);
    let Fr = F0 + (max(vec3f(1.0 - s.roughness), F0) - F0) * pow(max(1.0 - max(dot(N, V), 1e-3), 0.0), 5.0);
    let around = (hemi + envAt(N, 1.0)) * s.albedo * (1.0 - s.metallic) * (1.0 - Fr);
    col += (around + envAt(reflect(-V, N), s.roughness) * Fr) * s.occlusion + s.emissive;
  }
  if (O.how.y > 0.5) { let d = length(F.camPos.xyz - in.world); col = mix(col, F.fog.xyz, clamp(1.0 - exp(-F.fog.w * F.fog.w * d * d), 0.0, 1.0)); }
  // (what's no number, or without end, is black, not spread by the light that spills)
  if (!all(abs(col) < vec3f(1e6))) { col = vec3f(0.0); }
  return vec4f(col * s.alpha, s.alpha);
}`}`

// Passes over all of a picture.
const OVER = `struct Q { @builtin(position) at: vec4f, @location(0) uv: vec2f }
struct P { a: vec4f, b: vec4f, rects: array<vec4f, 8>, rounds: array<vec4f, 8> }
@group(0) @binding(0) var<uniform> p: P;
@group(1) @binding(0) var s: sampler; @group(1) @binding(1) var t: texture_2d<f32>; @group(1) @binding(2) var bloom: texture_2d<f32>; @group(1) @binding(3) var blur: texture_2d<f32>;
@vertex fn corners(@builtin(vertex_index) i: u32) -> Q { let c = vec2f(select(-1.0, 3.0, i == 1), select(-1.0, 3.0, i == 2)); return Q(vec4f(c, 0.0, 1.0), vec2f(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5)); }
fn dot_at(at: vec2f) -> vec3f { return textureSampleLevel(t, s, at, 0.0).rgb; }
@fragment fn plain(q: Q) -> @location(0) vec4f { return textureSampleLevel(t, s, q.uv, 0.0); }
@fragment fn bright(q: Q) -> @location(0) vec4f {
  let d = p.a.xy; let c = (dot_at(q.uv - d) + dot_at(q.uv + vec2f(d.x, -d.y)) + dot_at(q.uv + vec2f(-d.x, d.y)) + dot_at(q.uv + d)) * 0.125 + dot_at(q.uv) * 0.5;
  let br = max(c.r, max(c.g, c.b)); let knee = p.a.z * 0.5; var soft = clamp(br - p.a.z + knee, 0.0, 2.0 * knee);
  soft = soft * soft / (4.0 * knee + 1e-4);
  return vec4f(c * max(soft, br - p.a.z) / max(br, 1e-4), 1.0);
}
@fragment fn down(q: Q) -> @location(0) vec4f {
  let d = p.a.xy; var c = dot_at(q.uv) * 0.125;
  for (var y = -1.0; y < 2.0; y += 2.0) { for (var x = -1.0; x < 2.0; x += 2.0) {
    c += dot_at(q.uv + d * vec2f(x, y)) * 0.125 + dot_at(q.uv + d * vec2f(x, y) * 2.0) * 0.03125 + dot_at(q.uv + d * select(vec2f(0.0, x * 2.0), vec2f(x * 2.0, 0.0), y < 0.0)) * 0.0625;
  } }
  return vec4f(c, 1.0);
}
@fragment fn up(q: Q) -> @location(0) vec4f {
  let d = p.a.xy * p.a.z; var c = vec3f(0.0);
  for (var y = -1.0; y < 2.0; y += 1.0) { for (var x = -1.0; x < 2.0; x += 1.0) { c += dot_at(q.uv + d * vec2f(x, y)) * (2.0 - abs(x)) * (2.0 - abs(y)); } }
  return vec4f(c / 16.0, 1.0);
}
fn frosted(at: vec2f) -> f32 {
  var k = 0.0;
  for (var i = 0; i < 8 && f32(i) < p.b.x; i++) {
    let r = p.rects[i]; let round = p.rounds[i].x; let q = abs(at - (r.xy + r.zw) * 0.5) - (r.zw - r.xy) * 0.5 + round;
    k = max(k, clamp(0.5 - (length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - round), 0.0, 1.0));
  }
  return k;
}
fn aces(c: vec3f) -> vec3f {
  let x = mat3x3f(0.59719, 0.07600, 0.02840, 0.35458, 0.90834, 0.13383, 0.04823, 0.01566, 0.83777) * c;
  return clamp(mat3x3f(1.60475, -0.10208, -0.00327, -0.53108, 1.10813, -0.07276, -0.07367, -0.00605, 1.07602) * ((x * (x + 0.0245786) - 0.000090537) / (x * (0.983729 * x + 0.4329510) + 0.238081)), vec3f(0.0), vec3f(1.0));
}
@fragment fn last(q: Q) -> @location(0) vec4f {
  let spill = textureSampleLevel(bloom, s, q.uv, 0.0).rgb * p.a.z; var c = dot_at(q.uv) + spill;
  c = mix(c, textureSampleLevel(blur, s, q.uv, 0.0).rgb + spill * 0.6, frosted(q.at.xy));
  c = pow(aces(c * p.a.w / 0.6), vec3f(1.0 / 2.2));
  return vec4f(c + (fract(sin(dot(q.at.xy, vec2f(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0, 1.0);
}`

export class Player {
  static async on(canvas) {
    const card = await navigator.gpu?.requestAdapter({ powerPreference: 'low-power' })
    if (!card) throw Error('no WebGPU here')
    const p = new Player(), d = p.device = await card.requestDevice()
    p.canvas = canvas; p.byHand = !!(card.info?.isFallbackAdapter ?? card.isFallbackAdapter)
    d.addEventListener('uncapturederror', e => { p.wrong ??= e.error.message })
    p.format = navigator.gpu.getPreferredCanvasFormat()
    p.paper = canvas.getContext('webgpu'); p.paper.configure({ device: d, format: p.format, alphaMode: 'opaque' })
    p.things = new Map(); p.files = new Map(); p.fonts = new Map(); p.binds = new Map(); p.room = 0
    // (1: repeats, 2: smaller copies of itself)
    p.samplers = [0, 1, 2, 3].map(k => d.createSampler({ minFilter: 'linear', magFilter: 'linear', mipmapFilter: k & 2 ? 'linear' : 'nearest', addressModeU: k & 1 ? 'repeat' : 'clamp-to-edge', addressModeV: k & 1 ? 'repeat' : 'clamp-to-edge', maxAnisotropy: k & 2 ? 8 : 1 }))
    p.nearer = d.createSampler({ minFilter: 'linear', magFilter: 'linear', compare: 'less-equal' })
    const seen = GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, at = GPUShaderStage.FRAGMENT, own = k => ({ binding: k, visibility: seen, buffer: { hasDynamicOffset: true } })
    const pictures = n => Array.from({ length: n }, (_, k) => [{ binding: k * 2, visibility: at, texture: {} }, { binding: k * 2 + 1, visibility: at, sampler: {} }]).flat()
    p.numbers = [d.createBindGroupLayout({ entries: [own(0), own(1)] }), d.createBindGroupLayout({ entries: [own(0)] })]
    p.surface = d.createBindGroupLayout({ entries: [...pictures(5), { binding: 10, visibility: at, texture: { sampleType: 'depth' } }, { binding: 11, visibility: at, sampler: { type: 'comparison' } }] })
    p.shadow = d.createBindGroupLayout({ entries: pictures(1) })
    p.wide = d.createBindGroupLayout({ entries: [{ binding: 0, visibility: at, sampler: {} }, ...[1, 2, 3].map(k => ({ binding: k, visibility: at, texture: {} }))] })
    p.over = d.createShaderModule({ code: OVER })
    p.smaller = new Map()
    return p
  }
  end() { this.device.destroy() }
  whole(layouts) { return this.device.createPipelineLayout({ bindGroupLayouts: layouts }) }

  // `from`: a picture, or four bytes of one colour.
  texture(from, repeats, colours, smaller, over = false) {
    const { device } = this, one = from instanceof Uint8Array, w = one ? 1 : from.width, h = one ? 1 : from.height, format = colours ? 'rgba8unorm-srgb' : 'rgba8unorm'
    const levels = smaller ? 1 + Math.floor(Math.log2(Math.max(w, h))) : 1
    const t = device.createTexture({ size: [w, h], format, mipLevelCount: levels, usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT })
    if (one) device.queue.writeTexture({ texture: t }, from, { bytesPerRow: 4 }, [1, 1])
    else device.queue.copyExternalImageToTexture({ source: from }, { texture: t, premultipliedAlpha: over }, [w, h])
    if (levels > 1) {
      if (!this.smaller.has(format)) this.smaller.set(format, this.device.createRenderPipeline({ layout: this.whole([this.numbers[1], this.wide]), vertex: { module: this.over }, fragment: { module: this.over, entryPoint: 'plain', targets: [{ format }] } }))
      const e = device.createCommandEncoder(), none = device.createBuffer({ size: 288, usage: GPUBufferUsage.UNIFORM }), numbers = device.createBindGroup({ layout: this.numbers[1], entries: [{ binding: 0, resource: { buffer: none, size: 288 } }] })
      for (let k = 1; k < levels; k++) {
        const was = t.createView({ baseMipLevel: k - 1, mipLevelCount: 1 }), r = e.beginRenderPass({ colorAttachments: [{ view: t.createView({ baseMipLevel: k, mipLevelCount: 1 }), loadOp: 'clear', storeOp: 'store' }] })
        r.setPipeline(this.smaller.get(format)); r.setBindGroup(0, numbers, [0]); r.setBindGroup(1, device.createBindGroup({ layout: this.wide, entries: [{ binding: 0, resource: this.samplers[0] }, ...[1, 2, 3].map(b => ({ binding: b, resource: was }))] })); r.draw(3); r.end()
      }
      device.queue.submit([e.finish()])
    }
    return { texture: t, view: t.createView(), sampler: this.samplers[(repeats ? 1 : 0) | (smaller ? 2 : 0)] }
  }

  async face(file) {
    if (!file || !this.files.has(file)) return ''
    if (!this.fonts.has(file)) {
      const f = new FontFace(`Tag ${this.fonts.size + 1}`, this.files.get(file))
      this.fonts.set(file, f.load().then(() => { document.fonts.add(f); return `'${f.family.replace(/'/g, '')}',` }, () => ''))
    }
    return this.fonts.get(file)
  }

  buffer(id, bytes, usage) {
    const b = this.device.createBuffer({ size: Math.ceil(bytes.length / 4) * 4, usage: usage | GPUBufferUsage.COPY_DST, mappedAtCreation: true })
    new Uint8Array(b.getMappedRange()).set(bytes); b.unmap()
    this.things.set(id, { buffer: b })
  }
  need(id) { const t = this.things.get(id); if (!t) throw Error(`nothing numbered ${id}`); return t }
  // The pictures a thing's drawn with, bound together: made once for each lot.
  bound(layout, ids) {
    const key = `${layout === this.wide ? 'w' : layout === this.shadow ? 's' : ''}${ids}`
    let b = this.binds.get(key)
    if (!b) {
      const of = ids.map(id => this.need(id))
      const entries = layout === this.wide ? [{ binding: 0, resource: this.samplers[0] }, ...[0, 1, 2].map(k => ({ binding: k + 1, resource: (of[k] ?? of[0]).view }))]
        : of.flatMap((t, k) => [{ binding: k * 2, resource: t.view }, { binding: k * 2 + 1, resource: k === 5 ? this.nearer : t.sampler ?? this.samplers[0] }])
      this.binds.set(key, b = this.device.createBindGroup({ layout, entries }))
    }
    return b
  }

  shader(id, shadow, text) {
    const none = { text: '', has: false }
    let a = none, b = none
    // (what can't be said in WGSL leaves the thing plain, not the scene empty)
    if (text) try { a = hook(text, 'VERTEX_STAGE', shadow); b = hook(text, 'FRAGMENT_STAGE', shadow) } catch (e) { a = b = none; console.warn("baude: a theme's hook isn't drawn:", e.message) }
    this.things.set(id, { corners: this.device.createShaderModule({ code: CORNERS(a, shadow) }), pixels: this.device.createShaderModule({ code: PIXELS(b, shadow) }), shadow })
  }

  pipeline(id, shader, name, into, samples, how, corners) {
    const FORMAT = { 1: 'rgba16float', 3: this.format }, s = shader ? this.need(shader) : null
    const kind = (k, n, whole) => k === 5126 ? (n === 1 ? 'float32' : `float32x${n}`) : `${whole ? { 5120: 'snorm8', 5121: 'unorm8', 5122: 'snorm16', 5123: 'unorm16' }[k] : { 5120: 'sint8', 5121: 'uint8', 5122: 'sint16', 5123: 'uint16' }[k]}x${n > 2 ? 4 : 2}`
    const buffers = corners.map(c => ({ arrayStride: c.step, attributes: [{ shaderLocation: c.place, offset: 0, format: kind(c.kind, c.size, c.whole) }] }))
    if (buffers.length) buffers.push({ arrayStride: 80, stepMode: 'instance', attributes: [0, 1, 2, 3, 4].map(k => ({ shaderLocation: 5 + k, offset: k * 16, format: 'float32x4' })) })
    const one = { srcFactor: 'one', dstFactor: how & 8 ? 'one' : 'one-minus-src-alpha' }
    this.things.set(id, { shadow: s?.shadow, by: this.device.createRenderPipeline({
      layout: this.whole(s ? [this.numbers[0], s.shadow ? this.shadow : this.surface] : [this.numbers[1], this.wide]),
      vertex: { module: s?.corners ?? this.over, entryPoint: 'corners', buffers },
      fragment: { module: s?.pixels ?? this.over, entryPoint: s ? 'pixels' : name, targets: into ? [{ format: FORMAT[into], ...(how & 24 ? { blend: { color: one, alpha: one } } : {}) }] : [] },
      primitive: { topology: 'triangle-list', frontFace: 'ccw', cullMode: how & 4 ? 'back' : 'none' },
      ...(how & 3 ? { depthStencil: { format: 'depth32float', depthCompare: how & 1 ? 'less-equal' : 'always', depthWriteEnabled: !!(how & 2), ...(how & 32 ? { depthBias: 3, depthBiasSlopeScale: 1.5 } : {}) } } : {}),
      multisample: { count: Math.max(samples, 1) }
    }) })
  }

  // Everything told, in order; gives back whether a frame came of it.
  async run(list) {
    const { device } = this, all = new DataView(list.buffer, list.byteOffset, list.byteLength)
    let i = 0, whole = false, todo = [], numbers = []
    const u = () => { const v = all.getUint32(i, true); i += 4; return v }, f = () => { const v = all.getFloat32(i, true); i += 4; return v }
    const bytes = n => { if (i + n > list.length) throw Error('cut short'); const b = list.subarray(i, i + n); i += n; return b }, words = () => decoder.decode(bytes(u())), many = n => Array.from({ length: n }, u)
    // (each lot of numbers has a place of its own in the frame's one buffer)
    const block = () => { const at = numbers.length; numbers.push(bytes(u() * 4)); return at }
    let places = []
    const { VERTEX, INDEX } = GPUBufferUsage
    while (i < list.length) {
      const op = list[i++]
      if (op === 1) { const name = words(), n = u(); if (n !== 0xffffffff) this.files.set(name, bytes(n).slice()) }
      else if (op === 2) {
        const id = u(), widen = u(), d = this.files.get(words()), from = u(), n = u()
        if (!d || from + n > d.length) throw Error("a model's too short")
        const b = d.subarray(from, from + n)
        this.buffer(id, widen ? new Uint8Array(Uint16Array.from(b).buffer) : b, VERTEX | INDEX)
      } else if (op === 3) { const id = u(); this.buffer(id, bytes(u() * 4), VERTEX) }
      else if (op === 4) {
        const id = u(), d = this.files.get(words()), from = u(), n = u(), bits = u()
        let im = null
        try { im = await createImageBitmap(new Blob([n ? d.subarray(from, from + n) : d]), { premultiplyAlpha: 'none', colorSpaceConversion: 'none' }) } catch {}
        this.things.set(id, im ? this.texture(im, bits & 1, bits & 2, bits & 4) : this.texture(new Uint8Array([255, 255, 255, 255]), true, false, false))
        im?.close()
      } else if (op === 5) this.things.set(u(), this.texture(new Uint8Array(many(4)), true, false, false))
      else if (op === 6) { const id = u(), text = words(), how = words(), font = await this.face(words()); this.things.set(id, this.texture(tag(text, JSON.parse(how), font), false, true, true, true)) }
      else if (op === 7) {
        const id = u(), w = u(), h = u(), samples = Math.max(u(), 1), t = device.createTexture({ size: [w, h], sampleCount: samples, format: u() === 1 ? 'rgba16float' : 'depth32float', usage: GPUTextureUsage.RENDER_ATTACHMENT | (samples > 1 ? 0 : GPUTextureUsage.TEXTURE_BINDING) })
        this.things.set(id, { texture: t, view: t.createView() })
      } else if (op === 8) { const id = u(), shadow = u(); this.shader(id, !!shadow, words()) }
      else if (op === 9) {
        const id = u(), shader = u(), name = words(), into = u(), samples = u(), how = u()
        this.pipeline(id, shader, name, into, samples, how, Array.from({ length: u() }, () => ({ place: u(), size: u(), kind: u(), whole: u(), step: u() })))
      } else if (op === 10) { const t = this.things.get(u()); if (t) { t.texture?.destroy(); t.buffer?.destroy(); for (const [k, v] of this.things) if (v === t) this.things.delete(k); this.binds.clear() } }
      else if (op === 20) { const w = u(), h = u(); if (this.canvas.width !== w) this.canvas.width = w; if (this.canvas.height !== h) this.canvas.height = h }
      else if (op === 21) {
        const [into, smoothed, depth, how] = many(4), [r, g, b] = [f(), f(), f()]
        todo.push(e => {
          const to = into === 0xffffffff ? this.paper.getCurrentTexture().createView() : into ? this.need(into).view : null
          return e.beginRenderPass({
            colorAttachments: to ? [{ view: to, loadOp: how & 8 ? 'load' : 'clear', clearValue: [r, g, b, 1], ...(smoothed ? { resolveTarget: this.need(smoothed).view, storeOp: how & 4 ? 'store' : 'discard' } : { storeOp: 'store' }) }] : [],
            ...(depth ? { depthStencilAttachment: { view: this.need(depth).view, depthClearValue: 1, depthLoadOp: how & 2 ? 'clear' : 'load', depthStoreOp: how & 4 ? 'store' : 'discard' } } : {})
          })
        })
      } else if (op === 22) { const at = block(); todo.push((e, r) => { this.frame = places[at]; return r }) }
      else if (op === 23) {
        const id = u(), at = block(), pics = many(u()), corners = Array.from({ length: 6 }, () => [u(), u()]), [order, wide, from, count, copies] = many(5)
        todo.push((e, r) => {
          const p = this.need(id)
          r.setPipeline(p.by); r.setBindGroup(0, this.both, [this.frame, places[at]]); r.setBindGroup(1, this.bound(p.shadow ? this.shadow : this.surface, pics))
          corners.forEach(([b, from], k) => r.setVertexBuffer(k, this.need(b).buffer, from))
          if (order) { r.setIndexBuffer(this.need(order).buffer, wide === 4 ? 'uint32' : 'uint16'); r.drawIndexed(count, copies, from / wide) } else r.draw(count, copies)
          return r
        })
      } else if (op === 24) { const id = u(), at = block(), pics = many(u()); todo.push((e, r) => { r.setPipeline(this.need(id).by); r.setBindGroup(0, this.alone, [places[at]]); r.setBindGroup(1, this.bound(this.wide, pics)); r.draw(3); return r }) }
      else if (op === 25) todo.push((e, r) => { r.end(); return null })
      else if (op === 26) {
        let size = 0
        places = numbers.map(n => { const at = size; size += Math.ceil(n.length / STEP) * STEP; return at })
        if (size > this.room) {
          this.room = size * 2; this.store?.destroy()
          this.store = device.createBuffer({ size: this.room + 1024, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST })
          const part = (binding, size) => ({ binding, resource: { buffer: this.store, size } })
          this.both = device.createBindGroup({ layout: this.numbers[0], entries: [part(0, 720), part(1, 144)] })
          this.alone = device.createBindGroup({ layout: this.numbers[1], entries: [part(0, 288)] })
        }
        const put = new Uint8Array(size)
        numbers.forEach((n, k) => put.set(n, places[k]))
        device.queue.writeBuffer(this.store, 0, put)
        const e = device.createCommandEncoder()
        let r = null
        for (const t of todo) r = t(e, r)
        device.queue.submit([e.finish()])
        todo = []; numbers = []; whole = true
      } else throw Error(`command ${op}?`)
    }
    if (whole) await device.queue.onSubmittedWorkDone()
    if (this.wrong) throw Error(this.wrong)
    return whole
  }
}

const argb = (s, or) => {
  const v = typeof s === 'string' ? s.replace('#', '') : ''
  if (!/^([0-9a-f]{6}|[0-9a-f]{8})$/i.test(v)) return or
  const n = k => parseInt(v.slice(v.length - 6 + k, v.length - 4 + k), 16)
  return [n(0), n(2), n(4), v.length === 8 ? parseInt(v.slice(0, 2), 16) / 255 : 1]
}
const css = ([r, g, b, a], by = 1) => `rgba(${r},${g},${b},${a * by})`

// A tag: paper round at its corners, a hole for its string, the name as large as fits, light behind it where the theme says.
function tag(text, d, font) {
  const whole = (k, or, lo, hi) => typeof d[k] === 'number' ? Math.max(lo, Math.min(hi, Math.floor(d[k]))) : or
  const w = whole('width', 320, 1, 4096), h = whole('height', 96, 1, 4096), most = whole('lines', 1, 1, 3), hole = d.hole !== 'none'
  const c = Object.assign(document.createElement('canvas'), { width: w, height: h }), ink = c.getContext('2d')
  ink.fillStyle = css(argb(d.paper, [247, 242, 227, 1])); ink.beginPath(); ink.roundRect(0, 0, w, h, Math.min(h * 0.19, w / 2)); ink.fill()
  if (hole) { ink.fillStyle = css(argb(d.hole, [201, 185, 143, 1])); ink.beginPath(); ink.arc(h * 0.23, h / 2, h * 0.075, 0, 7); ink.fill() }
  const left = hole ? h * 0.44 : h * 0.15, room = w - left - h * 0.15, broad = s => ink.measureText(s).width
  let size = h * 0.5 / Math.min(most, 2) * (most > 1 ? 1.25 : 1), all
  for (;; size--) {
    ink.font = `${font ? '' : '600 '}${size}px ${font}system-ui,sans-serif`
    all = []
    if (most === 1) all.push(text)
    else for (const word of text.split(/\s+/).filter(Boolean)) {
      if (all.length && broad(`${all.at(-1)} ${word}`) <= room) { all.push(`${all.pop()} ${word}`); continue }
      let one = ''
      for (const ch of word) { if (one && broad(one + ch) > room) { all.push(one); one = '' } one += ch }
      all.push(one)
    }
    if (!all.length) all.push('')
    let fits = all.length <= most
    all.length = Math.min(all.length, most)
    if (!fits || broad(all.at(-1)) > room) {
      fits = false
      let s = [...all.pop()]
      while (s.length && broad(s.join('') + '…') > room) s.pop()
      all.push(s.join('').trimEnd() + '…')
    }
    if (fits || size <= h * 0.16) break
  }
  const m = ink.measureText('x'), up = m.fontBoundingBoxAscent, tall = up + m.fontBoundingBoxDescent, y = (h - tall * all.length) / 2
  const paint = (dx, dy, how) => { ink.fillStyle = how; all.forEach((s, k) => ink.fillText(s, left + (d.align === 'center' ? (room - broad(s)) / 2 : 0) + dx, y + dy + up + tall * k)) }
  if (typeof d.glow === 'string') {
    const soft = css(argb(d.glow, [255, 255, 255, 1]), 0.18), by = Math.max(h * 0.08 / most, 1)
    for (const [a, b] of [[-1, 0], [1, 0], [0, -1], [0, 1], [-0.7, -0.7], [0.7, 0.7], [-0.7, 0.7], [0.7, -0.7]]) paint(a * by, b * by + h * 0.012, soft)
  }
  paint(0, 0, css(argb(d.ink, [41, 28, 20, 1])))
  return c
}
