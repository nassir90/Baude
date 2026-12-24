//! Settings → Show in Applications (baudelib.applist, bins): Baude, Record, Emission and Multiplex in the platform's
//! list of apps together, for this user: on macOS ~/Applications/NAME.app each, elsewhere a .desktop entry and the
//! logo in the user's hicolor theme. Each starts its command in ~/.local/bin, written as they're installed. Baude's
//! and Record's logos take the accent picked (icons.logo), redrawn as it changes.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use crate::{copy::say, folders, prefs};

struct App {
    name: &'static str,
    id: &'static str,
    icon: &'static str,
    follows_accent: bool,
    command: &'static [&'static str],
    category: &'static str,
    entry: &'static [&'static str],
    small: Option<&'static str>,
}

/// The installed Linux desktop entry and its hicolor icon share this name.
pub const BAUDE_DESKTOP_ID: &str = "dev.baude.Baude";

const APPS: [App; 4] = [
    App {
        name: "Baude",
        id: BAUDE_DESKTOP_ID,
        icon: "baude",
        follows_accent: true,
        command: &["baude"],
        category: "public.app-category.developer-tools",
        entry: &[
            "GenericName=Claude Code client",
            "Comment=A desktop app for the claude CLI",
            "Categories=Development;",
            "Keywords=claude;ai;agent;chat;",
            "StartupNotify=true",
        ],
        small: None,
    },
    App {
        name: "Record",
        id: "dev.baude.Record",
        icon: "record",
        follows_accent: true,
        command: &["record"],
        category: "public.app-category.productivity",
        entry: &[
            "Comment=Read AI prose with a peer who knows what you know",
            "Categories=Utility;",
        ],
        small: None,
    },
    App {
        name: "Emission",
        id: crate::emission::APP_ID,
        icon: crate::emission::ICON,
        follows_accent: false,
        command: &["emission", "%u"],
        category: "public.app-category.productivity",
        entry: &[
            "GenericName=Web Browser",
            "Comment=Baude's browser",
            "Categories=Network;WebBrowser;",
        ],
        small: Some("emission-16"),
    },
    App {
        name: "Multiplex",
        id: "dev.baude.Multiplex",
        icon: "multiplex",
        follows_accent: false,
        command: &["multiplex"],
        category: "public.app-category.developer-tools",
        entry: &[
            "GenericName=Terminal",
            "Comment=Baude's terminal",
            "Categories=System;TerminalEmulator;",
        ],
        small: Some("multiplex-16"),
    },
];

/// What each command in ~/.local/bin runs: one of the suite's apps (found as companion finds it: "baude" is
/// Baude's own frontend, never whichever app wrote the commands), or a subcommand of the daemon. baude-headless is
/// `baude-daemon install`'s own.
enum Runs {
    Beside(&'static str),
    Daemon(&'static str),
}

const BINS: [(&str, Runs); 6] = [
    ("baude", Runs::Beside("baude")),
    ("record", Runs::Beside("record")),
    ("emission", Runs::Beside("emission")),
    ("multiplex", Runs::Beside("multiplex")),
    ("baude-oneshot", Runs::Daemon("oneshot")),
    ("baude-mcp", Runs::Daemon("mcp")),
];

/// The first line of a command Baude wrote (Python's wrote "#!/bin/sh\nroot=" ones: also Baude's, rewritten).
const MARK: &str = "#!/bin/sh\n# baude:";

const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

/// The list's name as the platform says it, for the row's title ("Show in Applications").
pub fn place() -> String {
    say(
        if cfg!(target_os = "macos") {
            "install.applications"
        } else {
            "install.application_menu"
        },
        &[],
    )
}

/// Parsed only by each app's own option loop, so an argument value or the
/// command after Multiplex's -- can never install or remove anything.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LauncherCommand {
    Install,
    Uninstall,
}

impl LauncherCommand {
    pub fn consume(arg: &str, action: &mut Option<Self>) -> Result<bool, String> {
        let next = match arg {
            "--install" => Self::Install,
            "--uninstall" => Self::Uninstall,
            _ => return Ok(false),
        };
        if action.is_some_and(|prior| prior != next) {
            return Err("Use --install or --uninstall, not both".into());
        }
        *action = Some(next);
        Ok(true)
    }

    pub fn help() -> String {
        let place = place();
        let line = |key| say(key, &[("where", place.as_str().into())]);
        format!("  --install    {}\n  --uninstall  {}", line("install.install_help"), line("install.uninstall_help"))
    }

    pub fn run(self) -> io::Result<()> {
        use crate::prefs::GeneralSettings as _;
        let paths = match self {
            Self::Install => {
                let settings = crate::state::Settings::load_default().ok();
                install_all(settings.as_ref().and_then(|s| s.accent()))?
            }
            Self::Uninstall => uninstall_all()?,
        };
        if self == Self::Uninstall && paths.is_empty() {
            println!("{}", say("install.not_installed", &[]));
        }
        let key = if self == Self::Install { "install.installed" } else { "install.removed" };
        for path in paths {
            println!("{}", say(key, &[("path", path.display().to_string().as_str().into())]));
        }
        Ok(())
    }

