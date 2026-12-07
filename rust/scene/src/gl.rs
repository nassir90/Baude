//! Small helpers over glow (scenegl.py's): programs with their uniforms' locations looked up once, textures and
//! render targets, and every sized object deleted together when the size changes.

use std::{cell::Cell, cell::RefCell, collections::HashMap, sync::Arc};

use glam::{Mat4, Vec3};
use glow::{HasContext, PixelUnpackData};

use crate::{Error, Result};

pub type Gl = Arc<glow::Context>;

pub struct Program {
    gl: Gl,
    pub id: glow::Program,
    locs: RefCell<HashMap<&'static str, Option<glow::UniformLocation>>>,
    /// The frame its per-frame uniforms were last set in.
    pub stamped: Cell<u64>,
}

impl Program {
    pub fn compile(gl: &Gl, vs: &str, fs: &str) -> Result<Self> {
        // SAFETY: the context is current; every object made here is checked or deleted.
        unsafe {
            let shader = |kind: u32, src: &str| -> Result<glow::Shader> {
                let s = gl.create_shader(kind).map_err(Error::Gl)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if gl.get_shader_compile_status(s) {
                    return Ok(s);
                }
                let log = gl.get_shader_info_log(s);
                gl.delete_shader(s);
                let numbered: String = src
                    .lines()
                    .enumerate()
                    .map(|(i, line)| format!("{}: {line}\n", i + 1))
                    .collect();
                eprintln!("baude-scene: a shader didn't compile: {log}\n{numbered}");
                Err(Error::Shader(log.trim().to_owned()))
            };
            let v = shader(glow::VERTEX_SHADER, vs)?;
            let f = shader(glow::FRAGMENT_SHADER, fs)?;
            let p = gl.create_program().map_err(Error::Gl)?;
            gl.attach_shader(p, v);
            gl.attach_shader(p, f);
            gl.link_program(p);
            gl.delete_shader(v);
            gl.delete_shader(f);
            if !gl.get_program_link_status(p) {
                let log = gl.get_program_info_log(p);
                gl.delete_program(p);
                return Err(Error::Shader(format!("link: {}", log.trim())));
            }
            Ok(Self {
                gl: gl.clone(),
                id: p,
                locs: RefCell::default(),
                stamped: Cell::new(u64::MAX),
            })
        }
    }

    fn loc(&self, name: &'static str) -> Option<glow::UniformLocation> {
        *self
            .locs
            .borrow_mut()
            .entry(name)
            // SAFETY: the program is this context's.
            .or_insert_with(|| unsafe { self.gl.get_uniform_location(self.id, name) })
    }

    pub fn use_(&self) {
        // SAFETY: as above.
        unsafe { self.gl.use_program(Some(self.id)) }
    }

    // SAFETY (each setter): the program is in use, its context current.
    pub fn f(&self, name: &'static str, v: f32) {
        if let Some(l) = self.loc(name) {
            unsafe { self.gl.uniform_1_f32(Some(&l), v) }
        }
    }

    pub fn i(&self, name: &'static str, v: i32) {
        if let Some(l) = self.loc(name) {
            unsafe { self.gl.uniform_1_i32(Some(&l), v) }
        }
    }

    pub fn v2(&self, name: &'static str, x: f32, y: f32) {
        if let Some(l) = self.loc(name) {
            unsafe { self.gl.uniform_2_f32(Some(&l), x, y) }
        }
    }

    pub fn v3(&self, name: &'static str, v: Vec3) {
        if let Some(l) = self.loc(name) {
            unsafe { self.gl.uniform_3_f32(Some(&l), v.x, v.y, v.z) }
        }
    }

    pub fn v4(&self, name: &'static str, v: [f32; 4]) {
        if let Some(l) = self.loc(name) {
            unsafe { self.gl.uniform_4_f32(Some(&l), v[0], v[1], v[2], v[3]) }
        }
    }

    pub fn v4a(&self, name: &'static str, values: &[f32]) {
        if values.is_empty() {
            return;
        }
        if let Some(l) = self.loc(name) {
            unsafe { self.gl.uniform_4_f32_slice(Some(&l), values) }
        }
    }

