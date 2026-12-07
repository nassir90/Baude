//! The engine's GLSL (sceneshaders.py, generated from it): GLSL ES 3.00, as package hooks are written, made
//! desktop GLSL 3.30 core by [`desktop`]. `@HOOK@` is where a material's hook goes, `@SHADOW@` the shadow pass's
//! define. See sceneshaders.py for what a hook sees.

pub const MAX_LIGHTS: usize = 8;

pub const VERTEX: &str = r#"#version 300 es

precision highp float;
uniform float uTime;
uniform vec4 uParams;
uniform vec3 uCamPos;
uniform vec3 uCamRight;
uniform vec3 uCamUp;
uniform mat4 uView;
uniform mat4 uViewProj;
uniform mat4 uProj;
uniform vec2 uViewport;
uniform vec3 uLight;
float hash11(float p) { p = fract(p * .1031); p *= p + 33.33; p *= p + p; return fract(p); }
float hash21(vec2 p) { vec3 p3 = fract(vec3(p.xyx) * .1031); p3 += dot(p3, p3.yzx + 33.33); return fract((p3.x + p3.y) * p3.z); }
vec3 srgbToLinear(vec3 c) { return pow(c, vec3(2.2)); }

layout(location = 0) in vec3 aPos;
layout(location = 1) in vec3 aNormal;
layout(location = 2) in vec2 aUv;
layout(location = 3) in vec4 aColor;
layout(location = 4) in vec4 aCustom;
layout(location = 5) in vec4 aI0;
layout(location = 6) in vec4 aI1;
layout(location = 7) in vec4 aI2;
layout(location = 8) in vec4 aI3;
layout(location = 9) in vec4 aICustom;
uniform mat4 uModel;
uniform mat4 uLightVP;
out vec3 vWorld;
out vec3 vNormal;
out vec2 vUv;
out vec4 vColor;
out vec4 vCustom;
out vec4 vShadow;
struct Vertex { vec3 position; vec3 normal; vec3 local; vec2 uv; vec4 color; vec4 custom; };
#define VERTEX_STAGE
@SHADOW@
@HOOK@
void main() {
    mat4 m = uModel * mat4(aI0, aI1, aI2, aI3);
    Vertex v;
    v.position = (m * vec4(aPos, 1.0)).xyz;
    v.normal = normalize(mat3(m) * aNormal);
    v.local = aPos;
    v.uv = aUv;
    v.color = aColor;
    v.custom = aCustom + aICustom;
#ifdef VERTEX_HOOK
    vertexHook(v);
#endif
    vWorld = v.position;
    vNormal = v.normal;
    vUv = v.uv;
    vColor = v.color;
    vCustom = v.custom;
#ifdef SHADOW_PASS
    vShadow = vec4(0.0);
    gl_Position = uLightVP * vec4(v.position, 1.0);
#else
    vShadow = uLightVP * vec4(v.position + v.normal * 0.02, 1.0);
    gl_Position = uViewProj * vec4(v.position, 1.0);
#endif
}
"#;

pub const SHADOW_FRAGMENT: &str = r#"#version 300 es

precision highp float;
uniform float uTime;
uniform vec4 uParams;
uniform vec3 uCamPos;
uniform vec3 uCamRight;
uniform vec3 uCamUp;
uniform mat4 uView;
uniform mat4 uViewProj;
uniform mat4 uProj;
uniform vec2 uViewport;
uniform vec3 uLight;
float hash11(float p) { p = fract(p * .1031); p *= p + 33.33; p *= p + p; return fract(p); }
float hash21(vec2 p) { vec3 p3 = fract(vec3(p.xyx) * .1031); p3 += dot(p3, p3.yzx + 33.33); return fract((p3.x + p3.y) * p3.z); }
vec3 srgbToLinear(vec3 c) { return pow(c, vec3(2.2)); }

in vec3 vWorld;
in vec3 vNormal;
in vec2 vUv;
in vec4 vColor;
in vec4 vCustom;
uniform sampler2D uBaseTex;
uniform vec4 uBase;
uniform float uCutoff;
out vec4 outColor;

struct Surface { vec3 albedo; float alpha; float metallic; float roughness; vec3 normal; vec3 emissive; float occlusion; };
struct Frag { vec3 position; vec3 normal; vec2 uv; vec4 color; vec4 custom; vec3 view; vec2 screen; };

