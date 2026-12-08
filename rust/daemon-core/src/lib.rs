//! Host daemon protocol handling and lifecycle.

mod access;
mod agent;
mod atomic;
mod bot;
mod drafts;
mod emission;
mod forms;
mod health;
mod imagehead;
mod mesh;
mod multiplex;
mod phones;
mod reports;
mod server;
mod sessions;
mod state;
mod tasks;
mod taskvars;
mod terminal;
mod toolnames;
mod track;
#[allow(dead_code)] // (till a port says its copy)
mod wording;

pub use baude_wire as wire;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