    pub fn exit_code(self, app: &str) -> std::process::ExitCode {
        match self.run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{app}: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
}

/// A test's or rig's folder for every launcher (BAUDE_LAUNCHERS), not the user's.
fn folder() -> Option<PathBuf> {
    std::env::var_os("BAUDE_LAUNCHERS")
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
}

fn registers() -> bool {
    folder().is_none()
}

/// Where an app's launcher goes: its .app, else its .desktop entry and its logo (small: and its 16 px logo).
fn launchers(app: &App, small: bool) -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        let apps = folder().unwrap_or_else(|| folders::home().join("Applications"));
        return vec![apps.join(format!("{}.app", app.name))];
    }
    let share = folder().unwrap_or_else(folders::data);
    let icons = share.join("icons/hicolor");
    let mut out = vec![
        share.join(format!("applications/{}.desktop", app.id)),
        icons.join(format!("scalable/apps/{}.svg", app.id)),
    ];
    if small {
        out.push(icons.join(format!("16x16/apps/{}.svg", app.id)));
    }
    out
}

/// Whether every app's launcher is there: what the switch shows.
pub fn installed() -> bool {
    APPS.iter().all(|app| launchers(app, false)[0].exists())
}

/// The apps' logos (pre-Sayonara's, schema/icons/apps), built in: an app installed from the site has no checkout
/// to read them from.
const LOGOS: [(&str, &str); 7] = [
    ("baude", include_str!("../../../schema/icons/apps/baude.svg")),
    ("baude-notification", include_str!("../../../schema/icons/apps/baude-notification.svg")),
    ("record", include_str!("../../../schema/icons/apps/record.svg")),
    ("emission", include_str!("../../../schema/icons/apps/emission.svg")),
    ("emission-16", include_str!("../../../schema/icons/apps/emission-16.svg")),
    ("multiplex", include_str!("../../../schema/icons/apps/multiplex.svg")),
    ("multiplex-16", include_str!("../../../schema/icons/apps/multiplex-16.svg")),
];

/// An app's logo: the checkout's (an edit to it seen at once), else the one built in.
fn icon_svg(icon: &str) -> String {
    fs::read_to_string(prefs::checkout().join(format!("schema/icons/apps/{icon}.svg")))
        .ok()
        .or_else(|| LOGOS.iter().find(|(name, _)| *name == icon).map(|(_, svg)| (*svg).to_owned()))
        .unwrap_or_default()
}

/// A companion app's logo set on its Dock tile as it starts (macOS; nothing elsewhere: its window icon and
/// launcher carry it): emission, multiplex, record.
pub fn show_logo(icon: &str) {
    crate::dock::set_icon(&logo(icon, None));
}

/// An app's logo (schema/icons/apps/<icon>.svg) with its tile (its first rect's fill) in the accent; as drawn for
/// None or a name that isn't an accent's (icons.logo).
pub fn logo(icon: &str, accent: Option<&str>) -> String {
    let drawn = icon_svg(icon);
    let Some(hex) = accent.and_then(accent_hex) else {
        return drawn;
    };
    let tile = regex::Regex::new(r#"<rect\b[^>]*\bfill="(#[0-9a-fA-F]{6})""#)
        .ok()
        .and_then(|re| re.captures(&drawn).map(|c| c[1].to_owned()));
    match tile {
        Some(tile) => drawn.replace(&tile, &hex),
        None => drawn,
    }
}

fn accent_hex(name: &str) -> Option<String> {
    prefs::accent_hex(name).map(str::to_owned)
}

/// Baude's logo in the accent (its window icon and Dock tile follow it).
pub fn baude_logo(accent: Option<&str>) -> String {
    logo("baude", accent)
}

/// Keep the file alive until notify-send --wait returns. Show in Applications
/// is optional, so the desktop may have no hicolor icon for Baude.
pub fn notification_logo(accent: Option<&str>) -> io::Result<Option<tempfile::NamedTempFile>> {
    use std::io::Write;
    if launchers(&APPS[0], false).get(1).is_some_and(|icon| icon.is_file()) {
        return Ok(None);
    }
    let mut file = tempfile::Builder::new().suffix(".svg").tempfile()?;
    file.write_all(baude_logo(accent).as_bytes())?;
    Ok(Some(file))
}

fn app_logo(app: &App, accent: Option<&str>) -> String {
    if app.follows_accent {
        logo(app.icon, accent)
    } else {
        icon_svg(app.icon)
    }
}

/// A logo (an SVG on a 128 square, its tile 112 of it) as a PNG; mac: with macOS's icon margin (tile 824 of 1024).
pub fn icon_png(svg: &str, size: u32, mac: bool) -> Option<Vec<u8>> {
    let svg = if mac {
        let k = 112.0 * 1024.0 / 824.0;
        let o = 64.0 - k / 2.0;
        svg.replace(
            r#"viewBox="0 0 128 128""#,
            &format!(r#"viewBox="{o} {o} {k} {k}""#),
        )
    } else {
        svg.to_owned()
    };
    let tree = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
    let scale = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().ok()
}

/// A logo as macOS's .icns: its ic07–ic10 PNGs, 128 to 1024 px.
fn icns(svg: &str) -> Vec<u8> {
    let mut entries = Vec::new();
    for (kind, size) in [
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
    ] {
        if let Some(png) = icon_png(svg, size, true) {
            entries.extend_from_slice(kind);
            entries.extend_from_slice(&(8 + png.len() as u32).to_be_bytes());
            entries.extend_from_slice(&png);
        }
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&(8 + entries.len() as u32).to_be_bytes());
    out.extend_from_slice(&entries);
    out
}

fn sha1_hex(text: &str) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn exec_quote(arg: &str) -> String {
    let arg = arg.replace('%', "%%");
    if arg
        .chars()
        .all(|c| c.is_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        return arg;
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        if "\"`$\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out + "\""
}

fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        return arg.to_owned();
    }
    format!("'{}'", arg.replace('\'', r"'\''"))
}

fn field_code(arg: &str) -> bool {
    arg.len() == 2 && arg.starts_with('%') && arg.as_bytes()[1].is_ascii_alphabetic()
}

/// An app's command as installed (~/.local/bin's, or BAUDE_BINS'): name, say "emission".
pub fn command(name: &str) -> PathBuf {
    bins_folder().join(name)
}

/// ~/.local/bin, or BAUDE_BINS (bins.folder).
fn bins_folder() -> PathBuf {
    std::env::var_os("BAUDE_BINS")
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| folders::home().join(".local/bin"))
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
    })
}

