//! The desktop apps updated from the Baude site, as the daemon updates itself (daemon-core release.rs) and the
//! Android app does: the site's baude-apps.json lists a package per app ("gtk", "gpui") and target, with its
//! versionCode, versionName, file, size and sha256 (baude_sitefeed). One newer than the installed copy is downloaded,
//! checked and unpacked into the apps folder (<data>/baude/apps/<app>/<version code>, the one running and the one
//! before kept),
//! and the app restarts onto it: Update at the sidebar's foot, or by itself once idle with Settings → Auto update on
//! (owner, 2026-12-13: "Baude should automatically pull the baude-daemon, baude-gtk, baude-gpui… and restart my
//! processes"; no local builds). An app run from somewhere else (a checkout's build) is offered the installed one too.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FEED: &str = "https://mpts.ie/apps/baude/baude-apps.json";

/// Which desktop app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Gtk,
    Gpui,
}

impl App {
    /// Its name in the feed and the apps folder.
    pub fn key(self) -> &'static str {
        match self {
            App::Gtk => "gtk",
            App::Gpui => "gpui",
        }
    }

    /// Its program's file name.
    fn exe(self) -> String {
        let name = match self {
            App::Gtk => "frontend-gtk",
            App::Gpui => "frontend-gpui",
        };
        format!("{name}{}", std::env::consts::EXE_SUFFIX)
    }

    /// Its macOS bundle's name (package.sh's product).
    fn bundle(self) -> &'static str {
        match self {
            App::Gtk => "Baude GTK.app",
            App::Gpui => "Baude GPUI.app",
        }
    }

    /// Where it's installed: <data>/baude/apps/<key> (BAUDE_APPS_DIR instead: a test's).
    pub fn folder(self) -> PathBuf {
        if let Some(dir) = std::env::var_os("BAUDE_APPS_DIR").filter(|d| !d.is_empty()) {
            return PathBuf::from(dir).join(self.key());
        }
        let data = std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".local/share"));
        data.join("baude/apps").join(self.key())
    }

    /// The program an unpacked package in dir holds: in its bundle on macOS, else at its top, in bin/ or a folder down.
    fn program_in(self, dir: &Path) -> Option<PathBuf> {
        let in_bundle = dir.join(self.bundle()).join("Contents/MacOS").join(self.exe());
        if in_bundle.is_file() {
            return Some(in_bundle);
        }
        baude_sitefeed::find(dir, &self.exe())
    }
}

/// What's installed (installed.json): the version whose folder (<folder>/<code>) is the one to run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    pub version_code: u64,
    #[serde(default)]
    pub version_name: String,
}

fn installed_file(app: App) -> PathBuf {
    app.folder().join("installed.json")
}

/// A version's own folder: each kept apart, so the one running keeps its files while another's put in place.
fn version_folder(app: App, code: u64) -> PathBuf {
    app.folder().join(code.to_string())
}

/// The installed copy's version, if there's one (and its program's there).
pub fn installed(app: App) -> Option<Installed> {
    let found: Installed = serde_json::from_slice(&std::fs::read(installed_file(app)).ok()?).ok()?;
    app.program_in(&version_folder(app, found.version_code)).map(|_| found)
}

/// The installed copy's program.
pub fn installed_program(app: App) -> Option<PathBuf> {
    installed(app).and_then(|i| app.program_in(&version_folder(app, i.version_code)))
}

/// The version code this process runs: the version folder it was started from, if it's one of the apps folder's
/// (its path and the folder's both followed through links, as the OS gives them), else 0 (a build run from
/// elsewhere: the installed copy, or the site's, is newer to it).
pub fn running_code(app: App) -> u64 {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let Some(exe) = crate::restart::program_path().map(|p| real(&p)) else { return 0 };
    let folder = real(&app.folder());
    let Ok(rest) = exe.strip_prefix(&folder) else { return 0 };
    rest.components()
        .next()
        .and_then(|c| c.as_os_str().to_str()?.parse().ok())
        .unwrap_or(0)
}

/// What a look at the site found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing newer than what runs.
    UpToDate,
    /// A newer version installed, to restart onto: its program, and its version's name.
    Ready { program: PathBuf, name: String, code: u64 },
    /// A newer version that couldn't be had: why (said plainly).
    Failed(String),
}

/// Downloads of each version that weren't what the feed says: a cut-off one tried again quietly, MISMATCHES times.
static MISMATCHED: std::sync::Mutex<std::collections::BTreeMap<u64, u32>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
const MISMATCHES: u32 = 3;

