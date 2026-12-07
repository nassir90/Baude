//! Host daemon protocol handling and lifecycle.

mod access;
mod agent;
mod agenttools;
mod atomic;
mod bot;
mod deps;
mod gitread;
mod health;
mod hostdb;
mod hostdocker;
mod hostfiles;
mod hostkube;
mod hostops;
mod lookup;
mod mcprelay;
mod mesh;
mod modelfiles;
mod procs;
mod server;
mod sessions;
mod state;
mod toolnames;
pub mod tools;
mod track;
mod wording;
mod worktree;

pub use baude_wire as wire;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