#define SHADOW_PASS
#define FRAGMENT_STAGE
vec3 sceneColor(vec2 at) { return vec3(0.0); }
@HOOK@
void main() {
    float a = uBase.a * texture(uBaseTex, vUv).a * vColor.a;
#ifdef SURFACE_HOOK
    Surface s; s.albedo = vec3(1.0); s.alpha = a; s.metallic = 0.0; s.roughness = 1.0; s.normal = normalize(vNormal);
    s.emissive = vec3(0.0); s.occlusion = 1.0;
    Frag f; f.position = vWorld; f.normal = normalize(vNormal); f.uv = vUv; f.color = vColor; f.custom = vCustom;
    f.view = normalize(uCamPos - vWorld); f.screen = gl_FragCoord.xy / uViewport;
    surfaceHook(s, f);
    a = s.alpha;
#endif
    if (a < uCutoff) discard;
    outColor = vec4(1.0);
}
"#;

pub const SURFACE_FRAGMENT: &str = r#"#version 300 es

precision highp float;
uniform float uTime;
uniform vec4 uParams;
uniform vec3 uCamPos;
uniform vec3 uCamRight;
uniform vec3 uCamUp;
uniform mat4 uView;
uniform mat4 uViewProj;
uniform mat4 uProj;
uniform vec2 uViewport;
uniform vec3 uLight;
float hash11(float p) { p = fract(p * .1031); p *= p + 33.33; p *= p + p; return fract(p); }
float hash21(vec2 p) { vec3 p3 = fract(vec3(p.xyx) * .1031); p3 += dot(p3, p3.yzx + 33.33); return fract((p3.x + p3.y) * p3.z); }
vec3 srgbToLinear(vec3 c) { return pow(c, vec3(2.2)); }

precision highp sampler2DShadow;
in vec3 vWorld;
in vec3 vNormal;
in vec2 vUv;
in vec4 vColor;
in vec4 vCustom;
in vec4 vShadow;
uniform sampler2D uBaseTex;
uniform sampler2D uMrTex;
uniform sampler2D uNormalTex;
uniform sampler2D uEmissiveTex;
uniform sampler2DShadow uShadowMap;
uniform vec4 uBase;
uniform float uMetallic;
uniform float uRoughness;
uniform float uNormalScale;
uniform float uHasNormal;
uniform vec3 uEmissive;
uniform float uCutoff;
uniform float uUnlit;
uniform vec3 uSunColor;
uniform float uShadowOn;
uniform vec2 uShadowTexel;
uniform vec3 uSkyColor;
uniform vec3 uGroundColor;
uniform vec3 uEnvZenith;
uniform vec3 uEnvHorizon;
uniform vec3 uEnvGround;
uniform float uEnvIntensity;
uniform vec3 uFogColor;
uniform float uFogDensity;
uniform float uFogOn;
uniform vec4 uPointPos[8];
uniform vec4 uPointColor[8];
uniform int uPointCount;
uniform sampler2D uSceneColor;
out vec4 outColor;

struct Surface { vec3 albedo; float alpha; float metallic; float roughness; vec3 normal; vec3 emissive; float occlusion; };
struct Frag { vec3 position; vec3 normal; vec2 uv; vec4 color; vec4 custom; vec3 view; vec2 screen; };

#define FRAGMENT_STAGE
// (what's drawn behind (the opaque scene, before anything see-through), at a place on the screen (0 to 1), linear
// HDR: for refraction; only filled while a hook of the package uses it)
vec3 sceneColor(vec2 at) { return texture(uSceneColor, clamp(at, vec2(0.001), vec2(0.999))).rgb; }
@HOOK@

vec3 perturb(vec3 n, vec3 p, vec2 uv, vec3 map) {
    vec3 dp1 = dFdx(p), dp2 = dFdy(p);
    vec2 du1 = dFdx(uv), du2 = dFdy(uv);
    vec3 dp2perp = cross(dp2, n), dp1perp = cross(n, dp1);
    vec3 t = dp2perp * du1.x + dp1perp * du2.x;
    vec3 b = dp2perp * du1.y + dp1perp * du2.y;
    float invmax = inversesqrt(max(dot(t, t), dot(b, b)) + 1e-12);
    return normalize(mat3(t * invmax, b * invmax, n) * map);
}

