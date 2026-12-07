//! The scene drawn (scenerender.py's Scene, ported): scene.json's glTF models placed and animated, lit by the sun
//! (soft shadows), a hemisphere, the sky's light and point lights (colour cycles); HDR, multisampled, bloom over
//! what's brighter than white, ACES-filmic tone mapping. Its slot's things (presents for chats, their names on their
//! tags) at rest where the physics puts them.

use std::{collections::HashMap, rc::Rc};

use ab_glyph::FontArc;
use glam::{Mat4, Quat, Vec3, Vec4};
use glow::{HasContext, PixelPackData};
use image::RgbaImage;
use serde_json::Value;

use crate::{
    Error, Item, Pane, Rect, Result, Shot,
    context::Headless,
    gl::{Gl, Program, Sized, texture},
    glb::{self, Glb, Image, Material, Primitive},
    physics::{Body, Hover, Physics, Pull},
    shaders::{self, MAX_LIGHTS},
    spec::{Look, colour, f32_or, floats, obj, str_of, vec3, vec3_or},
    tag,
};

/// GL_RENDERER's words for GL drawn by the CPU: no multisampling and at most half the size there, as in the Python
/// app.
const SOFTWARE: [&str; 5] = [
    "llvmpipe",
    "softpipe",
    "swiftshader",
    "software rasterizer",
    "software renderer",
];

/// Physics steps run at once when the things change, so they're drawn at rest (the Python app's three settled
/// frames of 90).
const SETTLE_STEPS: u32 = 270;

struct Prim {
    vao: glow::VertexArray,
    count: i32,
    indexed: bool,
    bounds: (Vec3, Vec3),
    /// Whether it has normals, uvs, colours and custom data per vertex.
    has: [bool; 4],
}

impl Prim {
    fn centre(&self) -> Vec3 {
        (self.bounds.0 + self.bounds.1) / 2.0
    }
}

struct Surf {
    m: Material,
    base: glow::Texture,
    mr: glow::Texture,
    normal: glow::Texture,
    emissive: glow::Texture,
    hook: Option<String>,
}

#[derive(Clone)]
struct Draw {
    prim: Rc<Prim>,
    mat: Rc<Surf>,
    model: Mat4,
    instances: Option<(glow::Buffer, i32)>,
    node: String,
    /// Its own base colour texture (a tag's), over its material's.
    tex: Option<glow::Texture>,
}

type Model = (Glb, Vec<Rc<Surf>>, Vec<Vec<Rc<Prim>>>);

/// What placing a model walks its node tree with.
struct Walk<'a> {
    glb: &'a Glb,
    mats: &'a [Rc<Surf>],
    prims: &'a [Vec<Rc<Prim>>],
    default: &'a Rc<Surf>,
    only: Option<&'a str>,
    hook: Option<&'a str>,
}

struct Anim {
    kind: String,
    speed: f32,
    amount: f32,
    draws: Vec<usize>,
    base: Vec<Mat4>,
    pivot: Vec3,
}

struct Light {
    position: Vec3,
    colour: Vec3,
    intensity: f32,
    range: f32,
    cycle: Option<Value>,
}

struct Slot {
    key: String,
    label: Option<String>,
    draws: Vec<Draw>,
    local: Vec<Mat4>,
    body: Option<usize>,
    model: Mat4,
}

struct Targets {
    sized: Sized,
    rw: i32,
    rh: i32,
    scene_tex: glow::Texture,
    scene_fbo: glow::Framebuffer,
    ms_fbo: Option<glow::Framebuffer>,
    grab: Option<(glow::Texture, glow::Framebuffer)>,
    bloom: Vec<(glow::Texture, glow::Framebuffer, i32, i32)>,
    blur: Vec<(glow::Texture, glow::Framebuffer, i32, i32)>,
    out_fbo: glow::Framebuffer,
}

struct Camera {
    pos: Vec3,
    at: Vec3,
    fov: f32,
    view: Mat4,
    proj: Mat4,
    view_proj: Mat4,
    light_vp: Mat4,
    right: Vec3,
    up: Vec3,
    sun: Vec3,
}

/// A present held: its slot, where the press was, whether it's moved 6px since, and the plane its string's end
/// is dragged in (a point and its normal).
#[derive(Clone, Copy, Debug)]
struct Held {
    slot: usize,
    down_at: (f32, f32),
    moved: bool,
    point: Vec3,
    normal: Vec3,
}

/// A theme package's scene in a headless GL context of its own. Not `Send`: keep it on the thread that made it.
pub struct SceneRenderer {
    scene: Value,
    hooks: HashMap<String, String>,
    font: Option<FontArc>,
    look: Look,
    grab: bool,
    software: bool,
    render_scale: f32,
    anisotropy: f32,
    white: glow::Texture,
    black: glow::Texture,
    quad: glow::VertexArray,
    bright: Program,
    down: Program,
    up: Program,
    composite: Program,
    programs: HashMap<(Option<String>, bool), Rc<Program>>,
    draws: Vec<Draw>,
    anims: Vec<Anim>,
    lights: Vec<Light>,
    templates: HashMap<String, Vec<Draw>>,
    slot_spec: Option<Value>,
    slots: Vec<Slot>,
    items_shown: bool,
    physics: Option<Physics>,
    settle: u32,
    shadow_size: i32,
    shadow_tex: glow::Texture,
    shadow_fbo: glow::Framebuffer,
    targets: Option<Targets>,
    cam: Camera,
    shot: Shot,
    stage: Option<Rect>,
    frost: Vec<Pane>,
    size: (f32, f32),
    last_time: Option<f64>,
    frame_no: u64,
    /// Frames drawn (the shadows' cadence).
    frames: u64,
    /// The present pressed and held on its string.
    held: Option<Held>,
    /// A still frame (themescene's: animations off, or frames too slow to move): its animations at stillTime, its
    /// presents settled at once.
    still: bool,
    /// Frames drawn since something changed (a still scene settles its presents over its first three).
    drawn: u64,
    point_pos: Vec<f32>,
    point_col: Vec<f32>,
    // (last, so it's dropped after everything above: its context goes with it, and every GL object)
    gl: Gl,
    context: Headless,
}

