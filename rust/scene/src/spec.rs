//! Reading scene.json: numbers, vectors and colours with their fallbacks, as scenerender.py reads them, and the
//! lighting it gives ([`Look`]).

use glam::Vec3;
use serde_json::Value;

pub fn f32_or(o: &Value, key: &str, fallback: f32) -> f32 {
    o.get(key)
        .and_then(Value::as_f64)
        .map_or(fallback, |v| v as f32)
}

pub fn vec3(v: &Value) -> Option<Vec3> {
    let a = v.as_array()?;
    (a.len() >= 3).then(|| {
        let n = |i: usize| a[i].as_f64().unwrap_or(0.0) as f32;
        Vec3::new(n(0), n(1), n(2))
    })
}

pub fn vec3_or(o: &Value, key: &str, fallback: Vec3) -> Vec3 {
    o.get(key).and_then(vec3).unwrap_or(fallback)
}

pub fn floats(v: &Value) -> Vec<f32> {
    v.as_array()
        .map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
        .unwrap_or_default()
}

/// #rrggbb as linear RGB (white if it isn't one).
pub fn colour(hex: &str) -> Vec3 {
    let h = hex.trim_start_matches('#');
    let byte = |i: usize| {
        h.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .map(|b| (f32::from(b) / 255.0).powf(2.2))
    };
    match (byte(0), byte(2), byte(4)) {
        (Some(r), Some(g), Some(b)) => Vec3::new(r, g, b),
        _ => Vec3::ONE,
    }
}

/// A colour given as #rrggbb (sRGB) or as [r, g, b] (linear already).
pub fn linear(o: &Value, key: &str, fallback: Vec3) -> Vec3 {
    match o.get(key) {
        Some(Value::String(s)) => colour(s),
        Some(v) => vec3(v).unwrap_or(fallback),
        None => fallback,
    }
}

/// #rrggbb or #aarrggbb (the phone's) as straight (r, g, b, a), 0 to 1.
pub fn argb(hex: Option<&str>, fallback: [f32; 4]) -> [f32; 4] {
    let Some(v) = hex.map(|h| h.trim_start_matches('#')) else {
        return fallback;
    };
    let byte = |i: usize| {
        v.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .map(|b| f32::from(b) / 255.0)
    };
    let got = match v.len() {
        8 => [byte(2), byte(4), byte(6), byte(0)],
        _ => [byte(0), byte(2), byte(4), Some(1.0)],
    };
    match got {
        [Some(r), Some(g), Some(b), Some(a)] => [r, g, b, a],
        _ => fallback,
    }
}

pub fn str_of<'a>(o: &'a Value, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

const NULL: Value = Value::Null;

pub fn obj<'a>(o: &'a Value, key: &str) -> &'a Value {
    o.get(key).filter(|v| v.is_object()).unwrap_or(&NULL)
}

/// The scene's lighting and post-processing, in linear light.
pub struct Look {
    pub sun: Vec3,
    pub sky: Vec3,
    pub ground: Vec3,
    pub zenith: Vec3,
    pub horizon: Vec3,
    pub env_ground: Vec3,
    pub env: f32,
    pub fog_colour: Vec3,
    pub fog_density: f32,
    pub fog: bool,
    pub bloom: f32,
    pub radius: f32,
    pub threshold: f32,
    pub exposure: f32,
    pub background: Vec3,
}

impl Look {
    pub fn read(sc: &Value) -> Self {
        let sun = obj(sc, "sun");
        let hemi = obj(sc, "hemisphere");
        let hi = f32_or(hemi, "intensity", 0.55);
        let (env, fog, bloom) = (obj(sc, "environment"), obj(sc, "fog"), obj(sc, "bloom"));
        let hex = |o: &Value, key: &str, fallback: &str| colour(str_of(o, key).unwrap_or(fallback));
        Self {
            sun: hex(sun, "color", "#c4d4ff") * f32_or(sun, "intensity", 1.5),
            sky: hex(hemi, "sky", "#3a4f8f") * hi,
            ground: hex(hemi, "ground", "#c8d4f0") * hi,
            zenith: linear(env, "zenith", Vec3::new(0.01, 0.02, 0.07)),
            horizon: linear(env, "horizon", Vec3::new(0.05, 0.08, 0.17)),
            env_ground: linear(env, "ground", Vec3::new(0.42, 0.45, 0.52)),
            env: f32_or(env, "intensity", 0.8),
            fog_colour: linear(fog, "color", Vec3::new(0.01, 0.03, 0.12)),
            fog_density: f32_or(fog, "density", 0.0),
            fog: sc.get("fog").is_some(),
            bloom: f32_or(bloom, "strength", 0.85),
            radius: f32_or(bloom, "radius", 0.5),
            threshold: f32_or(bloom, "threshold", 1.0),
            exposure: f32_or(sc, "exposure", 1.0),
            background: linear(sc, "background", Vec3::new(0.002, 0.004, 0.02)),
        }
    }
}
