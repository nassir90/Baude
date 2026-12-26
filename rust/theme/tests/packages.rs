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
        theme.gpui_theme_set().themes[1].colors["list.background"],
        "#445566"
    );
    assert_eq!(Color::from_skin("#80332211").unwrap().css(), "#33221180");
}

/// A theme that's light in both modes (Windows XP) is drawn as a light one when dark's asked for, and the other way
/// round; one with a light and a dark half as it's asked.
#[test]
fn a_theme_with_one_ground_is_drawn_in_its_mode() {
    let frame = |light: &str, dark: &str| {
        let half = |hex: &str| json!([{"baude":{"frame":{"$value":{"hex":hex}}}}]);
        let tokens = json!({
            "sets":{"custom":{"sources":half(light)}},
            "modifiers":{"theme":{"contexts":{"dark":half(dark)}}}
        });
        let theme = Theme::from_files("Custom", None, Some(&tokens.to_string())).unwrap();
        [Mode::Light, Mode::Dark].map(|asked| theme.shown_mode(asked))
    };
    assert_eq!(frame("#ece9d8", "#ece9d8"), [Mode::Light; 2]);
    assert_eq!(frame("#202020", "#101010"), [Mode::Dark; 2]);
    assert_eq!(frame("#c0c0c0", "#404040"), [Mode::Light, Mode::Dark]);
    let plain = Theme::from_files("Default", None, None).unwrap();
    assert_eq!([Mode::Light, Mode::Dark].map(|asked| plain.shown_mode(asked)), [Mode::Light, Mode::Dark]);
}

