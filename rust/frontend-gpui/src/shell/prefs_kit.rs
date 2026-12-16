//! Settings' and the dialogs' pieces: frontend_gpui::prefs_kit (Record draws its Settings from them too), and the
//! shell's own avatar.

pub use frontend_gpui::prefs_kit::*;

/// A round picture's stand-in with initials (Adw.Avatar): on Adwaita's avatar colour for the name, as libadwaita and
/// the Python app draw it (not the theme's accent), the one avatar the Git page's people have too.
pub fn avatar(name: &str, size: f32) -> gpui::AnyElement {
    super::side_panel::git::avatar(name, None, size)
}
