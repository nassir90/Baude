//! The fonts the apps bundle (fontsetup.py's fonts/): Symbols Nerd Font Mono, which every terminal draws Nerd Font
//! icons from where its own font has none, and JetBrains Mono, the default code font. Built into the binary, so a
//! release draws them with nothing installed: GPUI is handed their bytes ([`BUNDLED`]).

pub const NERD_SYMBOLS: &[u8] =
    include_bytes!("../../../fonts/NerdFontsSymbols/SymbolsNerdFontMono-Regular.ttf");
pub const JETBRAINS_MONO: &[u8] =
    include_bytes!("../../../fonts/JetBrainsMono/JetBrainsMono[wght].ttf");
pub const BUNDLED: &[(&str, &[u8])] = &[
    ("SymbolsNerdFontMono-Regular.ttf", NERD_SYMBOLS),
    ("JetBrainsMono[wght].ttf", JETBRAINS_MONO),
];
