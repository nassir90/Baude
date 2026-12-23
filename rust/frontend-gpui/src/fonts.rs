//! Text at every weight in variable fonts. gpui on Linux picks a face by the weights fontdb lists, and a variable
//! font is one face at its default weight, drawn at its default instance: bold (Markdown's, a heading's) came out
//! regular. Static faces are made of each variable font's weight axis (allsorts) at the weights the app asks for,
//! and added beside it under the same family, as a theme package ships static weights. macOS draws a variable
//! font's weights itself.
//!
//! The desktop's fonts are GTK's (org.gnome.desktop.interface), the ones the Python app's text is in.

use std::borrow::Cow;

use allsorts::{
    binary::read::ReadScope,
    font_data::FontData,
    tables::{Fixed, FontTableProvider, variable_fonts::fvar::FvarTable},
    tag,
};

/// Extra faces for the code font picked at launch. JetBrains Mono regular
/// is already in client_core::fonts::BUNDLED for the terminal.
pub(crate) fn code_faces(name: &str) -> &'static [&'static [u8]] {
    match name {
        "JetBrains Mono" => &[
            include_bytes!("../../../fonts/JetBrainsMono/JetBrainsMono-Italic[wght].ttf"),
        ],
        "IBM Plex Mono" => &[
            include_bytes!("../../../fonts/IBMPlexMono/IBMPlexMono-Bold.ttf"),
            include_bytes!("../../../fonts/IBMPlexMono/IBMPlexMono-Italic.ttf"),
            include_bytes!("../../../fonts/IBMPlexMono/IBMPlexMono-Regular.ttf"),
        ],
        "Fira Code" => &[
            include_bytes!("../../../fonts/FiraCode/FiraCode[wght].ttf"),
        ],
        "Source Code Pro" => &[
            include_bytes!("../../../fonts/SourceCodePro/SourceCodePro-Italic[wght].ttf"),
            include_bytes!("../../../fonts/SourceCodePro/SourceCodePro[wght].ttf"),
        ],
        "Geist Mono" => &[
            include_bytes!("../../../fonts/GeistMono/GeistMono-Italic[wght].ttf"),
            include_bytes!("../../../fonts/GeistMono/GeistMono[wght].ttf"),
        ],
        "Cascadia Code" => &[
            include_bytes!("../../../fonts/CascadiaCode/CascadiaCode-Italic[wght].ttf"),
            include_bytes!("../../../fonts/CascadiaCode/CascadiaCode[wght].ttf"),
        ],
        "Inconsolata" => &[
            include_bytes!("../../../fonts/Inconsolata/Inconsolata[wdth,wght].ttf"),
        ],
        "CommitMono" => &[
            include_bytes!("../../../fonts/CommitMono/CommitMono-400-Italic.otf"),
            include_bytes!("../../../fonts/CommitMono/CommitMono-400-Regular.otf"),
            include_bytes!("../../../fonts/CommitMono/CommitMono-700-Italic.otf"),
            include_bytes!("../../../fonts/CommitMono/CommitMono-700-Regular.otf"),
        ],
        _ => &[],
    }
}

/// Relative sizes measured for these families against the body font
/// (fontsetup.CODE_FONTS). Keep unknown user fonts at the old ratio.
pub(crate) fn code_scale(name: &str) -> f32 {
    match name {
        "JetBrains Mono" => 0.828,
        "IBM Plex Mono" => 0.864,
        "Fira Code" => 0.853,
        "Source Code Pro" => 0.899,
        "Geist Mono" => 0.849,
        "Cascadia Code" => 0.869,
        "Inconsolata" => 0.996,
        "CommitMono" => 0.838,
        "SF Mono" => 0.841,
        "Menlo" => 0.830,
        _ => 0.9,
    }
}

/// The weights asked for: medium, semibold, bold, extra bold (the regular is the font's own default).
const WEIGHTS: [f32; 4] = [500., 600., 700., 800.];

/// Static faces of the font in `bytes` (each face of a collection) at WEIGHTS, where it has a weight axis that
/// reaches them and its default isn't that weight already. None where it's static, or can't be read.
pub fn instances(bytes: &[u8]) -> Vec<Vec<u8>> {
    instances_at(bytes, &WEIGHTS)
}