    pub fn fa(&self, name: &'static str, values: &[f32]) {
        if values.is_empty() {
            return;
        }
        if let Some(l) = self.loc(name) {
            unsafe { self.gl.uniform_1_f32_slice(Some(&l), values) }
        }
    }

    pub fn m4(&self, name: &'static str, m: &Mat4) {
        if let Some(l) = self.loc(name) {
            unsafe {
                self.gl
                    .uniform_matrix_4_f32_slice(Some(&l), false, &m.to_cols_array())
            }
        }
    }

    pub fn tex(&self, name: &'static str, unit: u32, texture: glow::Texture) {
        if let Some(l) = self.loc(name) {
            unsafe {
                self.gl.active_texture(glow::TEXTURE0 + unit);
                self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                self.gl.uniform_1_i32(Some(&l), unit as i32);
            }
        }
    }
}

/// Pixels (RGBA, top row first) as a texture: sRGB (colours) or linear (normals, roughness).
pub fn texture(
    gl: &Gl,
    rgba: &[u8],
    (w, h): (u32, u32),
    repeat: bool,
    srgb: bool,
    mipmaps: bool,
    anisotropy: f32,
) -> Result<glow::Texture> {
    // SAFETY: the context is current; rgba holds w × h × 4 bytes.
    unsafe {
        let t = gl.create_texture().map_err(Error::Gl)?;
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        let internal = if srgb {
            glow::SRGB8_ALPHA8
        } else {
            glow::RGBA8
        };
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            internal as i32,
            w as i32,
            h as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            PixelUnpackData::Slice(Some(rgba)),
        );
        if mipmaps {
            gl.generate_mipmap(glow::TEXTURE_2D);
        }
        let min = if mipmaps {
            glow::LINEAR_MIPMAP_LINEAR
        } else {
            glow::LINEAR
        };
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, min as i32);
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        let wrap = if repeat {
            glow::REPEAT
        } else {
            glow::CLAMP_TO_EDGE
        } as i32;
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, wrap);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, wrap);
        if anisotropy > 1.0 {
            gl.tex_parameter_f32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAX_ANISOTROPY_EXT,
                anisotropy.min(8.0),
            );
        }
        Ok(t)
    }
}

/// What a size's render targets are made of, deleted together.
#[derive(Default)]
pub struct Sized {
    pub textures: Vec<glow::Texture>,
    pub framebuffers: Vec<glow::Framebuffer>,
    pub renderbuffers: Vec<glow::Renderbuffer>,
}

impl Sized {
    /// A colour texture to draw into (filtering linear, clamped), and its framebuffer.
    pub fn target(
        &mut self,
        gl: &Gl,
        w: i32,
        h: i32,
        internal: u32,
        kind: u32,
    ) -> Result<(glow::Texture, glow::Framebuffer)> {
        // SAFETY: the context is current.
        unsafe {
            let t = gl.create_texture().map_err(Error::Gl)?;
            self.textures.push(t);
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                internal as i32,
                w,
                h,
                0,
                glow::RGBA,
                kind,
                PixelUnpackData::Slice(None),
            );
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            let f = gl.create_framebuffer().map_err(Error::Gl)?;
            self.framebuffers.push(f);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(t),
                0,
            );
            Ok((t, f))
        }
    }

    pub fn renderbuffer(&mut self, gl: &Gl) -> Result<glow::Renderbuffer> {
        // SAFETY: the context is current.
        let rb = unsafe { gl.create_renderbuffer() }.map_err(Error::Gl)?;
        self.renderbuffers.push(rb);
        Ok(rb)
    }

    pub fn framebuffer(&mut self, gl: &Gl) -> Result<glow::Framebuffer> {
        // SAFETY: the context is current.
        let f = unsafe { gl.create_framebuffer() }.map_err(Error::Gl)?;
        self.framebuffers.push(f);
        Ok(f)
    }

    pub fn delete(&mut self, gl: &Gl) {
        // SAFETY: the context is current; these are its objects, not used after.
        unsafe {
            for t in self.textures.drain(..) {
                gl.delete_texture(t);
            }
            for f in self.framebuffers.drain(..) {
                gl.delete_framebuffer(f);
            }
            for r in self.renderbuffers.drain(..) {
                gl.delete_renderbuffer(r);
            }
        }
    }
}