// ---- the suite's programs: where each is (BaudeInternal: "open in Record can't find the binary")

/// A suite app's program in a folder: "baude" (Baude's own frontend: frontend-gpui), or a companion (record,
/// emission, multiplex: <name>-gpui, else <name>), with the platform's suffix (.exe on Windows).
pub fn suite_bin(dir: &Path, name: &str) -> Option<PathBuf> {
    let stem = if name == "baude" { "frontend" } else { name };
    let suffix = std::env::consts::EXE_SUFFIX;
    std::iter::once(format!("{stem}-gpui{suffix}"))
        .chain((name != "baude").then(|| format!("{name}{suffix}")))
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
}

/// The folders the site's installed packages keep their programs in (app_update's apps folder).
fn installed_dirs() -> Vec<PathBuf> {
    use crate::app_update::{App, installed_program};
    installed_program(App::Gpui).into_iter().filter_map(|p| p.parent().map(Path::to_path_buf)).collect()
}

/// What a command Baude wrote in ~/.local/bin runs: the program its `exec` names (None for any other file).
pub fn wrapper_target(command: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(command).ok()?;
    if !text.starts_with(MARK) {
        return None;
    }
    let line = text.lines().find_map(|l| l.strip_prefix("exec "))?;
    let target = match line.strip_prefix('\'') {
        Some(rest) => {
            // ('…' with '\'' for each ' in it: shell_quote's)
            let mut out = String::new();
            let mut rest = rest;
            loop {
                let end = rest.find('\'')?;
                out.push_str(&rest[..end]);
                rest = &rest[end + 1..];
                match rest.strip_prefix("\\''") {
                    Some(more) => {
                        out.push('\'');
                        rest = more;
                    }
                    None => break,
                }
            }
            out
        }
        None => line.split_whitespace().next()?.to_owned(),
    };
    Some(PathBuf::from(target))
}

/// Whether a command in ~/.local/bin runs a program that's there: a program itself, or a command Baude wrote whose
/// program's still there (not one a pruned version's folder took away). The program it runs, if so.
fn runnable_command(command: &Path) -> Option<PathBuf> {
    if !command.is_file() {
        return None;
    }
    match wrapper_target(command) {
        Some(target) => target.is_file().then_some(command.to_path_buf()),
        // (another's file: a program, a script of its own: taken as it is)
        None => Some(command.to_path_buf()),
    }
}

/// Where a suite app's program is, and every place looked: beside this one's, in the
/// site's installed packages, its command in ~/.local/bin (if what it runs is there), on the PATH.
pub fn companion_looked(name: &str) -> (Option<PathBuf>, Vec<PathBuf>) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(here) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        dirs.push(here);
    }
    dirs.extend(installed_dirs());
    find_companion(name, &dirs, &command(name), which)
}

/// companion_looked's search: in each folder, then the command (if what it runs is there), then on the PATH (on_path).
fn find_companion(
    name: &str,
    dirs: &[PathBuf],
    command: &Path,
    on_path: impl Fn(&str) -> Option<PathBuf>,
) -> (Option<PathBuf>, Vec<PathBuf>) {
    let mut looked = Vec::new();
    for dir in dirs {
        if let Some(found) = suite_bin(dir, name) {
            return (Some(found), looked);
        }
        looked.push(dir.clone());
    }
    if let Some(found) = runnable_command(command) {
        return (Some(found), looked);
    }
    looked.push(command.to_path_buf());
    // (the PATH's, if it runs: never the same command again, nor another whose program's gone)
    if let Some(found) = on_path(&format!("{name}{}", std::env::consts::EXE_SUFFIX))
        .filter(|p| p != command)
        .and_then(|p| runnable_command(&p))
    {
        return (Some(found), looked);
    }
    (None, looked)
}