// Fira Code and Source Code Pro have light default instances. Give
// platforms which only read the default face an actual regular weight.
pub(crate) fn code_fonts(name: &str) -> Vec<Cow<'static, [u8]>> {
    // Core Text accepts the original variable fonts, but rejects some
    // generated static instances. Linux uses fontdb's static face weights.
    code_fonts_for(name, cfg!(target_os = "linux"))
}

fn code_fonts_for(name: &str, static_weights: bool) -> Vec<Cow<'static, [u8]>> {
    let mut fonts = Vec::new();
    for &bytes in code_faces(name) {
        fonts.push(Cow::Borrowed(bytes));
        if static_weights {
            fonts.extend(instances_at(bytes, &[400.]).into_iter().map(Cow::Owned));
        }
    }
    fonts
}

fn instances_at(bytes: &[u8], weights: &[f32]) -> Vec<Vec<u8>> {
    let Ok(data) = ReadScope::new(bytes).read::<FontData<'_>>() else {
        return Vec::new();
    };
    let faces = match &data {
        FontData::OpenType(font) => match &font.data {
            allsorts::tables::OpenTypeData::Collection(ttc) => ttc.offset_tables.len(),
            allsorts::tables::OpenTypeData::Single(_) => 1,
        },
        _ => 1,
    };
    let mut out = Vec::new();
    for index in 0..faces {
        let Ok(provider) = data.table_provider(index) else {
            continue;
        };
        let Ok(Some(fvar)) = provider.table_data(tag::FVAR) else {
            continue;
        };
        let Ok(fvar) = ReadScope::new(&fvar).read::<FvarTable<'_>>() else {
            continue;
        };
        let axes: Vec<_> = fvar.axes().collect();
        let Some(wght) = axes.iter().find(|axis| axis.axis_tag == tag::WGHT) else {
            continue;
        };
        let (low, default, high) = (
            f32::from(wght.min_value),
            f32::from(wght.default_value),
            f32::from(wght.max_value),
        );
        for &weight in weights {
            if weight < low || weight > high || weight == default {
                continue;
            }
            let at: Vec<Fixed> = axes
                .iter()
                .map(|axis| {
                    if axis.axis_tag == tag::WGHT {
                        Fixed::from(weight)
                    } else {
                        axis.default_value
                    }
                })
                .collect();
            if let Ok((font, _)) = allsorts::variations::instance(&provider, &at) {
                out.push(font);
            }
        }
    }
    out
}

/// The desktop's interface and monospace families (GTK's settings, their sizes dropped); None where there's no
/// GNOME setting to read (and on macOS, whose own system font gpui knows).
pub fn desktop_families() -> (Option<String>, Option<String>) {
    if !cfg!(target_os = "linux") {
        return (None, None);
    }
    let read = |key: &str| -> Option<String> {
        let out = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", key])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        family_of(String::from_utf8_lossy(&out.stdout).trim())
    };
    (read("font-name"), read("monospace-font-name"))
}

/// A Pango font description's family: `'Adwaita Sans 11'` → `Adwaita Sans` (its size and any style words after
/// the comma dropped).
fn family_of(setting: &str) -> Option<String> {
    let text = setting.trim_matches(|c| c == '\'' || c == '"').trim();
    let text = text.split(',').next().unwrap_or(text).trim();
    let text = match text.rsplit_once(' ') {
        Some((family, size)) if size.parse::<f32>().is_ok() => family,
        _ => text,
    };
    (!text.is_empty()).then(|| text.to_owned())
}

