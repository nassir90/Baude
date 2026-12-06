//! A glTF 2.0 binary (.glb) read into what a scene draws (sceneglb.py's Glb, through the gltf crate): its meshes'
//! triangles with POSITION, NORMAL, TEXCOORD_0, COLOR_0 and a vec4 _CUSTOM per vertex; the core PBR material with
//! KHR_materials_emissive_strength and KHR_materials_unlit, and the extras a hook reads (hook, params, blend, order,
//! fog, shadow, depthWrite); EXT_mesh_gpu_instancing (TRANSLATION, ROTATION, SCALE and a vec4 _CUSTOM per
//! instance); its nodes as a tree with their transforms, and its images' bytes. Sparse accessors, skins and morph
//! targets aren't read.

use glam::{Mat4, Quat, Vec3};
use gltf::{
    Semantic,
    accessor::{DataType, Dimensions},
    buffer::Source,
    material::AlphaMode,
    mesh::Mode,
    texture::WrappingMode,
};
use serde_json::Value;

pub struct Primitive {
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub uvs: Option<Vec<[f32; 2]>>,
    pub colors: Option<Vec<[f32; 4]>>,
    pub custom: Option<Vec<f32>>,
    pub indices: Option<Vec<u32>>,
    pub material: Option<usize>,
    /// The box round it: min, max.
    pub bounds: (Vec3, Vec3),
}

#[derive(Clone, Copy)]
pub struct TextureRef {
    pub image: usize,
    pub repeat: bool,
    pub scale: f32,
}

#[derive(Clone)]
pub struct Material {
    pub base_color: [f32; 4],
    pub base_color_tex: Option<TextureRef>,
    pub metallic: f32,
    pub roughness: f32,
    pub metal_rough_tex: Option<TextureRef>,
    pub normal_tex: Option<TextureRef>,
    pub emissive: [f32; 3],
    pub emissive_tex: Option<TextureRef>,
    pub blend: bool,
    pub alpha_cutoff: Option<f32>,
    pub double_sided: bool,
    pub unlit: bool,
    pub hook: Option<String>,
    pub params: [f32; 4],
    pub casts_shadow: bool,
    pub additive: bool,
    pub depth_write: bool,
    pub order: i32,
    pub fog: bool,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            base_color: [0.8, 0.8, 0.8, 1.0],
            base_color_tex: None,
            metallic: 0.0,
            roughness: 0.8,
            metal_rough_tex: None,
            normal_tex: None,
            emissive: [0.0; 3],
            emissive_tex: None,
            blend: false,
            alpha_cutoff: None,
            double_sided: false,
            unlit: false,
            hook: None,
            params: [0.0; 4],
            casts_shadow: true,
            additive: false,
            depth_write: true,
            order: 0,
            fog: true,
        }
    }
}

/// Per instance: its matrix's 16 floats, then its _CUSTOM's 4 (what the vertex shader's aI0..aI3, aICustom read).
pub struct Instances {
    pub count: usize,
    pub data: Vec<f32>,
}

pub struct Node {
    pub name: String,
    pub matrix: Mat4,
    pub mesh: Option<usize>,
    pub children: Vec<usize>,
    pub instances: Option<Instances>,
}

pub enum Image {
    Bytes(Vec<u8>),
    /// A package path (the image is a file beside the model).
    Uri(String),
    None,
}

pub struct Glb {
    pub materials: Vec<Material>,
    pub meshes: Vec<Vec<Primitive>>,
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub images: Vec<Image>,
}

