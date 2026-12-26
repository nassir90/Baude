// A theme's scene drawn with Metal: the passes scene/list.blood lists, on a queue of their own, into a surface the window then shows as any
// picture. It knows nothing of scenes; what each command is stands there.
#import "native.h"
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <IOSurface/IOSurface.h>
#import <CoreText/CoreText.h>
#import <ImageIO/ImageIO.h>
#import <Accelerate/Accelerate.h>
#import <os/lock.h>

enum { SURFACES = 3 };

typedef struct { const uint8_t *b; size_t n, i; bool bad; } Reader;
static uint32_t u32(Reader *r) { if (r->i + 4 > r->n) { r->bad = true; return 0; } uint32_t v; memcpy(&v, r->b + r->i, 4); r->i += 4; return v; }
static float f32(Reader *r) { uint32_t v = u32(r); float f; memcpy(&f, &v, 4); return f; }
static const uint8_t *bytes(Reader *r, size_t n) { if (n > r->n - r->i) { r->bad = true; return (const uint8_t *)""; } const uint8_t *p = r->b + r->i; r->i += n; return p; }
static NSString *words(Reader *r) { uint32_t n = u32(r); const uint8_t *p = bytes(r, n); return [[NSString alloc] initWithBytes:p length:r->bad ? 0 : n encoding:NSUTF8StringEncoding] ?: @""; }

#define MSL(...) #__VA_ARGS__ "\n"

// What every shader has: the blocks as scene/blocks.blood fills them, and the words a package's hooks are written in (GLSL's).
static const char *COMMON = "#include <metal_stdlib>\nusing namespace metal;\n" MSL(
    typedef float2 vec2; typedef float3 vec3; typedef float4 vec4; typedef int2 ivec2; typedef int3 ivec3; typedef int4 ivec4;
    typedef float2x2 mat2; typedef float3x3 mat3; typedef float4x4 mat4;
    struct Frame {
        float4x4 view; float4x4 viewProj; float4x4 proj; float4x4 lightVP;
        float4 camPos; float4 camRight; float4 camUp; float4 light; float4 sun; float4 sky; float4 ground;
        float4 zenith; float4 horizon; float4 envGround; float4 fog; float4 size; float4 lamps;
        float4 lampAt[8]; float4 lampIn[8];
    };
    struct Object { float4x4 model; float4 params; float4 base; float4 emissive; float4 metal; float4 how; };
    struct In {
        float3 pos [[attribute(0)]]; float3 normal [[attribute(1)]]; float2 uv [[attribute(2)]]; float4 color [[attribute(3)]]; float4 custom [[attribute(4)]];
        float4 i0 [[attribute(5)]]; float4 i1 [[attribute(6)]]; float4 i2 [[attribute(7)]]; float4 i3 [[attribute(8)]]; float4 iCustom [[attribute(9)]];
    };
    struct Out { float4 at [[position]]; float3 world; float3 normal; float2 uv; float4 color; float4 custom; float4 shadow; };
    struct Tex { texture2d<float> t; sampler s; };
    struct Vertex { vec3 position; vec3 normal; vec3 local; vec2 uv; vec4 color; vec4 custom; };
    struct Surface { vec3 albedo; float alpha; float metallic; float roughness; vec3 normal; vec3 emissive; float occlusion; };
    struct Frag { vec3 position; vec3 normal; vec2 uv; vec4 color; vec4 custom; vec3 view; vec2 screen; };
) "#define inversesqrt rsqrt\n#define dFdx dfdx\n#define dFdy(x) (-dfdy(x))\n#define discard discard_fragment()\n#define lowp\n#define mediump\n#define highp\n"
    "#define WORDS(F, O) uTime(F.camPos.w), uParams(O.params), uCamPos(F.camPos.xyz), uCamRight(F.camRight.xyz), uCamUp(F.camUp.xyz), "
    "uView(F.view), uViewProj(F.viewProj), uProj(F.proj), uViewport(F.size.xy), uLight(F.light.xyz)\n";
// (in both shaders' own struct: a hook's functions find the frame's numbers there by their names)
static const char *WORDS = MSL(
        float uTime; vec4 uParams; vec3 uCamPos; vec3 uCamRight; vec3 uCamUp; mat4 uView; mat4 uViewProj; mat4 uProj; vec2 uViewport; vec3 uLight;
        float hash11(float p) { p = fract(p * .1031); p *= p + 33.33; p *= p + p; return fract(p); }
        float hash21(vec2 p) { vec3 p3 = fract(vec3(p.xyx) * .1031); p3 += dot(p3, p3.yzx + 33.33); return fract((p3.x + p3.y) * p3.z); }
        vec3 srgbToLinear(vec3 c) { return pow(c, vec3(2.2)); }
        mat3 toMat3(mat4 m) { return mat3(m[0].xyz, m[1].xyz, m[2].xyz); }
        mat3 toMat3(vec3 a, vec3 b, vec3 c) { return mat3(a, b, c); }
        mat3 toMat3(float a, float b, float c, float d, float e, float f, float g, float h, float i) { return mat3(vec3(a, b, c), vec3(d, e, f), vec3(g, h, i)); }
        template <typename T> T mod(T x, T y) { return x - y * floor(x / y); }
        template <typename T, int N> metal::vec<T, N> mod(metal::vec<T, N> x, T y) { return x - y * floor(x / y); }
        template <typename T> T atan(T x) { return metal::atan(x); }
        template <typename T> T atan(T y, T x) { return metal::atan2(y, x); }
        vec4 texture(Tex t, vec2 at) { return t.t.sample(t.s, at); }
        vec4 textureLod(Tex t, vec2 at, float l) { return t.t.sample(t.s, at, level(l)); }
);

static const char *CORNERS_HEAD = "#define VERTEX_STAGE\n" MSL(struct Corner { Corner(constant Frame &F, constant Object &O) : WORDS(F, O) {});
static const char *CORNERS_TAIL = MSL(
        Out run(In in, constant Frame &F, constant Object &O) {
            mat4 m = O.model * mat4(in.i0, in.i1, in.i2, in.i3);
            Vertex v;
            v.position = (m * vec4(in.pos, 1.0)).xyz;
            v.normal = normalize(toMat3(m) * in.normal);
            v.local = in.pos; v.uv = in.uv; v.color = in.color; v.custom = in.custom + in.iCustom;)
    "\n#ifdef VERTEX_HOOK\nvertexHook(v);\n#endif\n" MSL(
            Out o;
            o.world = v.position; o.normal = v.normal; o.uv = v.uv; o.color = v.color; o.custom = v.custom;)
    "\n#ifdef SHADOW_PASS\no.shadow = vec4(0.0); o.at = F.lightVP * vec4(v.position, 1.0);\n"
    "#else\no.shadow = F.lightVP * vec4(v.position + v.normal * 0.02, 1.0); o.at = F.viewProj * vec4(v.position, 1.0);\n#endif\n" MSL(
            // (depth here goes from 0 to 1)
            o.at.z = (o.at.z + o.at.w) * 0.5;
            return o;
        }
    };
    vertex Out corners(In in [[stage_in]], constant Frame &F [[buffer(0)]], constant Object &O [[buffer(1)]]) { return Corner(F, O).run(in, F, O); }
);