/// Static weights of the system's variable faces in `families`, to add before anything's drawn in them (gpui keeps
/// a family's faces once it's looked them up). Linux only: elsewhere none are needed.
pub fn system_instances(families: &[&str]) -> Vec<Cow<'static, [u8]>> {
    if !cfg!(target_os = "linux") || families.is_empty() {
        return Vec::new();
    }
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let mut files = std::collections::BTreeSet::new();
    for face in db.faces() {
        if face
            .families
            .iter()
            .any(|(name, _)| families.contains(&name.as_str()))
            && let fontdb::Source::File(path) = &face.source
        {
            files.insert(path.clone());
        }
    }
    files
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .flat_map(|bytes| instances(&bytes))
        .map(Cow::Owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_code_family_has_a_bundled_regular_face() {
        for name in client_core::prefs::CODE_FONTS {
            let mut db = fontdb::Database::new();
            for bytes in super::code_fonts_for(name, true) {
                db.load_font_data(bytes.to_vec());
            }
            db.load_font_data(client_core::fonts::JETBRAINS_MONO.to_vec());
            assert!(db.faces().any(|face| face.style == fontdb::Style::Normal
                && face.weight == fontdb::Weight::NORMAL
                && face.families.iter().any(|(family, _)| family == name)), "{name}: {:?}", db.faces().map(|f| (&f.families, f.weight)).collect::<Vec<_>>());
            assert!(super::code_scale(name) > 0. && super::code_scale(name) <= 1.);
        }
    }

    #[test]
    fn a_gtk_font_setting_names_its_family() {
        assert_eq!(
            family_of("'Adwaita Sans 11'").as_deref(),
            Some("Adwaita Sans")
        );
        assert_eq!(family_of("'Cantarell 11'").as_deref(), Some("Cantarell"));
        assert_eq!(
            family_of("'Noto Sans, Bold 10.5'").as_deref(),
            Some("Noto Sans")
        );
        assert_eq!(family_of("'Inter'").as_deref(), Some("Inter"));
        assert_eq!(family_of("''"), None);
    }

    #[test]
    fn a_static_font_has_no_instances() {
        assert!(instances(b"not a font").is_empty());
    }
}

/// Glyphs drawn as GTK draws them on a Mac: not thickened. GPUI dilates glyphs as macOS's font smoothing does, more the
/// lighter the text (light text on a dark window up to four steps heavier), unless the app's AppleFontSmoothing says 0;
/// GTK's text isn't, so GPUI's read bolder beside it. Said for this app's own domain only (the person's global setting
/// left as it is), before anything's drawn.
#[cfg(target_os = "macos")]
pub fn plain_glyphs() {
    use core_foundation::{base::TCFType, number::CFNumber, string::CFString};
    use core_foundation_sys::preferences::{CFPreferencesSetAppValue, kCFPreferencesCurrentApplication};
    let (key, zero) = (CFString::new("AppleFontSmoothing"), CFNumber::from(0i32));
    // SAFETY: both are live CF objects for the call; the domain constant is CoreFoundation's own.
    unsafe {
        CFPreferencesSetAppValue(key.as_concrete_TypeRef(), zero.as_CFTypeRef(), kCFPreferencesCurrentApplication)
    };
}

#[cfg(not(target_os = "macos"))]
pub fn plain_glyphs() {}

/// The bundled Nerd Font symbols known to CoreText too, for this process. gpui's Mac text system loads a family only if
/// it has an 'm' (the symbols have none), and its fallbacks go through CoreText's cascade list by family name, which
/// sees only fonts CoreText knows: handed to gpui in memory alone, a terminal's Nerd Font icons drew as boxes (C-53).
#[cfg(target_os = "macos")]
pub fn register_symbols() {
    use core_foundation::{base::TCFType, data::CFData};
    use std::ffi::c_void;
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGDataProviderCreateWithCFData(data: *const c_void) -> *const c_void;
        fn CGDataProviderRelease(provider: *const c_void);
        fn CGFontCreateWithDataProvider(provider: *const c_void) -> *const c_void;
        fn CGFontRelease(font: *const c_void);
    }
    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        fn CTFontManagerRegisterGraphicsFont(font: *const c_void, error: *mut *const c_void) -> bool;
    }
    let data = CFData::from_buffer(client_core::fonts::NERD_SYMBOLS);
    // SAFETY: data is a live CFData for the calls; what's created here is released here; CoreText keeps its own
    // reference to a font it registers.
    unsafe {
        let provider = CGDataProviderCreateWithCFData(data.as_concrete_TypeRef() as *const c_void);
        if provider.is_null() {
            return;
        }
        let font = CGFontCreateWithDataProvider(provider);
        CGDataProviderRelease(provider);
        if font.is_null() {
            return;
        }
        let mut error: *const c_void = std::ptr::null();
        // (false if it's registered already, by another window's start: as good)
        let _ = CTFontManagerRegisterGraphicsFont(font, &mut error);
        if !error.is_null() {
            core_foundation::base::CFRelease(error);
        }
        CGFontRelease(font);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn register_symbols() {}
