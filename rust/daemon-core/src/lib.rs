//! Host daemon protocol handling and lifecycle.

mod access;
mod agent;
mod atomic;
mod autofix;
mod bot;
mod deciders;
mod difflib;
mod docs;
mod drafts;
mod edits;
mod fixes;
mod forms;
mod health;
mod imagehead;
mod inbox;
mod mesh;
mod notes;
mod rotate;
mod search;
mod server;
mod sessions;
mod shared;
mod state;
mod toolnames;
mod track;
mod usagealerts;
#[allow(dead_code)] // (till a port says its copy)
mod wording;

pub use baude_wire as wire;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
