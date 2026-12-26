//! Settings' General page as both desktop frontends draw it (the settings rows,
//! the version's row): what each row shows, read from settings.json (shared with
//! Record, followed live through `SettingsFile`), and what a change writes. Also the running version and its
//! changelog, which ☰ → Changelog shows.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

use crate::{copy::say, state::Settings};

/// libadwaita's accents in Settings' order (schema/tokens accent.*), System first in the row.
pub const ACCENTS: [&str; 9] = [
    "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
];

/// The code fonts Settings offers, bundled under the SIL Open Font License, then macOS's own.
pub const CODE_FONTS: [&str; 8] = [
    "JetBrains Mono",
    "IBM Plex Mono",
    "Fira Code",
    "Source Code Pro",
    "Geist Mono",
    "Cascadia Code",
    "Inconsolata",
    "CommitMono",
];
pub const MACOS_CODE_FONTS: [&str; 2] = ["SF Mono", "Menlo"];
pub const DEFAULT_CODE_FONT: &str = "JetBrains Mono";

/// Text and icon scale and the chat zoom Global Scale sets.
pub const SCALE_MIN: f64 = 0.7;
pub const SCALE_MAX: f64 = 2.0;
pub const ZOOM_MIN: f64 = 0.6;
pub const ZOOM_MAX: f64 = 2.5;
pub const ZOOM_STEP: f64 = 0.1;

/// The settings Baude and Record share and follow live.
pub const SHARED: [&str; 12] = [
    "accent",
    "theme",
    "text_scale",
    "icon_scale",
    "zoom_default",
    "auto_update",
    "code_font",
    "meta_model",
    "meta_effort",
    "meta_code_mode",
    "meta_commands",
    "notify",
];

/// One node in `schema/tokens/base.tokens.json`.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(untagged)]
pub enum TokenNode {
    Number(serde_json::Number),
    Map(std::collections::BTreeMap<String, TokenNode>),
    String(String),
    Other(#[allow(dead_code)] serde::de::IgnoredAny),
}

impl TokenNode {
    pub fn get(&self, key: &str) -> Option<&TokenNode> {
        match self {
            TokenNode::Map(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            TokenNode::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            TokenNode::Number(n) => n.as_f64(),
            _ => None,
        }
    }
}

/// An accent's hex colour string (schema/tokens `accent.<name>.$value.hex`).
pub fn accent_hex(name: &str) -> Option<&'static str> {
    token(&format!("accent.{name}"))?
        .get("$value")?
        .get("hex")?
        .as_str()
}

/// An accent's colour (schema/tokens accent.<name>), as sRGB 0–1.
pub fn accent_rgb(name: &str) -> Option<[f32; 3]> {
    let hex = accent_hex(name)?.trim_start_matches('#');
    let channel = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?].map(|c| f32::from(c) / 255.0))
}

/// An accent's name as Settings lists it ("System", "Blue"…).
pub fn accent_label(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// A schema/tokens entry by its dotted path, from the base document.
pub fn token(path: &str) -> Option<&'static TokenNode> {
    static BASE: OnceLock<TokenNode> = OnceLock::new();
    let base = BASE.get_or_init(|| {
        baude_tokens::DOCUMENTS
            .iter()
            .find(|(name, _)| name.starts_with("base"))
            .and_then(|(_, text)| serde_json::from_str(text).ok())
            .unwrap_or(TokenNode::Map(std::collections::BTreeMap::new()))
    });
    path.split('.').try_fold(base, |node, key| node.get(key))
}

/// A fixed colour token's hex (base.tokens.json's: the same light and dark), e.g. "signal.pr-open".
pub fn token_hex(path: &str) -> Option<&'static str> {
    token(path)?.get("$value")?.get("hex")?.as_str()
}

/// A dimension token's pixels ("12px" → 12), 0 where there's none.
pub fn token_px(path: &str) -> f64 {
    token(path)
        .and_then(|t| match t.get("$value") {
            Some(TokenNode::Map(v)) => v.get("value").and_then(TokenNode::as_f64),
            Some(TokenNode::String(s)) => s.trim_end_matches("px").parse().ok(),
            Some(TokenNode::Number(n)) => n.as_f64(),
            _ => None,
        })
        .unwrap_or(0.0)
}

