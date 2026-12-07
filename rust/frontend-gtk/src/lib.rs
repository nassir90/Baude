//! What the other apps' gtk-rs windows (Multiplex, Emission, Record) share with Baude's: its look (the stylesheet,
//! a theme package over it) and its small widget helpers.

#[cfg(feature = "gtk")]
pub mod style;
#[cfg(feature = "gtk")]
pub mod widgets;