impl SceneRenderer {
    /// The package's scene loaded into a new headless context: None when it has no scene (or its skin is the plain
    /// one, which hides the scene in a window).
    pub fn new(theme: &baude_theme::Theme) -> Result<Option<Self>> {
        let Some(artwork) = theme.artwork() else {
            return Ok(None);
        };
        let Some(spec) = artwork.scene_for_window() else {
            return Ok(None);
        };
        let context = Headless::new()?;
        let gl = context.gl.clone();
        let scene = Value::Object(spec.properties.clone());
        let mut hooks = HashMap::new();
        for name in spec.shaders.keys() {
            let text = spec
                .shader(artwork, name)
                .ok_or_else(|| Error::Package(format!("no {}", spec.shaders[name])))?;
            hooks.insert(name.clone(), text.to_owned());
        }
        let font = artwork
            .font("label")
            .and_then(|f| FontArc::try_from_vec(f.bytes.to_vec()).ok());
        // SAFETY: the context is current on this thread.
        let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) }.to_lowercase();
        let software = SOFTWARE.iter().any(|w| renderer.contains(w));
        // (as scenerender.py: the theme's renderScale, software GL or not, so both draw the same picture)
        let render_scale = f32_or(&scene, "renderScale", 0.75).clamp(0.3, 1.0);
        let ext = gl.supported_extensions();
        let anisotropy = if ext.contains("GL_EXT_texture_filter_anisotropic")
            || ext.contains("GL_ARB_texture_filter_anisotropic")
        {
            // SAFETY: as above; the extension's there.
            unsafe { gl.get_parameter_f32(glow::MAX_TEXTURE_MAX_ANISOTROPY_EXT) }
        } else {
            1.0
        };
        let solid = |rgba: [u8; 4]| texture(&gl, &rgba, (1, 1), true, false, false, 1.0);
        let (white, black, flat_normal) = (
            solid([255; 4])?,
            solid([0, 0, 0, 255])?,
            solid([128, 128, 255, 255])?,
        );
        let prog = |fs: &str| {
            Program::compile(
                &gl,
                &shaders::desktop(shaders::QUAD_VS),
                &shaders::desktop(fs),
            )
        };
        let (bright, down, up, composite) = (
            prog(shaders::BRIGHT_FS)?,
            prog(shaders::DOWN_FS)?,
            prog(shaders::UP_FS)?,
            prog(shaders::COMPOSITE_FS)?,
        );
        let quad = quad(&gl)?;
        let shadow_size = obj(&scene, "shadow")
            .get("size")
            .and_then(Value::as_i64)
            .unwrap_or(1024)
            .clamp(16, 8192) as i32;
        let (shadow_tex, shadow_fbo) = shadow_map(&gl, shadow_size)?;
        let mut me = Self {
            look: Look::read(&scene),
            grab: hooks.values().any(|h| h.contains("sceneColor")),
            scene,
            hooks,
            font,
            software,
            render_scale,
            anisotropy,
            white,
            black,
            quad,
            bright,
            down,
            up,
            composite,
            programs: HashMap::new(),
            draws: Vec::new(),
            anims: Vec::new(),
            lights: Vec::new(),
            templates: HashMap::new(),
            slot_spec: None,
            slots: Vec::new(),
            items_shown: false,
            physics: None,
            settle: 0,
            shadow_size,
            shadow_tex,
            shadow_fbo,
            targets: None,
            cam: Camera {
                pos: Vec3::new(0.0, 2.9, 8.6),
                at: Vec3::new(0.0, 3.1, 0.0),
                fov: 40.0,
                view: Mat4::IDENTITY,
                proj: Mat4::IDENTITY,
                view_proj: Mat4::IDENTITY,
                light_vp: Mat4::IDENTITY,
                right: Vec3::X,
                up: Vec3::Y,
                sun: Vec3::Y,
            },
            shot: Shot::Home,
            stage: None,
            frost: Vec::new(),
            size: (1.0, 1.0),
            last_time: None,
            frame_no: 0,
            frames: 0,
            held: None,
            still: false,
            drawn: 0,
            point_pos: vec![0.0; MAX_LIGHTS * 4],
            point_col: vec![0.0; MAX_LIGHTS * 4],
            gl,
            context,
        };
        me.load(artwork, spec, flat_normal)?;
        Ok(Some(me))
    }

    /// Whether its GL is drawn by the CPU (Mesa's llvmpipe, say): the caller may want to draw a still frame there.
    pub fn software(&self) -> bool {
        self.software
    }

    /// The part of the area (in the px given to render) the shot's framed in, as the Python app frames it in the
    /// chat's area, not behind the sidebar. None: the whole of it.
    pub fn set_stage(&mut self, stage: Option<Rect>) {
        self.stage = stage;
    }

    /// The glass panes over the scene (in the px given to render), the scene blurred inside them; up to 8.
    pub fn set_frost(&mut self, panes: Vec<Pane>) {
        self.frost = panes;
    }

    /// The things the scene's slot is bound to (presents under the tree for chats): the first `max` of them, each
    /// keeping its place as others come and go. New ones fall into place, settled before the next frame.
    pub fn set_items(&mut self, items: &[Item]) -> Result<()> {
        self.context.make_current()?;
        let Some(spec) = self.slot_spec.clone() else {
            return Ok(());
        };
        let max = spec.get("max").and_then(Value::as_u64).unwrap_or(12) as usize;
        let mut keep: HashMap<String, Slot> =
            self.slots.drain(..).map(|s| (s.key.clone(), s)).collect();
        let mut next = Vec::new();
        let added_later = self.items_shown && !keep.is_empty();
        for (i, item) in items.iter().take(max).enumerate() {
            let mut s = match keep.remove(&item.key) {
                Some(s) => s,
                None => self.new_slot(&spec, &item.key, i, &item.kind, added_later),
            };
            if s.label.as_deref() != Some(item.label.as_str()) {
                s.label = Some(item.label.clone());
                self.tag(&mut s, &spec)?;
            }
            next.push(s);
        }
        // (the things gone: their tags' textures deleted, their bodies taken out of the physics)
        let mut gone: Vec<usize> = Vec::new();
        for old in keep.into_values() {
            self.forget_tags(&old);
            gone.extend(old.body);
        }
        if let Some(ph) = &mut self.physics {
            gone.sort_unstable();
            for &b in gone.iter().rev() {
                ph.bodies.remove(b);
                for s in &mut next {
                    if let Some(sb) = &mut s.body
                        && *sb > b
                    {
                        *sb -= 1;
                    }
                }
            }
        }
        self.slots = next;
        self.items_shown = true;
        self.drawn = 0;
        self.settle = SETTLE_STEPS;
        Ok(())
    }

    /// The key of the present under (x, y) (the area's px, as last drawn), the nearest along the ray from the eye:
    /// each body's box a little larger, as scenerender.press picks. None where there's none, or no physics.
    pub fn present_at(&self, x: f32, y: f32) -> Option<String> {
        self.hit(x, y).map(|(slot, _)| self.slots[slot].key.clone())
    }

    /// The ray through the area's point (x, y px): its origin and direction.
    fn ray(&self, x: f32, y: f32) -> Option<(Vec3, Vec3)> {
        let (w, h) = self.size;
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let inv = self.cam.view_proj.inverse();
        let (nx, ny) = (x / w * 2.0 - 1.0, 1.0 - y / h * 2.0);
        let near = inv.project_point3(Vec3::new(nx, ny, -1.0));
        let far = inv.project_point3(Vec3::new(nx, ny, 1.0));
        Some((near, (far - near).normalize_or_zero()))
    }

    /// The nearest present under (x, y): its slot, and where on it (in its own frame) the ray first meets it.
    fn hit(&self, x: f32, y: f32) -> Option<(usize, Vec3)> {
        let ph = self.physics.as_ref()?;
        let (o, d) = self.ray(x, y)?;
        let mut best: Option<(f32, usize, Vec3)> = None;
        for (i, s) in self.slots.iter().enumerate() {
            let Some(b) = s.body.and_then(|b| ph.bodies.get(b)) else {
                continue;
            };
            let inv_q = b.q.inverse();
            let (lo, ld) = (inv_q * (o - b.p), inv_q * d);
            let (mut t0, mut t1) = (f32::MIN, f32::MAX);
            let mut hit = true;
            for k in 0..3 {
                let hk = b.half[k] * 1.15 + 0.05;
                if ld[k].abs() < 1e-6 {
                    hit &= lo[k].abs() <= hk;
                    continue;
                }
                let (a, c) = ((-hk - lo[k]) / ld[k], (hk - lo[k]) / ld[k]);
                t0 = t0.max(a.min(c));
                t1 = t1.min(a.max(c));
            }
            if hit && t0 <= t1 && t1 > 0.0 && best.is_none_or(|(t, _, _)| t0 < t) {
                best = Some((t0, i, lo + ld * t0));
            }
        }
        best.map(|(_, slot, local)| (slot, local))
    }

    /// A press at (x, y): the present under it held on a string from where it was pressed, pulled about in the
    /// upright plane facing the camera through that point (scenerender.press). Whether one's held.
    pub fn press(&mut self, x: f32, y: f32) -> bool {
        let hit = self.hit(x, y);
        self.held = None;
        let Some((slot, local)) = hit else {
            return false;
        };
        let Some(body) = self.slots[slot].body else {
            return false;
        };
        let Some(ph) = self.physics.as_mut() else {
            return false;
        };
        let Some(b) = ph.bodies.get_mut(body) else {
            return false;
        };
        let point = b.world(local);
        let mut normal = self.cam.pos - point;
        normal.y = 0.0;
        b.wake();
        ph.pull = Some(Pull {
            body,
            local,
            target: point,
        });
        self.held = Some(Held {
            slot,
            down_at: (x, y),
            moved: false,
            point,
            normal: normal.normalize_or_zero(),
        });
        self.drawn = 0;
        true
    }

    /// The pointer moved to (x, y) while a present's held: past 6px from the press, its string's end follows it in
    /// that plane, kept above the ground.
    pub fn drag(&mut self, x: f32, y: f32) {
        let Some(mut held) = self.held else { return };
        if !held.moved && (x - held.down_at.0).hypot(y - held.down_at.1) < 6.0 {
            return;
        }
        held.moved = true;
        self.held = Some(held);
        let Some((o, d)) = self.ray(x, y) else { return };
        let denom = d.dot(held.normal);
        if denom.abs() < 1e-5 {
            return;
        }
        let t = (held.point - o).dot(held.normal) / denom;
        let Some(ph) = self.physics.as_mut() else {
            return;
        };
        let ground = ph.ground;
        if let Some(pull) = ph.pull.as_mut() {
            let at = o + d * t;
            pull.target = Vec3::new(at.x, at.y.max(ground + 0.04), at.z);
        }
        self.drawn = 0;
    }

    /// The press let go (or cancelled): the string dropped; a press that never moved taps the present (it jumps)
    /// and gives its key.
    pub fn release(&mut self, cancel: bool) -> Option<String> {
        let held = self.held.take()?;
        if let Some(ph) = self.physics.as_mut() {
            ph.pull = None;
        }
        if cancel || held.moved {
            return None;
        }
        let key = self.slots.get(held.slot)?.key.clone();
        self.tap(&key);
        Some(key)
    }

    /// Still frames (animations off, or frames too slow to move) or moving ones.
    pub fn set_still(&mut self, still: bool) {
        if self.still != still {
            self.still = still;
            self.drawn = 0;
        }
    }

    pub fn still(&self) -> bool {
        self.still
    }

    /// Whether a still frame wouldn't do: a present falling or tumbling (one floating at home bobs forever).
    /// Whether a present's held on its string (frames go on while it is, still or not).
    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    pub fn busy(&self) -> bool {
        self.physics.as_ref().is_some_and(Physics::moving)
    }

    /// Frames drawn since something changed (a still scene wants three: its presents settled over them).
    pub fn drawn(&self) -> u64 {
        self.drawn
    }

    /// The present `key` hops (the pointer's come to it): a little kick up, a floating one a turn too. Whether it
    /// could (scenerender.hop: not in a still scene).
    pub fn hop(&mut self, key: &str) -> bool {
        if self.still {
            return false;
        }
        self.kick(key, |b| {
            if b.home.is_some() {
                b.v.y += 0.9;
            } else {
                b.v.y += 1.7;
                // (a little turn, its way the key's: its tag still to the front)
                b.w.y += if key_hash(key) % 2 == 1 { 1.0 } else { -1.0 };
            }
        })
    }

    /// The present `key` is tapped (its chat's opened): it jumps (scenerender.release_press).
    pub fn tap(&mut self, key: &str) -> bool {
        self.kick(key, |b| b.v.y += 2.2)
    }

    fn kick(&mut self, key: &str, push: impl FnOnce(&mut Body)) -> bool {
        let Some(b) = self
            .slots
            .iter()
            .find(|s| s.key == key)
            .and_then(|s| s.body)
        else {
            return false;
        };
        let Some(body) = self.physics.as_mut().and_then(|ph| ph.bodies.get_mut(b)) else {
            return false;
        };
        push(body);
        body.wake();
        self.drawn = 0;
        true
    }

    /// A frame of the scene filling `width` × `height` px at `time_s` seconds (its animations and lights' cycles
    /// follow it; physics and the camera's move to a new shot follow the time between frames), from `shot`. The
    /// image is the scene's own size: the area's times its renderScale, to be scaled
    /// up by the caller.
    pub fn render(
        &mut self,
        width: u32,
        height: u32,
        time_s: f64,
        shot: Shot,
    ) -> Result<RgbaImage> {
        self.context.make_current()?;
        let (w, h) = (width.max(1), height.max(1));
        self.size = (w as f32, h as f32);
        let rw = ((w as f32 * self.render_scale) as i32).max(1);
        let rh = ((h as f32 * self.render_scale) as i32).max(1);
        if self
            .targets
            .as_ref()
            .is_none_or(|t| (t.rw, t.rh) != (rw, rh))
        {
            if let Some(mut old) = self.targets.take() {
                old.sized.delete(&self.gl);
            }
            self.targets = Some(self.make_targets(rw, rh)?);
        }
        let dt = match self.last_time {
            Some(last) => (time_s - last).clamp(0.0, 1.0 / 15.0) as f32,
            None => 0.0,
        };
        let jump = self.last_time.is_none();
        self.last_time = Some(time_s);
        if self.shot != shot {
            self.drawn = 0;
        }
        self.shot = shot;
        let t = if self.still {
            f32_or(&self.scene, "stillTime", 4.0)
        } else {
            time_s as f32
        };
        let busy = self.busy();
        if let Some(ph) = &mut self.physics {
            ph.face = Some(self.cam.pos);
            if self.settle > 0 {
                for _ in 0..self.settle {
                    ph.step(1.0 / 60.0);
                }
                self.settle = 0;
            } else if !self.still || ph.pull.is_some() {
                // (a still scene's presents move only while one's held: scenerender.frame)
                ph.step(if dt > 0.0 { dt } else { 1.0 / 60.0 });
            } else if self.drawn < 3 {
                for _ in 0..90 {
                    ph.step(1.0 / 60.0);
                }
            }
        }
        self.camera(dt, jump);
        self.animate(t);
        self.slots_frame();
        let lights = self.lights_now(t);
        // (the shadows again every fourth frame while nothing's moving: scenerender's)
        if self.still || self.frames % 4 == 0 || busy {
            self.shadow_pass(t, lights)?;
        }
        self.frames += 1;
        self.drawn += 1;
        self.main_pass(t, lights)?;
        self.post();
        self.read()
    }

    // ---- loading

    fn load(
        &mut self,
        artwork: &baude_theme::Artwork,
        spec: &baude_theme::Scene,
        flat_normal: glow::Texture,
    ) -> Result<()> {
        let mut models: HashMap<String, Model> = HashMap::new();
        for (name, path) in &spec.models {
            let failed = |message: String| Error::Model {
                name: name.clone(),
                message,
            };
            let data = artwork
                .asset(path)
                .ok_or_else(|| failed(format!("no {path}")))?;
            let glb = Glb::parse(data).map_err(failed)?;
            let mut cache = HashMap::new();
            let mats = glb
                .materials
                .iter()
                .map(|m| {
                    self.material(artwork, &glb, m, &mut cache, flat_normal)
                        .map(Rc::new)
                })
                .collect::<Result<Vec<_>>>()?;
            let prims = glb
                .meshes
                .iter()
                .map(|ps| {
                    ps.iter()
                        .map(|p| self.upload(p).map(Rc::new))
                        .collect::<Result<Vec<_>>>()
                })
                .collect::<Result<Vec<_>>>()?;
            models.insert(name.clone(), (glb, mats, prims));
        }
        let default = Rc::new(Surf {
            m: Material::default(),
            base: self.white,
            mr: self.white,
            normal: flat_normal,
            emissive: self.white,
            hook: None,
        });
        let scene = self.scene.clone();
        for p in scene
            .get("place")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let model = str_of(p, "model").unwrap_or_default();
            let made = self.place(
                &models,
                &default,
                model,
                place_matrix(p),
                str_of(p, "node"),
                str_of(p, "hook"),
            )?;
            let first = self.draws.len();
            self.draws.extend(made);
            for a in p
                .get("animate")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let node = str_of(a, "node");
                let ds: Vec<usize> = (first..self.draws.len())
                    .filter(|&i| node.is_none_or(|n| self.draws[i].node == n))
                    .collect();
                let pivot = a.get("pivot").and_then(vec3).or_else(|| {
                    ds.first().map(|&i| {
                        let d = &self.draws[i];
                        d.model.transform_point3(d.prim.centre())
                    })
                });
                self.anims.push(Anim {
                    kind: str_of(a, "type").unwrap_or_default().to_owned(),
                    speed: f32_or(a, "speed", 1.0),
                    amount: f32_or(a, "amount", 0.0),
                    base: ds.iter().map(|&i| self.draws[i].model).collect(),
                    draws: ds,
                    pivot: pivot.unwrap_or(Vec3::ZERO),
                });
            }
        }
        for li in scene
            .get("pointLights")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            self.lights.push(Light {
                position: vec3_or(li, "position", Vec3::ZERO),
                colour: colour(str_of(li, "color").unwrap_or("#ffffff")),
                intensity: f32_or(li, "intensity", 1.0),
                range: f32_or(li, "distance", 5.0),
                cycle: li.get("cycle").filter(|c| c.is_object()).cloned(),
            });
        }
        if let Some(ph) = scene.get("physics").filter(|p| p.is_object()) {
            let four = |key: &str| {
                let v = floats(ph.get(key).unwrap_or(&Value::Null));
                (v.len() >= 4).then(|| [v[0], v[1], v[2], v[3]])
            };
            let mut physics =
                Physics::new(f32_or(ph, "ground", 0.0), four("pillar"), four("bounds"));
            physics.gravity = f32_or(ph, "gravity", 9.8);
            physics.round = str_of(ph, "shape") == Some("ball");
            if let Some(hv) = ph.get("hover").filter(|h| h.is_object()) {
                physics.hover = Some(Hover {
                    spring: f32_or(hv, "spring", 2.0),
                    damping: f32_or(hv, "damping", 1.6),
                    wander: f32_or(hv, "wander", 0.25),
                    upright: f32_or(hv, "upright", 1.5),
                });
            }
            self.physics = Some(physics);
        }
        for s in scene
            .get("slots")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let mut names: Vec<&str> = s
                .get("variants")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            for kind in obj(s, "kinds")
                .as_object()
                .into_iter()
                .flat_map(|k| k.values())
            {
                names.extend(
                    kind.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str),
                );
            }
            let model = str_of(s, "model").unwrap_or_default();
            for name in names {
                let made =
                    self.place(&models, &default, model, Mat4::IDENTITY, Some(name), None)?;
                self.templates.insert(name.to_owned(), made);
            }
            self.slot_spec = Some(s.clone());
        }
        self.camera(0.0, true);
        Ok(())
    }

    /// A model's nodes' draws, placed at `at`: all of it, or only the node named `only` (and what's under it,
    /// moved to the origin); a hook given to its materials that have none.
    fn place(
        &self,
        models: &HashMap<String, Model>,
        default: &Rc<Surf>,
        model: &str,
        at: Mat4,
        only: Option<&str>,
        hook: Option<&str>,
    ) -> Result<Vec<Draw>> {
        let (glb, mats, prims) = models
            .get(model)
            .ok_or_else(|| Error::Package(format!("no model {model}")))?;
        let walk = Walk {
            glb,
            mats,
            prims,
            default,
            only,
            hook,
        };
        let mut out = Vec::new();
        match only.and_then(|o| glb.node_named(o)) {
            Some(root) => self.walk(
                &walk,
                root,
                at * glb.nodes[root].matrix.inverse(),
                true,
                &mut out,
            )?,
            None => {
                for &r in &glb.roots {
                    self.walk(&walk, r, at, false, &mut out)?;
                }
            }
        }
        Ok(out)
    }

    fn walk(
        &self,
        w: &Walk,
        i: usize,
        parent: Mat4,
        inside: bool,
        out: &mut Vec<Draw>,
    ) -> Result<()> {
        let n = &w.glb.nodes[i];
        let m = parent * n.matrix;
        let take = inside || w.only.is_none_or(|o| n.name == o);
        if take && let Some(mesh) = n.mesh.filter(|&k| k < w.prims.len()) {
            for (pi, prim) in w.prims[mesh].iter().enumerate() {
                let src = &w.glb.meshes[mesh][pi];
                let mat0 = src
                    .material
                    .and_then(|k| w.mats.get(k))
                    .unwrap_or(w.default);
                let mat = match w.hook {
                    Some(h) if mat0.hook.is_none() => Rc::new(Surf {
                        m: mat0.m.clone(),
                        base: mat0.base,
                        mr: mat0.mr,
                        normal: mat0.normal,
                        emissive: mat0.emissive,
                        hook: Some(h.to_owned()),
                    }),
                    _ => mat0.clone(),
                };
                let instances = match &n.instances {
                    Some(inst) if inst.count > 0 => {
                        Some((self.buffer(&inst.data)?, inst.count as i32))
                    }
                    _ => None,
                };
                out.push(Draw {
                    prim: prim.clone(),
                    mat,
                    model: m,
                    instances,
                    node: n.name.clone(),
                    tex: None,
                });
            }
        }
        for &c in &n.children {
            self.walk(w, c, m, take && w.only.is_some(), out)?;
        }
        Ok(())
    }

    fn material(
        &self,
        artwork: &baude_theme::Artwork,
        glb: &Glb,
        m: &Material,
        cache: &mut HashMap<(usize, bool, bool), glow::Texture>,
        flat_normal: glow::Texture,
    ) -> Result<Surf> {
        let mut tex = |r: Option<glb::TextureRef>,
                       srgb: bool,
                       fallback: glow::Texture|
         -> Result<glow::Texture> {
            let Some(r) = r else { return Ok(fallback) };
            if let Some(&t) = cache.get(&(r.image, srgb, r.repeat)) {
                return Ok(t);
            }
            let bytes = match glb.images.get(r.image) {
                Some(Image::Bytes(b)) => Some(b.as_slice()),
                Some(Image::Uri(uri)) => artwork.asset(uri),
                _ => None,
            };
            let t = match bytes.and_then(|b| image::load_from_memory(b).ok()) {
                Some(img) => {
                    let img = img.to_rgba8();
                    texture(
                        &self.gl,
                        &img,
                        img.dimensions(),
                        r.repeat,
                        srgb,
                        true,
                        self.anisotropy,
                    )?
                }
                None => fallback,
            };
            cache.insert((r.image, srgb, r.repeat), t);
            Ok(t)
        };
        Ok(Surf {
            base: tex(m.base_color_tex, true, self.white)?,
            mr: tex(m.metal_rough_tex, false, self.white)?,
            normal: tex(m.normal_tex, false, flat_normal)?,
            emissive: tex(m.emissive_tex, true, self.white)?,
            hook: m.hook.clone(),
            m: m.clone(),
        })
    }

    fn buffer(&self, data: &[f32]) -> Result<glow::Buffer> {
        let gl = &self.gl;
        // SAFETY: the context is current.
        unsafe {
            let b = gl.create_buffer().map_err(Error::Gl)?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(b));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(data), glow::STATIC_DRAW);
            Ok(b)
        }
    }

    fn upload(&self, p: &Primitive) -> Result<Prim> {
        let gl = &self.gl;
        // SAFETY: the context is current; each buffer's bound while its attribute's pointed at it.
        unsafe {
            let vao = gl.create_vertex_array().map_err(Error::Gl)?;
            gl.bind_vertex_array(Some(vao));
            let attr = |loc: u32, data: Option<&[f32]>, n: i32| -> Result<bool> {
                match data.filter(|d| !d.is_empty()) {
                    Some(d) => {
                        self.buffer(d)?;
                        gl.enable_vertex_attrib_array(loc);
                        gl.vertex_attrib_pointer_f32(loc, n, glow::FLOAT, false, 0, 0);
                        Ok(true)
                    }
                    None => {
                        gl.disable_vertex_attrib_array(loc);
                        Ok(false)
                    }
                }
            };
            attr(0, Some(p.positions.as_flattened()), 3)?;
            let has = [
                attr(1, p.normals.as_deref().map(<[[f32; 3]]>::as_flattened), 3)?,
                attr(2, p.uvs.as_deref().map(<[[f32; 2]]>::as_flattened), 2)?,
                attr(3, p.colors.as_deref().map(<[[f32; 4]]>::as_flattened), 4)?,
                attr(4, p.custom.as_deref(), 4)?,
            ];
            if let Some(indices) = &p.indices {
                let b = gl.create_buffer().map_err(Error::Gl)?;
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(b));
                gl.buffer_data_u8_slice(
                    glow::ELEMENT_ARRAY_BUFFER,
                    bytes(indices),
                    glow::STATIC_DRAW,
                );
            }
            gl.bind_vertex_array(None);
            Ok(Prim {
                vao,
                count: p.indices.as_ref().map_or(p.positions.len(), Vec::len) as i32,
                indexed: p.indices.is_some(),
                bounds: p.bounds,
                has,
            })
        }
    }

    fn program(&mut self, hook: Option<&str>, shadow: bool) -> Result<Rc<Program>> {
        let key = (hook.map(str::to_owned), shadow);
        if let Some(p) = self.programs.get(&key) {
            return Ok(p.clone());
        }
        let src = match hook {
            Some(h) => Some(
                self.hooks
                    .get(h)
                    .ok_or_else(|| Error::Package(format!("no shader {h}")))?
                    .as_str(),
            ),
            None => None,
        };
        let (vs, fs) = shaders::program(src, shadow);
        let p = Rc::new(Program::compile(&self.gl, &vs, &fs)?);
        self.programs.insert(key, p.clone());
        Ok(p)
    }

    // ---- targets

    fn make_targets(&self, rw: i32, rh: i32) -> Result<Targets> {
        let gl = &self.gl;
        let mut sized = Sized::default();
        let (scene_tex, scene_fbo) = sized.target(gl, rw, rh, glow::RGBA16F, glow::HALF_FLOAT)?;
        let depth = sized.renderbuffer(gl)?;
        // SAFETY: the context is current; the scene's framebuffer is bound.
        let samples = unsafe {
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, rw, rh);
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            if self.software {
                0
            } else {
                (self
                    .scene
                    .get("samples")
                    .and_then(Value::as_i64)
                    .unwrap_or(4) as i32)
                    .min(gl.get_parameter_i32(glow::MAX_SAMPLES))
            }
        };
        let mut ms_fbo = None;
        if samples > 1 {
            let f = sized.framebuffer(gl)?;
            // SAFETY: as above.
            unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                for (attach, fmt) in [
                    (glow::COLOR_ATTACHMENT0, glow::RGBA16F),
                    (glow::DEPTH_ATTACHMENT, glow::DEPTH_COMPONENT24),
                ] {
                    let rb = sized.renderbuffer(gl)?;
                    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
                    gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, fmt, rw, rh);
                    gl.framebuffer_renderbuffer(
                        glow::FRAMEBUFFER,
                        attach,
                        glow::RENDERBUFFER,
                        Some(rb),
                    );
                }
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE {
                    ms_fbo = Some(f);
                }
            }
        }
        let grab = if self.grab {
            Some(sized.target(gl, rw, rh, glow::RGBA16F, glow::HALF_FLOAT)?)
        } else {
            None
        };
        let mut chain = |n: usize| -> Result<Vec<_>> {
            let mut out = Vec::new();
            let (mut w, mut h) = ((rw / 2).max(1), (rh / 2).max(1));
            while out.len() < n && w >= 4 && h >= 4 {
                let (t, f) = sized.target(gl, w, h, glow::RGBA16F, glow::HALF_FLOAT)?;
                out.push((t, f, w, h));
                (w, h) = (w / 2, h / 2);
            }
            Ok(out)
        };
        let bloom = chain(6)?;
        let blur = chain(4)?;
        let (_, out_fbo) = sized.target(gl, rw, rh, glow::RGBA8, glow::UNSIGNED_BYTE)?;
        Ok(Targets {
            sized,
            rw,
            rh,
            scene_tex,
            scene_fbo,
            ms_fbo,
            grab,
            bloom,
            blur,
            out_fbo,
        })
    }

    // ---- the things: presents

    fn new_slot(
        &mut self,
        spec: &Value,
        key: &str,
        index: usize,
        kind: &str,
        added_later: bool,
    ) -> Slot {
        let variants: Vec<&str> = obj(spec, "kinds")
            .get(kind)
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
            .or_else(|| spec.get("variants").and_then(Value::as_array))
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let hash = key_hash(key);
        let variant = (!variants.is_empty()).then(|| variants[hash as usize % variants.len()]);
        let template = variant
            .and_then(|v| self.templates.get(v))
            .cloned()
            .unwrap_or_default();
        let (mut lo, mut hi) = (Vec3::splat(1e9), Vec3::splat(-1e9));
        for d in &template {
            if d.node.starts_with("box") || Some(d.node.as_str()) == variant || template.len() == 1
            {
                let (a, b) = d.prim.bounds;
                for c in 0..8 {
                    let corner = Vec3::new(
                        if c & 1 == 0 { a.x } else { b.x },
                        if c & 2 == 0 { a.y } else { b.y },
                        if c & 4 == 0 { a.z } else { b.z },
                    );
                    let p = d.model.transform_point3(corner);
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
        }
        if lo.x > hi.x {
            (lo, hi) = (Vec3::splat(-0.3), Vec3::splat(0.3));
        }
        let c = (lo + hi) / 2.0;
        let half = (hi - lo) / 2.0;
        let local = template
            .iter()
            .map(|d| Mat4::from_translation(-c) * d.model)
            .collect();
        let layout = obj(spec, "layout");
        let at = (str_of(layout, "type") == Some("scatter")).then(|| scatter(index, layout));
        let (x, z, turn) = match at {
            Some(a) => (a.x, a.z, 0.0),
            None => arcs(index, layout),
        };
        let mut s = Slot {
            key: key.to_owned(),
            label: None,
            draws: template,
            local,
            body: None,
            model: Mat4::IDENTITY,
        };
        match &mut self.physics {
            Some(ph) => {
                let mut b = Body::new(half, f32_or(spec, "mass", 1.0));
                b.p = Vec3::new(
                    x,
                    ph.ground + half.y + if added_later { 1.6 } else { 0.02 },
                    z,
                );
                b.q = Quat::from_rotation_y(turn);
                if let Some(at) = at {
                    if ph.hover.is_some() {
                        // (a floating one's home is its place; a new one rises to it from the ground, the first
                        // ones are there)
                        b.home = Some(at);
                        b.phase = (hash % 1000) as f32 / 1000.0;
                        if !added_later {
                            b.p.y = at.y;
                        }
                    } else {
                        b.p.y = at.y;
                    }
                }
                ph.bodies.push(b);
                s.body = Some(ph.bodies.len() - 1);
            }
            None => {
                s.model = Mat4::from_translation(Vec3::new(x, at.map_or(half.y, |a| a.y), z))
                    * Mat4::from_rotation_y(turn);
            }
        }
        s
    }

    fn tag(&mut self, s: &mut Slot, spec: &Value) -> Result<()> {
        let t = obj(spec, "tag");
        if t.is_null() {
            return Ok(());
        }
        let node = str_of(t, "node").unwrap_or("tag");
        let Some(pixels) = tag::draw(
            t,
            s.label.as_deref().unwrap_or_default(),
            self.font.as_ref(),
        ) else {
            return Ok(());
        };
        self.forget_tags(s);
        let tex = texture(
            &self.gl,
            &pixels.rgba,
            (pixels.width, pixels.height),
            false,
            true,
            true,
            self.anisotropy,
        )?;
        for d in s.draws.iter_mut().filter(|d| d.node == node) {
            d.tex = Some(tex);
        }
        Ok(())
    }

    fn forget_tags(&self, s: &Slot) {
        if let Some(t) = s.draws.iter().find_map(|d| d.tex) {
            // SAFETY: the context is current; the texture's only this slot's.
            unsafe { self.gl.delete_texture(t) }
        }
    }

    // ---- each frame

    fn shot_spec(&self) -> Option<(Vec3, Vec3, f32)> {
        let c = obj(&self.scene, "camera");
        let (_, _, sw, sh) = self.stage();
        let shots = obj(c, "shots");
        let named = |name: &str| shots.get(name).filter(|s| s.is_object());
        // (the desktop's own shot for its home, where the package gives one: its window is wider than a phone's)
        let base = (if self.shot == Shot::Home {
            named("desktop")
        } else {
            None
        })
        .or_else(|| named(self.shot.name()))
        .unwrap_or(c);
        let s = if sh > sw {
            base.get("portrait")
                .filter(|p| p.is_object())
                .unwrap_or(base)
        } else {
            base
        };
        let (p, a) = (
            s.get("position").and_then(vec3)?,
            s.get("target").and_then(vec3)?,
        );
        Some((p, a, f32_or(s, "fov", f32_or(c, "fov", 40.0))))
    }

    fn stage(&self) -> (f32, f32, f32, f32) {
        self.stage
            .map_or((0.0, 0.0, self.size.0, self.size.1), |r| {
                (r.x, r.y, r.width, r.height)
            })
    }

    fn camera(&mut self, dt: f32, jump: bool) {
        let c = obj(&self.scene, "camera").clone();
        if let Some((pos, at, fov)) = self.shot_spec() {
            self.cam.fov = fov;
            let k = if jump || self.still {
                1.0
            } else {
                1.0 - (-3.2 * dt).exp()
            };
            self.cam.pos += (pos - self.cam.pos) * k;
            self.cam.at += (at - self.cam.at) * k;
        }
        let (sx, sy, sw, sh) = self.stage();
        let (width, height) = self.size;
        let aspect = width / height;
        let stage_aspect = sw.max(1.0) / sh.max(1.0);
        // (the shot framed in the stage: its fov the stage's height's, widened so the scene's width fits a tall
        // stage; the picture's centre moved to the stage's by a lens shift)
        let mut half = (self.cam.fov.to_radians() / 2.0).tan()
            * (f32_or(&c, "fitAspect", 1.55) / stage_aspect).max(1.0);
        half *= height / sh.max(1.0);
        let fov = (2.0 * half.atan()).to_degrees().min(120.0);
        let shift_x = (sx + sw / 2.0) / width * 2.0 - 1.0;
        let shift_y = 1.0 - (sy + sh / 2.0) / height * 2.0;
        let cam = &mut self.cam;
        cam.view = Mat4::look_at_rh(cam.pos, cam.at, Vec3::Y);
        cam.proj = perspective(
            fov,
            aspect,
            f32_or(&c, "near", 0.1),
            f32_or(&c, "far", 1200.0),
            shift_x,
            shift_y,
        );
        cam.view_proj = cam.proj * cam.view;
        let v = cam.view.to_cols_array();
        cam.right = Vec3::new(v[0], v[4], v[8]);
        cam.up = Vec3::new(v[1], v[5], v[9]);
        let sun = obj(&self.scene, "sun");
        cam.sun = vec3_or(sun, "direction", Vec3::new(-12.0, 18.0, 8.0)).normalize_or(Vec3::Y);
        let shadow = obj(&self.scene, "shadow");
        let centre = vec3_or(shadow, "center", Vec3::new(0.0, 2.0, 0.0));
        let e = f32_or(shadow, "extent", 10.0);
        let eye = centre + cam.sun * 30.0;
        cam.light_vp = Mat4::orthographic_rh_gl(-e, e, -e, e, 1.0, 60.0)
            * Mat4::look_at_rh(eye, centre, Vec3::Y);
    }

    fn animate(&mut self, t: f32) {
        for a in &self.anims {
            let (p, speed, amount) = (a.pivot, a.speed, a.amount);
            let about = |m: Mat4| Mat4::from_translation(p) * m * Mat4::from_translation(-p);
            let m = match a.kind.as_str() {
                "faceCamera" => {
                    let c = self.cam.pos;
                    about(Mat4::from_rotation_y(
                        (c.x - p.x).atan2(c.z - p.z) + (t * speed).sin() * amount,
                    ))
                }
                "spin" => about(Mat4::from_rotation_y(t * speed)),
                "sway" => about(Mat4::from_rotation_y((t * speed).sin() * amount)),
                "bob" => Mat4::from_translation(Vec3::new(0.0, (t * speed).sin() * amount, 0.0)),
                "pulse" => about(Mat4::from_scale(Vec3::splat(
                    1.0 + (t * speed).sin() * amount,
                ))),
                _ => continue,
            };
            for (&i, base) in a.draws.iter().zip(&a.base) {
                self.draws[i].model = m * *base;
            }
        }
    }

    fn slots_frame(&mut self) {
        for s in &mut self.slots {
            let m = match (s.body, &self.physics) {
                (Some(b), Some(ph)) => ph.bodies[b].matrix(),
                _ => s.model,
            };
            for (d, local) in s.draws.iter_mut().zip(&s.local) {
                d.model = m * *local;
            }
        }
    }

    fn lights_now(&mut self, t: f32) -> usize {
        let mut n = 0;
        for li in self.lights.iter().take(MAX_LIGHTS) {
            let mut c = li.colour;
            if let Some(cycle) = &li.cycle {
                let pal: Vec<&str> = cycle
                    .get("colors")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .filter(|p: &Vec<&str>| !p.is_empty())
                    .unwrap_or_else(|| vec!["#ffffff"]);
                let k = t / f32_or(cycle, "period", 0.8) + f32_or(cycle, "phase", 0.0);
                let step = k.floor();
                let f = k - step;
                let at = |i: f32| colour(pal[(i as i64).rem_euclid(pal.len() as i64) as usize]);
                let (a, b) = (at(step), at(step + 1.0));
                let x = ((f - 0.82) / 0.18).clamp(0.0, 1.0);
                c = a.lerp(b, x * x * (3.0 - 2.0 * x));
            }
            let p = li.position;
            self.point_pos[n * 4..n * 4 + 4].copy_from_slice(&[p.x, p.y, p.z, li.range]);
            let c = c * li.intensity;
            self.point_col[n * 4..n * 4 + 4].copy_from_slice(&[c.x, c.y, c.z, 0.0]);
            n += 1;
        }
        n
    }

    fn all_draws(&self) -> Vec<Draw> {
        let mut out = self.draws.clone();
        for s in &self.slots {
            out.extend(s.draws.iter().cloned());
        }
        out
    }

    fn bind(&self, p: &Program, d: &Draw) {
        let gl = &self.gl;
        p.m4("uModel", &d.model);
        // SAFETY: the context is current; the draw's VAO and buffers are its own.
        unsafe {
            gl.bind_vertex_array(Some(d.prim.vao));
            let defaults = [[0.0, 1.0, 0.0, 0.0], [0.0; 4], [1.0; 4], [0.0; 4]];
            for (k, (&has, v)) in d.prim.has.iter().zip(defaults).enumerate() {
                if !has {
                    gl.vertex_attrib_4_f32(1 + k as u32, v[0], v[1], v[2], v[3]);
                }
            }
            match d.instances {
                Some((vbo, _)) => {
                    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                    for k in 0..5 {
                        gl.enable_vertex_attrib_array(5 + k);
                        gl.vertex_attrib_pointer_f32(
                            5 + k,
                            4,
                            glow::FLOAT,
                            false,
                            80,
                            k as i32 * 16,
                        );
                        gl.vertex_attrib_divisor(5 + k, 1);
                    }
                }
                None => {
                    for k in 0..5 {
                        gl.disable_vertex_attrib_array(5 + k);
                    }
                    for (k, col) in Mat4::IDENTITY.to_cols_array_2d().iter().enumerate() {
                        gl.vertex_attrib_4_f32(5 + k as u32, col[0], col[1], col[2], col[3]);
                    }
                    gl.vertex_attrib_4_f32(9, 0.0, 0.0, 0.0, 0.0);
                }
            }
        }
    }

    fn submit(&self, d: &Draw) {
        let (gl, prim) = (&self.gl, &d.prim);
        // SAFETY: the VAO bound by bind() holds count vertices (or indices).
        unsafe {
            match (d.instances, prim.indexed) {
                (Some((_, n)), true) => gl.draw_elements_instanced(
                    glow::TRIANGLES,
                    prim.count,
                    glow::UNSIGNED_INT,
                    0,
                    n,
                ),
                (Some((_, n)), false) => {
                    gl.draw_arrays_instanced(glow::TRIANGLES, 0, prim.count, n)
                }
                (None, true) => {
                    gl.draw_elements(glow::TRIANGLES, prim.count, glow::UNSIGNED_INT, 0)
                }
                (None, false) => gl.draw_arrays(glow::TRIANGLES, 0, prim.count),
            }
        }
    }

    fn common(&self, p: &Program, t: f32, lights: usize, mat: &Surf) {
        if p.stamped.get() != self.frame_no {
            p.stamped.set(self.frame_no);
            self.frame_uniforms(p, t, lights);
        }
        p.v4("uParams", mat.m.params);
    }

    fn shadow_pass(&mut self, t: f32, lights: usize) -> Result<()> {
        self.frame_no += 1;
        let gl = self.gl.clone();
        // SAFETY: the context is current.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.shadow_fbo));
            gl.viewport(0, 0, self.shadow_size, self.shadow_size);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);
            gl.disable(glow::BLEND);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(1.5, 3.0);
        }
        for d in self.all_draws() {
            let m = &d.mat.m;
            if !m.casts_shadow || m.blend || m.additive || m.unlit {
                continue;
            }
            let p = self.program(d.mat.hook.as_deref(), true)?;
            p.use_();
            self.common(&p, t, lights, &d.mat);
            p.tex("uBaseTex", 0, d.tex.unwrap_or(d.mat.base));
            p.v4("uBase", m.base_color);
            p.f("uCutoff", m.alpha_cutoff.unwrap_or(-1.0));
            // SAFETY: as above.
            unsafe {
                if m.double_sided || m.alpha_cutoff.is_some() {
                    gl.disable(glow::CULL_FACE);
                } else {
                    gl.enable(glow::CULL_FACE);
                    gl.cull_face(glow::BACK);
                }
            }
            self.bind(&p, &d);
            self.submit(&d);
        }
        // SAFETY: as above.
        unsafe { gl.disable(glow::POLYGON_OFFSET_FILL) }
        Ok(())
    }

    fn main_pass(&mut self, t: f32, lights: usize) -> Result<()> {
        self.frame_no += 1;
        let gl = self.gl.clone();
        let tg = self
            .targets
            .as_ref()
            .expect("targets are made before a frame");
        let (rw, rh, target, scene_fbo, grab) = (
            tg.rw,
            tg.rh,
            tg.ms_fbo.unwrap_or(tg.scene_fbo),
            tg.scene_fbo,
            tg.grab,
        );
        let ms = tg.ms_fbo.is_some();
        let bg = self.look.background;
        // SAFETY: the context is current.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
            gl.viewport(0, 0, rw, rh);
            gl.clear_color(bg.x, bg.y, bg.z, 1.0);
            gl.depth_mask(true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
        }
        let cam = self.cam.pos;
        let (mut opaque, mut blended) = (Vec::new(), Vec::new());
        for (i, d) in self.all_draws().into_iter().enumerate() {
            let m = &d.mat.m;
            if m.blend || m.additive {
                let c = d.model.transform_point3(d.prim.centre());
                blended.push((m.order, -c.distance_squared(cam), i, d));
            } else {
                opaque.push((m.order, d.mat.hook.clone().unwrap_or_default(), i, d));
            }
        }
        opaque.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        blended.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        // SAFETY: as above.
        unsafe { gl.disable(glow::BLEND) }
        for (.., d) in &opaque {
            self.surface(d, t, lights)?;
        }
        if let Some((_, grab_fbo)) = grab
            && !blended.is_empty()
        {
            // (what's opaque copied (resolved, if multisampled) for the see-through to refract)
            // SAFETY: as above.
            unsafe {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(target));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(grab_fbo));
                gl.blit_framebuffer(
                    0,
                    0,
                    rw,
                    rh,
                    0,
                    0,
                    rw,
                    rh,
                    glow::COLOR_BUFFER_BIT,
                    glow::NEAREST,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
            }
        }
        // SAFETY: as above.
        unsafe { gl.enable(glow::BLEND) }
        for (.., d) in &blended {
            // SAFETY: as above.
            unsafe {
                if d.mat.m.additive {
                    gl.blend_func(glow::ONE, glow::ONE);
                } else {
                    gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                }
            }
            self.surface(d, t, lights)?;
        }
        // SAFETY: as above.
        unsafe {
            gl.disable(glow::BLEND);
            gl.depth_mask(true);
            if ms {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(target));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(scene_fbo));
                gl.blit_framebuffer(
                    0,
                    0,
                    rw,
                    rh,
                    0,
                    0,
                    rw,
                    rh,
                    glow::COLOR_BUFFER_BIT,
                    glow::NEAREST,
                );
            }
        }
        Ok(())
    }

    fn surface(&mut self, d: &Draw, t: f32, lights: usize) -> Result<()> {
        let gl = self.gl.clone();
        let m = &d.mat.m;
        let p = self.program(d.mat.hook.as_deref(), false)?;
        p.use_();
        self.common(&p, t, lights, &d.mat);
        p.tex("uBaseTex", 0, d.tex.unwrap_or(d.mat.base));
        p.tex("uMrTex", 1, d.mat.mr);
        p.tex("uNormalTex", 2, d.mat.normal);
        p.tex("uEmissiveTex", 3, d.mat.emissive);
        if self.grab {
            let grab = self
                .targets
                .as_ref()
                .and_then(|t| t.grab)
                .map_or(self.black, |g| g.0);
            p.tex("uSceneColor", 5, grab);
        }
        p.v4("uBase", m.base_color);
        p.f("uMetallic", m.metallic);
        p.f("uRoughness", m.roughness);
        p.f("uNormalScale", m.normal_tex.map_or(1.0, |n| n.scale));
        p.f("uHasNormal", if m.normal_tex.is_some() { 1.0 } else { 0.0 });
        let emissive = if m.emissive_tex.is_some() && m.emissive.iter().all(|&e| e == 0.0) {
            Vec3::ONE
        } else {
            Vec3::from(m.emissive)
        };
        p.v3("uEmissive", emissive);
        p.f("uCutoff", m.alpha_cutoff.unwrap_or(-1.0));
        p.f("uUnlit", if m.unlit { 1.0 } else { 0.0 });
        p.f("uFogOn", if m.fog && self.look.fog { 1.0 } else { 0.0 });
        // SAFETY: the context is current.
        unsafe {
            gl.depth_mask(m.depth_write);
            if m.double_sided {
                gl.disable(glow::CULL_FACE);
            } else {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::BACK);
            }
        }
        self.bind(&p, d);
        self.submit(d);
        Ok(())
    }

    fn frame_uniforms(&self, p: &Program, t: f32, lights: usize) {
        let (lk, cam) = (&self.look, &self.cam);
        let (rw, rh) = self.targets.as_ref().map_or((1, 1), |t| (t.rw, t.rh));
        p.v3("uSunColor", lk.sun);
        p.tex("uShadowMap", 4, self.shadow_tex);
        p.f("uShadowOn", 1.0);
        p.v2(
            "uShadowTexel",
            1.0 / self.shadow_size as f32,
            1.0 / self.shadow_size as f32,
        );
        p.v3("uSkyColor", lk.sky);
        p.v3("uGroundColor", lk.ground);
        p.v3("uEnvZenith", lk.zenith);
        p.v3("uEnvHorizon", lk.horizon);
        p.v3("uEnvGround", lk.env_ground);
        p.f("uEnvIntensity", lk.env);
        p.v3("uFogColor", lk.fog_colour);
        p.f("uFogDensity", lk.fog_density);
        p.i("uPointCount", lights as i32);
        p.v4a("uPointPos", &self.point_pos[..lights * 4]);
        p.v4a("uPointColor", &self.point_col[..lights * 4]);
        p.f("uTime", t);
        p.v3("uCamPos", cam.pos);
        p.v3("uCamRight", cam.right);
        p.v3("uCamUp", cam.up);
        p.m4("uView", &cam.view);
        p.m4("uViewProj", &cam.view_proj);
        p.m4("uProj", &cam.proj);
        p.v2("uViewport", rw as f32, rh as f32);
        p.v3("uLight", cam.sun);
        p.m4("uLightVP", &cam.light_vp);
    }

    fn post(&self) {
        let (gl, lk) = (&self.gl, &self.look);
        let tg = self
            .targets
            .as_ref()
            .expect("targets are made before a frame");
        let (rw, rh) = (tg.rw, tg.rh);
        let pass = |f: glow::Framebuffer, w: i32, h: i32| {
            // SAFETY: the context is current; the quad's VAO is bound.
            unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                gl.viewport(0, 0, w, h);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
        };
        // SAFETY: as above.
        unsafe {
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(self.quad));
        }
        let (strength, levels) = (lk.bloom, tg.bloom.len());
        if levels > 0 && strength > 0.0 {
            self.bright.use_();
            let (_, f0, w0, h0) = tg.bloom[0];
            self.bright.tex("uTex", 0, tg.scene_tex);
            self.bright.v2("uTexel", 1.0 / rw as f32, 1.0 / rh as f32);
            self.bright.f("uThreshold", lk.threshold);
            pass(f0, w0, h0);
            self.down.use_();
            for i in 1..levels {
                let (pt, _, pw, ph) = tg.bloom[i - 1];
                let (_, f, w, h) = tg.bloom[i];
                self.down.tex("uTex", 0, pt);
                self.down.v2("uTexel", 1.0 / pw as f32, 1.0 / ph as f32);
                pass(f, w, h);
            }
            self.up.use_();
            // SAFETY: as above.
            unsafe {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE);
            }
            self.up.f("uRadius", 0.5 + lk.radius * 1.5);
            for i in (1..levels).rev() {
                let (t, _, w, h) = tg.bloom[i];
                let (_, pf, pw, ph) = tg.bloom[i - 1];
                self.up.tex("uTex", 0, t);
                self.up.v2("uTexel", 1.0 / w as f32, 1.0 / h as f32);
                pass(pf, pw, ph);
            }
            // SAFETY: as above.
            unsafe { gl.disable(glow::BLEND) }
        }
        let frost = if tg.blur.len() > 1 {
            self.frost_rects(rw, rh)
        } else {
            Vec::new()
        };
        if !frost.is_empty() {
            // (down the chain from the scene, then back up, each level written over)
            self.down.use_();
            let (mut src, mut sw, mut sh) = (tg.scene_tex, rw, rh);
            for &(t, f, w, h) in &tg.blur {
                self.down.tex("uTex", 0, src);
                self.down.v2("uTexel", 1.0 / sw as f32, 1.0 / sh as f32);
                pass(f, w, h);
                (src, sw, sh) = (t, w, h);
            }
            self.up.use_();
            self.up.f("uRadius", 1.5);
            for i in (1..tg.blur.len()).rev() {
                let (t, _, w, h) = tg.blur[i];
                let (_, pf, pw, ph) = tg.blur[i - 1];
                self.up.tex("uTex", 0, t);
                self.up.v2("uTexel", 1.0 / w as f32, 1.0 / h as f32);
                pass(pf, pw, ph);
            }
        }
        let c = &self.composite;
        c.use_();
        c.i("uFrostCount", frost.len() as i32);
        if !frost.is_empty() {
            c.tex("uFrost", 2, tg.blur[0].0);
            let rects: Vec<f32> = frost.iter().flat_map(|r| [r.x, r.y, r.z, r.w]).collect();
            let radii: Vec<f32> = self
                .frost
                .iter()
                .take(frost.len())
                .map(|p| p.radius * rw as f32 / self.size.0)
                .collect();
            c.v4a("uFrostRect", &rects);
            c.fa("uFrostRadius", &radii);
        }
        c.tex("uScene", 0, tg.scene_tex);
        c.tex("uBloom", 1, tg.bloom.first().map_or(self.black, |b| b.0));
        c.f(
            "uBloomStrength",
            if levels > 0 {
                strength / (levels.max(2) - 1) as f32 * 2.0
            } else {
                0.0
            },
        );
        c.f("uExposure", lk.exposure);
        pass(tg.out_fbo, rw, rh);
        // SAFETY: as above.
        unsafe {
            gl.bind_vertex_array(None);
            gl.active_texture(glow::TEXTURE0);
        }
    }

    /// The glass panes' rects in the output's px, from its foot (GL's): (x0, y0, x1, y1).
    fn frost_rects(&self, rw: i32, rh: i32) -> Vec<Vec4> {
        let (sx, sy) = (rw as f32 / self.size.0, rh as f32 / self.size.1);
        let rh = rh as f32;
        self.frost
            .iter()
            .take(8)
            .map(|p| {
                let r = p.rect;
                Vec4::new(
                    r.x * sx,
                    rh - (r.y + r.height) * sy,
                    (r.x + r.width) * sx,
                    rh - r.y * sy,
                )
            })
            .collect()
    }

    fn read(&self) -> Result<RgbaImage> {
        let tg = self
            .targets
            .as_ref()
            .expect("targets are made before a frame");
        let (w, h) = (tg.rw as u32, tg.rh as u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        // SAFETY: the context is current; buf holds w × h RGBA8 pixels.
        unsafe {
            self.gl
                .bind_framebuffer(glow::READ_FRAMEBUFFER, Some(tg.out_fbo));
            self.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            self.gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                PixelPackData::Slice(Some(&mut buf)),
            );
        }
        // (GL's rows from the foot; an image's from the top)
        let row = (w * 4) as usize;
        let flipped: Vec<u8> = buf.chunks_exact(row).rev().flatten().copied().collect();
        RgbaImage::from_raw(w, h, flipped).ok_or_else(|| Error::Gl("short read".into()))
    }
}

