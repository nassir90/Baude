//! A headless OpenGL 3.3 core context, current on the thread that made it, with no surface: everything's drawn into
//! framebuffer objects. EGL on Linux (a device display: a GPU's, or Mesa's software one), CGL on macOS.

use std::sync::Arc;

#[cfg(target_os = "macos")]
use glutin::api::cgl::{context::PossiblyCurrentContext, display::Display};
#[cfg(not(target_os = "macos"))]
use glutin::api::egl::{context::PossiblyCurrentContext, display::Display};
use glutin::{
    config::{ConfigSurfaceTypes, ConfigTemplateBuilder},
    context::{ContextApi, ContextAttributesBuilder, GlProfile, Version},
    display::GlDisplay,
};

use crate::{Error, Result};

pub struct Headless {
    pub gl: Arc<glow::Context>,
    context: PossiblyCurrentContext,
    _display: Display,
}

impl Headless {
    pub fn new() -> Result<Self> {
        let mut last = Error::Context("no display".into());
        for display in displays()? {
            match Self::on(display) {
                Ok(made) => return Ok(made),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn on(display: Display) -> Result<Self> {
        let failed = |what: &str, e: glutin::error::Error| Error::Context(format!("{what}: {e}"));
        let template = ConfigTemplateBuilder::new()
            .with_surface_type(ConfigSurfaceTypes::empty())
            .with_alpha_size(8)
            .build();
        // SAFETY: the display outlives its configs and context (both are kept in Self, the display last).
        let config = unsafe { display.find_configs(template) }
            .map_err(|e| failed("configs", e))?
            .next()
            .ok_or_else(|| Error::Context("no GL config".into()))?;
        let attributes = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .with_profile(GlProfile::Core)
            .build(None);
        // SAFETY: no raw window handle is given; the config comes from this display.
        let context = unsafe { display.create_context(&config, &attributes) }
            .map_err(|e| failed("context", e))?
            .make_current_surfaceless()
            .map_err(|e| failed("current", e))?;
        // SAFETY: the context is current on this thread; the loader's pointers are its own.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };
        Ok(Self {
            gl: Arc::new(gl),
            context,
            _display: display,
        })
    }

    /// Its context made current again (something else on this thread may have made another current).
    pub fn make_current(&self) -> Result<()> {
        self.context
            .make_current_surfaceless()
            .map_err(|e| Error::Context(e.to_string()))
    }
}

#[cfg(target_os = "macos")]
fn displays() -> Result<Vec<Display>> {
    use raw_window_handle::{AppKitDisplayHandle, RawDisplayHandle};
    let raw = RawDisplayHandle::AppKit(AppKitDisplayHandle::new());
    // SAFETY: CGL's display takes no pointers from the handle.
    let display = unsafe { Display::new(raw) }.map_err(|e| Error::Context(e.to_string()))?;
    Ok(vec![display])
}

#[cfg(not(target_os = "macos"))]
fn displays() -> Result<Vec<Display>> {
    use glutin::api::egl::device::Device;
    let devices =
        Device::query_devices().map_err(|e| Error::Context(format!("EGL devices: {e}")))?;
    // (a GPU's first, Mesa's software device last)
    let mut devices: Vec<Device> = devices.collect();
    devices.sort_by_key(|d| d.extensions().contains("EGL_MESA_device_software"));
    Ok(devices
        .iter()
        // SAFETY: no DRM handle is given.
        .filter_map(|device| unsafe { Display::with_device(device, None) }.ok())
        .collect())
}
