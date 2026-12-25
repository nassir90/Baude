//! The desktop apps updated from the Baude site, as the daemon updates itself (daemon-core release.rs) and the
//! Android app does: the site's baude-apps.json lists a package per app ("gpui") and target, with its
//! versionCode, versionName, file, size and sha256 (baude_sitefeed). One newer than the installed copy is downloaded,
//! checked and unpacked into the apps folder (<data>/baude/apps/<app>/<version code>, the one running and the one
//! before kept),
//! and the app restarts onto it: Update at the sidebar's foot, or by itself once idle with Settings → Auto update on
//! (owner, 2026-12-13: "Baude should automatically pull the baude-daemon, baude-gtk, baude-gpui… and restart my
//! processes"; no local builds). A release's build run from anywhere is weighed by its version; a checkout's build only
//! by whether its commit has the release in it: one built from the latest main is never offered an update
//! (BaudeInternal#701).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FEED: &str = "https://mpts.ie/apps/baude/baude-apps.json";

/// Which desktop app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Gpui,
}

impl App {
    /// Its name in the feed and the apps folder.
    pub fn key(self) -> &'static str {
        match self {
            App::Gpui => "gpui",
        }
    }

    /// Its program's file name.
    fn exe(self) -> String {
        let name = match self {
            App::Gpui => "frontend-gpui",
        };
        format!("{name}{}", std::env::consts::EXE_SUFFIX)
    }

    /// Its macOS bundle's name (package.sh's product).
    fn bundle(self) -> &'static str {
        match self {
            App::Gpui => "Baude GPUI.app",
        }
    }

    /// Where it's installed: <data>/baude/apps/<key> (BAUDE_APPS_DIR instead: a test's).
    pub fn folder(self) -> PathBuf {
        if let Some(dir) = std::env::var_os("BAUDE_APPS_DIR").filter(|d| !d.is_empty()) {
            return PathBuf::from(dir).join(self.key());
        }
        crate::folders::data().join("baude/apps").join(self.key())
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
    /// What the feed said of it as it was put in place (BaudeInternal#701): its release's commit, the package's
    /// checksum (checked) and size, when its release was published, its page, what's new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// The suite's apps its package holds (Baude, Record, Emission, Multiplex), as found when it was put in place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
}

/// The suite's apps: each one's name, and what app_list::suite_bin finds its program by.
const SUITE: [(&str, &str); 4] = [("Baude", "baude"), ("Record", "record"), ("Emission", "emission"), ("Multiplex", "multiplex")];

/// The suite's apps a package's programs' folder holds, by name (Baude, Record, Emission, Multiplex).
pub fn suite_apps(dir: &Path, _app: App) -> Vec<String> {
    SUITE
        .into_iter()
        .filter(|(_, name)| crate::app_list::suite_bin(dir, name).is_some())
        .map(|(shown, _)| shown.to_owned())
        .collect()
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
    crate::restart::program_path().map_or(0, |p| code_of(app, &p))
}

/// The version a program is of, by its folder in the apps folder (0: none of them).
pub(crate) fn code_of(app: App, program: &Path) -> u64 {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    code_in(&real(&app.folder()), &real(program))
}

/// Whether a version's program is there.
pub(crate) fn has(app: App, code: u64) -> bool {
    app.program_in(&version_folder(app, code)).is_some()
}

/// The version named the installed one (written whole, then renamed over the last).
pub(crate) fn write_installed(app: App, now: &Installed) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(now)?;
    crate::files::write_atomic(&installed_file(app), &bytes).map_err(std::io::Error::other)
}

/// No version named the installed one.
pub(crate) fn forget_installed(app: App) -> std::io::Result<()> {
    std::fs::remove_file(installed_file(app))
}

fn code_in(folder: &Path, exe: &Path) -> u64 {
    let Ok(rest) = exe.strip_prefix(folder) else { return 0 };
    rest.components()
        .next()
        .and_then(|c| c.as_os_str().to_str()?.parse().ok())
        .unwrap_or(0)
}

/// A manual restart can offer a newer installed suite. Never switch a checkout
/// or standalone build, and use the same release comparison as the updater.
pub fn suite_restart(name: &str) -> Option<Ready> {
    let app = this_app();
    restart_candidate(app, name, running_code(app), crate::prefs::updates_allowed(), || build_info(app).this())
}

fn restart_candidate(app: App, name: &str, running: u64, enabled: bool, build: impl FnOnce() -> This) -> Option<Ready> {
    if !enabled || running == 0 {
        return None;
    }
    let Found::Ready(mut ready) = installed_offer(app, &build(), &installed(app)?) else {
        return None;
    };
    ready.program = suite_program(&ready.program, name)?;
    Some(ready)
}

fn suite_program(program: &Path, name: &str) -> Option<PathBuf> {
    let candidate = crate::app_list::suite_bin(program.parent()?, name)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if candidate.metadata().ok()?.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    Some(candidate)
}

/// Where the build this process runs came from (BaudeInternal#701).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildSource {
    /// A version of the site's: run from the apps folder, or a release's build run from anywhere (BAUDE_RELEASE).
    Packaged { code: u64, name: String },
    /// Built in a checkout (cargo build, its target/): its folder, and whether it had uncommitted changes as it was.
    Checkout { top: PathBuf, dirty: bool },
    /// Neither said (a build from somewhere unknown).
    Unknown,
}

/// What this process runs, as it was built (embedded as it was: client-core's build.rs), never what a checkout's at
/// now: its source, its commit, when that was made (seconds), and its program's path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildInfo {
    pub source: BuildSource,
    pub commit: Option<String>,
    pub built_at: Option<i64>,
    pub program: Option<PathBuf>,
}