fn bytes<T: Copy>(data: &[T]) -> &[u8] {
    // SAFETY: f32 and u32 have no padding; the slice is read as its bytes, in place.
    unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), std::mem::size_of_val(data)) }
}

fn quad(gl: &Gl) -> Result<glow::VertexArray> {
    // SAFETY: the context is current.
    unsafe {
        let vao = gl.create_vertex_array().map_err(Error::Gl)?;
        gl.bind_vertex_array(Some(vao));
        let b = gl.create_buffer().map_err(Error::Gl)?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(b));
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            bytes(&[-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0]),
            glow::STATIC_DRAW,
        );
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
        gl.bind_vertex_array(None);
        Ok(vao)
    }
}

fn shadow_map(gl: &Gl, n: i32) -> Result<(glow::Texture, glow::Framebuffer)> {
    // SAFETY: the context is current.
    unsafe {
        let t = gl.create_texture().map_err(Error::Gl)?;
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::DEPTH_COMPONENT24 as i32,
            n,
            n,
            0,
            glow::DEPTH_COMPONENT,
            glow::UNSIGNED_INT,
            glow::PixelUnpackData::Slice(None),
        );
        for (k, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_COMPARE_MODE, glow::COMPARE_REF_TO_TEXTURE),
            (glow::TEXTURE_COMPARE_FUNC, glow::LEQUAL),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
        }
        let f = gl.create_framebuffer().map_err(Error::Gl)?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::TEXTURE_2D,
            Some(t),
            0,
        );
        gl.draw_buffers(&[glow::NONE]);
        gl.read_buffer(glow::NONE);
        Ok((t, f))
    }
}

