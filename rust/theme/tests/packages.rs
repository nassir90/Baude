use std::{fs, path::Path};

use baude_theme::{Color, Mode, Theme};
use serde_json::{Value, json};

#[test]
fn resolver_preserves_aliases_and_gtk_css() {
    let css = "window { color: red; }\n";
    let tokens = json!({
        "sets":{"custom":{"sources":[{
            "libadwaita":{
                "window_bg_color":{"$value":{"hex":"#112233"}},
                "view_bg_color":{"$value":"{libadwaita.window_bg_color}"}
            }
        }]}},
        "modifiers":{"theme":{"contexts":{"dark":[{
            "libadwaita":{"window_bg_color":{"$value":{"hex":"#445566"}}}
        }]}}}
    });
    let theme = Theme::from_files("Custom", Some(css), Some(&tokens.to_string())).unwrap();
    for (mode, hex) in [(Mode::Light, "#112233"), (Mode::Dark, "#445566")] {
        assert_eq!(
            theme.palette(mode).colors["libadwaita.view_bg_color"].css(),
            hex
        );
        assert!(theme.gtk_stylesheet(mode).ends_with(css));
    }
    assert_eq!(
        theme.gpui_theme_set()["themes"][1]["colors"]["background"],
        "#445566"
    );
    assert_eq!(Color::from_skin("#80332211").unwrap().css(), "#33221180");
}

#[test]
fn published_packages_match_their_python_resolved_colors() {
    let Some(directory) = std::env::var_os("BAUDE_TEST_THEME_DIR") else {
        return;
    };
    let files: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|file| file.extension().is_some_and(|ext| ext == "baudetheme"))
        .collect();
    assert!(!files.is_empty());
    for path in files {
        check_package(&path);
    }
}

#[test]
fn format_three_preserves_scaled_and_selected_skin_images() {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    let file = tempfile::NamedTempFile::new().unwrap();
    let mut zip = ZipWriter::new(file.reopen().unwrap());
    for (name, data) in [
        (
            "manifest.json",
            r#"{"name":"Sample", "format":3, "skin":"skin.json", "scene":"scene.json", "baude":{"wire_min":57, "wire_max":58}}"#,
        ),
        (
            "skin.json",
            r##"{"tabs":{"art":"skin/art.png","art2x":"skin/art@2x.png","selected":"skin/picked.png",
            "selectedMiddle2x":"skin/middle@2x.png","selectedInk":"#80332211", "slice":[4,8],"height":32,"padding":[1,2,3,4]},
            "scrollbars":"classic","shapes":{"control":2,"card":8}}"##,
        ),
        ("scene.json", r#"{"physics":{"gravity":0}}"#),
        ("skin/art.png", "art"),
        ("skin/art@2x.png", "scaled"),
        ("skin/picked.png", "selected"),
        ("skin/middle@2x.png", "middle"),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let theme = Theme::load(file.path(), 57).unwrap();
    let artwork = theme.artwork().unwrap();
    assert!(artwork.scene.is_some());
    assert!(artwork.scene_for_window().is_none());
    assert!(Theme::load(file.path(), 59).unwrap().artwork().is_none());
    let spec = artwork.skin.as_ref().unwrap().tabs.as_ref().unwrap();
    assert_eq!(spec.slice, [4, 8]);
    assert_eq!(spec.padding, [1, 2, 3, 4]);
    assert_eq!(
        spec.image(artwork, false).unwrap().art2x,
        Some(b"scaled".as_slice())
    );
    let selected = spec.image(artwork, true).unwrap();
    assert_eq!(selected.art, b"selected");
    assert_eq!(selected.middle2x, Some(b"middle".as_slice()));
    assert_eq!(selected.ink.unwrap().css(), "#33221180");
    assert_eq!(theme.gpui_theme_set()["themes"][0]["radius"], 2);
}

fn check_package(path: &Path) {
    let theme = Theme::load(path, i64::MAX).unwrap();
    let artwork = theme.artwork().unwrap();
    let manifest = theme.manifest.as_ref().unwrap();
    let colors: Value =
        serde_json::from_slice(artwork.asset(manifest.colours.as_deref().unwrap()).unwrap())
            .unwrap();
    for (mode, key) in [(Mode::Light, "light"), (Mode::Dark, "dark")] {
        let overrides: std::collections::BTreeMap<_, _> = theme
            .palette(mode)
            .overrides
            .iter()
            .map(|(key, color)| (key, color.css()))
            .collect();
        assert_eq!(json!(overrides), colors[key], "{} {key}", theme.name);
    }
    if let Some(scene) = artwork.scene_for_window() {
        for name in scene.models.keys() {
            assert!(scene.model(artwork, name).unwrap().starts_with(b"glTF"));
        }
        for name in scene.shaders.keys() {
            assert!(!scene.shader(artwork, name).unwrap().is_empty());
        }
    }
    assert!(artwork.fonts.values().all(|font| !font.families.is_empty()));
    for spec in artwork
        .skin
        .iter()
        .flat_map(|skin| [&skin.address, &skin.tabs])
        .flatten()
    {
        assert!(spec.image(artwork, false).is_some());
        if spec.selected.is_some() {
            assert!(spec.image(artwork, true).is_some());
        }
    }
    let incompatible = Theme::load(path, -1).unwrap();
    assert!(incompatible.artwork().is_none());
    assert_eq!(
        incompatible.palette(Mode::Light).colors,
        theme.palette(Mode::Light).colors
    );
}