float shadowAt(vec4 sp) {
    vec3 c = sp.xyz / sp.w * 0.5 + 0.5;
    if (c.x <= 0.0 || c.x >= 1.0 || c.y <= 0.0 || c.y >= 1.0 || c.z >= 1.0) return 1.0;
    c.z -= 0.0015;
    float s = 0.0;
    float a = hash21(gl_FragCoord.xy) * 6.2831;
    mat2 r = mat2(cos(a), sin(a), -sin(a), cos(a));
    vec2 k[12] = vec2[](vec2(-0.326,-0.406), vec2(-0.840,-0.074), vec2(-0.696,0.457), vec2(-0.203,0.621),
        vec2(0.962,-0.195), vec2(0.473,-0.480), vec2(0.519,0.767), vec2(0.185,-0.893), vec2(0.507,0.064),
        vec2(0.896,0.412), vec2(-0.322,-0.933), vec2(-0.792,-0.598));
    for (int i = 0; i < 12; i++) s += texture(uShadowMap, vec3(c.xy + r * k[i] * uShadowTexel * 2.2, c.z));
    return s / 12.0;
}

vec3 envAt(vec3 d, float rough) {
    float h = d.y;
    vec3 up = mix(uEnvHorizon, uEnvZenith, pow(clamp(h, 0.0, 1.0), mix(0.45, 1.0, rough)));
    vec3 down = mix(uEnvHorizon, uEnvGround, smoothstep(0.0, -0.4, h));
    return (h >= 0.0 ? up : down) * uEnvIntensity;
}

float D_GGX(float nh, float a) { float a2 = a * a; float d = nh * nh * (a2 - 1.0) + 1.0; return a2 / (3.14159 * d * d); }
float V_Smith(float nv, float nl, float a) {
    float k = a * 0.5;
    return 0.25 / ((nv * (1.0 - k) + k) * (nl * (1.0 - k) + k));
}

vec3 light(vec3 L, vec3 radiance, vec3 N, vec3 V, vec3 albedo, float metallic, float a, vec3 F0) {
    float nl = max(dot(N, L), 0.0);
    if (nl <= 0.0) return vec3(0.0);
    vec3 H = normalize(L + V);
    float nv = max(dot(N, V), 1e-3), nh = max(dot(N, H), 0.0), vh = max(dot(V, H), 0.0);
    vec3 F = F0 + (1.0 - F0) * pow(1.0 - vh, 5.0);
    vec3 spec = D_GGX(nh, a) * V_Smith(nv, nl, a) * F;
    vec3 kd = (1.0 - F) * (1.0 - metallic);
    return (kd * albedo / 3.14159 + spec) * radiance * nl;
}

void main() {
    vec4 base = uBase * texture(uBaseTex, vUv) * vColor;
    vec4 mr = texture(uMrTex, vUv);
    Surface s;
    s.albedo = base.rgb;
    s.alpha = base.a;
    s.metallic = uMetallic * mr.b;
    s.roughness = uRoughness * mr.g;
    vec3 n = normalize(vNormal);
    if (!gl_FrontFacing) n = -n;
    if (uHasNormal > 0.5) {
        vec3 m = texture(uNormalTex, vUv).xyz * 2.0 - 1.0;
        m.xy *= uNormalScale;
        n = perturb(n, vWorld, vUv, normalize(m));
    }
    s.normal = n;
    s.emissive = uEmissive * texture(uEmissiveTex, vUv).rgb;
    s.occlusion = 1.0;
    Frag f;
    f.position = vWorld; f.normal = n; f.uv = vUv; f.color = vColor; f.custom = vCustom;
    f.view = normalize(uCamPos - vWorld); f.screen = gl_FragCoord.xy / uViewport;
#ifdef SURFACE_HOOK
    surfaceHook(s, f);
#endif
    if (s.alpha < uCutoff) discard;
    vec3 col;
    if (uUnlit > 0.5) {
        col = s.albedo + s.emissive;
    } else {
        vec3 N = normalize(s.normal), V = f.view;
        float a = max(s.roughness * s.roughness, 0.003);
        vec3 F0 = mix(vec3(0.04), s.albedo, s.metallic);
        float sh = uShadowOn > 0.5 ? shadowAt(vShadow) : 1.0;
        col = light(uLight, uSunColor * sh, N, V, s.albedo, s.metallic, a, F0);
        for (int i = 0; i < 8; i++) {
            if (i >= uPointCount) break;
            vec3 d = uPointPos[i].xyz - vWorld;
            float dist = length(d);
            float range = uPointPos[i].w;
            float fall = pow(clamp(1.0 - pow(dist / range, 4.0), 0.0, 1.0), 2.0) / (dist * dist + 1.0);
            col += light(d / dist, uPointColor[i].rgb * fall, N, V, s.albedo, s.metallic, a, F0);
        }
        vec3 hemi = mix(uGroundColor, uSkyColor, N.y * 0.5 + 0.5);
        float nv = max(dot(N, V), 1e-3);
        vec3 Fr = F0 + (max(vec3(1.0 - s.roughness), F0) - F0) * pow(1.0 - nv, 5.0);
        vec3 diffuseEnv = (hemi + envAt(N, 1.0)) * s.albedo * (1.0 - s.metallic) * (1.0 - Fr);
        vec3 specEnv = envAt(reflect(-V, N), s.roughness) * Fr;
        col += (diffuseEnv + specEnv) * s.occlusion;
        col += s.emissive;
    }
    if (uFogOn > 0.5) {
        float d = length(uCamPos - vWorld);
        float fog = 1.0 - exp(-uFogDensity * uFogDensity * d * d);
        col = mix(col, uFogColor, clamp(fog, 0.0, 1.0));
    }
    // (a pixel come out NaN or infinite (software GL keeps them, where GPUs flush them): black, not spread by bloom
    // and blur over the whole frame)
    if (any(isnan(col)) || any(isinf(col))) col = vec3(0.0);
    outColor = vec4(col * s.alpha, s.alpha);
}
"#;