/// A perspective projection; shift_x, shift_y move the picture's centre (in clip space, -1 to 1) off the camera's
/// axis: a lens shift, its view not turned.
fn perspective(
    fovy_deg: f32,
    aspect: f32,
    near: f32,
    far: f32,
    shift_x: f32,
    shift_y: f32,
) -> Mat4 {
    let f = 1.0 / (fovy_deg.to_radians() / 2.0).tan();
    let nf = 1.0 / (near - far);
    Mat4::from_cols_array(&[
        f / aspect,
        0.0,
        0.0,
        0.0,
        0.0,
        f,
        0.0,
        0.0,
        -shift_x,
        -shift_y,
        (far + near) * nf,
        -1.0,
        0.0,
        0.0,
        2.0 * far * near * nf,
        0.0,
    ])
}

fn place_matrix(p: &Value) -> Mat4 {
    let pos = vec3_or(p, "position", Vec3::ZERO);
    let rot = match floats(p.get("rotation").unwrap_or(&Value::Null)).as_slice() {
        [x, y, z, w, ..] => Quat::from_xyzw(*x, *y, *z, *w),
        _ => Quat::from_rotation_y(f32_or(p, "rotationY", 0.0)),
    };
    let scale = match p.get("scale") {
        Some(v) if v.is_array() => vec3(v).unwrap_or(Vec3::ONE),
        Some(v) => Vec3::splat(v.as_f64().unwrap_or(1.0) as f32),
        None => Vec3::ONE,
    };
    let m = glb::compose(pos, rot, scale);
    match p.get("offset").and_then(vec3) {
        Some(off) => m * Mat4::from_translation(off),
        None => m,
    }
}

