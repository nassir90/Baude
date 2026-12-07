use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::Path,
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Map, Value};
use zip::ZipArchive;

use crate::{Color, Error, MAX_TEXT, Theme, invalid};

const FORMAT: u32 = 3;
const ARCHIVE_MAX: u64 = 64 * 1024 * 1024;
const UNPACKED_MAX: u64 = 200 * 1024 * 1024;
const MAX_ENTRIES: usize = 16_384;

type Files = BTreeMap<String, Arc<[u8]>>;

#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub name: String,
    #[serde(default = "first_format")]
    pub format: u32,
    pub title: Option<String>,
    pub description: Option<String>,
    pub version: Option<String>,
    pub tokens: Option<String>,
    pub colours: Option<String>,
    pub skin: Option<String>,
    pub scene: Option<String>,
    #[serde(default)]
    pub baude: WireCompatibility,
    #[serde(default)]
    pub credits: Vec<Value>,
    /// Choices each person makes about how the theme draws (schema/types/ThemeOption.json).
    #[serde(default)]
    pub options: Vec<ThemeOption>,
}

/// One of a package's options (schema/types/ThemeOption.json): picked per person in settings.json's theme_options,
/// its picked choice's CSS drawn after the theme's theme.css.
#[derive(Clone, Debug, Deserialize)]
pub struct ThemeOption {
    pub id: String,
    pub title: Option<String>,
    pub choices: Vec<ThemeChoice>,
    pub default: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ThemeChoice {
    pub id: String,
    pub title: Option<String>,
    pub css: Option<String>,
}

impl ThemeOption {
    /// The choice drawn: the one picked if it's one of its choices, else its default, else its first.
    pub fn choice(&self, picked: Option<&str>) -> &ThemeChoice {
        let by = |id: Option<&str>| id.and_then(|id| self.choices.iter().find(|c| c.id == id));
        by(picked)
            .or_else(|| by(self.default.as_deref()))
            .unwrap_or(&self.choices[0])
    }
}

fn first_format() -> u32 {
    1
}

#[derive(Debug, Default, Deserialize)]
pub struct WireCompatibility {
    pub wire_min: Option<i64>,
    pub wire_max: Option<i64>,
}

impl Manifest {
    pub fn supports_artwork(&self, wire_version: i64) -> bool {
        self.format <= FORMAT
            && self.baude.wire_min.is_none_or(|min| wire_version >= min)
            && self.baude.wire_max.is_none_or(|max| wire_version <= max)
    }
}

pub struct Artwork {
    pub skin: Option<Skin>,
    pub scene: Option<Scene>,
    pub fonts: BTreeMap<String, Font>,
    files: Files,
}

impl Artwork {
    /// Any package-relative asset, such as a skin image, GLSL hook, or glTF buffer.
    pub fn asset(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(AsRef::as_ref)
    }

    /// Package paths have already been validated during loading.
    pub fn assets(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_ref()))
    }

    pub fn font(&self, role: &str) -> Option<&Font> {
        let path = self
            .skin
            .as_ref()?
            .properties
            .get("fonts")?
            .get(role)?
            .as_str()?;
        self.fonts.get(path)
    }

    /// The plain skin intentionally uses the app's normal surfaces and hides the scene.
    pub fn scene_for_window(&self) -> Option<&Scene> {
        if self.skin.as_ref().is_some_and(Skin::is_plain) {
            None
        } else {
            self.scene.as_ref()
        }
    }
}

