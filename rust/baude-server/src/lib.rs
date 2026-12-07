//! The Baude server. Hosts dial out to it and keep a connection open, so no host needs a port of its own open;
//! an account signed in to it, from Baude for the Web or a desktop app that added the server, reaches its hosts
//! through it, speaking Baude's own protocol (schema/) end to end.

pub mod copy;
pub mod dial;
pub mod http;
pub mod relay;
pub mod secret;
pub mod store;
