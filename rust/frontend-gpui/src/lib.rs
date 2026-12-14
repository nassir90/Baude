//! GPUI adapters for the shared Baude desktop models.

#[cfg(feature = "gpui")]
pub mod assets;
#[cfg(feature = "gpui")]
pub mod fonts;
#[cfg(feature = "gpui")]
pub mod scene;
#[cfg(feature = "gpui")]
pub mod theme;
#[cfg(feature = "gpui")]
pub mod header;
#[cfg(feature = "gpui")]
pub mod alert;
#[cfg(feature = "gpui")]
pub mod snapshot;
#[cfg(feature = "gpui")]
pub mod term;
#[cfg(feature = "gpui")]
pub mod term_bots;
#[cfg(feature = "gpui")]
pub mod term_pane;
#[cfg(feature = "gpui")]
pub mod term_view;

/// GPUI's own warnings and errors (a window it couldn't draw, a font it couldn't load) on stderr; RUST_LOG for more.
#[cfg(feature = "gpui")]
pub fn log_to_stderr() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).try_init();
}

#[cfg(feature="gpui")]
pub mod emission;

#[cfg(feature = "gpui")]
pub mod fields;
#[cfg(feature = "gpui")]
pub mod host_list;