/// A commit as it's shown: its first 7.
fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

impl BuildInfo {
    /// Its commit as it's shown (7 characters).
    pub fn short_commit(&self) -> Option<&str> {
        self.commit.as_deref().map(short)
    }

    /// What it is, in a few words: "0.1.56 (ecabc44)", "Local build 4e07238", "Local build 4e07238 (uncommitted
    /// changes)"; "Version unknown" if nothing says.
    pub fn label(&self) -> String {
        let commit = self.short_commit();
        match (&self.source, commit) {
            (BuildSource::Packaged { name, .. }, Some(c)) => crate::copy::say(
                "updates.build_release",
                &[("version", name.as_str().into()), ("commit", c.into())],
            ),
            (BuildSource::Packaged { name, .. }, None) => name.clone(),
            (BuildSource::Checkout { dirty, .. }, Some(c)) => crate::copy::say(
                if *dirty { "updates.build_local_dirty" } else { "updates.build_local" },
                &[("commit", c.into())],
            ),
            (_, Some(c)) => c.to_owned(),
            (_, None) => crate::copy::say("updates.version_unknown", &[]),
        }
    }

    /// Whether it's a checkout's own build (updated by Restart on binary change, never by the site's packages).
    pub fn is_checkout(&self) -> bool {
        matches!(self.source, BuildSource::Checkout { .. })
    }

    fn this(&self) -> This {
        match (&self.source, &self.commit) {
            (BuildSource::Packaged { code, .. }, commit) => This::Code(*code, commit.clone()),
            (BuildSource::Checkout { top, .. }, Some(commit)) => This::Checkout { commit: commit.clone(), top: top.clone() },
            _ => This::Code(0, None),
        }
    }
}

impl BuildInfo {
    /// Identify the outgoing binary even when a rebuild has already replaced it on disk.
    pub fn restart_version(&self) -> Option<String> {
        match self.source {
            BuildSource::Packaged { code, .. } => Some(format!("release-{code}")),
            BuildSource::Checkout { .. } => self.commit.clone(),
            BuildSource::Unknown => None,
        }
    }

    /// Compare the two running builds, never the checkout's current HEAD. Called off the UI thread.
    pub fn restarted_notice(&self, app: &str, previous: &str) -> Option<String> {
        match &self.source {
            BuildSource::Packaged { code, .. } => {
                let old = previous.strip_prefix("release-")?.parse::<u64>().ok()?;
                if old >= *code {
                    return None;
                }
            }
            BuildSource::Checkout { top, .. } => {
                let now = self.commit.as_deref()?;
                if previous == now || !matches!(previous.len(), 40 | 64) || !previous.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                let ancestor = |a, b| git_in(top, &["merge-base", "--is-ancestor", a, b]).is_some_and(|o| o.status.success());
                if ancestor(now, previous) {
                    return None;
                }
                if ancestor(previous, now) && let Some(n) = commit_count(top, previous, now).filter(|n| *n > 0) {
                    return Some(crate::copy::say("updates.updated_commits", &[("app", app.into()), ("n", n.into())]));
                }
            }
            BuildSource::Unknown => return None,
        }
        Some(crate::copy::say("updates.updated", &[("app", app.into())]))
    }
}

/// A release's name (0.1.N) from its version code (1000 + N).
pub(crate) fn release_name(code: u64) -> String {
    format!("0.1.{}", code.saturating_sub(1000))
}

/// This app's build (build_info): fixed till it restarts, so asked once, off the window's thread where one can.
pub fn running_build() -> &'static BuildInfo {
    static BUILD: std::sync::OnceLock<BuildInfo> = std::sync::OnceLock::new();
    BUILD.get_or_init(|| build_info(this_app()))
}

/// The build this process runs (as it was embedded in it): the apps folder's version it runs, else the release it was
/// built as, else the checkout it was built in.
pub fn build_info(app: App) -> BuildInfo {
    let embedded = |v: Option<&'static str>| v.map(str::trim).filter(|v| !v.is_empty());
    let commit = embedded(option_env!("BAUDE_BUILT_COMMIT")).map(str::to_ascii_lowercase);
    let built_at = embedded(option_env!("BAUDE_BUILT_AT")).and_then(|a| a.parse().ok());
    let release = embedded(option_env!("BAUDE_BUILT_RELEASE")).or(embedded(option_env!("BAUDE_RELEASE")));
    let code = running_code(app);
    let source = if code > 0 {
        let name = installed(app)
            .filter(|i| i.version_code == code)
            .map(|i| i.version_name)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| release_name(code));
        BuildSource::Packaged { code, name }
    } else if let Some((release, code)) = release.and_then(|r| release_code(r).map(|c| (r, c))) {
        BuildSource::Packaged { code, name: release.to_owned() }
    } else if let Some(top) = embedded(option_env!("BAUDE_BUILT_CHECKOUT")) {
        BuildSource::Checkout { top: PathBuf::from(top), dirty: option_env!("BAUDE_BUILT_DIRTY") == Some("1") }
    } else {
        BuildSource::Unknown
    };
    BuildInfo { source, commit, built_at, program: crate::restart::program_path() }
}

/// The app this process is: GPUI's, the one desktop app.
pub fn this_app() -> App {
    App::Gpui
}

/// Whether Settings → Auto update may restart this app onto the site's packages by itself: only a site package's
/// build (a checkout's own build follows its checkout, by Restart on binary change: never moved off it unasked).
pub fn can_auto_update(app: App) -> bool {
    crate::prefs::updates_allowed() && matches!(build_info(app).source, BuildSource::Packaged { .. })
}

