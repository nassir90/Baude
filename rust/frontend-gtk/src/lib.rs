//! What the other apps' gtk-rs windows (Multiplex, Emission, Record) share with Baude's: its look (the stylesheet,
//! a theme package over it, its skin and its scene behind the window) and its small widget helpers.

#[cfg(feature = "gtk")]
pub mod chat;
#[cfg(feature = "gtk")]
pub mod scene;
#[cfg(feature = "gtk")]
pub mod skin;
#[cfg(feature = "gtk")]
pub mod style;
#[cfg(feature = "gtk")]
pub mod widgets;