impl Glb {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let gltf = gltf::Gltf::from_slice_without_validation(data).map_err(|e| e.to_string())?;
        let blob = gltf.blob.as_deref();
        let doc = &gltf.document;
        let materials = doc.materials().map(material).collect();
        let meshes = doc
            .meshes()
            .map(|mesh| {
                mesh.primitives()
                    .filter_map(|p| primitive(&p, blob))
                    .collect()
            })
            .collect();
        let accessors: Vec<gltf::Accessor> = doc.accessors().collect();
        let nodes = doc
            .nodes()
            .map(|n| Node {
                name: n
                    .name()
                    .map_or_else(|| format!("node{}", n.index()), str::to_owned),
                matrix: Mat4::from_cols_array_2d(&n.transform().matrix()),
                mesh: n.mesh().map(|m| m.index()),
                children: n.children().map(|c| c.index()).collect(),
                instances: n
                    .extension_value("EXT_mesh_gpu_instancing")
                    .and_then(|e| e.get("attributes"))
                    .map(|a| instances(a, &accessors, blob)),
            })
            .collect::<Vec<_>>();
        let roots = match doc.default_scene().or_else(|| doc.scenes().next()) {
            Some(scene) => scene.nodes().map(|n| n.index()).collect(),
            None => {
                let kids: std::collections::HashSet<usize> = nodes
                    .iter()
                    .flat_map(|n| n.children.iter().copied())
                    .collect();
                (0..nodes.len()).filter(|i| !kids.contains(i)).collect()
            }
        };
        let images = doc
            .images()
            .map(|image| match image.source() {
                gltf::image::Source::View { view, .. } => blob
                    .and_then(|b| b.get(view.offset()..view.offset() + view.length()))
                    .map_or(Image::None, |b| Image::Bytes(b.to_vec())),
                gltf::image::Source::Uri { uri, .. } if !uri.starts_with("data:") => {
                    Image::Uri(uri.to_owned())
                }
                gltf::image::Source::Uri { .. } => Image::None,
            })
            .collect();
        Ok(Self {
            materials,
            meshes,
            nodes,
            roots,
            images,
        })
    }

    pub fn node_named(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
    }
}

fn texture(info: Option<(gltf::Texture, f32)>) -> Option<TextureRef> {
    let (tex, scale) = info?;
    Some(TextureRef {
        image: tex.source().index(),
        repeat: tex.sampler().wrap_s() == WrappingMode::Repeat,
        scale,
    })
}

fn material(m: gltf::Material) -> Material {
    let pbr = m.pbr_metallic_roughness();
    let extras: Value = m
        .extras()
        .as_ref()
        .and_then(|raw| serde_json::from_str(raw.get()).ok())
        .filter(Value::is_object)
        .unwrap_or(Value::Null);
    let mode = m.alpha_mode();
    let blend = mode == AlphaMode::Blend;
    let additive = extras.get("blend").and_then(Value::as_str) == Some("add");
    let flag = |key: &str, fallback: bool| extras.get(key).map_or(fallback, truthy);
    let strength = m.emissive_strength().unwrap_or(1.0);
    let mut params = [0.0; 4];
    for (slot, v) in params.iter_mut().zip(
        extras
            .get("params")
            .and_then(Value::as_array)
            .into_iter()
            .flatten(),
    ) {
        *slot = v.as_f64().unwrap_or(0.0) as f32;
    }
    Material {
        base_color: pbr.base_color_factor(),
        base_color_tex: texture(pbr.base_color_texture().map(|t| (t.texture(), 1.0))),
        metallic: pbr.metallic_factor(),
        roughness: pbr.roughness_factor(),
        metal_rough_tex: texture(pbr.metallic_roughness_texture().map(|t| (t.texture(), 1.0))),
        normal_tex: texture(m.normal_texture().map(|t| (t.texture(), t.scale()))),
        emissive: m.emissive_factor().map(|c| c * strength),
        emissive_tex: texture(m.emissive_texture().map(|t| (t.texture(), 1.0))),
        blend,
        alpha_cutoff: (mode == AlphaMode::Mask).then(|| m.alpha_cutoff().unwrap_or(0.5)),
        double_sided: m.double_sided(),
        unlit: m.unlit(),
        hook: extras
            .get("hook")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        params,
        casts_shadow: flag("shadow", !blend),
        additive,
        depth_write: flag("depthWrite", !blend && !additive),
        order: extras.get("order").and_then(Value::as_i64).unwrap_or(0) as i32,
        fog: flag("fog", true),
    }
}

/// Python's bool() of a JSON value, as the extras are read there.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn primitive(p: &gltf::Primitive, blob: Option<&[u8]>) -> Option<Primitive> {
    if p.mode() != Mode::Triangles {
        return None;
    }
    let reader = p.reader(|buffer| match buffer.source() {
        Source::Bin => blob,
        Source::Uri(_) => None,
    });
    let positions: Vec<[f32; 3]> = reader.read_positions()?.collect();
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for q in &positions {
        lo = lo.min(Vec3::from(*q));
        hi = hi.max(Vec3::from(*q));
    }
    if positions.is_empty() {
        (lo, hi) = (Vec3::ZERO, Vec3::ZERO);
    }
    Some(Primitive {
        normals: reader.read_normals().map(Iterator::collect),
        uvs: reader.read_tex_coords(0).map(|t| t.into_f32().collect()),
        colors: reader.read_colors(0).map(|c| c.into_rgba_f32().collect()),
        custom: p
            .get(&Semantic::Extras("CUSTOM".into()))
            .and_then(|a| floats(&a, blob)),
        indices: reader.read_indices().map(|i| i.into_u32().collect()),
        material: p.material().index(),
        bounds: (lo, hi),
        positions,
    })
}