/// Where a suite app's program is ("baude", "record", "emission", "multiplex"): companion_looked's, found.
pub fn companion(name: &str) -> Option<PathBuf> {
    companion_looked(name).0
}

/// The programs the commands in ~/.local/bin run (those Baude wrote): what an update mustn't let go of.
pub fn commands_targets() -> Vec<PathBuf> {
    BINS.iter().filter_map(|(name, _)| wrapper_target(&command(name))).collect()
}

/// The places looked for a program, as an error says them (~ for home).
pub fn looked_said(looked: &[PathBuf]) -> String {
    let home = folders::home().display().to_string();
    looked
        .iter()
        .map(|p| {
            let p = p.display().to_string();
            match p.strip_prefix(&home) {
                Some(rest) if !home.is_empty() => format!("~{rest}"),
                _ => p,
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The daemon's program: beside this app's, the one the site installed (~/.local/share/baude/daemon), on the PATH
/// (a macOS app's PATH hasn't ~/.local/bin on it: never relied on alone).
fn daemon_bin(here: &Path) -> Option<PathBuf> {
    let name = format!("baude-daemon{}", std::env::consts::EXE_SUFFIX);
    [here.join(&name), folders::data().join("baude/daemon").join(&name), bins_folder().join(&name)]
        .into_iter()
        .find(|p| p.is_file())
        .or_else(|| which(&name))
}

/// Whether a program's a checkout's own build (cargo's target/), not a package's.
fn built_in_checkout(program: &Path) -> bool {
    let parts: Vec<String> = program.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    // (target/release, or a cross build's target/<triple>/release)
    parts.iter().enumerate().any(|(i, p)| {
        p == "target"
            && (parts.get(i + 1).is_some_and(|n| matches!(n.as_str(), "release" | "debug"))
                || parts.get(i + 2).is_some_and(|n| matches!(n.as_str(), "release" | "debug")))
    })
}

// The previous Python launchers (baudelib/bins.py) had no marker. A
// root= line alone is common in unrelated shell scripts.
fn our_command(name: &str, script: &str) -> bool {
    if script.starts_with(&format!("{MARK} {name}\n")) {
        return true;
    }
    let Some(rest) = script.strip_prefix("#!/bin/sh\nroot=") else { return false };
    let Some((_, line)) = rest.split_once('\n') else { return false };
    let line = line.trim_end();
    if !line.starts_with("exec ") || line.contains('\n') {
        return false;
    }
    if name == "baude" {
        line.ends_with(r#"import baude; sys.exit(baude.main())' "$root" "$@""#)
    } else {
        let module = name.replace('-', "_");
        line.ends_with(&format!(r#" "$root/{module}.py" "$@""#))
    }
}

fn command_available(path: &Path, name: &str) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_file() && fs::read_to_string(path).is_ok_and(|s| our_command(name, &s))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// The commands written (bins.install), each running a Rust binary: from the programs in from (this app's folder,
/// else a package just installed), a companion that isn't there taken from the site's installed packages. A file
/// there Baude didn't write is left; a command running a checkout's own build that's still there isn't moved onto a
/// package's by a package's app (a checkout build of yours stays what your commands run); a git worktree writes none
/// unless BAUDE_BINS names another folder.
fn install_bins_from(from: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    if let Some(root) = prefs::checkout_dir() {
        let root = root.canonicalize().unwrap_or(root);
        if root.join(".git").is_file() && std::env::var_os("BAUDE_BINS").is_none() {
            return Ok(vec![]);
        }
    }
    let me = std::env::current_exe()?;
    // (a debug build's never what the commands run: a dev run leaves them as they are)
    if me.components().any(|c| c.as_os_str() == "debug") && std::env::var_os("BAUDE_BINS").is_none() {
        return Ok(vec![]);
    }
    let here = from.map(Path::to_path_buf).unwrap_or_else(|| me.parent().map(Path::to_path_buf).unwrap_or_default());
    let packaged = !built_in_checkout(&here);
    let installed = installed_dirs();
    let exe = |name: &str| std::iter::once(&here).chain(installed.iter()).find_map(|dir| suite_bin(dir, name));
    let daemon = daemon_bin(&here);
    let folder = bins_folder();
    fs::create_dir_all(&folder)?;
    let mut written = vec![];
    for (name, runs) in BINS {
        let path = folder.join(name);
        // (only Baude's own launchers written over: a binary, a link, or anyone else's script left as it is)
        if !command_available(&path, name)? {
            continue;
        }
        // A package leaves an existing command running a checkout's build.
        if packaged && wrapper_target(&path).is_some_and(|t| t.is_file() && built_in_checkout(&t)) {
            continue;
        }
        let run = match runs {
            Runs::Beside(bin) => match exe(bin) {
                Some(p) => format!("exec {} \"$@\"", shell_quote(&p.display().to_string())),
                None => continue,
            },
            Runs::Daemon(sub) => match &daemon {
                Some(d) => format!(
                    "exec {} {sub} \"$@\"",
                    shell_quote(&d.display().to_string())
                ),
                None => continue,
            },
        };
        let text = format!("{MARK} {name}\n{run}\n");
        if fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
            continue;
        }
        write_mode(&path, text.as_bytes(), 0o755)?;
        written.push(path);
    }
    Ok(written)
}

/// The commands written from a package just put in place (its programs' folder): what an update does before the
/// version before is let go of, so no command runs a folder that's gone.
pub fn refresh_bins_from(dir: &Path) -> io::Result<Vec<PathBuf>> {
    install_bins_from(Some(dir))
}

fn install_bins() -> io::Result<Vec<PathBuf>> {
    install_bins_from(None)
}

/// One app in the list as it stands: its launcher, its command in ~/.local/bin, the program that runs, and whether
/// it all opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppHealth {
    pub name: &'static str,
    pub launcher_present: bool,
    pub command_present: bool,
    pub target: Option<PathBuf>,
    pub target_exists: bool,
    pub ok: bool,
}

/// Every app in the list as it stands (health).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuiteHealth {
    pub apps: Vec<AppHealth>,
}

impl SuiteHealth {
    /// Every app opens.
    pub fn all_ok(&self) -> bool {
        self.apps.iter().all(|a| a.ok)
    }

    /// The apps that don't open.
    pub fn broken(&self) -> Vec<&'static str> {
        self.apps.iter().filter(|a| !a.ok).map(|a| a.name).collect()
    }

    /// What Settings says of them: that every app opens, or which won't.
    pub fn summary(&self) -> String {
        let broken = self.broken();
        if broken.is_empty() {
            say("install.all_verified", &[])
        } else {
            say("install.broken_apps", &[("apps", broken.join(", ").into())])
        }
    }
}

/// Every app in the list (Baude, Record, Emission, Multiplex) as it stands: each launcher there, its command there,
/// and the program it runs there (never a command left running a version's folder that's gone).
pub fn health() -> SuiteHealth {
    SuiteHealth {
        apps: APPS
            .iter()
            .map(|app| {
                let launcher_present = launchers(app, false)[0].exists();
                let command = command(app.command[0]);
                let command_present = command.is_file();
                let target = if command_present { wrapper_target(&command).or_else(|| Some(command.clone())) } else { None };
                let target_exists = target.as_deref().is_some_and(Path::is_file);
                AppHealth {
                    name: app.name,
                    launcher_present,
                    command_present,
                    target,
                    target_exists,
                    ok: launcher_present && command_present && target_exists,
                }
            })
            .collect(),
    }
}

/// The list put right: the commands written again, then every launcher (in the accent), and how it stands after.
pub fn repair(accent: Option<&str>) -> io::Result<SuiteHealth> {
    install_all(accent)?;
    Ok(health())
}

fn write_mode(path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    crate::files::write_atomic(path, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    let _ = mode;
    Ok(())
}

fn install_one(app: &App, svg: &str, command: &[String]) -> io::Result<Vec<PathBuf>> {
    let paths = launchers(app, app.small.is_some());
    if cfg!(target_os = "macos") {
        let contents = paths[0].join("Contents");
        fs::create_dir_all(contents.join("MacOS"))?;
        fs::create_dir_all(contents.join("Resources"))?;
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDisplayName</key>
	<string>{name}</string>
	<key>CFBundleExecutable</key>
	<string>{name}</string>
	<key>CFBundleIconFile</key>
	<string>{name}</string>
	<key>CFBundleIdentifier</key>
	<string>{id}</string>
	<key>CFBundleName</key>
	<string>{name}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>LSApplicationCategoryType</key>
	<string>{category}</string>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
"#,
            name = app.name,
            id = app.id,
            category = app.category
        );
        fs::write(contents.join("Info.plist"), plist)?;
        fs::write(
            contents.join(format!("Resources/{}.icns", app.name)),
            icns(svg),
        )?;
        fs::write(
            contents.join(format!("Resources/{}.drawn", app.name)),
            sha1_hex(svg),
        )?;
        let args: Vec<String> = command
            .iter()
            .filter(|a| !field_code(a))
            .map(|a| shell_quote(a))
            .collect();
        let script = format!(
            "#!/bin/sh\ncd \"$HOME\"\nexec \"${{SHELL:-/bin/zsh}}\" -lc 'exec \"$0\" \"$@\"' {} \"$@\"\n",
            args.join(" ")
        );
        write_mode(
            &contents.join(format!("MacOS/{}", app.name)),
            script.as_bytes(),
            0o755,
        )?;
        if registers() && Path::new(LSREGISTER).exists() {
            let _ = Command::new(LSREGISTER).arg("-f").arg(&paths[0]).output();
        }
        if registers() && which("mdimport").is_some() {
            let _ = Command::new("mdimport").arg(&paths[0]).output();
        }
        return Ok(paths);
    }
    let mut lines = vec![
        "[Desktop Entry]".to_owned(),
        "Type=Application".to_owned(),
        format!("Name={}", app.name),
    ];
    lines.extend(app.entry.iter().map(|l| (*l).to_owned()));
    lines.push(format!("Exec={}", desktop_exec(command)));
    lines.push(format!("Icon={}", app.id));
    lines.push("Terminal=false".to_owned());
    lines.push(format!("StartupWMClass={}", app.id));
    lines.push(String::new());
    let small = app.small.map(icon_svg);
    let contents = [Some(lines.join("\n")), Some(svg.to_owned()), small];
    for (path, data) in paths.iter().zip(contents) {
        if let Some(data) = data {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(path, data)?;
        }
    }
    Ok(paths)
}

/// The commands in ~/.local/bin (baude, record, emission, multiplex, the daemon's) written again from this app's
/// programs, as it starts: those Baude wrote (or none there), never another's. Pre-Sayonara's bins.refresh: a
/// companion's always found (the daemon starts Emission through emission on the PATH), the apps never said not to
/// be installed (owner, 2026-12-14). Its errors aren't the start's: said back, not raised.
pub fn refresh_bins() -> io::Result<Vec<PathBuf>> {
    install_bins()
}

fn launcher_command(app: &App) -> Vec<String> {
    let mut args = vec![command(app.command[0]).display().to_string()];
    args.extend(app.command[1..].iter().map(|arg| (*arg).to_owned()));
    args
}

fn desktop_exec(command: &[String]) -> String {
    let exec: Vec<String> = command
        .iter()
        .map(|a| {
            if field_code(a) {
                a.clone()
            } else {
                exec_quote(a)
            }
        })
        .collect();
    exec.join(" ")
}

fn our_desktop(app: &App, text: &str) -> bool {
    let is = |key: &str, value: &str| {
        text.lines().find_map(|line| line.strip_prefix(key)) == Some(value)
    };
    text.starts_with("[Desktop Entry]\n")
        && is("Icon=", app.id)
        && is("StartupWMClass=", app.id)
        && is("Exec=", &desktop_exec(&launcher_command(app)))
}

// Check the whole suite before changing any entry. An application with the
// same name, a symlink or an icon without its desktop entry may belong to
// someone else.
fn check_launcher(app: &App, paths: &[PathBuf]) -> io::Result<()> {
    let mut desktop = false;
    for (index, path) in paths.iter().enumerate() {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let ours = if cfg!(target_os = "macos") {
            metadata.is_dir() && our_bundle(path, app.id)
        } else if index == 0 {
            desktop = metadata.is_file() && fs::read_to_string(path).is_ok_and(|s| our_desktop(app, &s));
            desktop
        } else {
            desktop && metadata.is_file()
        };
        if !ours {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists,
                format!("{} is not a Baude launcher", path.display())));
        }
    }
    Ok(())
}

fn check_launchers() -> io::Result<()> {
    for app in &APPS {
        check_launcher(app, &launchers(app, app.small.is_some()))?;
    }
    Ok(())
}

fn our_bundle(path: &Path, id: &str) -> bool {
    fs::read_to_string(path.join("Contents/Info.plist")).is_ok_and(|plist| {
        plist.split_once("<key>CFBundleIdentifier</key>")
            .is_some_and(|(_, value)| value.trim_start().starts_with(&format!("<string>{id}</string>")))
    })
}

/// Every app in the list, with the commands they start, logos in the accent: the paths written.
pub fn install_all(accent: Option<&str>) -> io::Result<Vec<PathBuf>> {
    check_launchers()?;
    for app in &APPS {
        let path = command(app.command[0]);
        if !command_available(&path, app.command[0])? {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists,
                format!("{} is not a Baude command", path.display())));
        }
    }
    let mut written = install_bins()?;
    for app in &APPS {
        written.extend(install_one(app, &app_logo(app, accent), &launcher_command(app))?);
    }
    Ok(written)
}