static const char *PIXELS_HEAD = "#define FRAGMENT_STAGE\n" MSL(struct Pixel {
        Tex uBaseTex; Tex uMrTex; Tex uNormalTex; Tex uEmissiveTex; Tex uSceneColor; vec4 gl_FragCoord;
        Pixel(constant Frame &F, constant Object &O, Tex a, Tex b, Tex c, Tex d, Tex e, vec4 at) : WORDS(F, O), uBaseTex(a), uMrTex(b), uNormalTex(c), uEmissiveTex(d), uSceneColor(e), gl_FragCoord(at) {}
        vec3 sceneColor(vec2 at) { at = clamp(at, vec2(0.001), vec2(0.999)); return uSceneColor.t.sample(uSceneColor.s, vec2(at.x, 1.0 - at.y)).rgb; }
);
static const char *SURFACE_TAIL = MSL(
        vec3 perturb(vec3 n, vec3 p, vec2 uv, vec3 map) {
            vec3 dp1 = dfdx(p); vec3 dp2 = -dfdy(p);
            vec2 du1 = dfdx(uv); vec2 du2 = -dfdy(uv);
            vec3 dp2perp = cross(dp2, n); vec3 dp1perp = cross(n, dp1);
            vec3 t = dp2perp * du1.x + dp1perp * du2.x;
            vec3 b = dp2perp * du1.y + dp1perp * du2.y;
            float most = rsqrt(max(dot(t, t), dot(b, b)) + 1e-12);
            return normalize(mat3(t * most, b * most, n) * map);
        }
        float shadowAt(vec4 sp, depth2d<float> map, sampler near, vec2 texel) {
            vec3 c = sp.xyz / sp.w * 0.5 + 0.5;
            if (c.x <= 0.0 || c.x >= 1.0 || c.y <= 0.0 || c.y >= 1.0 || c.z >= 1.0) return 1.0;
            c.y = 1.0 - c.y;
            c.z -= 0.0015;
            float s = 0.0;
            float a = hash21(gl_FragCoord.xy) * 6.2831;
            mat2 r = mat2(vec2(cos(a), sin(a)), vec2(-sin(a), cos(a)));
            const vec2 k[12] = { vec2(-0.326,-0.406), vec2(-0.840,-0.074), vec2(-0.696,0.457), vec2(-0.203,0.621), vec2(0.962,-0.195), vec2(0.473,-0.480),
                vec2(0.519,0.767), vec2(0.185,-0.893), vec2(0.507,0.064), vec2(0.896,0.412), vec2(-0.322,-0.933), vec2(-0.792,-0.598) };
            for (int i = 0; i < 12; i++) s += map.sample_compare(near, c.xy + r * k[i] * texel * 2.2, c.z);
            return s / 12.0;
        }
        vec3 envAt(vec3 d, float rough, constant Frame &F) {
            float h = d.y;
            vec3 up = mix(F.horizon.xyz, F.zenith.xyz, pow(clamp(h, 0.0, 1.0), mix(0.45, 1.0, rough)));
            vec3 down = mix(F.horizon.xyz, F.envGround.xyz, smoothstep(0.0, -0.4, h));
            return (h >= 0.0 ? up : down) * F.envGround.w;
        }
        vec3 lit(vec3 L, vec3 radiance, vec3 N, vec3 V, vec3 albedo, float metallic, float a, vec3 F0) {
            float nl = max(dot(N, L), 0.0);
            if (nl <= 0.0) return vec3(0.0);
            vec3 H = normalize(L + V);
            float nv = max(dot(N, V), 1e-3); float nh = max(dot(N, H), 0.0); float vh = max(dot(V, H), 0.0);
            vec3 fr = F0 + (1.0 - F0) * pow(1.0 - vh, 5.0);
            float a2 = a * a; float d = nh * nh * (a2 - 1.0) + 1.0; float k = a * 0.5;
            vec3 spec = a2 / (3.14159 * d * d) * 0.25 / ((nv * (1.0 - k) + k) * (nl * (1.0 - k) + k)) * fr;
            return ((1.0 - fr) * (1.0 - metallic) * albedo / 3.14159 + spec) * radiance * nl;
        }
        vec4 run(Out in, bool front, constant Frame &F, constant Object &O, depth2d<float> shadow, sampler near) {
            vec4 base = O.base * texture(uBaseTex, in.uv) * in.color;
            vec4 mr = texture(uMrTex, in.uv);
            Surface s;
            s.albedo = base.rgb; s.alpha = base.a; s.metallic = O.metal.x * mr.b; s.roughness = O.metal.y * mr.g;
            vec3 n = normalize(in.normal);
            if (!front) n = -n;
            vec3 bumped = texture(uNormalTex, in.uv).xyz * 2.0 - 1.0;
            bumped.xy *= O.metal.z;
            vec3 pushed = perturb(n, in.world, in.uv, normalize(bumped));
            if (O.metal.w > 0.5) n = pushed;
            s.normal = n;
            s.emissive = O.emissive.xyz * texture(uEmissiveTex, in.uv).rgb;
            s.occlusion = 1.0;
            Frag f;
            f.position = in.world; f.normal = n; f.uv = in.uv; f.color = in.color; f.custom = in.custom;
            f.view = normalize(uCamPos - in.world); f.screen = gl_FragCoord.xy / uViewport;)
    "\n#ifdef SURFACE_HOOK\nsurfaceHook(s, f);\n#endif\n" MSL(
            if (s.alpha < O.emissive.w) discard_fragment();
            vec3 col;
            if (O.how.x > 0.5) col = s.albedo + s.emissive;
            else {
                vec3 N = normalize(s.normal); vec3 V = f.view;
                float a = max(s.roughness * s.roughness, 0.003);
                vec3 F0 = mix(vec3(0.04), s.albedo, s.metallic);
                float sh = F.light.w > 0.5 ? shadowAt(in.shadow, shadow, near, F.size.zw) : 1.0;
                col = lit(uLight, F.sun.xyz * sh, N, V, s.albedo, s.metallic, a, F0);
                for (int i = 0; i < 8 && float(i) < F.lamps.x; i++) {
                    vec3 d = F.lampAt[i].xyz - in.world;
                    float dist = length(d);
                    float fall = pow(clamp(1.0 - pow(dist / F.lampAt[i].w, 4.0), 0.0, 1.0), 2.0) / (dist * dist + 1.0);
                    col += lit(d / dist, F.lampIn[i].rgb * fall, N, V, s.albedo, s.metallic, a, F0);
                }
                vec3 hemi = mix(F.ground.xyz, F.sky.xyz, N.y * 0.5 + 0.5);
                float nv = max(dot(N, V), 1e-3);
                vec3 Fr = F0 + (max(vec3(1.0 - s.roughness), F0) - F0) * pow(1.0 - nv, 5.0);
                vec3 around = (hemi + envAt(N, 1.0, F)) * s.albedo * (1.0 - s.metallic) * (1.0 - Fr);
                col += (around + envAt(reflect(-V, N), s.roughness, F) * Fr) * s.occlusion + s.emissive;
            }
            if (O.how.y > 0.5) {
                float d = length(uCamPos - in.world);
                col = mix(col, F.fog.xyz, clamp(1.0 - exp(-F.fog.w * F.fog.w * d * d), 0.0, 1.0));
            }
            if (any(isnan(col)) || any(isinf(col))) col = vec3(0.0);
            return vec4(col * s.alpha, s.alpha);
        }
    };
    fragment float4 pixels(Out in [[stage_in]], bool front [[front_facing]], constant Frame &F [[buffer(0)]], constant Object &O [[buffer(1)]],
            texture2d<float> a [[texture(0)]], texture2d<float> b [[texture(1)]], texture2d<float> c [[texture(2)]], texture2d<float> d [[texture(3)]],
            texture2d<float> e [[texture(4)]], depth2d<float> shadow [[texture(5)]],
            sampler sa [[sampler(0)]], sampler sb [[sampler(1)]], sampler sc [[sampler(2)]], sampler sd [[sampler(3)]], sampler se [[sampler(4)]], sampler near [[sampler(5)]]) {
        return Pixel(F, O, Tex{a, sa}, Tex{b, sb}, Tex{c, sc}, Tex{d, sd}, Tex{e, se}, vec4(in.at.x, F.size.y - in.at.y, in.at.zw)).run(in, front, F, O, shadow, near);
    }
);
static const char *SHADOW_TAIL = MSL(
        void run(Out in, constant Object &O) {
            float a = O.base.a * texture(uBaseTex, in.uv).a * in.color.a;)
    "\n#ifdef SURFACE_HOOK\n" MSL(
            Surface s; s.albedo = vec3(1.0); s.alpha = a; s.metallic = 0.0; s.roughness = 1.0; s.normal = normalize(in.normal); s.emissive = vec3(0.0); s.occlusion = 1.0;
            Frag f; f.position = in.world; f.normal = s.normal; f.uv = in.uv; f.color = in.color; f.custom = in.custom;
            f.view = normalize(uCamPos - in.world); f.screen = gl_FragCoord.xy / uViewport;
            surfaceHook(s, f);
            a = s.alpha;)
    "\n#endif\n" MSL(
            if (a < O.emissive.w) discard_fragment();
        }
    };
    fragment void pixels(Out in [[stage_in]], constant Frame &F [[buffer(0)]], constant Object &O [[buffer(1)]], texture2d<float> a [[texture(0)]], sampler sa [[sampler(0)]]) {
        Tex t = Tex{a, sa};
        Pixel(F, O, t, t, t, t, t, vec4(in.at.x, F.size.y - in.at.y, in.at.zw)).run(in, O);
    }
);