/// What this process is, as an update's weighed against it (BaudeInternal#701).
#[derive(Clone, Debug, PartialEq, Eq)]
enum This {
    /// A version of the site's (0: from nowhere known, anything's newer), and its commit if it's known.
    Code(u64, Option<String>),
    /// Built in a checkout (cargo build, its target/): its commit, and the checkout's folder.
    Checkout { commit: String, top: PathBuf },
}

/// A release's version code (0.1.N: 1000 + N, as the site's feed has it: site/build_shots.ts); a -dev build's none.
fn release_code(release: &str) -> Option<u64> {
    release.strip_prefix("0.1.")?.parse::<u64>().ok().map(|n| 1000 + n)
}

/// How a version weighs against this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Weighed {
    /// Newer: offered.
    Newer,
    /// The same, older, or not known: not offered.
    Not,
    /// A checkout's build that has the release in it, and more: ahead of it.
    Ahead,
}

/// How a version (its code, name and commit, if the feed says) weighs against this: a site build's by code (the
/// same commit never newer, whatever its code); a checkout's by whether its commit has the release in it (the
/// release's own commit: the same, at once, without git); not known (no git, the tag not to be had): not offered, a
/// checkout's own build never pressed to be replaced on a guess.
fn weigh(
    this: &This,
    code: u64,
    name: &str,
    commit: Option<&str>,
    has: impl Fn(&Path, &str, &str, Option<&str>) -> Option<bool>,
) -> Weighed {
    match this {
        This::Code(running, mine) => {
            let same = matches!((mine.as_deref(), commit), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
            if code > *running && !same { Weighed::Newer } else { Weighed::Not }
        }
        This::Checkout { commit: mine, top } => {
            if commit.is_some_and(|c| c.eq_ignore_ascii_case(mine)) {
                return Weighed::Not;
            }
            match has(top, mine, name, commit) {
                Some(false) => Weighed::Newer,
                Some(true) => Weighed::Ahead,
                None => Weighed::Not,
            }
        }
    }
}

pub(crate) fn git_in(top: &Path, args: &[&str]) -> Option<std::process::Output> {
    std::process::Command::new("git").arg("-C").arg(top).args(args).output().ok()
}

/// A release's commit in the checkout at top: the one the feed says, if the checkout has it, else its tag's
/// (rust-v<name>), fetched from its origin if it's not there yet; None if it can't be had.
fn release_commit(top: &Path, name: &str, commit: Option<&str>) -> Option<String> {
    let has = |c: &str| git_in(top, &["cat-file", "-e", &format!("{c}^{{commit}}")]).is_some_and(|o| o.status.success());
    if let Some(c) = commit.filter(|c| has(c)) {
        return Some(c.to_owned());
    }
    let tag = format!("refs/tags/rust-v{name}");
    let tagged = || {
        let out = git_in(top, &["rev-parse", "-q", "--verify", &format!("{tag}^{{commit}}")])?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    match tagged() {
        Some(found) => Some(found),
        None => {
            git_in(top, &["fetch", "-q", "--no-tags", "origin", &format!("{tag}:{tag}")])?;
            tagged()
        }
    }
}

/// Whether the checkout at top's commit has release name's commit in it (it, or an ancestor of it); None if it can't
/// be told.
fn release_in(top: &Path, commit: &str, name: &str, release: Option<&str>) -> Option<bool> {
    static TOLD: std::sync::Mutex<std::collections::BTreeMap<(String, String), bool>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let key = (commit.to_owned(), name.to_owned());
    if let Some(told) = TOLD.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Some(*told);
    }
    let release = release_commit(top, name, release)?;
    let told = match git_in(top, &["merge-base", "--is-ancestor", &release, commit])?.status.code() {
        Some(0) => true,
        Some(1) => false,
        _ => return None,
    };
    TOLD.lock().unwrap_or_else(|e| e.into_inner()).insert(key, told);
    Some(told)
}

/// How many commits release name has that the checkout's commit hasn't (git rev-list --count), if it can be told.
fn commits_behind(top: &Path, commit: &str, name: &str, release: Option<&str>) -> Option<u32> {
    let release = release_commit(top, name, release)?;
    commit_count(top, commit, &release)
}

fn commit_count(top: &Path, commit: &str, release: &str) -> Option<u32> {
    let out = git_in(top, &["rev-list", "--count", &format!("{commit}..{release}")])?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().parse().ok()).flatten()
}

/// A newer version installed, to restart onto: what an Update button and its confirmation say of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    /// Its program, to restart onto.
    pub program: PathBuf,
    /// Its version's name (0.1.N) and code.
    pub name: String,
    pub code: u64,
    /// What the feed said of it (none from an older feed): its release's commit, its checksum (checked as it was
    /// downloaded) and size, when it was published, its page, what's new.
    pub commit: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    pub published_at: Option<String>,
    pub release_url: Option<String>,
    pub notes: Option<String>,
    /// For a checkout's build: how many commits the release has that it hasn't, if git can tell.
    pub commits_ahead: Option<u32>,
    /// It moves this app off a checkout's own build onto the site's package (say so before restarting).
    pub switches_from_checkout: bool,
    /// The suite's apps it brings (Baude, Record, Emission, Multiplex): suite_apps of its package.
    pub apps: Vec<String>,
}

impl Ready {
    /// What the Update's confirmation says it brings: "Includes Baude, Record, Emission, Multiplex".
    pub fn apps_said(&self) -> Option<String> {
        (!self.apps.is_empty()).then(|| crate::copy::say("update_bar.suite_apps", &[("apps", self.apps.join(", ").into())]))
    }
}

impl Ready {
    /// What it's called as it's offered: "0.1.56 (ecabc44)", or its name.
    pub fn label(&self) -> String {
        match self.commit.as_deref() {
            Some(c) => crate::copy::say("updates.build_release", &[("version", self.name.as_str().into()), ("commit", short(c).into())]),
            None => self.name.clone(),
        }
    }