/// Every app taken out of the list (the commands in ~/.local/bin stay): the paths that were there.
pub fn uninstall_all() -> io::Result<Vec<PathBuf>> {
    check_launchers()?;
    let mut gone = vec![];
    for app in &APPS {
        let there: Vec<PathBuf> = launchers(app, app.small.is_some())
            .into_iter()
            .filter(|p| p.exists())
            .collect();
        if cfg!(target_os = "macos")
            && !there.is_empty()
            && registers()
            && Path::new(LSREGISTER).exists()
        {
            let _ = Command::new(LSREGISTER).arg("-u").arg(&there[0]).output();
        }
        for path in &there {
            if path.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        gone.extend(there);
    }
    Ok(gone)
}

/// The installed launchers' logos that take the accent drawn again in it, where they aren't already (redraw_logos).
/// Run off the main thread: a .icns is drawn at 1024 px.
pub fn redraw_logos(accent: Option<&str>) {
    for app in APPS.iter().filter(|app| app.follows_accent) {
        let svg = app_logo(app, accent);
        let paths = launchers(app, false);
        if !paths[0].exists() || check_launcher(app, &paths).is_err() {
            continue;
        }
        if cfg!(target_os = "macos") {
            let drawn = paths[0].join(format!("Contents/Resources/{}.drawn", app.name));
            if fs::read_to_string(&drawn).is_ok_and(|h| h == sha1_hex(&svg)) {
                continue;
            }
            let icon = paths[0].join(format!("Contents/Resources/{}.icns", app.name));
            if fs::write(&icon, icns(&svg)).is_ok() {
                let _ = fs::write(&drawn, sha1_hex(&svg));
                let _ = Command::new("touch").arg(&paths[0]).output();
                if registers() && Path::new(LSREGISTER).exists() {
                    let _ = Command::new(LSREGISTER).arg("-f").arg(&paths[0]).spawn();
                }
            }
        } else if fs::read_to_string(&paths[1]).ok().as_deref() != Some(svg.as_str())
            && fs::write(&paths[1], &svg).is_ok()
            && let Some(hicolor) = paths[1].ancestors().nth(3)
        {
            let _ = Command::new("touch").arg(hicolor).output();
        }
    }
}

/// Tests that set the environment (BAUDE_BINS, BAUDE_LAUNCHERS, BAUDE_APPS_DIR): one at a time, crate-wide.
#[cfg(test)]
pub(crate) static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_options_are_explicit_and_mutually_exclusive() {
        for (flag, command, conflict) in [
            ("--install", LauncherCommand::Install, "--uninstall"),
            ("--uninstall", LauncherCommand::Uninstall, "--install"),
        ] {
            let mut action = None;
            assert!(!LauncherCommand::consume("--installer", &mut action).unwrap());
            assert_eq!(action, None);
            assert!(LauncherCommand::consume(flag, &mut action).unwrap());
            assert!(LauncherCommand::consume(flag, &mut action).unwrap());
            assert_eq!(action, Some(command));
            assert!(LauncherCommand::consume(conflict, &mut action).is_err());
            assert!(LauncherCommand::help().contains(flag));
        }
    }

    #[test]
    fn only_a_matching_bundle_identifier_belongs_to_the_suite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let id = crate::record::APP_ID;
        assert!(!our_bundle(path, id));
        let contents = path.join("Contents");
        fs::create_dir(&contents).unwrap();
        let plist = contents.join("Info.plist");
        fs::write(&plist, format!("<key>CFBundleName</key><string>{id}</string>")).unwrap();
        assert!(!our_bundle(path, id));
        fs::write(&plist, format!("<key>CFBundleIdentifier</key>\n  <string>{id}</string>")).unwrap();
        assert!(our_bundle(path, id));
        assert!(!our_bundle(path, BAUDE_DESKTOP_ID));
    }

    #[test]
    fn launcher_identity_includes_its_command() {
        let _one = ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let app = &APPS[1];
        let entry = format!("[Desktop Entry]\nIcon={}\nStartupWMClass={}\nExec=", app.id, app.id);
        assert!(our_desktop(app, &format!("{entry}{}", desktop_exec(&launcher_command(app)))));
        assert!(!our_desktop(app, &format!("{entry}/another/record")));
        let script = "#!/bin/sh\nroot=/opt/mine\nexec python \"$root/my-tool.py\" \"$@\"\n";
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("record");
        fs::write(&path, script).unwrap();
        assert!(!command_available(&path, "record").unwrap());
        let old = script.replace("my-tool", "record");
        assert!(our_command("record", &old));
        assert!(!our_command("emission", &old));
        assert!(our_command("baude", "#!/bin/sh\nroot=/x\nexec python -c 'import baude; sys.exit(baude.main())' \"$root\" \"$@\"\n"));
    }

    fn program(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_mode(path, b"#!/bin/sh\n", 0o755).unwrap();
    }

    #[test]
    fn a_suite_app_is_found_by_its_name_and_baude_is_its_frontend() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let x = std::env::consts::EXE_SUFFIX;
        program(&d.join(format!("record-gpui{x}")));
        program(&d.join(format!("multiplex{x}")));
        assert_eq!(suite_bin(d, "record"), Some(d.join(format!("record-gpui{x}"))));
        // (a plain name: an older build's)
        assert_eq!(suite_bin(d, "multiplex"), Some(d.join(format!("multiplex{x}"))));
        // ("baude" is Baude's own frontend: never another app of the suite)
        assert_eq!(suite_bin(d, "baude"), None);
        program(&d.join(format!("frontend-gpui{x}")));
        assert_eq!(suite_bin(d, "baude"), Some(d.join(format!("frontend-gpui{x}"))));
        assert_eq!(suite_bin(d, "emission"), None);
    }

    #[test]
    fn a_command_running_a_program_thats_gone_isnt_taken() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let target = d.join("apps/gpui/1061/Baude GPUI.app/Contents/MacOS/record-gpui");
        let command = d.join("bin/record");
        write_mode(&command, format!("{MARK} record\nexec {} \"$@\"\n", shell_quote(&target.display().to_string())).as_bytes(), 0o755).unwrap();
        assert_eq!(wrapper_target(&command), Some(target.clone()));
        // (its program pruned: not found there, the PATH looked at next, every place said)
        let (found, looked) = find_companion("record", &[d.join("nowhere")], &command, |_| None);
        assert_eq!(found, None);
        assert_eq!(looked, vec![d.join("nowhere"), command.clone()]);
        // (the PATH giving the same command back: still not taken)
        let same = command.clone();
        assert_eq!(find_companion("record", &[], &command, |_| Some(same.clone())).0, None);
        // (its program there: the command's taken)
        program(&target);
        assert_eq!(find_companion("record", &[d.join("nowhere")], &command, |_| None).0, Some(command.clone()));
        // (beside this app first, the installed package's next)
        let installed = d.join("apps/gpui/1061/bin");
        program(&installed.join(format!("record-gpui{}", std::env::consts::EXE_SUFFIX)));
        assert_eq!(
            find_companion("record", &[d.join("nowhere"), installed.clone()], &command, |_| None).0,
            Some(installed.join(format!("record-gpui{}", std::env::consts::EXE_SUFFIX)))
        );
        // (a quote in its path read back as written)
        let odd = d.join("it's here/record-gpui");
        write_mode(&command, format!("{MARK} record\nexec {} \"$@\"\n", shell_quote(&odd.display().to_string())).as_bytes(), 0o755).unwrap();
        assert_eq!(wrapper_target(&command), Some(odd));
    }

    #[test]
    fn the_commands_run_baudes_frontend_whichever_app_writes_them_and_health_says_whats_broken() {
        let _one = ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        // SAFETY: (ENV held: no other test reads these meanwhile)
        unsafe {
            std::env::set_var("BAUDE_BINS", d.join("bin"));
            std::env::set_var("BAUDE_LAUNCHERS", d.join("launchers"));
            std::env::set_var("BAUDE_APPS_DIR", d.join("apps"));
        }
        let x = std::env::consts::EXE_SUFFIX;
        let package = d.join("package");
        for name in ["frontend-gpui", "record-gpui", "emission-gpui", "multiplex-gpui"] {
            program(&package.join(format!("{name}{x}")));
        }
        refresh_bins_from(&package).unwrap();
        assert_eq!(wrapper_target(&command("baude")), Some(package.join(format!("frontend-gpui{x}"))));
        assert_eq!(wrapper_target(&command("multiplex")), Some(package.join(format!("multiplex-gpui{x}"))));
        // (no launchers yet: not ok, though every command runs)
        let h = health();
        assert!(!h.all_ok());
        assert!(h.apps.iter().all(|a| a.command_present && a.target_exists && !a.launcher_present));
        for app in &APPS {
            let path = &launchers(app, false)[0];
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if cfg!(target_os = "macos") { fs::create_dir_all(path).unwrap() } else { fs::write(path, "").unwrap() }
        }
        assert!(health().all_ok(), "{:?}", health());
        assert_eq!(health().summary(), say("install.all_verified", &[]));
        // (Record's program gone (its version pruned): said as broken, by name)
        fs::remove_file(package.join(format!("record-gpui{x}"))).unwrap();
        let h = health();
        assert_eq!(h.broken(), vec!["Record"]);
        assert!(h.summary().contains("Record"));
        // (put back where it is now: the commands written again from there)
        let newer = d.join("newer");
        for name in ["frontend-gpui", "record-gpui", "emission-gpui", "multiplex-gpui"] {
            program(&newer.join(format!("{name}{x}")));
        }
        refresh_bins_from(&newer).unwrap();
        assert!(health().all_ok(), "{:?}", health());
        unsafe {
            std::env::remove_var("BAUDE_BINS");
            std::env::remove_var("BAUDE_LAUNCHERS");
            std::env::remove_var("BAUDE_APPS_DIR");
        }
    }

    #[test]
    fn emission_keeps_its_own_window_and_launcher_icon() {
        let app = APPS.iter().find(|app| app.id == "dev.baude.Emission").unwrap();
        let svg = logo(crate::emission::ICON, None);
        assert_ne!(svg, baude_logo(None));
        assert_eq!(app_logo(app, Some("red")), svg);
        assert!(icon_png(&svg, 128, false).is_some());
        assert!(icon_png(&svg, 128, true).is_some());
        assert!(icon_png(&logo(app.small.unwrap(), None), 16, false).is_some());
    }

    #[test]
    fn logo_takes_the_accent() {
        for app in &APPS {
            let original = app_logo(app, None);
            let red = app_logo(app, Some("red"));
            assert_eq!(red != original, app.follows_accent, "{}", app.name);
            if app.follows_accent {
                assert!(red.contains("#e62d42"), "{}", app.name);
                assert!(icon_png(&red, 64, true).is_some());
                assert!(icon_png(&red, 128, false).is_some());
            }
            assert_eq!(app_logo(app, Some("nope")), original);
        }
    }

    #[test]
    fn quoting() {
        assert_eq!(exec_quote("/a b/c"), "\"/a b/c\"");
        assert_eq!(exec_quote("%u"), "%%u");
        assert!(field_code("%u"));
    }
}