/// A duration token ({"value", "unit": "ms" | "s"}), None where there's none.
pub fn token_duration(path: &str) -> Option<std::time::Duration> {
    let TokenNode::Map(v) = token(path)?.get("$value")? else {
        return None;
    };
    let n = v.get("value")?.as_f64()?;
    let secs = match v.get("unit")? {
        TokenNode::String(u) if u == "ms" => n / 1000.,
        TokenNode::String(u) if u == "s" => n,
        _ => return None,
    };
    std::time::Duration::try_from_secs_f64(secs).ok()
}

/// A number token, 0 where there's none.
pub fn token_number(path: &str) -> f64 {
    token(path)
        .and_then(|t| t.get("$value")?.as_f64())
        .unwrap_or(0.0)
}

/// The on/off settings a row or ☰'s menu switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    FullWidth,
    CodeWrap,
    Notify,
    AutoUpdate,
    /// Restart on binary change (the app opens again, as it was, when its program file's replaced).
    RestartOnRebuild,
    MetaCodeMode,
    MetaCommands,
}

impl Flag {
    fn slot(self, settings: &mut Settings) -> &mut Option<bool> {
        match self {
            Self::FullWidth => &mut settings.full_width,
            Self::CodeWrap => &mut settings.code_wrap,
            Self::Notify => &mut settings.notify,
            Self::AutoUpdate => &mut settings.auto_update,
            Self::RestartOnRebuild => &mut settings.restart_on_rebuild,
            Self::MetaCodeMode => &mut settings.meta_code_mode,
            Self::MetaCommands => &mut settings.meta_commands,
        }
    }

    /// As it's kept, None unset.
    pub fn get(self, settings: &Settings) -> Option<bool> {
        match self {
            Self::FullWidth => settings.full_width,
            Self::CodeWrap => settings.code_wrap,
            Self::Notify => settings.notify,
            Self::AutoUpdate => settings.auto_update,
            Self::RestartOnRebuild => settings.restart_on_rebuild,
            Self::MetaCodeMode => settings.meta_code_mode,
            Self::MetaCommands => settings.meta_commands,
        }
    }

    /// What it is till someone switches it: code's long lines wrap, the rest are off.
    pub fn unset(self) -> bool {
        matches!(self, Self::CodeWrap)
    }

    pub fn set(self, settings: &mut Settings, on: bool) {
        *self.slot(settings) = Some(on);
    }
}

/// The size rows: Text Scale, Icon Scale and Global Scale (the chat zoom Ctrl+0 goes back to).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Text,
    Icon,
    Zoom,
}

impl Scale {
    pub fn get(self, settings: &Settings) -> Option<f64> {
        match self {
            Self::Text => settings.text_scale,
            Self::Icon => settings.icon_scale,
            Self::Zoom => settings.zoom_default,
        }
    }

    /// Apply a click to the settings reloaded for this update.
    pub fn step(self, settings: &mut Settings, up: bool) {
        let value = step_scale(self, settings.scale(self), up);
        self.set(settings, value);
    }

    /// Keeps value, in the row's range, to 2 decimals.
    pub fn set(self, settings: &mut Settings, value: f64) {
        let value = scale_value(self, value);
        let slot = match self {
            Self::Text => &mut settings.text_scale,
            Self::Icon => &mut settings.icon_scale,
            Self::Zoom => &mut settings.zoom_default,
        };
        *slot = Some(value);
    }
}

/// The settings a drop-down row picks a name for (None: its default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    CodeFont,
    Accent,
    Theme,
    MetaModel,
    MetaEffort,
}

impl Pick {
    pub fn set(self, settings: &mut Settings, value: Option<String>) {
        *match self {
            Self::CodeFont => &mut settings.code_font,
            Self::Accent => &mut settings.accent,
            Self::Theme => &mut settings.theme,
            Self::MetaModel => &mut settings.meta_model,
            Self::MetaEffort => &mut settings.meta_effort,
        } = value;
    }
}

/// What the General page's rows show, read from the settings now.
pub trait GeneralSettings {
    fn accent(&self) -> Option<&str>;
    fn code_font(&self) -> String;
    fn scale(&self, scale: Scale) -> f64;
    fn zoom_default(&self) -> f64;
    fn zoom(&self) -> f64;
    fn flag(&self, flag: Flag) -> bool;
    fn notify(&self) -> bool;
    fn auto_update(&self) -> bool;
    fn theme(&self) -> Option<&str>;
}