    /// A ready one to show (a scene's, a preview's): nothing downloaded.
    pub fn preview(program: PathBuf, name: &str, code: u64) -> Self {
        Self { program, name: name.to_owned(), code, ..Self::default() }
    }
}

/// What a look at the site found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing newer than what runs.
    UpToDate,
    /// A checkout's build with the site's newest release in it, and more: nothing to update to.
    AheadOfRelease { release_name: String },
    /// A newer version installed, to restart onto.
    Ready(Ready),
    /// A newer version that couldn't be had: why (said plainly).
    Failed(String),
}

impl Found {
    /// The ready version, if there's one.
    pub fn ready(&self) -> Option<&Ready> {
        match self {
            Found::Ready(r) => Some(r),
            _ => None,
        }
    }
}

/// What Settings says of updates as things stand: "Up to date · 0.1.56 (ecabc44)", "Local build 4e07238 · ahead of
/// release 0.1.56", "Update to 0.1.57", or why one couldn't be had.
pub fn status_summary(app: App, found: &Found) -> String {
    let running = build_info(app).label();
    match found {
        Found::UpToDate => crate::copy::say("update_bar.up_to_date_as", &[("version", running.into())]),
        Found::AheadOfRelease { release_name } => crate::copy::say(
            "update_bar.ahead_of",
            &[("build", running.into()), ("version", release_name.as_str().into())],
        ),
        Found::Ready(r) => crate::copy::say("update_bar.update_to", &[("version", r.label().into())]),
        Found::Failed(why) => why.clone(),
    }
}

/// Downloads of each version that weren't what the feed says: a cut-off one tried again quietly, MISMATCHES times.
static MISMATCHED: std::sync::Mutex<std::collections::BTreeMap<u64, u32>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
const MISMATCHES: u32 = 3;

fn installed_offer(app: App, this: &This, i: &Installed) -> Found {
    let weighed = |i: &Installed| weigh(this, i.version_code, &i.version_name, i.commit.as_deref(), release_in);
    match app.program_in(&version_folder(app, i.version_code)) {
        Some(program) if weighed(i) == Weighed::Newer => Found::Ready(Ready {
            name: i.version_name.clone(),
            code: i.version_code,
            commit: i.commit.clone(),
            sha256: i.sha256.clone().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
            size: i.size,
            published_at: i.published_at.clone(),
            release_url: i.release_url.clone(),
            notes: i.notes.clone(),
            commits_ahead: match this {
                This::Checkout { commit, top } => commits_behind(top, commit, &i.version_name, i.commit.as_deref()),
                This::Code(..) => None,
            },
            switches_from_checkout: matches!(this, This::Checkout { .. }),
            apps: if i.apps.is_empty() {
                program.parent().map(|dir| suite_apps(dir, app)).unwrap_or_default()
            } else {
                i.apps.clone()
            },
            program,
        }),
        _ => Found::UpToDate,
    }
}

/// The site's feed looked at, and a newer package than the installed one downloaded, checked and put in place:
/// what this process can restart onto. Blocking (downloads, git): run off the main thread.
/// asked: someone asked for it, so one that didn't come up here is offered again.
pub fn look(app: App, asked: bool) -> Found {
    // (one look at a time, other Baudes' too: a second would take away the version a first is having checked. Gone on
    // without if there's no such file to be had: the look says what's wrong with the folder)
    let _ = std::fs::create_dir_all(app.folder());
    let turn = std::fs::File::create(app.folder().join("look.lock")).ok();
    let _ = turn.as_ref().map(std::fs::File::lock);
    let found = looked(app, asked);
    if let Found::Ready(ready) = &found
        && let Some(dir) = ready.program.parent()
    {
        // (one put in place in a run before this, or by another process)
        first_starts(dir, app, ready.code);
    }
    found
}

/// The programs of a version, in dir, checked by the system, all at once: Baude restarts onto one, and so does Record
/// (baude_children::checked). Each version once a run.
fn first_starts(dir: &Path, app: App, code: u64) {
    static CHECKED: std::sync::Mutex<Vec<(App, u64)>> = std::sync::Mutex::new(Vec::new());
    let mut checked = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
    if checked.contains(&(app, code)) {
        return;
    }
    std::thread::scope(|scope| {
        for program in SUITE.iter().filter_map(|(_, name)| crate::app_list::suite_bin(dir, name)) {
            scope.spawn(move || baude_children::checked(&program));
        }
    });
    checked.push((app, code));
}