pub struct Font {
    pub bytes: Arc<[u8]>,
    pub families: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Skin {
    pub address: Option<ThreeSlice>,
    pub tabs: Option<ThreeSlice>,
    /// Retains every skin option. Asset references are relative to the package root.
    #[serde(flatten)]
    pub properties: Map<String, Value>,
}

impl Skin {
    pub fn is_plain(&self) -> bool {
        ["surfaces", "cards"]
            .into_iter()
            .all(|key| match self.properties.get(key) {
                Some(Value::Object(items)) => items.is_empty(),
                Some(Value::Array(items)) => items.is_empty(),
                Some(Value::Null) | None => true,
                _ => false,
            })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ThreeSlice {
    pub art: Option<String>,
    pub art2x: Option<String>,
    pub middle: Option<String>,
    pub middle2x: Option<String>,
    pub selected: Option<String>,
    pub selected2x: Option<String>,
    pub selected_middle: Option<String>,
    pub selected_middle2x: Option<String>,
    pub slice: [u32; 2],
    pub padding: [u32; 4],
    pub height: u32,
    ink: Option<String>,
    selected_ink: Option<String>,
}

impl ThreeSlice {
    pub fn image<'a>(&'a self, artwork: &'a Artwork, selected: bool) -> Option<Image<'a>> {
        let (art, high, middle, middle_high, ink) = if selected && self.selected.is_some() {
            (
                &self.selected,
                &self.selected2x,
                &self.selected_middle,
                &self.selected_middle2x,
                &self.selected_ink,
            )
        } else {
            (
                &self.art,
                &self.art2x,
                &self.middle,
                &self.middle2x,
                &self.ink,
            )
        };
        let resolve =
            |path: &'a Option<String>| path.as_deref().and_then(|path| artwork.asset(path));
        Some(Image {
            art: resolve(art)?,
            art2x: resolve(high),
            middle: resolve(middle),
            middle2x: resolve(middle_high),
            ink: ink.as_deref().and_then(Color::from_skin),
        })
    }
}

pub struct Image<'a> {
    pub art: &'a [u8],
    pub art2x: Option<&'a [u8]>,
    pub middle: Option<&'a [u8]>,
    pub middle2x: Option<&'a [u8]>,
    pub ink: Option<Color>,
}

#[derive(Debug, Deserialize)]
pub struct Scene {
    #[serde(default)]
    pub models: BTreeMap<String, String>,
    #[serde(default)]
    pub shaders: BTreeMap<String, String>,
    /// Camera, lighting, placement, physics, slots, and renderer extension keys.
    #[serde(flatten)]
    pub properties: Map<String, Value>,
}

impl Scene {
    pub fn model<'a>(&self, artwork: &'a Artwork, name: &str) -> Option<&'a [u8]> {
        artwork.asset(self.models.get(name)?)
    }

    pub fn shader<'a>(&self, artwork: &'a Artwork, name: &str) -> Option<&'a str> {
        std::str::from_utf8(artwork.asset(self.shaders.get(name)?)?).ok()
    }
}

pub(crate) fn load_directory(path: &Path, wire_version: i64) -> Result<Theme, Error> {
    fn read(path: &Path) -> Result<Option<String>, Error> {
        let mut file = match File::open(path) {
            Ok(file) => file.take(MAX_TEXT + 1),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        Ok(Some(text))
    }
    let css = read(&path.join("theme.css"))?;
    let tokens = read(&path.join("tokens.json"))?;
    let package = path.join("package.baudetheme");
    match package.try_exists()? {
        true => load(&package, wire_version, css.as_deref(), tokens.as_deref()),
        false => {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| invalid("theme directory has no name"))?;
            Theme::from_files(name, css.as_deref(), tokens.as_deref())
        }
    }
}