impl GeneralSettings for Settings {
    /// The accent picked, None for System (or one not libadwaita's).
    fn accent(&self) -> Option<&str> {
        self.accent
            .as_deref()
            .filter(|name| ACCENTS.contains(name))
    }

    /// Settings → Code Font: DEFAULT_CODE_FONT unless one's been picked.
    fn code_font(&self) -> String {
        self.code_font
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(DEFAULT_CODE_FONT)
            .to_owned()
    }

    /// A size row's value, 1.0 the usual.
    fn scale(&self, scale: Scale) -> f64 {
        let (low, high) = scale_range(scale);
        let value = scale.get(self).filter(|v| *v != 0.0);
        round2(value.unwrap_or(1.0).clamp(low, high))
    }

    /// Global Scale: the chat zoom Ctrl+0 goes back to.
    fn zoom_default(&self) -> f64 {
        self.scale(Scale::Zoom)
    }

    /// The chat's text zoom now: as Ctrl/⌘ + and − left it, else the Global Scale.
    fn zoom(&self) -> f64 {
        let (low, high) = scale_range(Scale::Zoom);
        round2(self.zoom.filter(|z| *z > 0.0).unwrap_or_else(|| self.zoom_default()).clamp(low, high))
    }

    /// A plain on/off setting (full-width text, code wrap), off unless set.
    fn flag(&self, flag: Flag) -> bool {
        flag.get(self).unwrap_or(flag.unset())
    }

    /// Notifications: on unless switched off.
    fn notify(&self) -> bool {
        self.notify != Some(false)
    }

    /// Auto restart on update: off until turned on, and never with BAUDE_UPDATE=0.
    fn auto_update(&self) -> bool {
        updates_allowed() && self.auto_update == Some(true)
    }

    /// The theme picked (its name), None for Default.
    fn theme(&self) -> Option<&str> {
        self.theme.as_deref().filter(|name| !name.is_empty())
    }
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// A size row's range: Global Scale's the chat zoom's, Text and Icon Scale's SCALE_MIN/MAX.
pub fn scale_range(scale: Scale) -> (f64, f64) {
    if scale == Scale::Zoom {
        (ZOOM_MIN, ZOOM_MAX)
    } else {
        (SCALE_MIN, SCALE_MAX)
    }
}

/// A size as settings.json keeps it: in its row's range, to 2 decimals.
pub fn scale_value(scale: Scale, value: f64) -> f64 {
    let (low, high) = scale_range(scale);
    round2(value.clamp(low, high))
}

/// A size row's − (up false) or + pressed: one ZOOM_STEP from value, kept in range.
pub fn step_scale(scale: Scale, value: f64, up: bool) -> f64 {
    scale_value(
        scale,
        if up {
            value + ZOOM_STEP
        } else {
            value - ZOOM_STEP
        },
    )
}

/// The code fonts the row lists: the ones there are, then a hand-written one and the one running, if they aren't.
pub fn code_fonts(picked: &str, running: &str) -> Vec<String> {
    let mut out: Vec<String> = CODE_FONTS.iter().map(|f| (*f).to_owned()).collect();
    if cfg!(target_os = "macos") {
        out.extend(MACOS_CODE_FONTS.iter().map(|f| (*f).to_owned()));
    }
    for font in [picked, running] {
        if !out.iter().any(|f| f == font) {
            out.push(font.to_owned());
        }
    }
    out
}

/// The Code Font row's subtitle: "<font> from Baude's next start" while the pick isn't the font running, else none.
pub fn code_font_note(picked: &str, running: &str, app: &str) -> Option<String> {
    (picked != running).then(|| {
        say(
            "shared_settings.code_font_next_start",
            &[("font", picked.into()), ("app", app.into())],
        )
    })
}

/// BAUDE_UPDATE=0 turns updating off whatever the setting.
pub fn updates_allowed() -> bool {
    std::env::var("BAUDE_UPDATE").map_or(true, |v| v != "0")
}

/// The Baude checkout this app runs from: BAUDE_ROOT, else the first folder above the binary with schema/ and
/// rust/Cargo.toml, else the one it was built in.
pub fn checkout() -> PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        if let Some(root) = std::env::var_os("BAUDE_ROOT") {
            return root.into();
        }
        let is_checkout =
            |dir: &Path| dir.join("schema").is_dir() && dir.join("rust/Cargo.toml").is_file();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.ancestors().find(|dir| is_checkout(dir))
        {
            return dir.to_path_buf();
        }
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    })
    .clone()
}

