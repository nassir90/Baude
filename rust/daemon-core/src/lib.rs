//! Host daemon protocol handling and lifecycle.

mod access;
mod accounts;
mod agent;
mod atomic;
mod bot;
mod catalogue;
mod claudetrust;
mod deps;
mod health;
mod machine;
mod hostdb;
mod hostdocker;
mod hostfiles;
mod hostkube;
mod hostops;
mod hostsetup;
mod lookupgit;
mod lookupkube;
mod mcprelay;
mod mesh;
mod modelfiles;
mod procs;
mod providers;
mod server;
mod sessions;
mod state;
mod telemetry;
mod themes;
mod toolnames;
mod track;
mod uiindex;
mod wording;

pub use baude_wire as wire;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