pub const QUAD_VS: &str = r#"#version 300 es
layout(location = 0) in vec2 aPos;
out vec2 vUv;
void main() { vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }
"#;

pub const BRIGHT_FS: &str = r#"#version 300 es
precision highp float;
in vec2 vUv;
uniform sampler2D uTex;
uniform vec2 uTexel;
uniform float uThreshold;
out vec4 outColor;
vec3 pick(vec3 c) {
    float br = max(c.r, max(c.g, c.b));
    float knee = uThreshold * 0.5;
    float soft = clamp(br - uThreshold + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee + 1e-4);
    float w = max(soft, br - uThreshold) / max(br, 1e-4);
    return c * w;
}
void main() {
    vec3 a = texture(uTex, vUv + uTexel * vec2(-1.0, -1.0)).rgb;
    vec3 b = texture(uTex, vUv + uTexel * vec2(1.0, -1.0)).rgb;
    vec3 c = texture(uTex, vUv + uTexel * vec2(-1.0, 1.0)).rgb;
    vec3 d = texture(uTex, vUv + uTexel * vec2(1.0, 1.0)).rgb;
    vec3 e = texture(uTex, vUv).rgb;
    outColor = vec4(pick((a + b + c + d) * 0.125 + e * 0.5), 1.0);
}
"#;

pub const DOWN_FS: &str = r#"#version 300 es
precision highp float;
in vec2 vUv;
uniform sampler2D uTex;
uniform vec2 uTexel;
out vec4 outColor;
void main() {
    vec3 c = texture(uTex, vUv).rgb * 0.125;
    c += (texture(uTex, vUv + uTexel * vec2(-1, -1)).rgb + texture(uTex, vUv + uTexel * vec2(1, -1)).rgb +
          texture(uTex, vUv + uTexel * vec2(-1, 1)).rgb + texture(uTex, vUv + uTexel * vec2(1, 1)).rgb) * 0.125;
    c += (texture(uTex, vUv + uTexel * vec2(-2, 0)).rgb + texture(uTex, vUv + uTexel * vec2(2, 0)).rgb +
          texture(uTex, vUv + uTexel * vec2(0, -2)).rgb + texture(uTex, vUv + uTexel * vec2(0, 2)).rgb) * 0.0625;
    c += (texture(uTex, vUv + uTexel * vec2(-2, -2)).rgb + texture(uTex, vUv + uTexel * vec2(2, -2)).rgb +
          texture(uTex, vUv + uTexel * vec2(-2, 2)).rgb + texture(uTex, vUv + uTexel * vec2(2, 2)).rgb) * 0.03125;
    outColor = vec4(c, 1.0);
}
"#;

pub const UP_FS: &str = r#"#version 300 es
precision highp float;
in vec2 vUv;
uniform sampler2D uTex;
uniform vec2 uTexel;
uniform float uRadius;
out vec4 outColor;
void main() {
    vec2 o = uTexel * uRadius;
    vec3 c = texture(uTex, vUv).rgb * 4.0;
    c += (texture(uTex, vUv + vec2(-o.x, 0)).rgb + texture(uTex, vUv + vec2(o.x, 0)).rgb +
          texture(uTex, vUv + vec2(0, -o.y)).rgb + texture(uTex, vUv + vec2(0, o.y)).rgb) * 2.0;
    c += texture(uTex, vUv + vec2(-o.x, -o.y)).rgb + texture(uTex, vUv + vec2(o.x, -o.y)).rgb +
         texture(uTex, vUv + vec2(-o.x, o.y)).rgb + texture(uTex, vUv + vec2(o.x, o.y)).rgb;
    outColor = vec4(c / 16.0, 1.0);
}
"#;