/// The Baude checkout this app runs from, if there's one here: checkout(), if it's a folder with the checkout's
/// schema/ in it (a site package's build names the CI machine's checkout it was built in, not one on this machine).
pub fn checkout_dir() -> Option<PathBuf> {
    let root = checkout();
    (root.join("schema").is_dir()).then_some(root)
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// The commit this process's code is: the one it was built from (embedded as it was built), never what the checkout
/// it was started from is at now (a site package started from a checkout said that checkout's HEAD:
/// BaudeInternal#701); the checkout's HEAD as it started only for a build that says nothing of itself.
#[cfg(not(target_arch = "wasm32"))]
pub fn started() -> Option<String> {
    static STARTED: OnceLock<Option<String>> = OnceLock::new();
    STARTED
        .get_or_init(|| {
            crate::app_update::build_info(crate::app_update::this_app())
                .commit
                .or_else(|| git(&checkout(), &["rev-parse", "HEAD"]))
        })
        .clone()
}

/// The branch the checkout follows ("origin/main"), None where it follows none.
pub fn upstream() -> Option<String> {
    git(
        &checkout(),
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
}

/// A commit's short hash and when it was made (seconds since 1970), None outside a checkout.
pub fn version(commit: Option<&str>) -> Option<(String, i64)> {
    let commit = commit?;
    let asked = git(&checkout(), &["log", "-1", LOG_FORMAT, commit]);
    let found = match &asked {
        Some(log) => commits(log).next(),
        None => commits(BUILT_COMMITS).find(|(c, _)| same_commit(&c.short, commit)),
    };
    found.map(|(c, _)| (c.short, c.made))
}

/// One commit of the changelog: its short hash, when made, its subject.
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub short: String,
    pub made: i64,
    pub subject: String,
}

/// A released app's own commits, newest first (build.rs, as LOG_FORMAT): it has no checkout to ask. Empty in any other.
const BUILT_COMMITS: &str = include_str!(concat!(env!("OUT_DIR"), "/commits.txt"));

/// How git log is asked for commits(): short hash, when made, its parents' short hashes, subject.
const LOG_FORMAT: &str = "--format=%h%x1f%ct%x1f%p%x1f%s";

/// A log's commits, each with its parents' short hashes.
fn commits(log: &str) -> impl Iterator<Item = (Commit, Vec<&str>)> {
    log.lines().filter_map(|line| {
        let mut parts = line.splitn(4, '\x1f');
        let (short, stamp, parents, subject) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let commit = Commit { short: short.to_owned(), made: stamp.parse().ok()?, subject: subject.to_owned() };
        Some((commit, parents.split(' ').filter(|p| !p.is_empty()).collect()))
    })
}

/// Whether a commit's short hash and another's, short or whole, are the same one's.
fn same_commit(short: &str, other: &str) -> bool {
    let other = other.trim();
    other.len() >= 7 && (other.starts_with(short) || short.starts_with(other))
}

/// The commits a version has, newest first, merges left out: from the checkout, else those a released app was built with.
pub fn changelog(commit: Option<&str>) -> Vec<Commit> {
    let Some(commit) = commit else { return vec![] };
    match git(&checkout(), &["log", "--no-merges", LOG_FORMAT, commit]) {
        Some(log) => commits(&log).map(|(c, _)| c).collect(),
        None => commits_of(BUILT_COMMITS, commit),
    }
}

/// The commits of a whole log that commit has, itself and what came before it, in the log's order, merges left out.
fn commits_of(log: &str, commit: &str) -> Vec<Commit> {
    let mut all: Vec<_> = commits(log).map(Some).collect();
    let at: std::collections::HashMap<String, usize> =
        all.iter().enumerate().filter_map(|(i, c)| Some((c.as_ref()?.0.short.clone(), i))).collect();
    let mut kept = std::collections::BTreeMap::new();
    let mut next: Vec<usize> =
        all.iter().position(|c| c.as_ref().is_some_and(|(c, _)| same_commit(&c.short, commit))).into_iter().collect();
    while let Some(i) = next.pop() {
        let Some((commit, parents)) = all[i].take() else { continue };
        next.extend(parents.iter().filter_map(|p| at.get(*p)));
        if parents.len() < 2 {
            kept.insert(i, commit);
        }
    }
    kept.into_values().collect()
}

/// How the changelog and the Version row say when a commit was made: "5 December 2026, 14:03".
pub fn made_when(stamp: i64) -> String {
    jiff::Timestamp::from_second(stamp)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%-d %B %Y, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// The Version row of the app this process is: version_row_for's.
#[cfg(not(target_arch = "wasm32"))]
pub fn version_row() -> (String, String) {
    version_row_for(crate::app_update::this_app())
}

/// The Version row: (title, subtitle): what this binary is, as it was built (BaudeInternal#701): "Version 0.1.56
/// (ecabc44)" · "Site package · 16 December 2026, 14:03", or "Local build 4e07238" · "Built in ~/projects/Baude · …".
#[cfg(not(target_arch = "wasm32"))]
pub fn version_row_for(app: crate::app_update::App) -> (String, String) {
    use crate::app_update::BuildSource;
    let built = crate::app_update::build_info(app);
    let made = built.built_at.map(made_when).filter(|m| !m.is_empty());
    let title = match built.source {
        BuildSource::Packaged { .. } => say("updates.version", &[("commit", built.label().into())]),
        _ => built.label(),
    };
    let subtitle = match (&built.source, made) {
        (BuildSource::Packaged { .. }, Some(made)) => say("updates.source_site", &[("made", made.into())]),
        (BuildSource::Packaged { .. }, None) => say("updates.source_site_undated", &[]),
        (BuildSource::Checkout { top, .. }, made) => {
            let folder = crate::record::short_dir(&top.to_string_lossy());
            match made {
                Some(made) => say("updates.source_checkout", &[("folder", folder.into()), ("made", made.into())]),
                None => say("updates.source_checkout_undated", &[("folder", folder.into())]),
            }
        }
        (BuildSource::Unknown, made) => made.unwrap_or_default(),
    };
    (title, subtitle)
}

/// The Auto update row of the app this process is: auto_restart_row_for's.
#[cfg(not(target_arch = "wasm32"))]
pub fn auto_restart_row() -> (String, bool) {
    auto_restart_row_for(crate::app_update::this_app())
}

/// The Auto update row: (subtitle, whether it can be switched): a site package's updated from the site; a checkout's
/// build never (it follows its checkout: Restart on binary change), so it can't be switched on (BaudeInternal#701).
#[cfg(not(target_arch = "wasm32"))]
pub fn auto_restart_row_for(app: crate::app_update::App) -> (String, bool) {
    if crate::app_update::build_info(app).is_checkout() {
        (say("updates.local_rebuilds", &[]), false)
    } else {
        (say("updates.from_site", &[]), updates_allowed())
    }
}

/// The Changelog dialog's subtitle: "Version <hash> · <date>", empty outside a checkout.
#[cfg(not(target_arch = "wasm32"))]
pub fn changelog_subtitle() -> String {
    version(started().as_deref())
        .map(|(short, made)| {
            say(
                "changelog.version_made",
                &[("commit", short.into()), ("made", made_when(made).into())],
            )
        })
        .unwrap_or_default()
}

/// Where this machine keeps installed themes, a folder each.
#[cfg(not(target_arch = "wasm32"))]
pub fn themes_folder() -> Option<PathBuf> {
    let strategy = etcetera::choose_base_strategy().ok()?;
    use etcetera::BaseStrategy;
    Some(strategy.data_dir().join("baude/themes"))
}

/// Settings → Theme's entries: Default, the host's themes, then the one picked if the host lists it not.
pub fn theme_names(
    host_themes: Option<&baude_wire::types::ThemesReply>,
    picked: Option<&str>,
) -> Vec<String> {
    let mut out = vec![String::new()];
    for theme in host_themes.into_iter().flat_map(|r| r.themes.iter().flatten()) {
        out.push(theme.name.clone());
    }
    if let Some(picked) = picked
        && !out.iter().any(|n| n == picked)
    {
        out.push(picked.to_owned());
    }
    out
}

/// A theme entry's name as the row says it: Default for Baude's own look.
pub fn theme_label(name: &str) -> String {
    if name.is_empty() {
        say("meta_settings.effort_default", &[])
    } else {
        name.to_owned()
    }
}

/// How many changelog rows show before "Show N more".
pub const CHANGELOG_FIRST: usize = 50;

pub fn changelog_shown(count: usize, expanded: bool) -> usize {
    if expanded { count } else { count.min(CHANGELOG_FIRST) }
}

#[test]
fn changelog_starts_with_fifty_and_expands_to_every_entry() {
    for count in [0, 1, 49, 50, 51, 125] {
        assert_eq!(changelog_shown(count, false), count.min(50));
        assert_eq!(changelog_shown(count, true), count);
    }
    assert!(changelog(None).is_empty());
    assert_eq!(version(None), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A released app's log: a merge of two lines from one commit, and a commit on none of them.
    const LOG: &str = "ddddddd\x1f5\x1fbbbbbbb ccccccc\x1fMerge it\neeeeeee\x1f4\x1fbbbbbbb\x1fElsewhere\nccccccc\x1f3\x1faaaaaaa\x1fRight: a \x1f in it\nbbbbbbb\x1f2\x1faaaaaaa\x1fLeft\naaaaaaa\x1f1\x1f\x1fFirst";

    /// Given a released app's commits, when one's changelog is asked for by its whole hash or its short one, then it's what
    /// that commit has, newest first, without merges or what came after it; and none for one it doesn't know.
    #[test]
    fn a_releases_changelog_is_what_its_commit_has() {
        let has = |commit: &str| commits_of(LOG, commit).into_iter().map(|c| (c.short, c.made)).collect::<Vec<_>>();
        let row = |short: &str, made| (short.to_owned(), made);
        assert_eq!(has("ddddddd0123456789"), [row("ccccccc", 3), row("bbbbbbb", 2), row("aaaaaaa", 1)]);
        assert_eq!(has("eeeeeee"), [row("eeeeeee", 4), row("bbbbbbb", 2), row("aaaaaaa", 1)]);
        assert_eq!(commits_of(LOG, "ccccccc")[0].subject, "Right: a \x1f in it");
        assert!(has("fffffff").is_empty() && has("").is_empty() && has("aaa").is_empty());
    }

    #[test]
    fn accents_have_colours() {
        for name in ACCENTS {
            assert!(accent_rgb(name).is_some(), "{name}");
        }
    }

    #[test]
    fn settings_read_with_their_defaults() {
        let settings = Settings::default();
        assert_eq!(settings.code_font(), DEFAULT_CODE_FONT);
        assert_eq!(settings.scale(Scale::Text), 1.0);
        assert!(settings.notify());
        assert!(settings.accent().is_none());
        // (long lines wrap till that's switched off, and stay as they were switched)
        assert!(settings.flag(Flag::CodeWrap) && !settings.flag(Flag::RestartOnRebuild));
        let mut off = settings.clone();
        Flag::CodeWrap.set(&mut off, false);
        assert!(!off.flag(Flag::CodeWrap));
        let fonts = code_fonts("Hack", DEFAULT_CODE_FONT);
        assert_eq!(fonts.last().map(String::as_str), Some("Hack"));
    }
}

/// Ctrl/⌘ + − 0 on the chat's text, for any head: from the zoom now and the Global Scale, a step
/// (+0.1, −0.1) or None (0: back to the Global Scale) → the zoom to draw at and what settings.json keeps (None: the kept
/// zoom let go of, the chat following the Global Scale again); None if nothing changes.
pub fn zoom_step(now: f64, global: f64, step: Option<f64>) -> Option<(f64, Option<f64>)> {
    let (low, high) = scale_range(Scale::Zoom);
    let (zoom, kept) = match step {
        Some(step) => {
            let z = round2((now + step).clamp(low, high));
            (z, Some(z))
        }
        None => (global, None),
    };
    ((zoom - now).abs() >= 0.001 || kept.is_none()).then_some((zoom, kept))
}

#[cfg(test)]
mod zoom_tests {
    #[test]
    fn zoom_steps_a_tenth_and_stays_in_range() {
        use super::zoom_step;
        assert_eq!(zoom_step(1.0, 1.0, Some(0.1)), Some((1.1, Some(1.1))));
        assert_eq!(zoom_step(2.5, 1.0, Some(0.1)), None);
        assert_eq!(zoom_step(0.6, 1.0, Some(-0.1)), None);
        assert_eq!(zoom_step(1.3, 1.2, None), Some((1.2, None)));
    }
}