fn looked(app: App, asked: bool) -> Found {
    let built = build_info(app);
    let running = running_code(app);
    let this = built.this();
    let ready = |i: &Installed| installed_offer(app, &this, i);
    let have = installed(app);
    // (what's installed, if it's newer: said whatever else this look finds, a failure to get a later one included)
    let as_is = |why: Option<String>| match (have.as_ref().map(ready), why) {
        (Some(found @ Found::Ready(_)), _) => found,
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
    match weigh(&this, package.code, &package.name, package.commit.as_deref(), release_in) {
        Weighed::Ahead => return Found::AheadOfRelease { release_name: package.name.clone() },
        Weighed::Not => return as_is(None),
        // (it was started here and didn't come up: not downloaded and gone for again by itself)
        Weighed::Newer if !asked && crate::app_start::failed(app, package.code) => {
            let on = match &built.source {
                BuildSource::Packaged { name, .. } => name.clone(),
                _ => built.label(),
            };
            return as_is(Some(crate::copy::say(
                "update_bar.why_crashed",
                &[("version", package.name.as_str().into()), ("running", on.into())],
            )));
        }
        Weighed::Newer if have.as_ref().is_some_and(|i| i.version_code >= package.code) => return as_is(None),
        Weighed::Newer => {}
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
    let Some(unpacked) = app.program_in(&fresh) else {
        baude_sitefeed::note(false);
        let _ = std::fs::remove_dir_all(&fresh);
        return as_is(Some(said("update_bar.why_unreadable")));
    };
    // (the suite's apps it holds, as they'll be in place: Baude's own always, its companions where they came)
    let apps = unpacked.parent().map(|dir| suite_apps(dir, app)).unwrap_or_default();
    // (before it's in place, and so before a restart can go for it)
    if let Some(dir) = unpacked.parent() {
        first_starts(dir, app, package.code);
    }
    // (put in place as a folder of its own, then named the installed one (written whole, then renamed over the last))
    let unwritable = || {
        baude_sitefeed::note(false);
        crate::copy::say("update_bar.why_unwritable", &[("folder", app.folder().display().to_string().into())])
    };
    let target = version_folder(app, package.code);
    let _ = std::fs::remove_dir_all(&target);
    if std::fs::rename(&fresh, &target).is_err() {
        return as_is(Some(unwritable()));
    }
    let now = Installed {
        version_code: package.code,
        version_name: package.name.clone(),
        commit: package.commit.clone(),
        sha256: Some(package.sha256.clone()),
        size: Some(package.size),
        published_at: package.published_at.clone(),
        release_url: package.release_url.clone(),
        notes: package.notes.clone(),
        apps,
    };
    if write_installed(app, &now).is_err() {
        return as_is(Some(unwritable()));
    }
    // (the commands in ~/.local/bin, and so the launchers in Applications, run the new version once it's been up
    // (app_start::confirm), and till then the one before, which prune keeps)
    prune(app, &[package.code, running, have.map_or(0, |i| i.version_code), crate::app_start::good(app).unwrap_or(0)]);
    ready(&now)
}

// ---- the update receipt: what a restart onto a new version went for, checked once it's started (BaudeInternal#701)

/// What a restart onto a new version went for, written just before it (pending-update.json in the app's folder).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Receipt {
    /// What ran before: its label.
    from: String,
    /// What it went for: its code, name, label and commit (if the feed said).
    to_code: u64,
    to_name: String,
    to_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_commit: Option<String>,
    /// How many commits it had that the build before hadn't, if it was told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commits: Option<u32>,
    /// When (seconds since 1970).
    at: i64,
}

fn receipt_file(app: App) -> PathBuf {
    app.folder().join("pending-update.json")
}

/// How long a receipt's good for: a restart that hasn't checked it by then isn't this one's.
const RECEIPT_GOOD_S: i64 = 24 * 60 * 60;

pub(crate) fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Written just before restarting onto a ready version (restart_onto's): what it went for, checked once the app's
/// started again (verify_after_restart).
pub fn record_update_intent(app: App, from: &BuildInfo, to: &Ready) -> std::io::Result<()> {
    let receipt = Receipt {
        from: from.label(),
        to_code: to.code,
        to_name: to.name.clone(),
        to_label: to.label(),
        to_commit: to.commit.clone(),
        commits: to.commits_ahead,
        at: now_s(),
    };
    std::fs::create_dir_all(app.folder())?;
    crate::files::write_atomic(&receipt_file(app), &serde_json::to_vec_pretty(&receipt).map_err(std::io::Error::other)?)
}

/// A restart that didn't go (restart_onto came back: its exec failed, or its windows couldn't be kept): its receipt
/// taken away, so a later start isn't told of a restart that never was.
pub fn forget_update_intent(app: App) {
    let _ = std::fs::remove_file(receipt_file(app));
}

/// How a restart onto a new version went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateOutcome {
    /// It runs what it went for: from what, to what, and how many commits that brought, if it was told.
    Succeeded { from: String, to: String, commits: Option<u32> },
    /// It runs something else: what it went for, and what runs.
    Mismatch { expected: String, actual: String },
}

impl UpdateOutcome {
    /// Its toast: "Updated Baude to 0.1.56 (ecabc44)", or "Restarted, but still running 0.1.52 instead of 0.1.56".
    pub fn said(&self) -> String {
        match self {
            UpdateOutcome::Succeeded { to, commits: Some(n), .. } => crate::copy::say(
                "update_bar.updated_commits",
                &[("version", to.as_str().into()), ("n", (*n).into())],
            ),
            UpdateOutcome::Succeeded { to, .. } => crate::copy::say("update_bar.updated", &[("version", to.as_str().into())]),
            UpdateOutcome::Mismatch { expected, actual } => crate::copy::say(
                "update_bar.mismatch",
                &[("expected", expected.as_str().into()), ("actual", actual.as_str().into())],
            ),
        }
    }

    /// Whether it's a warning (said louder).
    pub fn is_warning(&self) -> bool {
        matches!(self, UpdateOutcome::Mismatch { .. })
    }
}

/// A receipt weighed against what runs now.
fn outcome(receipt: &Receipt, now: &BuildInfo) -> UpdateOutcome {
    let by_code = matches!(now.source, BuildSource::Packaged { code, .. } if code == receipt.to_code);
    let by_commit = matches!((&receipt.to_commit, &now.commit), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
    if by_code || by_commit {
        UpdateOutcome::Succeeded { from: receipt.from.clone(), to: receipt.to_label.clone(), commits: receipt.commits }
    } else {
        UpdateOutcome::Mismatch { expected: receipt.to_label.clone(), actual: now.label() }
    }
}

/// At start: the receipt of the restart that started this, if there's one (taken away as it's read), weighed against
/// what runs: what to tell the person. None without one, or one too old to be this start's.
pub fn verify_after_restart(app: App) -> Option<UpdateOutcome> {
    let file = receipt_file(app);
    let bytes = std::fs::read(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    let receipt: Receipt = serde_json::from_slice(&bytes).ok()?;
    (now_s() - receipt.at <= RECEIPT_GOOD_S).then(|| outcome(&receipt, &build_info(app)))
}

/// The version folders let go of but those kept (the installed one, the one running, the one before), and any a
/// command in ~/.local/bin still runs (written by a build that doesn't move them: a checkout's): never a command left
/// running a folder that's gone.
fn prune(app: App, keep: &[u64]) {
    let folder = app.folder();
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let folder_real = real(&folder);
    let run: Vec<u64> = crate::app_list::commands_targets()
        .into_iter()
        .filter_map(|t| {
            let t = real(&t);
            let rest = t.strip_prefix(&folder_real).ok()?;
            rest.components().next()?.as_os_str().to_str()?.parse().ok()
        })
        .collect();
    let keep: Vec<u64> = keep.iter().copied().chain(run).collect();
    for entry in std::fs::read_dir(app.folder()).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(code) = name.to_str().and_then(|n| n.parse::<u64>().ok()) else { continue };
        if !keep.contains(&code) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// How often the site's looked at (as the daemon's).
pub const LOOK_EVERY_S: u64 = 5 * 60;

/// Is a look nobody asked for left for now (the last updates downloaded couldn't be used)?
pub fn resting() -> bool {
    baude_sitefeed::resting(std::time::Duration::from_secs(LOOK_EVERY_S))
}

/// How long nobody's touched the app before an automatic update restarts it.
pub const IDLE_S: u64 = 60;

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "ecabc44b3ab708dab0d18fb9fc73017c6b9080b9";
    const B: &str = "4e07238aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn a_site_build_is_offered_newer_releases_only() {
        let never = |_: &Path, _: &str, _: &str, _: Option<&str>| -> Option<bool> { panic!("a site build isn't weighed by git") };
        // (an older one's offered the newer; the current one, or a newer, isn't)
        assert_eq!(weigh(&This::Code(1051, None), 1052, "0.1.52", None, never), Weighed::Newer);
        assert_eq!(weigh(&This::Code(1052, None), 1052, "0.1.52", None, never), Weighed::Not);
        assert_eq!(weigh(&This::Code(1053, None), 1052, "0.1.52", None, never), Weighed::Not);
        // (a higher code on the very commit it runs: not newer)
        assert_eq!(weigh(&This::Code(1051, Some(A.into())), 1052, "0.1.52", Some(A), never), Weighed::Not);
        assert_eq!(weigh(&This::Code(1051, Some(A.into())), 1052, "0.1.52", Some(B), never), Weighed::Newer);
        assert_eq!(release_code("0.1.52"), Some(1052));
        assert_eq!(release_code("0.1.53-dev"), None);
        assert_eq!(release_name(1056), "0.1.56");
    }

    #[test]
    fn a_checkout_build_is_offered_a_release_only_if_its_commit_lacks_it() {
        let built = This::Checkout { commit: A.into(), top: PathBuf::from("/src/Baude") };
        let asked = |answer: Option<bool>| {
            move |top: &Path, commit: &str, n: &str, release: Option<&str>| {
                assert_eq!((top, commit, n, release), (Path::new("/src/Baude"), A, "0.1.52", Some(B)));
                answer
            }
        };
        // (the release's own commit: up to date, said without git)
        let never = |_: &Path, _: &str, _: &str, _: Option<&str>| -> Option<bool> { panic!("the same commit needs no git") };
        assert_eq!(weigh(&built, 1052, "0.1.52", Some(&A.to_uppercase()), never), Weighed::Not);
        // (built from a later main: the release is in it: ahead of it, never offered)
        assert_eq!(weigh(&built, 1052, "0.1.52", Some(B), asked(Some(true))), Weighed::Ahead);
        // (built from an older main: a release since is offered)
        assert_eq!(weigh(&built, 1052, "0.1.52", Some(B), asked(Some(false))), Weighed::Newer);
        // (can't be told (no git, no network): never offered on a guess)
        assert_eq!(weigh(&built, 1052, "0.1.52", Some(B), asked(None)), Weighed::Not);
    }

    fn packaged(code: u64, commit: Option<&str>) -> BuildInfo {
        BuildInfo {
            source: BuildSource::Packaged { code, name: release_name(code) },
            commit: commit.map(str::to_owned),
            built_at: None,
            program: None,
        }
    }

    #[test]
    fn a_build_says_what_it_is() {
        assert_eq!(packaged(1056, Some(A)).label(), "0.1.56 (ecabc44)");
        assert_eq!(packaged(1056, None).label(), "0.1.56");
        let local = |dirty| BuildInfo {
            source: BuildSource::Checkout { top: PathBuf::from("/src/Baude"), dirty },
            commit: Some(B.into()),
            built_at: Some(1),
            program: None,
        };
        assert_eq!(local(false).label(), "Local build 4e07238");
        assert!(local(true).label().starts_with("Local build 4e07238 ("));
        assert!(local(false).is_checkout() && !packaged(1056, None).is_checkout());
        assert_eq!(local(false).short_commit(), Some("4e07238"));
        let unknown = BuildInfo { source: BuildSource::Unknown, commit: None, built_at: None, program: None };
        assert_eq!(unknown.label(), crate::copy::say("updates.version_unknown", &[]));
        let ready = Ready { commit: Some(A.into()), ..Ready::preview(PathBuf::from("/x"), "0.1.56", 1056) };
        assert_eq!(ready.label(), "0.1.56 (ecabc44)");
    }

    #[test]
    fn a_restart_onto_an_update_is_checked_once_it_has_started() {
        let to = Ready { commit: Some(A.into()), commits_ahead: Some(3), ..Ready::preview(PathBuf::from("/x"), "0.1.56", 1056) };
        let receipt = Receipt {
            from: packaged(1052, Some(B)).label(),
            to_code: to.code,
            to_name: to.name.clone(),
            to_label: to.label(),
            to_commit: to.commit.clone(),
            commits: to.commits_ahead,
            at: now_s(),
        };
        // (it runs what it went for: by its code, or by its commit)
        let went = outcome(&receipt, &packaged(1056, None));
        assert_eq!(went, UpdateOutcome::Succeeded { from: "0.1.52 (4e07238)".into(), to: "0.1.56 (ecabc44)".into(), commits: Some(3) });
        assert!(!went.is_warning());
        assert!(went.said().contains("0.1.56 (ecabc44)"), "{}", went.said());
        let by_commit = BuildInfo { source: BuildSource::Unknown, commit: Some(A.into()), built_at: None, program: None };
        assert!(matches!(outcome(&receipt, &by_commit), UpdateOutcome::Succeeded { .. }));
        // (it came back as what ran before: said loudly)
        let stuck = outcome(&receipt, &packaged(1052, Some(B)));
        assert_eq!(stuck, UpdateOutcome::Mismatch { expected: "0.1.56 (ecabc44)".into(), actual: "0.1.52 (4e07238)".into() });
        assert!(stuck.is_warning());
        let said = stuck.said();
        assert!(said.contains("0.1.52 (4e07238)") && said.contains("0.1.56 (ecabc44)"), "{said}");
    }

    #[test]
    fn a_receipt_is_read_once_and_an_old_one_not_at_all() {
        let _one = crate::app_list::ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("baude-receipt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // SAFETY: (this test's own folder; no other test reads BAUDE_APPS_DIR)
        unsafe { std::env::set_var("BAUDE_APPS_DIR", &dir) };
        let to = Ready::preview(PathBuf::from("/x"), "0.1.56", 1056);
        record_update_intent(App::Gpui, &packaged(1052, None), &to).unwrap();
        assert!(verify_after_restart(App::Gpui).is_some());
        assert_eq!(verify_after_restart(App::Gpui), None, "taken away as it's read");
        let old = Receipt { from: "a".into(), to_code: 1, to_name: "b".into(), to_label: "b".into(), to_commit: None, commits: None, at: 0 };
        std::fs::write(receipt_file(App::Gpui), serde_json::to_vec(&old).unwrap()).unwrap();
        assert_eq!(verify_after_restart(App::Gpui), None);
        unsafe { std::env::remove_var("BAUDE_APPS_DIR") };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_restart_uses_only_the_named_install() {
        let _one = crate::app_list::ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let temp = tempfile::tempdir().unwrap();
        let prior = std::env::var_os("BAUDE_APPS_DIR");
        // SAFETY: serialized with the other install-directory tests.
        unsafe { std::env::set_var("BAUDE_APPS_DIR", temp.path()) };
        let app = App::Gpui;
        let build = || This::Code(1055, Some("abcdef".into()));
        let pick = |name| restart_candidate(app, name, 1055, true, build);
        for code in [1054, 1055, 1056, 1057] {
            let folder = version_folder(app, code);
            std::fs::create_dir_all(&folder).unwrap();
            let program = folder.join(app.exe());
            std::fs::write(&program, b"").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let install = |code: u64, commit: &str, checksum: Option<String>| {
            let item = Installed { version_code: code, commit: Some(commit.into()), sha256: checksum, ..Default::default() };
            std::fs::write(installed_file(app), serde_json::to_vec(&item).unwrap()).unwrap();
        };
        assert!(pick("baude").is_none());
        for (code, id) in [(1054, "fedcba"), (1055, "fedcba"), (1056, "abcdef")] {
            install(code, id, Some("a".repeat(64)));
            assert!(pick("baude").is_none());
        }
        install(1056, "fedcba", None);
        assert!(pick("baude").unwrap().sha256.is_none());
        // (Record offers what Baude does, its own program beside it: one that couldn't be checked too, to say so)
        assert!(pick("record").is_none());
        let record = version_folder(app, 1056).join(app.exe()).with_file_name(format!("record-gpui{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(version_folder(app, 1056).join(app.exe()), &record).unwrap();
        let offer = pick("record").unwrap();
        assert!(offer.sha256.is_none());
        assert_eq!(offer.program, record);
        std::fs::remove_file(record).unwrap();
        assert!(restart_candidate(app, "baude", 0, true, build).is_none());
        assert!(restart_candidate(app, "baude", 1055, false, build).is_none());
        install(1056, "fedcba", Some("a".repeat(64)));
        assert!(pick("record").is_none());
        let offer = pick("baude").unwrap();
        assert_eq!(offer.program, version_folder(app, 1056).join(app.exe()));
        drop(offer);
        assert!(!receipt_file(app).exists());
        assert!(suite_restart("baude").is_none()); // checkout test executable
        unsafe {
            match prior {
                Some(dir) => std::env::set_var("BAUDE_APPS_DIR", dir),
                None => std::env::remove_var("BAUDE_APPS_DIR"),
            }
        }
    }

    #[test]
    fn only_a_newer_installed_suite_with_record_can_take_over_a_restart() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let bin = root.join("1056/Baude GPUI.app/Contents/MacOS");
        std::fs::create_dir_all(&bin).unwrap();
        let app = bin.join(format!("frontend-gpui{}", std::env::consts::EXE_SUFFIX));
        let record = bin.join(format!("record-gpui{}", std::env::consts::EXE_SUFFIX));
        let resolve = || suite_program(&app, "record");
        assert!(resolve().is_none());
        std::fs::write(&record, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(resolve().is_none());
            std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(resolve(), Some(record.clone()));
        std::fs::copy(&record, &app).unwrap();
        assert_eq!(suite_program(&app, "baude"), Some(app));
        let running = This::Code(1055, Some("abcdef".into()));
        assert_eq!(weigh(&running, 1056, "next", Some("ABCDEF"), release_in), Weighed::Not);
        assert_eq!(weigh(&running, 1056, "next", Some("abcdef1"), release_in), Weighed::Newer);
    }

    #[test]
    fn a_packages_suite_apps_are_said_by_name() {
        let dir = std::env::temp_dir().join(format!("baude-suite-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let x = std::env::consts::EXE_SUFFIX;
        for name in ["frontend-gpui", "record-gpui", "emission-gpui"] {
            std::fs::write(dir.join(format!("{name}{x}")), b"").unwrap();
        }
        assert_eq!(suite_apps(&dir, App::Gpui), ["Baude", "Record", "Emission"]);
        let ready = Ready { apps: suite_apps(&dir, App::Gpui), ..Ready::preview(PathBuf::from("/x"), "0.1.61", 1061) };
        assert_eq!(ready.apps_said().as_deref(), Some("Includes Baude, Record, Emission"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_older_installed_json_still_reads() {
        let old: Installed = serde_json::from_str(r#"{"version_code": 1052, "version_name": "0.1.52"}"#).unwrap();
        assert_eq!((old.version_code, old.commit, old.sha256), (1052, None, None));
    }

    #[test]
    fn a_checkout_has_the_releases_cut_on_its_commit_and_before() {
        // (a checkout of its own: A tagged rust-v0.1.1, then B tagged rust-v0.1.2; no origin to fetch from)
        let top = std::env::temp_dir().join(format!("baude-release-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&top).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&top)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())?;
            Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        if git(&["init", "-q"]).is_none() {
            return; // (no git here)
        }
        git(&["commit", "-q", "--allow-empty", "-m", "A"]).unwrap();
        git(&["tag", "rust-v0.1.1"]).unwrap();
        let a = git(&["rev-parse", "HEAD"]).unwrap();
        git(&["commit", "-q", "--allow-empty", "-m", "B"]).unwrap();
        git(&["tag", "rust-v0.1.2"]).unwrap();
        let b = git(&["rev-parse", "HEAD"]).unwrap();
        let build = |commit: &str| BuildInfo {
            source: BuildSource::Checkout { top: top.clone(), dirty: false },
            commit: Some(commit.to_owned()),
            program: None,
            built_at: None,
        };
        let old = build(&a).restart_version().unwrap();
        assert_eq!(build(&b).restarted_notice("Record", &old).as_deref(), Some("Record updated: 1 new commit"));
        assert_eq!(build(&a).restarted_notice("Record", &old), None);
        assert_eq!(build(&a).restarted_notice("Record", &b), None);
        assert_eq!(build(&b).restarted_notice("Record", "--all"), None);
        let release = packaged(1052, None);
        assert_eq!(release.restarted_notice("Record", "release-1051").as_deref(), Some("Record updated"));
        assert_eq!(release.restarted_notice("Record", &release.restart_version().unwrap()), None);
        // (built from B, the latest: both releases in it; built from A: the later one isn't)
        assert_eq!(release_in(&top, &b, "0.1.2", None), Some(true));
        assert_eq!(release_in(&top, &b, "0.1.1", None), Some(true));
        assert_eq!(release_in(&top, &a, "0.1.2", None), Some(false));
        // (the feed's commit for it, where the checkout has it: used without the tag)
        assert_eq!(release_in(&top, &a, "0.1.9", Some(&b)), Some(false));
        assert_eq!(commits_behind(&top, &a, "0.1.2", None), Some(1));
        git(&["commit", "-q", "--allow-empty", "-m", "C"]).unwrap();
        let c = git(&["rev-parse", "HEAD"]).unwrap();
        assert_eq!(build(&c).restarted_notice("Record", &a).as_deref(), Some("Record updated: 2 new commits"));
        git(&["checkout", "-q", "--detach", &a]).unwrap();
        git(&["commit", "-q", "--allow-empty", "-m", "D"]).unwrap();
        let d = git(&["rev-parse", "HEAD"]).unwrap();
        assert_eq!(build(&d).restarted_notice("Record", &c).as_deref(), Some("Record updated"));
        // (a release not cut yet, nowhere to fetch it from: not known)
        assert_eq!(release_in(&top, &b, "0.1.3", None), None);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_bundle_program_is_found_inside_it() {
        let dir = std::env::temp_dir().join(format!("baude-app-update-{}", std::process::id()));
        let macos = dir.join("Baude GPUI.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        assert_eq!(App::Gpui.program_in(&dir), None);
        std::fs::write(macos.join(App::Gpui.exe()), b"").unwrap();
        assert_eq!(App::Gpui.program_in(&dir), Some(macos.join(App::Gpui.exe())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A feed's package downloaded, checked, put in place and offered (BAUDE_APPS_FEED and BAUDE_APPS_DIR set: run by
    /// hand against a local feed; built as an older release, BAUDE_RELEASE=0.1.0, as a checkout's build is offered
    /// only releases its commit lacks).
    #[test]
    #[ignore]
    fn a_feeds_package_is_installed_and_offered() {
        let found = look(App::Gpui, false);
        assert!(matches!(found, Found::Ready(_)), "{found:?}");
        assert!(installed(App::Gpui).is_some());
        // (looked at again: nothing more downloaded, the installed one offered still)
        assert!(matches!(look(App::Gpui, false), Found::Ready(_)));
    }
}