/// The site's feed looked at, and a newer package than the installed one downloaded, checked and put in place:
/// what this process can restart onto. Blocking (downloads): run off the main thread.
pub fn look(app: App) -> Found {
    let running = running_code(app);
    let ready = |i: &Installed| match app.program_in(&version_folder(app, i.version_code)) {
        Some(program) if i.version_code > running => Found::Ready { program, name: i.version_name.clone(), code: i.version_code },
        _ => Found::UpToDate,
    };
    let have = installed(app);
    // (what's installed, if it's newer: said whatever else this look finds, a failure to get a later one included)
    let as_is = |why: Option<String>| match (have.as_ref().map(ready), why) {
        (Some(found @ Found::Ready { .. }), _) => found,
        (_, Some(why)) => Found::Failed(why),
        _ => Found::UpToDate,
    };
    let address = std::env::var("BAUDE_APPS_FEED").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| FEED.into());
    let agent = baude_sitefeed::agent("baude-app");
    let Some(package) = baude_sitefeed::read(&agent, &address)
        .and_then(|feed| baude_sitefeed::newest(&feed, &address, "apps", |p| p["app"] == app.key()))
    else {
        // (the site not reachable, or offering nothing for this machine)
        return as_is(None);
    };
    if have.as_ref().is_some_and(|i| i.version_code >= package.code) || package.code <= running {
        return as_is(None);
    }
    let said = |key: &str| crate::copy::say(key, &[("version", package.name.as_str().into())]);
    let fresh = app.folder().join(format!("new-{}", package.code));
    match baude_sitefeed::download(&agent, &package, &fresh) {
        baude_sitefeed::Got::Unpacked => {}
        baude_sitefeed::Got::NotNow => return as_is(None),
        baude_sitefeed::Got::Mismatched => {
            let _ = std::fs::remove_dir_all(&fresh);
            let mut mismatched = MISMATCHED.lock().unwrap_or_else(|e| e.into_inner());
            let n = mismatched.entry(package.code).or_default();
            *n += 1;
            return as_is((*n >= MISMATCHES).then(|| said("update_bar.why_mismatched")));
        }
        baude_sitefeed::Got::Unreadable => {
            let _ = std::fs::remove_dir_all(&fresh);
            return as_is(Some(said("update_bar.why_unreadable")));
        }
    }
    if app.program_in(&fresh).is_none() {
        let _ = std::fs::remove_dir_all(&fresh);
        return as_is(Some(said("update_bar.why_unreadable")));
    }
    // (put in place as a folder of its own, then named the installed one (written whole, then renamed over the last))
    let unwritable = || crate::copy::say("update_bar.why_unwritable", &[("folder", app.folder().display().to_string().into())]);
    let target = version_folder(app, package.code);
    let _ = std::fs::remove_dir_all(&target);
    if std::fs::rename(&fresh, &target).is_err() {
        return as_is(Some(unwritable()));
    }
    let now = Installed { version_code: package.code, version_name: package.name.clone() };
    let temporary = app.folder().join("installed.json.new");
    let written = serde_json::to_vec_pretty(&now)
        .ok()
        .and_then(|bytes| std::fs::write(&temporary, bytes).ok())
        .and_then(|()| std::fs::rename(&temporary, installed_file(app)).ok());
    if written.is_none() {
        return as_is(Some(unwritable()));
    }
    prune(app, &[package.code, running, have.map_or(0, |i| i.version_code)]);
    ready(&now)
}

/// The version folders let go of but those kept (the installed one, the one running, the one before).
fn prune(app: App, keep: &[u64]) {
    for entry in std::fs::read_dir(app.folder()).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(code) = name.to_str().and_then(|n| n.parse::<u64>().ok()) else { continue };
        if !keep.contains(&code) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// How often the site's looked at (as the daemon's and the Android app's: hourly).
pub const LOOK_EVERY_S: u64 = 60 * 60;

/// How long nobody's touched the app before an automatic update restarts it.
pub const IDLE_S: u64 = 60;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_program_is_found_inside_it() {
        let dir = std::env::temp_dir().join(format!("baude-app-update-{}", std::process::id()));
        let macos = dir.join("Baude GTK.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join(App::Gtk.exe()), b"").unwrap();
        assert_eq!(App::Gtk.program_in(&dir), Some(macos.join(App::Gtk.exe())));
        assert_eq!(App::Gpui.program_in(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A feed's package downloaded, checked, put in place and offered (BAUDE_APPS_FEED and BAUDE_APPS_DIR set: run by
    /// hand against a local feed).
    #[test]
    #[ignore]
    fn a_feeds_package_is_installed_and_offered() {
        let found = look(App::Gtk);
        assert!(matches!(found, Found::Ready { .. }), "{found:?}");
        assert!(installed(App::Gtk).is_some());
        // (looked at again: nothing more downloaded, the installed one offered still)
        assert!(matches!(look(App::Gtk), Found::Ready { .. }));
    }
}