// Passes over all of a picture. P: texel (xy), then what each says.
static const char *OVER = "#include <metal_stdlib>\nusing namespace metal;\n" MSL(
    struct Q { float4 at [[position]]; float2 uv; };
    struct P { float4 a; float4 b; float4 rects[8]; float4 rounds[8]; };
    vertex Q corners(uint i [[vertex_id]]) { float2 p = float2(i == 1 ? 3.0 : -1.0, i == 2 ? 3.0 : -1.0); return Q{ float4(p, 0.0, 1.0), float2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5) }; }
    float3 pick(float3 c, float from) {
        float br = max(c.r, max(c.g, c.b));
        float knee = from * 0.5;
        float soft = clamp(br - from + knee, 0.0, 2.0 * knee);
        soft = soft * soft / (4.0 * knee + 1e-4);
        return c * max(soft, br - from) / max(br, 1e-4);
    }
    fragment float4 bright(Q q [[stage_in]], constant P &p [[buffer(0)]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) {
        float2 d = p.a.xy;
        float3 c = t.sample(s, q.uv - d).rgb + t.sample(s, q.uv + float2(d.x, -d.y)).rgb + t.sample(s, q.uv + float2(-d.x, d.y)).rgb + t.sample(s, q.uv + d).rgb;
        return float4(pick(c * 0.125 + t.sample(s, q.uv).rgb * 0.5, p.a.z), 1.0);
    }
    fragment float4 down(Q q [[stage_in]], constant P &p [[buffer(0)]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) {
        float2 d = p.a.xy; float3 c = t.sample(s, q.uv).rgb * 0.125;
        for (int y = -1; y < 2; y += 2) for (int x = -1; x < 2; x += 2) {
            c += t.sample(s, q.uv + d * float2(x, y)).rgb * 0.125 + t.sample(s, q.uv + d * float2(x, y) * 2.0).rgb * 0.03125;
            c += t.sample(s, q.uv + d * (y < 0 ? float2(x * 2, 0) : float2(0, x * 2))).rgb * 0.0625;
        }
        return float4(c, 1.0);
    }
    fragment float4 up(Q q [[stage_in]], constant P &p [[buffer(0)]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) {
        float2 d = p.a.xy * p.a.z; float3 c = 0.0;
        for (int y = -1; y < 2; y++) for (int x = -1; x < 2; x++) c += t.sample(s, q.uv + d * float2(x, y)).rgb * float((2 - abs(x)) * (2 - abs(y)));
        return float4(c / 16.0, 1.0);
    }
    float frosted(float2 at, constant P &p) {
        float k = 0.0;
        for (int i = 0; i < 8 && float(i) < p.b.x; i++) {
            float4 r = p.rects[i]; float round = p.rounds[i].x;
            float2 q = abs(at - (r.xy + r.zw) * 0.5) - (r.zw - r.xy) * 0.5 + round;
            k = max(k, clamp(0.5 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - round), 0.0, 1.0));
        }
        return k;
    }
    float3 aces(float3 x) {
        const float3x3 i = float3x3(float3(0.59719, 0.07600, 0.02840), float3(0.35458, 0.90834, 0.13383), float3(0.04823, 0.01566, 0.83777));
        const float3x3 o = float3x3(float3(1.60475, -0.10208, -0.00327), float3(-0.53108, 1.10813, -0.07276), float3(-0.07367, -0.00605, 1.07602));
        x = i * x;
        return clamp(o * ((x * (x + 0.0245786) - 0.000090537) / (x * (0.983729 * x + 0.4329510) + 0.238081)), 0.0, 1.0);
    }
    fragment float4 last(Q q [[stage_in]], constant P &p [[buffer(0)]], texture2d<float> scene [[texture(0)]], texture2d<float> bloom [[texture(1)]], texture2d<float> blur [[texture(2)]], sampler s [[sampler(0)]]) {
        float3 spill = bloom.sample(s, q.uv).rgb * p.a.z;
        float3 c = scene.sample(s, q.uv).rgb + spill;
        float f = frosted(q.at.xy, p);
        if (f > 0.0) c = mix(c, blur.sample(s, q.uv).rgb + spill * 0.6, f);
        c = pow(aces(c * p.a.w / 0.6), float3(1.0 / 2.2));
        return float4(c + (fract(sin(dot(q.at.xy, float2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0, 1.0);
    }
);

@interface ScenePlayer : NSObject
@end

@implementation ScenePlayer {
    @public
    dispatch_queue_t queue;
    id<MTLDevice> device;
    id<MTLCommandQueue> lane;
    id<MTLLibrary> over;
    id<MTLSamplerState> samplers[4], nearer;
    id<MTLDepthStencilState> depths[4];
    NSMutableDictionary<NSString *, NSData *> *files;
    // (by our numbers: a buffer, a picture, a library or a pipeline; which pictures repeat)
    NSMutableDictionary<NSNumber *, id> *things;
    NSMutableDictionary<NSNumber *, NSNumber *> *bits;
    IOSurfaceRef surfaces[SURFACES];
    id<MTLTexture> shown[SURFACES];
    int w, h, next;
    bool failed;
    os_unfair_lock lock;
    // (under the lock: the last whole frame, till it's taken; how long it took, µs)
    IOSurfaceRef ready;
    uint64_t took;
    uint32_t state;
}

- (void)fail:(NSString *)why {
    if (failed) return;
    failed = true;
    note([@"the theme's scene can't be drawn: " stringByAppendingString:why]);
    os_unfair_lock_lock(&lock); state = 2; os_unfair_lock_unlock(&lock);
    wake();
}

- (bool)begin {
    if (device) return true;
    if (failed) return false;
    device = MTLCreateSystemDefaultDevice();
    if (!device) { [self fail:@"no Metal here"]; return false; }
    lane = [device newCommandQueue];
    things = [NSMutableDictionary new]; bits = [NSMutableDictionary new];
    // (1: repeats, 2: smaller copies of itself)
    for (int i = 0; i < 4; i++) {
        MTLSamplerDescriptor *d = [MTLSamplerDescriptor new];
        d.minFilter = d.magFilter = MTLSamplerMinMagFilterLinear;
        d.sAddressMode = d.tAddressMode = i & 1 ? MTLSamplerAddressModeRepeat : MTLSamplerAddressModeClampToEdge;
        if (i & 2) { d.mipFilter = MTLSamplerMipFilterLinear; d.maxAnisotropy = 8; }
        samplers[i] = [device newSamplerStateWithDescriptor:d];
    }
    MTLSamplerDescriptor *s = [MTLSamplerDescriptor new];
    s.minFilter = s.magFilter = MTLSamplerMinMagFilterLinear; s.compareFunction = MTLCompareFunctionLessEqual;
    nearer = [device newSamplerStateWithDescriptor:s];
    // (1: tested, 2: written)
    for (int i = 0; i < 4; i++) {
        MTLDepthStencilDescriptor *d = [MTLDepthStencilDescriptor new];
        d.depthCompareFunction = i & 1 ? MTLCompareFunctionLessEqual : MTLCompareFunctionAlways; d.depthWriteEnabled = (i & 2) != 0;
        depths[i] = [device newDepthStencilStateWithDescriptor:d];
    }
    over = [self library:@(OVER)];
    return over != nil;
}

- (id<MTLLibrary>)library:(NSString *)text {
    NSError *why = nil;
    MTLCompileOptions *o = [MTLCompileOptions new];
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    // (or what isn't a number is taken never to be, and spreads over the picture)
    o.fastMathEnabled = NO;
#pragma clang diagnostic pop
    id<MTLLibrary> l = [device newLibraryWithSource:text options:o error:&why];
    if (!l) [self fail:[@"its shader: " stringByAppendingString:why.localizedDescription ?: @""]];
    return l;
}

// A package's hook as Metal takes it: what goes back through a parameter is a reference, a list of values stands in braces.
static NSString *hook(NSString *t) {
    NSString *(^by)(NSString *, NSString *, NSString *) = ^(NSString *s, NSString *of, NSString *to) {
        return [[NSRegularExpression regularExpressionWithPattern:of options:NSRegularExpressionAnchorsMatchLines error:nil] stringByReplacingMatchesInString:s options:0 range:NSMakeRange(0, s.length) withTemplate:to];
    };
    t = by(t, @"^\\s*(#version|precision\\b).*$", @"");
    t = by(t, @"\\b(?:inout|out)\\s+(?:(?:low|medium|high)p\\s+)?(\\w+)\\s+(\\w+)", @"thread $1 &$2");
    t = by(t, @"([(,]\\s*)(?:const\\s+)?in\\s+(\\w+\\s+\\w+)", @"$1$2");
    t = by(t, @"\\bmat3\\s*\\(", @"toMat3(");
    NSRegularExpression *list = [NSRegularExpression regularExpressionWithPattern:@"=\\s*\\w+\\s*\\[\\s*\\d*\\s*\\]\\s*\\(" options:0 error:nil];
    for (NSTextCheckingResult *m; (m = [list firstMatchInString:t options:0 range:NSMakeRange(0, t.length)]);) {
        NSUInteger i = NSMaxRange(m.range), deep = 1, from = i;
        for (; i < t.length && deep; i++) { unichar c = [t characterAtIndex:i]; if (c == '(') deep++; else if (c == ')') deep--; }
        if (deep) break;
        t = [NSString stringWithFormat:@"%@= {%@}%@", [t substringToIndex:m.range.location], [t substringWithRange:NSMakeRange(from, i - 1 - from)], [t substringFromIndex:i]];
    }
    return t;
}

- (id<MTLTexture>)texture:(const void *)px w:(NSUInteger)a h:(NSUInteger)b colours:(bool)colours mips:(bool)mips {
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:colours ? MTLPixelFormatRGBA8Unorm_sRGB : MTLPixelFormatRGBA8Unorm width:a height:b mipmapped:mips];
    id<MTLTexture> t = [device newTextureWithDescriptor:d];
    [t replaceRegion:MTLRegionMake2D(0, 0, a, b) mipmapLevel:0 withBytes:px bytesPerRow:a * 4];
    if (mips && t.mipmapLevelCount > 1) {
        id<MTLCommandBuffer> c = [lane commandBuffer];
        id<MTLBlitCommandEncoder> e = [c blitCommandEncoder];
        [e generateMipmapsForTexture:t]; [e endEncoding]; [c commit];
    }
    return t;
}

- (id<MTLTexture>)picture:(NSData *)d bits:(uint32_t)how {
    CGImageSourceRef s = d ? CGImageSourceCreateWithData((__bridge CFDataRef)d, NULL) : NULL;
    CGImageRef im = s ? CGImageSourceCreateImageAtIndex(s, 0, NULL) : NULL;
    if (s) CFRelease(s);
    if (!im) return nil;
    id<MTLTexture> t = nil;
    size_t a = CGImageGetWidth(im), b = CGImageGetHeight(im);
    if (a && b && a <= 16384 && b <= 16384) {
        // (its numbers as they stand: a normal is no colour to be matched)
        bool grey = CGColorSpaceGetModel(CGImageGetColorSpace(im)) == kCGColorSpaceModelMonochrome;
        CGColorSpaceRef rgb = CGColorSpaceCreateDeviceRGB(), own = grey ? CGColorSpaceCreateDeviceGray() : CGColorSpaceRetain(rgb);
        CGImageRef plain = CGImageCreateCopyWithColorSpace(im, own);
        uint8_t *px = calloc(a * b, 4);
        CGContextRef c = CGBitmapContextCreate(px, a, b, 8, a * 4, rgb, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
        if (c) {
            CGContextSetBlendMode(c, kCGBlendModeCopy);
            CGContextDrawImage(c, CGRectMake(0, 0, a, b), plain ?: im);
            vImage_Buffer v = { px, b, a, a * 4 };
            vImageUnpremultiplyData_RGBA8888(&v, &v, kvImageNoFlags);
            t = [self texture:px w:a h:b colours:how & 2 mips:how & 4];
            CGContextRelease(c);
        }
        free(px);
        if (plain) CGImageRelease(plain);
        CGColorSpaceRelease(rgb); CGColorSpaceRelease(own);
    }
    CGImageRelease(im);
    return t;
}

static void argb(NSString *s, const CGFloat or[4], CGFloat out[4]) {
    memcpy(out, or, 4 * sizeof(CGFloat));
    if (![s isKindOfClass:NSString.class]) return;
    NSString *v = [s stringByTrimmingCharactersInSet:[NSCharacterSet characterSetWithCharactersInString:@"#"]];
    unsigned long long n = 0;
    if ((v.length != 6 && v.length != 8) || ![[NSScanner scannerWithString:v] scanHexLongLong:&n]) return;
    if (v.length == 6) n |= 0xff000000;
    out[0] = (n >> 16 & 255) / 255.0; out[1] = (n >> 8 & 255) / 255.0; out[2] = (n & 255) / 255.0; out[3] = (n >> 24 & 255) / 255.0;
}
static CGColorRef ink(CGColorSpaceRef space, const CGFloat c[4], CGFloat by) { CGFloat x[4] = { c[0], c[1], c[2], c[3] * by }; return CGColorCreate(space, x); }
static CTLineRef line(NSString *s, CTFontRef font, CGColorRef c) {
    NSAttributedString *a = [[NSAttributedString alloc] initWithString:s attributes:@{ (id)kCTFontAttributeName: (__bridge id)font, (id)kCTForegroundColorAttributeName: (__bridge id)c }];
    return CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)a);
}
static double broad(NSString *s, CTFontRef font, CGColorRef c) { CTLineRef l = line(s, font, c); double w = CTLineGetTypographicBounds(l, NULL, NULL, NULL); CFRelease(l); return w; }

// A name in at most `most` lines of `room`: broken at words, or in one too long for a line; what's left over cut short.
static NSArray<NSString *> *lines(NSString *text, CTFontRef font, CGColorRef c, double room, int most, bool *fits) {
    NSMutableArray<NSString *> *all = [NSMutableArray new];
    if (most == 1) [all addObject:text];
    else for (NSString *word in [text componentsSeparatedByCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet]) {
        if (!word.length) continue;
        if (all.count) { NSString *both = [NSString stringWithFormat:@"%@ %@", all.lastObject, word]; if (broad(both, font, c) <= room) { all[all.count - 1] = both; continue; } }
        __block NSString *one = @"";
        [word enumerateSubstringsInRange:NSMakeRange(0, word.length) options:NSStringEnumerationByComposedCharacterSequences usingBlock:^(NSString *ch, NSRange a, NSRange b, BOOL *stop) {
            NSString *more = [one stringByAppendingString:ch];
            if (one.length && broad(more, font, c) > room) { [all addObject:one]; one = ch; } else one = more;
        }];
        [all addObject:one];
    }
    if (!all.count) [all addObject:@""];
    *fits = all.count <= (NSUInteger)most;
    if (!*fits) [all removeObjectsInRange:NSMakeRange(most, all.count - most)];
    if (!*fits || broad(all.lastObject, font, c) > room) {
        *fits = false;
        NSString *s = all.lastObject;
        while (s.length && broad([s stringByAppendingString:@"…"], font, c) > room) s = [s substringToIndex:[s rangeOfComposedCharacterSequenceAtIndex:s.length - 1].location];
        all[all.count - 1] = [[s stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet] stringByAppendingString:@"…"];
    }
    return all;
}


// A tag: paper round at its corners, a hole for its string, the name as large as fits, light behind it where the theme says.
- (id<MTLTexture>)tag:(NSString *)text how:(NSString *)json font:(NSData *)face {
    NSDictionary *d = [NSJSONSerialization JSONObjectWithData:[json dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
    if (![d isKindOfClass:NSDictionary.class]) d = @{};
    int (^whole)(NSString *, int, int, int) = ^(NSString *k, int or, int lo, int hi) { id n = d[k]; return [n isKindOfClass:NSNumber.class] ? MAX(lo, MIN(hi, [n intValue])) : or; };
    int w = whole(@"width", 320, 1, 4096), h = whole(@"height", 96, 1, 4096), most = whole(@"lines", 1, 1, 3);
    CGColorSpaceRef rgb = CGColorSpaceCreateDeviceRGB();
    uint8_t *px = calloc((size_t)w * h, 4);
    CGContextRef c = CGBitmapContextCreate(px, w, h, 8, w * 4, rgb, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    if (!c) { free(px); CGColorSpaceRelease(rgb); return nil; }
    CGFloat paper[4], ring[4], dark[4], light[4];
    argb(d[@"paper"], (CGFloat[]){ 0.97, 0.95, 0.89, 1 }, paper);
    argb(d[@"hole"], (CGFloat[]){ 0.79, 0.73, 0.56, 1 }, ring);
    argb(d[@"ink"], (CGFloat[]){ 0.16, 0.11, 0.08, 1 }, dark);
    argb(d[@"glow"], (CGFloat[]){ 1, 1, 1, 1 }, light);
    bool hole = ![d[@"hole"] isEqual:@"none"], centre = [d[@"align"] isEqual:@"center"], glows = [d[@"glow"] isKindOfClass:NSString.class];
    double r = MIN(h * 0.19, w / 2.0), left = hole ? h * 0.44 : h * 0.15, room = w - left - h * 0.15;
    CGPathRef edge = CGPathCreateWithRoundedRect(CGRectMake(0, 0, w, h), r, r, NULL);
    CGContextSetFillColorSpace(c, rgb);
    CGContextSetFillColor(c, paper); CGContextAddPath(c, edge); CGContextFillPath(c); CGPathRelease(edge);
    if (hole) { CGContextSetFillColor(c, ring); double q = h * 0.075; CGContextFillEllipseInRect(c, CGRectMake(h * 0.23 - q, h / 2.0 - q, q * 2, q * 2)); }
    CGFontRef own = NULL;
    if (face) { CGDataProviderRef p = CGDataProviderCreateWithCFData((__bridge CFDataRef)face); own = CGFontCreateWithDataProvider(p); CGDataProviderRelease(p); }
    CGColorRef full = ink(rgb, dark, 1);
    double size = h * 0.5 / MIN(most, 2) * (most > 1 ? 1.25 : 1);
    NSArray<NSString *> *all;
    CTFontRef font;
    for (;;) {
        font = own ? CTFontCreateWithGraphicsFont(own, size, NULL, NULL) : CTFontCreateUIFontForLanguage(kCTFontUIFontEmphasizedSystem, size, NULL);
        bool fits;
        all = lines(text, font, full, room, most, &fits);
        if (fits || size <= h * 0.16) break;
        CFRelease(font);
        size -= 1;
    }
    double up = CTFontGetAscent(font), tall = up + CTFontGetDescent(font), y = (h - tall * all.count) / 2;
    void (^paint)(double, double, CGColorRef) = ^(double dx, double dy, CGColorRef in) {
        for (NSUInteger i = 0; i < all.count; i++) {
            CTLineRef l = line(all[i], font, in);
            double x = left + (centre ? (room - CTLineGetTypographicBounds(l, NULL, NULL, NULL)) / 2 : 0) + dx;
            CGContextSetTextPosition(c, x, h - (y + dy + up + tall * i));
            CTLineDraw(l, c);
            CFRelease(l);
        }
    };
    if (glows) {
        CGColorRef soft = ink(rgb, light, 0.18);
        double by = MAX(h * 0.08 / most, 1);
        static const double ways[8][2] = { { -1, 0 }, { 1, 0 }, { 0, -1 }, { 0, 1 }, { -0.7, -0.7 }, { 0.7, 0.7 }, { -0.7, 0.7 }, { 0.7, -0.7 } };
        for (int i = 0; i < 8; i++) paint(ways[i][0] * by, ways[i][1] * by + h * 0.012, soft);
        CGColorRelease(soft);
    }
    paint(0, 0, full);
    CGColorRelease(full); CFRelease(font); if (own) CGFontRelease(own);
    CGContextRelease(c); CGColorSpaceRelease(rgb);
    id<MTLTexture> t = [self texture:px w:w h:h colours:true mips:true];
    free(px);
    return t;
}


- (void)size:(int)a by:(int)b {
    if (a == w && b == h && shown[0]) return;
    [self unsize];
    w = a; h = b;
    for (int i = 0; i < SURFACES; i++) {
        surfaces[i] = IOSurfaceCreate((__bridge CFDictionaryRef)@{ (id)kIOSurfaceWidth: @(w), (id)kIOSurfaceHeight: @(h), (id)kIOSurfaceBytesPerElement: @4, (id)kIOSurfacePixelFormat: @((unsigned)'BGRA') });
        MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:w height:h mipmapped:NO];
        d.usage = MTLTextureUsageRenderTarget;
        shown[i] = surfaces[i] ? [device newTextureWithDescriptor:d iosurface:surfaces[i] plane:0] : nil;
        if (!shown[i]) { [self fail:@"no room for its picture"]; return; }
    }
}
- (void)unsize { for (int i = 0; i < SURFACES; i++) { shown[i] = nil; if (surfaces[i]) CFRelease(surfaces[i]); surfaces[i] = NULL; } }

static MTLPixelFormat format(uint32_t f) { return f == 1 ? MTLPixelFormatRGBA16Float : f == 2 ? MTLPixelFormatDepth32Float : f == 3 ? MTLPixelFormatBGRA8Unorm : MTLPixelFormatInvalid; }
// How a corner's numbers are kept: glTF's kinds, how many, whether 0 to 1.
static MTLVertexFormat corner(uint32_t kind, uint32_t n, bool whole) {
    if (kind == 5126) return n == 1 ? MTLVertexFormatFloat : MTLVertexFormatFloat2 + (n - 2);
    if (n < 2) n = 2;
    if (kind == 5121) return (whole ? MTLVertexFormatUChar2Normalized : MTLVertexFormatUChar2) + (n - 2);
    if (kind == 5120) return (whole ? MTLVertexFormatChar2Normalized : MTLVertexFormatChar2) + (n - 2);
    if (kind == 5123) return (whole ? MTLVertexFormatUShort2Normalized : MTLVertexFormatUShort2) + (n - 2);
    if (kind == 5122) return (whole ? MTLVertexFormatShort2Normalized : MTLVertexFormatShort2) + (n - 2);
    return MTLVertexFormatInvalid;
}

- (id<MTLTexture>)pic:(uint32_t)n { id t = things[@(n)]; return [t conformsToProtocol:@protocol(MTLTexture)] ? t : nil; }

- (void)run:(NSData *)all {
    if (![self begin]) return;
    CFTimeInterval begun = CACurrentMediaTime();
    Reader rr = { all.bytes, all.length, 0, false }, *r = &rr;
    id<MTLCommandBuffer> frame = nil;
    id<MTLRenderCommandEncoder> pass = nil;
    while (r->i < r->n && !r->bad && !failed) {
        uint8_t op = r->b[r->i++];
        switch (op) {
        case 1: { NSString *name = words(r); uint32_t n = u32(r); if (n != 0xffffffff) { const uint8_t *p = bytes(r, n); if (!r->bad) files[name] = [NSData dataWithBytes:p length:n]; } break; }
        case 2: {
            uint32_t who = u32(r), widen = u32(r); NSData *d = files[words(r)]; uint32_t from = u32(r), n = u32(r);
            if (!d || from > d.length || n > d.length - from || !n) { [self fail:@"a model's too short"]; break; }
            const uint8_t *p = (const uint8_t *)d.bytes + from;
            id<MTLBuffer> b = [device newBufferWithLength:widen ? n * 2 : n options:MTLResourceStorageModeShared];
            if (widen) { uint16_t *to = b.contents; for (uint32_t i = 0; i < n; i++) to[i] = p[i]; } else memcpy(b.contents, p, n);
            things[@(who)] = b;
            break;
        }
        case 3: { uint32_t who = u32(r), n = u32(r); const uint8_t *p = bytes(r, (size_t)n * 4); if (!r->bad && n) things[@(who)] = [device newBufferWithBytes:p length:(size_t)n * 4 options:MTLResourceStorageModeShared]; break; }
        case 4: {
            uint32_t who = u32(r); NSData *d = files[words(r)]; uint32_t from = u32(r), n = u32(r), how = u32(r);
            if (d && n) d = from <= d.length && n <= d.length - from ? [d subdataWithRange:NSMakeRange(from, n)] : nil;
            uint8_t white[4] = { 255, 255, 255, 255 };
            things[@(who)] = [self picture:d bits:how] ?: [self texture:white w:1 h:1 colours:false mips:false];
            bits[@(who)] = @((how & 1) | (how & 4 ? 2 : 0));
            break;
        }
        case 5: { uint32_t who = u32(r); uint8_t c[4]; for (int i = 0; i < 4; i++) c[i] = (uint8_t)u32(r); things[@(who)] = [self texture:c w:1 h:1 colours:false mips:false]; break; }
        case 6: { uint32_t who = u32(r); NSString *text = words(r), *how = words(r), *font = words(r); things[@(who)] = [self tag:text how:how font:files[font]]; bits[@(who)] = @2; break; }
        case 7: {
            uint32_t who = u32(r), a = u32(r), b = u32(r), samples = u32(r), f = u32(r);
            if (!a || !b || a > 16384 || b > 16384 || format(f) == MTLPixelFormatInvalid) { r->bad = true; break; }
            MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format(f) width:a height:b mipmapped:NO];
            if (samples > 1) { d.textureType = MTLTextureType2DMultisample; d.sampleCount = samples; }
            d.usage = MTLTextureUsageRenderTarget | (samples > 1 ? 0 : MTLTextureUsageShaderRead); d.storageMode = MTLStorageModePrivate;
            id<MTLTexture> t = [device newTextureWithDescriptor:d];
            if (!t) [self fail:@"nothing to draw into"]; else things[@(who)] = t;
            break;
        }
        case 8: {
            uint32_t who = u32(r), shadow = u32(r); NSString *own = hook(words(r));
            NSString *text = [NSString stringWithFormat:@"%s%s%s%s%@\n%s", COMMON, shadow ? "#define SHADOW_PASS\n" : "", CORNERS_HEAD, WORDS, own, CORNERS_TAIL];
            NSString *pixels = [NSString stringWithFormat:@"%s%s%s%s%@\n%s", COMMON, shadow ? "#define SHADOW_PASS\n" : "", PIXELS_HEAD, WORDS, own, shadow ? SHADOW_TAIL : SURFACE_TAIL];
            id<MTLLibrary> a = [self library:text], b = a ? [self library:pixels] : nil;
            if (b) things[@(who)] = @[[a newFunctionWithName:@"corners"], [b newFunctionWithName:@"pixels"]];
            break;
        }
        case 9: {
            uint32_t who = u32(r), shader = u32(r); NSString *name = words(r); uint32_t f = u32(r), samples = u32(r), how = u32(r), n = u32(r);
            MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
            NSArray *two = shader ? things[@(shader)] : nil;
            if (shader && ![two isKindOfClass:NSArray.class]) { r->bad = true; break; }
            d.vertexFunction = two ? two[0] : [over newFunctionWithName:@"corners"];
            d.fragmentFunction = two ? two[1] : [over newFunctionWithName:name];
            d.rasterSampleCount = MAX(samples, 1);
            if (f) d.colorAttachments[0].pixelFormat = format(f);
            if (how & 3) d.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
            if (f && how & 24) {
                MTLRenderPipelineColorAttachmentDescriptor *c = d.colorAttachments[0];
                c.blendingEnabled = YES; c.sourceRGBBlendFactor = c.sourceAlphaBlendFactor = MTLBlendFactorOne;
                c.destinationRGBBlendFactor = c.destinationAlphaBlendFactor = how & 8 ? MTLBlendFactorOne : MTLBlendFactorOneMinusSourceAlpha;
            }
            if (n) {
                MTLVertexDescriptor *v = [MTLVertexDescriptor new];
                for (uint32_t i = 0; i < n && !r->bad; i++) {
                    uint32_t place = u32(r), size = u32(r), kind = u32(r), whole = u32(r), step = u32(r);
                    if (place > 4) { r->bad = true; break; }
                    v.attributes[place].format = corner(kind, size, whole); v.attributes[place].bufferIndex = 2 + place;
                    v.layouts[2 + place].stride = step ?: 16;
                    if (!step) { v.layouts[2 + place].stepFunction = MTLVertexStepFunctionConstant; v.layouts[2 + place].stepRate = 0; }
                }
                for (int k = 0; k < 5; k++) { v.attributes[5 + k].format = MTLVertexFormatFloat4; v.attributes[5 + k].offset = k * 16; v.attributes[5 + k].bufferIndex = 7; }
                v.layouts[7].stride = 80; v.layouts[7].stepFunction = MTLVertexStepFunctionPerInstance;
                d.vertexDescriptor = v;
            }
            NSError *why = nil;
            id<MTLRenderPipelineState> p = r->bad ? nil : [device newRenderPipelineStateWithDescriptor:d error:&why];
            if (p) { things[@(who)] = p; bits[@(who)] = @(how); } else [self fail:[@"its pipeline: " stringByAppendingString:why.localizedDescription ?: @""]];
            break;
        }
        case 10: { NSNumber *who = @(u32(r)); [things removeObjectForKey:who]; [bits removeObjectForKey:who]; break; }
        case 20: { int a = (int)u32(r), b = (int)u32(r); if (a > 0 && b > 0 && a <= 16384 && b <= 16384) [self size:a by:b]; else r->bad = true; frame = [lane commandBuffer]; break; }
        case 21: {
            uint32_t colour = u32(r), whole = u32(r), depth = u32(r), how = u32(r); float a = f32(r), b = f32(r), c = f32(r);
            if (!frame || pass) { r->bad = true; break; }
            MTLRenderPassDescriptor *d = [MTLRenderPassDescriptor new];
            id<MTLTexture> to = colour == 0xffffffff ? shown[next] : [self pic:colour];
            if (to) {
                MTLRenderPassColorAttachmentDescriptor *k = d.colorAttachments[0];
                k.texture = to; k.clearColor = MTLClearColorMake(a, b, c, 1);
                k.loadAction = how & 1 ? MTLLoadActionClear : how & 8 ? MTLLoadActionLoad : MTLLoadActionDontCare;
                // (what's smoothed is only kept when more is drawn on it)
                if (whole) { k.resolveTexture = [self pic:whole]; k.storeAction = how & 4 ? MTLStoreActionStoreAndMultisampleResolve : MTLStoreActionMultisampleResolve; }
                else k.storeAction = MTLStoreActionStore;
            }
            if (depth) {
                d.depthAttachment.texture = [self pic:depth]; d.depthAttachment.clearDepth = 1;
                d.depthAttachment.loadAction = how & 2 ? MTLLoadActionClear : MTLLoadActionLoad;
                d.depthAttachment.storeAction = how & 4 ? MTLStoreActionStore : MTLStoreActionDontCare;
            }
            if (!to && !depth) { r->bad = true; break; }
            pass = [frame renderCommandEncoderWithDescriptor:d];
            [pass setFrontFacingWinding:MTLWindingCounterClockwise];
            break;
        }
        case 22: { uint32_t n = u32(r); const uint8_t *p = bytes(r, (size_t)n * 4); if (r->bad || !pass || n > 1024) { r->bad = true; break; } [pass setVertexBytes:p length:n * 4 atIndex:0]; [pass setFragmentBytes:p length:n * 4 atIndex:0]; break; }
        case 23: {
            uint32_t who = u32(r); id<MTLRenderPipelineState> p = things[@(who)]; uint32_t how = bits[@(who)].unsignedIntValue, n = u32(r); const uint8_t *own = bytes(r, (size_t)n * 4);
            if (r->bad || !p || !pass || n > 1024) { r->bad = true; break; }
            [pass setRenderPipelineState:p]; [pass setDepthStencilState:depths[how & 3]];
            [pass setCullMode:how & 4 ? MTLCullModeBack : MTLCullModeNone];
            [pass setDepthBias:how & 32 ? 3 : 0 slopeScale:how & 32 ? 1.5 : 0 clamp:0];
            [pass setVertexBytes:own length:n * 4 atIndex:1]; [pass setFragmentBytes:own length:n * 4 atIndex:1];
            uint32_t many = u32(r);
            for (uint32_t i = 0; i < many && !r->bad; i++) { uint32_t t = u32(r); id<MTLTexture> pic = [self pic:t]; if (i > 5 || !pic) { r->bad = true; break; } [pass setFragmentTexture:pic atIndex:i]; [pass setFragmentSamplerState:i == 5 ? nearer : samplers[bits[@(t)].unsignedIntValue & 3] atIndex:i]; }
            for (int i = 0; i < 6 && !r->bad; i++) { uint32_t b = u32(r), from = u32(r); id<MTLBuffer> of = things[@(b)]; if (![of conformsToProtocol:@protocol(MTLBuffer)] || from >= of.length) { r->bad = true; break; } [pass setVertexBuffer:of offset:from atIndex:2 + i]; }
            uint32_t order = u32(r), wide = u32(r), from = u32(r), count = u32(r), copies = u32(r);
            if (r->bad) break;
            if (order) {
                id<MTLBuffer> of = things[@(order)];
                if (![of conformsToProtocol:@protocol(MTLBuffer)] || (uint64_t)from + (uint64_t)count * wide > of.length) { r->bad = true; break; }
                [pass drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:count indexType:wide == 4 ? MTLIndexTypeUInt32 : MTLIndexTypeUInt16 indexBuffer:of indexBufferOffset:from instanceCount:copies];
            } else [pass drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:count instanceCount:copies];
            break;
        }
        case 24: {
            uint32_t who = u32(r); id<MTLRenderPipelineState> p = things[@(who)]; uint32_t n = u32(r); const uint8_t *own = bytes(r, (size_t)n * 4); uint32_t many = u32(r);
            if (r->bad || !p || !pass || n > 1024) { r->bad = true; break; }
            [pass setRenderPipelineState:p]; [pass setFragmentBytes:own length:n * 4 atIndex:0]; [pass setFragmentSamplerState:samplers[0] atIndex:0];
            for (uint32_t i = 0; i < many && !r->bad; i++) { id<MTLTexture> pic = [self pic:u32(r)]; if (i > 5 || !pic) { r->bad = true; break; } [pass setFragmentTexture:pic atIndex:i]; }
            if (!r->bad) [pass drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
            break;
        }
        case 25: [pass endEncoding]; pass = nil; break;
        case 26: if (pass || !frame) { r->bad = true; break; } [self show:frame begun:begun]; frame = nil; break;
        default: r->bad = true;
        }
    }
    [pass endEncoding];
    if (r->bad) [self fail:@"what it's told to draw makes no sense"];
}

- (void)show:(id<MTLCommandBuffer>)frame begun:(CFTimeInterval)begun {
    [frame commit]; [frame waitUntilCompleted];
    if (frame.error) { [self fail:frame.error.localizedDescription]; return; }
    os_unfair_lock_lock(&lock);
    if (ready) CFRelease(ready);
    ready = (IOSurfaceRef)CFRetain(surfaces[next]);
    took = (uint64_t)((CACurrentMediaTime() - begun) * 1e6);
    state = 0;
    os_unfair_lock_unlock(&lock);
    next = (next + 1) % SURFACES;
    wake();
}

- (void)end {
    [self unsize];
    things = nil; bits = nil; device = nil; failed = true;
    os_unfair_lock_lock(&lock); if (ready) CFRelease(ready); ready = NULL; os_unfair_lock_unlock(&lock);
}
@end

static NSMutableDictionary<NSNumber *, ScenePlayer *> *g_players;
// (what a window shows, till it shows the next)
static NSMutableDictionary<NSNumber *, id> *g_shown;

// Commands for a window's scene; none: it's gone.
void native_scene(uint32_t window, const uint8_t *p, size_t n) {
    if (!g_players) { g_players = [NSMutableDictionary new]; g_shown = [NSMutableDictionary new]; }
    ScenePlayer *who = g_players[@(window)];
    if (!n) { if (who) { [g_players removeObjectForKey:@(window)]; [g_shown removeObjectForKey:@(window)]; dispatch_async(who->queue, ^{ @autoreleasepool { [who end]; } }); } return; }
    if (!who) {
        who = [ScenePlayer new];
        who->queue = dispatch_queue_create("scene", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0));
        who->files = [NSMutableDictionary new];
        who->lock = OS_UNFAIR_LOCK_INIT;
        g_players[@(window)] = who;
    }
    NSData *d = [NSData dataWithBytes:p length:n];
    dispatch_async(who->queue, ^{ @autoreleasepool { [who run:d]; } });
}

// The frame that's whole since the last was taken (an IOSurface, kept till the next is), how many µs it took, and 2 if it can't be drawn.
uint64_t native_scene_drawn(uint32_t window, uint64_t *out, size_t n) {
    ScenePlayer *who = g_players[@(window)];
    if (!who || n < 2) return 0;
    os_unfair_lock_lock(&who->lock);
    IOSurfaceRef s = who->ready;
    who->ready = NULL;
    out[0] = who->took; out[1] = who->state;
    os_unfair_lock_unlock(&who->lock);
    if (s) g_shown[@(window)] = CFBridgingRelease(s);
    return (uint64_t)(uintptr_t)s;
}
