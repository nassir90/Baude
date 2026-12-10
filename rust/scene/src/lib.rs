//! A theme package's 3D scene (scene.json, its glTF models and GLSL hooks) drawn offscreen with OpenGL, for the
//! GPUI frontend: the Python app's scenerender.py, ported. The same shaders and passes: soft sun shadows, PBR lit by
//! the sun, a hemisphere, the sky's light and point lights (with colour cycles), HDR with MSAA, bloom over what's
//! brighter than white, ACES tone mapping, and a copy of the opaque scene for hooks that refract it (`sceneColor`).
//!
//! There's no window: a headless context (EGL on Linux, CGL on macOS) draws into framebuffer objects, and each frame
//! is read back as an image. A [`SceneRenderer`] owns its context and must stay on the thread that made it.

pub mod backdrop;
mod context;
mod gl;
mod glb;
mod physics;
mod render;
mod shaders;
mod spec;
mod tag;

pub use render::SceneRenderer;

/// Which framing of the scene to draw (scene.json's `camera.shots`). The desktop window uses [`Shot::Home`] while
/// its chat is empty (where a package gives a `desktop` shot, that one), [`Shot::Chat`] once the chat has something
/// in it and [`Shot::Inbox`] while the Inbox is open, as the Python app's themescene does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shot {
    #[default]
    Home,
    Inbox,
    Chat,
}

impl Shot {
    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Inbox => "inbox",
            Self::Chat => "chat",
        }
    }
}

/// A rectangle in the caller's own px (the size given to [`SceneRenderer::render`]), from the top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A glass pane over the scene: the scene is blurred inside it, rounded at its corners by `radius` px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pane {
    pub rect: Rect,
    pub radius: f32,
}

/// A thing the scene's slot is bound to (a chat, a Bot, an ask): a present under the tree, a bubble in the sky.
/// `kind` is "chat", "bot" or "ask" (a slot's `kinds` may give each its own variants); `key` picks its look and
/// keeps its place; `label` is written on its tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub label: String,
    pub kind: String,
}

impl Item {
    pub fn chat(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            kind: "chat".into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no OpenGL context: {0}")]
    Context(String),
    #[error("OpenGL: {0}")]
    Gl(String),
    #[error("a scene's shader didn't compile: {0}")]
    Shader(String),
    #[error("the scene's package: {0}")]
    Package(String),
    #[error("model {name}: {message}")]
    Model { name: String, message: String },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
