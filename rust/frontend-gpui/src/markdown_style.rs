//! How Markdown's code is coloured. Its other looks are page_looks', in a box, and gpui_kit::text's, in a message.

/// Code blocks coloured as every head of Baude colours them (client_core), light or dark: asked for once, as an app starts.
pub fn colour_code() {
    gpui_kit::text::set_code_colours(|code, lang, dark| {
        // (a huge block left plain, as GTK's: coloured whole it held the window up)
        if code.len() > 100_000 {
            return Vec::new();
        }
        client_core::side_panel::code::spans(code, lang, dark)
            .into_iter()
            .map(|(a, b, [r, g, bl])| (a..b, gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(bl)).into()))
            .collect()
    });
}