pub(crate) fn load(
    path: &Path,
    wire_version: i64,
    css: Option<&str>,
    tokens: Option<&str>,
) -> Result<Theme, Error> {
    let source = fs::File::open(path)?;
    if source.metadata()?.len() > ARCHIVE_MAX {
        return Err(invalid("theme archive exceeds 64 MiB"));
    }
    let mut archive = ZipArchive::new(source)?;
    if archive.len() > MAX_ENTRIES {
        return Err(invalid("theme archive has too many entries"));
    }
    let mut files = Files::new();
    let mut remaining = UNPACKED_MAX;
    for index in 0..archive.len() {
        let file = archive.by_index(index)?;
        let name = file.name().trim_end_matches('/');
        if !valid_path(name) || file.is_symlink() || file.enclosed_name().is_none() {
            return Err(invalid(format!("invalid theme entry {name:?}")));
        }
        if file.is_dir() {
            continue;
        }
        let name = name.to_owned();
        if file.size() > remaining {
            return Err(invalid("theme archive expands beyond 200 MiB"));
        }
        let declared_size = file.size();
        let mut bytes = Vec::new();
        file.take(declared_size + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != declared_size {
            return Err(invalid(format!("invalid size for theme entry {name:?}")));
        }
        remaining -= declared_size;
        if files.insert(name.clone(), bytes.into()).is_some() {
            return Err(invalid(format!("duplicate theme entry {name:?}")));
        }
    }
    from_assets(files, wire_version, css, tokens)
}

fn valid_path(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn text<'a>(files: &'a Files, path: &str) -> Result<Option<&'a str>, Error> {
    if !valid_path(path) {
        return Err(invalid(format!("invalid package asset path {path:?}")));
    }
    files
        .get(path)
        .map(|bytes| {
            std::str::from_utf8(bytes).map_err(|error| invalid(format!("{path}: {error}")))
        })
        .transpose()
}

fn from_assets(
    files: Files,
    wire_version: i64,
    css: Option<&str>,
    tokens: Option<&str>,
) -> Result<Theme, Error> {
    let manifest: Manifest = serde_json::from_str(
        text(&files, "manifest.json")?
            .ok_or_else(|| invalid("a theme needs a root manifest.json"))?,
    )?;
    let name = manifest.name.as_bytes();
    if name.len() > 40
        || !name.first().is_some_and(u8::is_ascii_alphanumeric)
        || !name
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b" _-".contains(c))
    {
        return Err(invalid("invalid theme name in manifest.json"));
    }

    let css = match css {
        Some(css) => Some(css.to_owned()),
        None => text(&files, "theme.css")?.map(str::to_owned),
    };
    let token_text = match tokens {
        Some(tokens) => Some(tokens.to_owned()),
        None => {
            text(&files, manifest.tokens.as_deref().unwrap_or("tokens.json"))?.map(str::to_owned)
        }
    };
    let precomputed = if token_text.is_none() {
        text(
            &files,
            manifest.colours.as_deref().unwrap_or("colours.json"),
        )?
        .map(str::to_owned)
    } else {
        None
    };
    let artwork = if manifest.supports_artwork(wire_version) {
        let skin = manifest
            .skin
            .as_deref()
            .map(|path| text(&files, path))
            .transpose()?
            .flatten()
            .map(serde_json::from_str)
            .transpose()?;
        let scene = manifest
            .scene
            .as_deref()
            .map(|path| text(&files, path))
            .transpose()?
            .flatten()
            .map(serde_json::from_str)
            .transpose()?;
        let fonts = files
            .iter()
            .filter(|(path, _)| {
                path.starts_with("fonts/")
                    && path.rsplit_once('.').is_some_and(|(_, ext)| {
                        matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc")
                    })
            })
            .map(|(path, bytes)| {
                let mut families = Vec::new();
                for index in 0..ttf_parser::fonts_in_collection(bytes).unwrap_or(1) {
                    if let Ok(face) = ttf_parser::Face::parse(bytes, index) {
                        for id in [
                            ttf_parser::name_id::TYPOGRAPHIC_FAMILY,
                            ttf_parser::name_id::FAMILY,
                        ] {
                            if let Some(name) = face
                                .names()
                                .into_iter()
                                .filter(|name| name.name_id == id)
                                .find_map(|name| name.to_string())
                            {
                                if !families.contains(&name) {
                                    families.push(name);
                                }
                                break;
                            }
                        }
                    }
                }
                (
                    path.clone(),
                    Font {
                        bytes: Arc::clone(bytes),
                        families,
                    },
                )
            })
            .collect();
        Some(Artwork {
            skin,
            scene,
            fonts,
            files,
        })
    } else {
        None
    };
    Theme::new(
        manifest.name.clone(),
        css.as_deref(),
        token_text.as_deref(),
        precomputed.as_deref(),
        Some(manifest),
        artwork,
    )
}