/// A chat's key as a number that's the same every run (a present's look is picked by it).
fn key_hash(key: &str) -> u32 {
    crc32fast::hash(key.as_bytes())
}

/// The index'th place scattered through layout's box ([x0, x1, y0, y1, z0, z1]), evenly (an R3 low-discrepancy
/// sequence, from the front), so a chat keeps its place as others come and go after it.
fn scatter(index: usize, layout: &Value) -> Vec3 {
    let b = match floats(layout.get("box").unwrap_or(&Value::Null)) {
        b if b.len() >= 6 => b,
        _ => vec![-3.0, 3.0, 1.0, 5.0, -1.0, 1.0],
    };
    let g = [0.819_172_5_f64, 0.671_043_6, 0.549_700_5];
    let at = |k: usize| {
        let f = (0.5 + g[k] * (index + 1) as f64) % 1.0;
        b[k * 2] + (b[k * 2 + 1] - b[k * 2]) * f as f32
    };
    Vec3::new(at(0), at(1), at(2))
}

/// The index'th place in front-facing arcs round the tree (rings out from r0, dr apart): x, z and a turn.
fn arcs(index: usize, layout: &Value) -> (f32, f32, f32) {
    let (r0, dr, gap) = (
        f32_or(layout, "r0", 1.75),
        f32_or(layout, "dr", 0.85),
        f32_or(layout, "spacing", 0.95),
    );
    let (mut left, mut ring) = (index, 0);
    loop {
        let r = r0 + dr * ring as f32;
        let span = std::f32::consts::PI * (1.3 - 0.1 * ring as f32).max(0.8);
        let fits = ((r * span / gap).floor() as usize).max(3);
        if left < fits {
            let a = std::f32::consts::FRAC_PI_2 + ((left as f32 + 0.5) / fits as f32 - 0.5) * span;
            return (a.cos() * r, a.sin() * r, (index as f32 * 2.3).sin() * 0.4);
        }
        left -= fits;
        ring += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perspective_without_shift_matches_glam() {
        let a = perspective(40.0, 1.5, 0.1, 100.0, 0.0, 0.0);
        let b = Mat4::perspective_rh_gl(40f32.to_radians(), 1.5, 0.1, 100.0);
        assert!(a.abs_diff_eq(b, 1e-5));
    }

    #[test]
    fn arcs_ring_the_tree_from_the_front() {
        let layout = serde_json::json!({"r0": 2.75, "dr": 0.95, "spacing": 1.0});
        // (the first ring holds 11, the middle one straight in front of the tree)
        let (x, z, _) = arcs(5, &layout);
        assert!(x.abs() < 1e-4 && (z - 2.75).abs() < 1e-4, "{x} {z}");
        let (x, z, _) = arcs(11, &layout);
        assert!(((x * x + z * z).sqrt() - 3.7).abs() < 1e-4);
    }
}
