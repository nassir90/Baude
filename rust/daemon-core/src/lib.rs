//! Host daemon protocol handling and lifecycle.

mod access;
mod accounts;
mod agent;
mod agentproxy;
mod antigravity;
mod antigravityquota;
mod atomic;
mod bot;
mod catalogue;
mod claudetrust;
mod codex;
mod deps;
mod machine;
mod hostdb;
mod hostdocker;
mod hostfiles;
mod hostkept;
mod hostkube;
mod hostops;
mod hostresume;
mod hostsetup;
mod infer;
mod localmodels;
mod lookupgit;
mod lookupkube;
mod mcprelay;
mod drafts;
#[allow(dead_code)] // (till the Inbox and tasks ports use them)
mod forms;
mod health;
#[allow(dead_code)] // (till the Inbox and tasks ports use them)
mod imagehead;
mod mesh;
mod mlxserver;
mod models;
mod modelfiles;
mod procs;
mod providers;
mod selfupdate;
mod server;
mod sessions;
mod state;
mod telemetry;
mod themes;
mod toolnames;
mod track;
mod uiindex;
mod usagealerts;
mod wording;

pub use baude_wire as wire;
pub use selfupdate::restart_exe;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