/// An accessor read as floats (normalised integers made 0..1 or -1..1), as sceneglb.py's _accessor reads one.
fn floats(a: &gltf::Accessor, blob: Option<&[u8]>) -> Option<Vec<f32>> {
    let n = a.dimensions().multiplicity();
    let count = a.count();
    let Some(view) = a.view() else {
        return Some(vec![0.0; count * n]);
    };
    let blob = blob?;
    let size = a.data_type().size();
    let stride = view.stride().unwrap_or(size * n);
    let base = view.offset() + a.offset();
    let norm = a.normalized();
    let mut out = Vec::with_capacity(count * n);
    for i in 0..count {
        for k in 0..n {
            let at = base + i * stride + k * size;
            let b = blob.get(at..at + size)?;
            let v = match a.data_type() {
                DataType::F32 => f32::from_le_bytes(b.try_into().ok()?),
                DataType::U32 => u32::from_le_bytes(b.try_into().ok()?) as f32,
                DataType::U16 => scaled(
                    f32::from(u16::from_le_bytes(b.try_into().ok()?)),
                    norm,
                    65535.0,
                ),
                DataType::I16 => scaled(
                    f32::from(i16::from_le_bytes(b.try_into().ok()?)),
                    norm,
                    32767.0,
                ),
                DataType::U8 => scaled(f32::from(b[0]), norm, 255.0),
                DataType::I8 => scaled(f32::from(b[0] as i8), norm, 127.0),
            };
            out.push(v);
        }
    }
    Some(out)
}

fn scaled(v: f32, normalized: bool, max: f32) -> f32 {
    if normalized { (v / max).max(-1.0) } else { v }
}

fn instances(attributes: &Value, accessors: &[gltf::Accessor], blob: Option<&[u8]>) -> Instances {
    let read = |key: &str, dims: Dimensions| {
        let i = attributes.get(key)?.as_u64()? as usize;
        let a = accessors.get(i)?;
        (a.dimensions() == dims).then(|| floats(a, blob)).flatten()
    };
    let t = read("TRANSLATION", Dimensions::Vec3);
    let r = read("ROTATION", Dimensions::Vec4);
    let s = read("SCALE", Dimensions::Vec3);
    let c = read("_CUSTOM", Dimensions::Vec4);
    let count = [(&t, 3), (&r, 4), (&s, 3), (&c, 4)]
        .iter()
        .find_map(|(v, n)| v.as_ref().map(|v| v.len() / n))
        .unwrap_or(0);
    let mut data = Vec::with_capacity(count * 20);
    for i in 0..count {
        let t = t
            .as_ref()
            .map_or(Vec3::ZERO, |v| Vec3::from_slice(&v[i * 3..]));
        let r = r
            .as_ref()
            .map_or(Quat::IDENTITY, |v| Quat::from_slice(&v[i * 4..]));
        let s = s
            .as_ref()
            .map_or(Vec3::ONE, |v| Vec3::from_slice(&v[i * 3..]));
        data.extend(compose(t, r, s).to_cols_array());
        data.extend(c.as_ref().map_or([0.0; 4], |v| {
            [v[i * 4], v[i * 4 + 1], v[i * 4 + 2], v[i * 4 + 3]]
        }));
    }
    Instances { count, data }
}

/// translation × rotation × scale, the quaternion taken as it is (not normalised), as scenemath.compose does.
pub fn compose(t: Vec3, q: Quat, s: Vec3) -> Mat4 {
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    Mat4::from_cols_array(&[
        (1.0 - 2.0 * (yy + zz)) * s.x,
        2.0 * (xy + wz) * s.x,
        2.0 * (xz - wy) * s.x,
        0.0,
        2.0 * (xy - wz) * s.y,
        (1.0 - 2.0 * (xx + zz)) * s.y,
        2.0 * (yz + wx) * s.y,
        0.0,
        2.0 * (xz + wy) * s.z,
        2.0 * (yz - wx) * s.z,
        (1.0 - 2.0 * (xx + yy)) * s.z,
        0.0,
        t.x,
        t.y,
        t.z,
        1.0,
    ])
}