/// A switch that's off has a track of its own, not the panel's colour.
#[test]
fn an_off_switch_is_seen_on_its_ground() {
    let theme = Theme::from_files("Default", None, None).unwrap();
    for half in theme.gpui_theme_set().themes {
        let track = &half.colors["switch.background"];
        assert!(track != &half.colors["background"], "{track}");
    }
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
    assert_eq!(theme.gpui_theme_set().themes[0].radius, Some(2));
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

#[test]
fn published_packages_dress_their_surfaces() {
    let Some(directory) = std::env::var_os("BAUDE_TEST_THEME_DIR") else {
        return;
    };
    for file in fs::read_dir(directory)
        .unwrap()
        .map(|file| file.unwrap().path())
    {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        if !name.ends_with(".baudetheme") {
            continue;
        }
        let theme = Theme::load(&file, 60).unwrap();
        let look = theme.look();
        if name.starts_with("Christmas-") {
            assert_eq!(look.surface("inbox"), Some("foil"));
            assert_eq!(look.shelf.as_ref().unwrap().presents.len(), 8);
            assert_eq!(look.leaf.len(), 6);
            assert!(look.papers["kraft"].texture.is_some());
            assert!(look.backdrop.is_some() && look.glass.is_some());
            assert_eq!(look.fonts["title"], "Instrument Serif");
        }
        if name.starts_with("Aero-") {
            assert_eq!(look.card_for("any chat", 0, false), "blob");
            assert_eq!(look.blob.as_ref().unwrap().tints.len(), 3);
            assert!(look.orbs.is_some() && look.backdrop.is_some());
            // (its own theme.css, as the GPUI frontend reads it: the sidebar's top on white glass)
            use baude_theme::stylesheet::{Node, Paint, Stylesheet};
            let sheet = Stylesheet::of_theme(&theme, baude_theme::Mode::Light);
            let top = sheet.style(&[
                Node::new("window", &["background", "scene-on"]),
                Node::new("box", &["baude-sidebar"]),
                Node::new("box", &["sidebar-top"]),
            ]);
            assert_eq!(top.radius, Some([20.; 4]));
            assert!(matches!(
                top.background_image.as_deref(),
                Some([Paint::Linear { .. }, ..])
            ));
        }
    }
}

#[test]
fn look_reads_plain_skin_keys_and_picks_cards_by_id() {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    let file = tempfile::NamedTempFile::new().unwrap();
    let mut zip = ZipWriter::new(file.reopen().unwrap());
    for (name, data) in [
        (
            "manifest.json",
            r#"{"name":"Plain", "format":1, "skin":"skin.json", "baude":{"wire_min":55}}"#,
        ),
        (
            "skin.json",
            r##"{"scrollbars":"classic","shapes":{"control":2,"card":8},"welcome":{"size":32},
            "avatars":{"colors":["#ff0000","#00ff00"],"ink":"#ffffff"},"gold":"#ffd36b",
            "cards":{"leaf":["note","kraft"]},"surfaces":{"inbox":"foil"},"foil":{"from":"#a3141c"}}"##,
        ),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let look = Theme::load(file.path(), 60).unwrap().look();
    assert!(look.classic_scrollbars && look.greets && look.welcome.is_none());
    assert_eq!(look.shapes["card"], 8.0);
    assert_eq!(look.avatars.as_ref().unwrap().0.len(), 2);
    assert_eq!(look.foil.unwrap().from.css(), "#a3141c");
    // the same card for a chat every time, by crc32, as the phone's Skin.pick
    let card = look.card_for("11111111-0000-4000-8000-000000000001", 0, false);
    assert_eq!(
        card,
        look.card_for("11111111-0000-4000-8000-000000000001", 0, false)
    );
    assert!(["note", "kraft"].contains(&card.as_str()));
    assert_eq!(look.card_for("x", 0, true), "greeting");
    assert_eq!(look.card_for("x", 4, false), "letter");
    assert!(
        Theme::from_files("Default", None, None)
            .unwrap()
            .look()
            .papers
            .is_empty()
    );
}

#[test]
fn look_reads_the_layout_skin_keys() {
    // (generic hooks a theme opts into, Claude's first: no gutters, a full-height sidebar with a Search row, the
    // status line in the accent; unknown values ignored, a plain theme none of them)
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    let load = |skin: &str| {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut zip = ZipWriter::new(file.reopen().unwrap());
        for (name, data) in [
            ("manifest.json", r#"{"name":"Layout", "format":1, "skin":"skin.json", "baude":{"wire_min":55}}"#),
            ("skin.json", skin),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        Theme::load(file.path(), 60).unwrap().look()
    };
    let look = load(r#"{"gutters":false,"sidebar":{"height":"full","search":"row"},"status":"accent"}"#);
    assert!(look.gutterless && look.sidebar_full && look.search_row);
    assert_eq!(look.status.as_deref(), Some("accent"));
    assert_eq!(load(r#"{"status":"quiet"}"#).status.as_deref(), Some("quiet"));
    let plain = load(r#"{"status":"hidden","gutters":true,"sidebar":{"height":"half"}}"#);
    assert!(!plain.gutterless && !plain.sidebar_full && !plain.search_row && plain.status.is_none());
}

/// A skin somebody wrote with mistakes in it: each is as if it weren't given, and the rest is drawn.
#[test]
fn a_skins_mistakes_are_left_out_one_at_a_time() {
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    let file = tempfile::NamedTempFile::new().unwrap();
    let mut zip = ZipWriter::new(file.reopen().unwrap());
    for (name, data) in [
        ("manifest.json", r#"{"name":"Odd", "format":1, "skin":"skin.json"}"#),
        ("skin/box.png", "box"),
        (
            "skin.json",
            r##"{"gold":"#ffd36b","header":{"ink":5,"shadow":"#000000","height":"tall"},"gold":["#ffd36b"],"glass":"yes",
            "foil":{"from":"red-ish","to":"#5e0b11"},"blob":{"fill":["#010203",4],"tints":["#040506",null,"x"]},
            "shelf":{"presents":["skin/box.png",7],"faces":[{"plate":[[0,1]]},
                {"plate":[[0,0],[1,0],[1,1],[0,1]],"out":"far"}]},
            "surfaces":{"inbox":"foil","search":2},"cards":["note"],"sidebar":"full","gutters":"no",
            "shapes":{"control":"round","card":-2,"composer":3},"welcome":true,"buttons":{"primary":"red"}}"##,
        ),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let theme = Theme::load(file.path(), 60).unwrap();
    let look = theme.look();
    assert_eq!((look.header_ink, look.header_shadow), (None, Some(Color([0, 0, 0, 255]))));
    assert_eq!(theme.artwork().unwrap().skin.as_ref().unwrap().header_height(), None);
    assert!(look.gold.is_none() && look.glass.is_some_and(|glass| glass.radius == 14.));
    assert_eq!(look.foil.map(|foil| (foil.from.css(), foil.to.css())), Some(("#a3141c".into(), "#5e0b11".into())));
    let blob = look.blob.as_ref().unwrap();
    assert_eq!((blob.fill[0].css(), blob.tints.len()), ("#010203".into(), 1));
    let shelf = look.shelf.as_ref().unwrap();
    assert_eq!((shelf.presents.len(), shelf.faces[0].is_some()), (1, false));
    assert_eq!(shelf.faces[1].unwrap().out, [0., 0.]);
    assert!(look.dressed() && look.surfaces.len() == 1 && look.cards.is_empty());
    assert!(!look.sidebar_full && !look.gutterless && !look.greets);
    assert_eq!(look.shapes.iter().collect::<Vec<_>>(), [(&"composer".to_owned(), &3.)]);
    let half = &theme.gpui_theme_set().themes[0];
    assert_eq!((half.radius, half.radius_lg), (None, None));
    let accent = &theme.palette(Mode::Light).colors["libadwaita.accent_bg_color"];
    assert_eq!(half.colors["primary.background"], accent.css());
    assert!(!half.colors.contains_key("primary.hover.background"));
}
