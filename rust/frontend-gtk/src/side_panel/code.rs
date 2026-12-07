//! A command as code in its colours (toolcards.paint_command): Pango attributes over its text, monospace, light or
//! dark as the theme is now (client_core::side_panel::code).

use gtk::pango;
use gtk4 as gtk;
use libadwaita as adw;

/// text's attributes: monospace, coloured as the shell's code is.
pub fn shell_attrs(text: &str) -> pango::AttrList {
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrString::new_family("monospace"));
    let dark = adw::StyleManager::default().is_dark();
    for (start, end, [r, g, b]) in client_core::side_panel::code::spans(text, "bash", dark) {
        let mut attr = pango::AttrColor::new_foreground(
            u16::from(r) * 257,
            u16::from(g) * 257,
            u16::from(b) * 257,
        );
        attr.set_start_index(start as u32);
        attr.set_end_index(end as u32);
        attrs.insert(attr);
    }
    attrs
}