pub const COMPOSITE_FS: &str = r#"#version 300 es
precision highp float;
in vec2 vUv;
uniform sampler2D uScene;
uniform sampler2D uBloom;
uniform float uBloomStrength;
uniform float uExposure;
uniform sampler2D uFrost;
uniform vec4 uFrostRect[8];
uniform float uFrostRadius[8];
uniform int uFrostCount;
out vec4 outColor;
float frosted(vec2 p) {
    // (1 inside one of the glass panes over it, rounded at their corners, 0 outside: the scene's blurred there)
    float k = 0.0;
    for (int i = 0; i < 8; i++) {
        if (i >= uFrostCount) break;
        vec4 r = uFrostRect[i];
        vec2 c = (r.xy + r.zw) * 0.5, h = (r.zw - r.xy) * 0.5;
        float rad = uFrostRadius[i];
        vec2 q = abs(p - c) - h + rad;
        float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - rad;
        k = max(k, clamp(0.5 - d, 0.0, 1.0));
    }
    return k;
}
vec3 aces(vec3 x) {
    const mat3 i = mat3(0.59719, 0.07600, 0.02840, 0.35458, 0.90834, 0.13383, 0.04823, 0.01566, 0.83777);
    const mat3 o = mat3(1.60475, -0.10208, -0.00327, -0.53108, 1.10813, -0.07276, -0.07367, -0.00605, 1.07602);
    x = i * x;
    vec3 a = x * (x + 0.0245786) - 0.000090537;
    vec3 b = x * (0.983729 * x + 0.4329510) + 0.238081;
    return clamp(o * (a / b), 0.0, 1.0);
}
void main() {
    vec3 c = texture(uScene, vUv).rgb + texture(uBloom, vUv).rgb * uBloomStrength;
    float f = uFrostCount > 0 ? frosted(gl_FragCoord.xy) : 0.0;
    if (f > 0.0) c = mix(c, texture(uFrost, vUv).rgb + texture(uBloom, vUv).rgb * uBloomStrength * 0.6, f);
    c = aces(c * uExposure / 0.6);
    c = pow(c, vec3(1.0 / 2.2));
    c += (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
    outColor = vec4(c, 1.0);
}
"#;

/// A material's programs' sources: its vertex shader and its surface (or shadow pass) fragment shader, the hook in
/// both, made desktop GLSL.
pub fn program(hook: Option<&str>, shadow: bool) -> (String, String) {
    let hook = hook.unwrap_or("");
    let vs = VERTEX
        .replace("@SHADOW@", if shadow { "#define SHADOW_PASS" } else { "" })
        .replace("@HOOK@", hook);
    let fs = if shadow {
        SHADOW_FRAGMENT
    } else {
        SURFACE_FRAGMENT
    }
    .replace("@HOOK@", hook);
    (desktop(&vs), desktop(&fs))
}

/// GLSL ES 3.00 made GLSL 3.30 core: its version line, and no precision statements (desktop GLSL takes them only
/// for some types, and they mean nothing there).
pub fn desktop(src: &str) -> String {
    let src = src.replacen("#version 300 es", "#version 330 core", 1);
    src.lines()
        .filter(|line| !is_precision(line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_precision(line: &str) -> bool {
    let Some(rest) = line.trim().strip_suffix(';') else {
        return false;
    };
    let words: Vec<&str> = rest.split_whitespace().collect();
    words.len() == 3 && words[0] == "precision"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_drops_precision_and_version() {
        let out = desktop(
            "#version 300 es\nprecision highp float;\n  precision highp sampler2DShadow ;\nvoid main() {}\n",
        );
        assert_eq!(out, "#version 330 core\nvoid main() {}");
    }

    #[test]
    fn shadow_define_only_in_shadow_pass() {
        let (vs, _) = program(Some("// hook"), true);
        assert!(vs.contains("#define SHADOW_PASS") && vs.contains("// hook"));
        let (vs, fs) = program(None, false);
        assert!(!vs.contains("#define SHADOW_PASS") && !fs.contains("@HOOK@"));
    }
}
