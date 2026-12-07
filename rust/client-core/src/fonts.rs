//! The fonts the apps bundle (fontsetup.py's fonts/): Symbols Nerd Font Mono, which every terminal draws Nerd Font
//! icons from where its own font has none, and JetBrains Mono, the default code font. Built into the binary, so a
//! release draws them with nothing installed. GTK finds them through a FontConfig config of the apps' own
//! ([`setup_fontconfig`], before GTK starts); GPUI is handed their bytes ([`BUNDLED`]).

use std::path::PathBuf;

pub const NERD_SYMBOLS: &[u8] =
    include_bytes!("../../../fonts/NerdFontsSymbols/SymbolsNerdFontMono-Regular.ttf");
pub const JETBRAINS_MONO: &[u8] =
    include_bytes!("../../../fonts/JetBrainsMono/JetBrainsMono[wght].ttf");
pub const BUNDLED: &[(&str, &[u8])] = &[
    ("SymbolsNerdFontMono-Regular.ttf", NERD_SYMBOLS),
    ("JetBrainsMono[wght].ttf", JETBRAINS_MONO),
];

/// The family a terminal is drawn in, Nerd Font icons from the bundled symbols where it has none
/// (multiplexterm.MONO_FONT).
pub fn terminal_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo, Symbols Nerd Font Mono 12"
    } else {
        "Monospace, Symbols Nerd Font Mono 11"
    }
}

fn cache_dir() -> Option<PathBuf> {
    use etcetera::BaseStrategy;
    etcetera::choose_base_strategy()
        .ok()
        .map(|s| s.cache_dir().join("baude"))
}

/// The bundled fonts written where FontConfig can find them (once: kept while unchanged).
pub fn bundled_dir() -> Option<PathBuf> {
    let dir = cache_dir()?.join("fonts");
    std::fs::create_dir_all(&dir).ok()?;
    for (name, bytes) in BUNDLED {
        let path = dir.join(name);
        if std::fs::metadata(&path).map(|m| m.len()).ok() != Some(bytes.len() as u64) {
            std::fs::write(&path, bytes).ok()?;
        }
    }
    Some(dir)
}

/// Before GTK (and Pango) start: a FontConfig config of the apps' own with the bundled fonts, "monospace" the code
/// font (fontsetup.setup). PANGOCAIRO_BACKEND or FONTCONFIG_FILE set already, or no FontConfig: left as it is.
pub fn setup_fontconfig(code_font: &str) {
    if std::env::var_os("PANGOCAIRO_BACKEND").is_some()
        || std::env::var_os("FONTCONFIG_FILE").is_some()
    {
        return;
    }
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/opt/homebrew/etc/fonts/fonts.conf",
            "/usr/local/etc/fonts/fonts.conf",
        ]
    } else {
        &["/etc/fonts/fonts.conf"]
    };
    let Some(main) = candidates.iter().find(|p| std::path::Path::new(p).exists()) else {
        return;
    };
    let Some(fonts) = bundled_dir() else { return };
    let alias = |a: &str, b: &str| {
        format!(
            "  <alias binding=\"strong\"><family>{a}</family><prefer><family>{b}</family></prefer></alias>\n"
        )
    };
    let mut conf = format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">\n<fontconfig>\n  \
         <include ignore_missing=\"yes\">{main}</include>\n  <dir>{}</dir>\n",
        fonts.display()
    );
    if cfg!(target_os = "macos") {
        let terminal = "/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts";
        if std::path::Path::new(terminal).is_dir() {
            conf.push_str(&format!("  <dir>{terminal}</dir>\n"));
        }
        conf.push_str(&alias("sans-serif", "System Font"));
        conf.push_str(&alias(".AppleSystemUIFont", "System Font"));
    }
    if code_font != "monospace" {
        conf.push_str(&alias("monospace", code_font));
    }
    conf.push_str("</fontconfig>\n");
    let Some(path) = cache_dir().map(|d| d.join("fonts.conf")) else {
        return;
    };
    if std::fs::write(&path, conf).is_err() {
        return;
    }
    // SAFETY: called first thing in main, before any other thread is started.
    unsafe {
        if cfg!(target_os = "macos") {
            std::env::set_var("PANGOCAIRO_BACKEND", "fc");
        }
        std::env::set_var("FONTCONFIG_FILE", path);
    }
}
