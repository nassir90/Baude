//! The Rust daemon as this machine's host process, installed the way `baude_headless.py install` does it
//! (baudelib/bins.py): `baude-headless` in ~/.local/bin (BAUDE_BINS instead: a test's or rig's), the command ssh runs
//! on a host (`baude-headless connect`) and the one Baude's desktop app starts (baudelib/hosts.py start_here), now a
//! launcher of this binary. `baude-daemon uninstall` puts Python's launcher back, so a host can be switched to the
//! Rust daemon and back.
//!
//! What's installed is kept in install.json, beside the binary in the data folder (~/.local/share/baude/daemon):
//! - follows "checkout": the binary built in a Baude checkout (rust/target/release/baude-daemon). Updates are the
//!   checkout's: fetched and fast-forwarded (or only followed), built, restarted onto (selfupdate.rs).
//! - follows "site": a copy of a released binary in the data folder. Updates are the Baude site's, as the Android
//!   app's are: its baude-daemon.json's daemon for this target with a higher version code than install.json's,
//!   downloaded, checked (size, sha256), tried (`--version`, `serve`), put in place with the one it replaces kept,
//!   restarted onto (release.rs). ("release", what it was called when updates came from GitHub's releases, is taken
//!   as "site".)
//!
//! Subcommands only Python's baude-headless has (list, models, link, mesh, tools, mcp-relay…) go on to a checkout's
//! baude_headless.py from the launcher, when there's one. If the binary's gone (a `cargo clean`, a removed worktree,
//! a failed build), the launcher runs Python's baude-headless instead (the one install kept, else the checkout's
//! baude_headless.py), so `baude-headless connect` over ssh and the app's start of its host still work.

use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::state::{home, xdg};

/// The launcher's first lines: what marks it as this one's (Python's start "#!/bin/sh\nroot=").
const MARK: &str = "#!/bin/sh\n# baude-daemon:";
const NAME: &str = "baude-headless";

/// The release this binary is (the release workflow's BAUDE_RELEASE, 0.1.N), if it's one.
pub const RELEASE: Option<&str> = option_env!("BAUDE_RELEASE");
/// The commit this binary was built from (BAUDE_COMMIT at its build, else the checkout's HEAD then).
pub const COMMIT: Option<&str> = option_env!("BAUDE_COMMIT");
/// When that commit was made (seconds since the epoch; build.rs asks git at the build), if BAUDE_COMMIT was given.
pub const COMMIT_MADE: Option<&str> = option_env!("BAUDE_COMMIT_MADE");
/// The target triple it was built for: the release tarball's name has it.
pub const TARGET: &str = env!("BAUDE_TARGET");

/// Where the commands go: BAUDE_BINS, else ~/.local/bin.
pub fn bins() -> PathBuf {
    env::var_os("BAUDE_BINS")
        .filter(|b| !b.is_empty())
        .map_or_else(|| home().join(".local/bin"), PathBuf::from)
}

/// The daemon's own folder: a released binary, install.json, Python's launcher kept while this one's installed.
pub fn folder() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("baude/daemon")
}

/// install.json: how the daemon's installed here (what its updates follow, its binary, its checkout, the Python its
/// launcher had) and the version it is, with an update pending, the one before it, one rolled back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    #[serde(default)]
    pub follows: Option<String>,
    #[serde(default)]
    pub exe: Option<PathBuf>,
    #[serde(default)]
    pub checkout: Option<PathBuf>,
    #[serde(default)]
    pub python: Option<String>,
    /// (0: none said, so the feed's is taken)
    #[serde(default, deserialize_with = "crate::given::lenient")]
    pub version_code: u64,
    #[serde(default)]
    pub version_name: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    /// An update put in place, not yet kept (confirm): its version, whether it's been started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Pending>,
    /// The version an update replaced, to roll back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Version>,
    /// A version that was rolled back: never installed again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rolled_back: Option<u64>,
    /// What another version wrote here that this one doesn't read, passed through unread.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    #[serde(default)]
    pub version_code: Option<u64>,
    #[serde(default)]
    pub started: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Version {
    #[serde(default, deserialize_with = "crate::given::lenient")]
    pub version_code: u64,
    #[serde(default)]
    pub version_name: Option<String>,
}

/// install.json written.
pub(crate) fn write_info(info: &Installed) -> io::Result<()> {
    write_atomic(
        &folder().join("install.json"),
        serde_json::to_string_pretty(info).unwrap().as_bytes(),
        0o644,
    )
}

/// install.json, if the Rust daemon's installed here.
pub fn installed() -> Option<Installed> {
    crate::given::parse(&std::fs::read(folder().join("install.json")).ok()?)
}

/// A Baude checkout: the Rust suite and the schema it speaks (no Python file: those go).
fn is_checkout(dir: &Path) -> bool {
    dir.join("rust/Cargo.toml").is_file() && dir.join("schema").is_dir()
}

/// The Baude checkout this daemon's from, if there's one here: BAUDE_CHECKOUT, else install.json's, else the one it
/// was built in (a release built elsewhere has none).
pub fn checkout() -> Option<PathBuf> {
    if let Some(c) = env::var_os("BAUDE_CHECKOUT").filter(|c| !c.is_empty()) {
        return Some(PathBuf::from(c));
    }
    if let Some(c) = installed().and_then(|i| i.checkout) {
        return Some(c);
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let built = built.canonicalize().unwrap_or(built);
    is_checkout(&built).then_some(built)
}

/// Does install.json say updates come from the site (or "release", its old name)?
pub fn follows_site() -> bool {
    installed().is_some_and(|i| matches!(i.follows.as_deref(), Some("site" | "release")))
}

/// The checkout a binary was built in: <checkout>/rust/target/<profile>/baude-daemon (or a target dir inside it).
fn checkout_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .find(|d| is_checkout(d))
        .map(Path::to_path_buf)
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

/// The Python a launcher of Python's runs (its exec line's first word), if it's one of Python's.
fn named_python(text: &str) -> Option<String> {
    let line = text.lines().find_map(|l| l.strip_prefix("exec "))?;
    let first = shlex::split(line)?.into_iter().next()?;
    Some(first)
}

/// Where install keeps Python's launcher (for uninstall to put back, and for the launcher to fall back on).
fn kept_python() -> PathBuf {
    folder().join("baude-headless.python")
}

/// Where `install --force` keeps the baude-headless it wrote over (not Baude's), for uninstall to put back.
fn kept_replaced() -> PathBuf {
    folder().join("baude-headless.replaced")
}

fn launcher(exe: &Path, checkout: Option<&Path>) -> String {
    format!(
        "{MARK} this machine's host process, the Rust daemon.\n\
         exe={exe}\ncheckout={checkout}\nkept={kept}\n\
         if [ ! -x \"$exe\" ]; then\n  \
           echo \"baude-headless: $exe is missing: install the daemon again (rust/BUILDING.md)\" >&2\n  \
           exit 127\n\
         fi\n\
         exec \"$exe\" \"$@\"\n",
        exe = quote(exe),
        checkout = checkout.map_or_else(|| "''".to_owned(), quote),
        kept = quote(&kept_python()),
    )
}

fn write_atomic(path: &Path, text: &[u8], mode: u32) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.{}",
        path.file_name().unwrap().to_string_lossy(),
        std::process::id()
    ));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text)?;
        f.sync_all()?;
    }
    crate::platform::set_mode(&tmp, mode)?;
    fs::rename(&tmp, path)
}

/// A file copied into place (atomically: a running one's never written over in place).
pub(crate) fn put(from: &Path, to: &Path) -> io::Result<()> {
    let tmp = to.with_extension(format!("new{}", std::process::id()));
    fs::create_dir_all(to.parent().unwrap())?;
    fs::copy(from, &tmp)?;
    crate::platform::set_mode(&tmp, 0o755)?;
    fs::rename(&tmp, to)
}

/// `baude-daemon install [--follow checkout|site] [--version-code N] [--checkout DIR] [--force]`: what it did, said
/// line by line. --version-code: the site's version code of this binary (what the feed that listed it said), for
/// updates to compare with; without it, following the site, the one install.json had for it, else 0 (the feed's
/// taken at the first look).
pub fn install(args: &[String]) -> io::Result<String> {
    #[cfg(not(unix))]
    {
        let _ = args;
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "baude-daemon install isn't on Windows yet",
        ));
    }
    #[cfg(unix)]
    install_unix(args)
}

#[cfg(unix)]
fn install_unix(args: &[String]) -> io::Result<String> {
    let (mut follow, mut given, mut force, mut code) = (None, None, false, None);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--follow" => follow = rest.next().cloned(),
            "--version-code" => {
                code = Some(
                    rest.next()
                        .and_then(|c| c.parse::<u64>().ok())
                        .ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "--version-code needs a number",
                            )
                        })?,
                )
            }
            "--checkout" => given = rest.next().map(PathBuf::from),
            "--force" => force = true,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unrecognized argument: {a}"),
                ));
            }
        }
    }
    let exe = env::current_exe()?.canonicalize()?;
    let built_in = checkout_of(&exe);
    let follow: String = match follow.as_deref() {
        Some("checkout") => "checkout".into(),
        Some("site") | Some("release") => "site".into(),
        None => {
            if built_in.is_some() {
                "checkout".into()
            } else {
                "site".into()
            }
        }
        Some(other) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("--follow {other}: checkout or site"),
            ));
        }
    };
    let checkout = match given {
        Some(c) => {
            let c = c.canonicalize()?;
            // (following the site, the checkout only gives Bot tasks' Python SDK, sdk/python: one without rust/
            // does; following the checkout, it's built from, so it needs rust/)
            let usable = if follow == "site" {
                c.join("sdk/python").is_dir() || c.join("baude_headless.py").is_file()
            } else {
                is_checkout(&c)
            };
            if !usable {
                return Err(io::Error::other(format!(
                    "{} isn't a Baude checkout",
                    c.display()
                )));
            }
            Some(c)
        }
        None => built_in.clone().or_else(checkout),
    };
    if follow == "checkout" && built_in.is_none() {
        return Err(io::Error::other(format!(
            "{} wasn't built in a Baude checkout: build it there (cargo build --release -p baude-daemon), or \
             install with --follow site",
            exe.display()
        )));
    }
    let mut said = vec![];
    let dir = folder();
    // (the version installed: --version-code's, else (installing the copy already there) the one install.json says)
    let (mut version_code, mut version_name) = (
        code,
        COMMIT.map(|c| c[..8.min(c.len())].to_owned()),
    );
    let exe = if follow == "site" {
        let to = dir.join("baude-daemon");
        if exe != to {
            put(&exe, &to)?;
            said.push(format!("copied {} to {}", exe.display(), to.display()));
            // (local models' chats run in pi-claude, found beside the daemon (models::pi_exe): a link to the daemon,
            // which runs as pi-claude when started by that name, so updating the daemon updates it too)
            let pi = dir.join("pi-claude");
            let _ = fs::remove_file(&pi);
            #[cfg(unix)]
            std::os::unix::fs::symlink("baude-daemon", &pi)?;
            said.push(format!("linked {} to baude-daemon", pi.display()));
        } else if let Some(i) = installed().filter(|_| code.is_none()) {
            version_code = Some(i.version_code);
            version_name = i.version_name;
        }
        to
    } else {
        exe
    };
    let path = bins().join(NAME);
    let before = fs::read_to_string(&path).ok();
    let python = match before.as_deref() {
        Some(t) if t.starts_with(MARK) => {
            installed().and_then(|i| i.python)
        }
        Some(t) if t.starts_with("#!/bin/sh\nroot=") => {
            // (Python's: kept, for uninstall to put back)
            write_atomic(&kept_python(), t.as_bytes(), 0o755)?;
            said.push(format!(
                "kept Python's {} as {}",
                path.display(),
                kept_python().display()
            ));
            named_python(t)
        }
        Some(_) if !force => {
            return Err(io::Error::other(format!(
                "left {}: Baude didn't write it (--force writes over it)",
                path.display()
            )));
        }
        Some(t) => {
            // (written over: kept, for uninstall to put back)
            write_atomic(&kept_replaced(), t.as_bytes(), 0o755)?;
            said.push(format!(
                "kept the {} it wrote over as {}",
                path.display(),
                kept_replaced().display()
            ));
            None
        }
        _ => None,
    }
    .unwrap_or_else(|| "python3".into());
    write_atomic(
        &path,
        launcher(&exe, checkout.as_deref()).as_bytes(),
        0o755,
    )?;
    said.push(format!(
        "installed {}: the Rust daemon, {}",
        path.display(),
        exe.display()
    ));
    let info = Installed {
        follows: Some(follow.to_owned()),
        exe: Some(exe.clone()),
        checkout: checkout.clone(),
        python: Some(python.clone()),
        version_code: version_code.unwrap_or(0),
        version_name,
        target: Some(TARGET.to_owned()),
        ..Default::default()
    };
    write_info(&info)?;
    said.push(format!(
        "updates follow the {}{}",
        follow,
        if follow == "checkout" {
            format!(" ({})", checkout.as_ref().unwrap().display())
        } else {
            String::new()
        }
    ));
    said.push("a host process running now goes on till it's quit: `baude-headless quit`, and the next start is this one's".into());
    Ok(said.join("\n"))
}

/// `baude-daemon uninstall`: Python's launcher put back (the one install kept, else `baude_headless.py install` in
/// the checkout), install.json gone. The released binary is left in the data folder.
pub fn uninstall() -> io::Result<String> {
    #[cfg(not(unix))]
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "baude-daemon uninstall isn't on Windows yet",
        ));
    }
    #[cfg(unix)]
    uninstall_unix()
}

#[cfg(unix)]
fn uninstall_unix() -> io::Result<String> {
    let path = bins().join(NAME);
    let mut said = vec![];
    match fs::read_to_string(&path) {
        Ok(t) if !t.starts_with(MARK) => {
            return Err(io::Error::other(format!(
                "left {}: it isn't the Rust daemon's launcher",
                path.display()
            )));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let dir = folder();
    let checkout = checkout();
    if let Ok(t) = fs::read_to_string(kept_python()) {
        write_atomic(&path, t.as_bytes(), 0o755)?;
        fs::remove_file(kept_python())?;
        said.push(format!("put Python's {} back", path.display()));
        if kept_replaced().exists() {
            said.push(format!(
                "left {}: the {} install --force wrote over, if you want it back",
                kept_replaced().display(),
                path.display()
            ));
        }
    } else if let Ok(t) = fs::read_to_string(kept_replaced()) {
        write_atomic(&path, t.as_bytes(), 0o755)?;
        fs::remove_file(kept_replaced())?;
        said.push(format!(
            "put back the {} install --force wrote over",
            path.display()
        ));
    } else if let Some(c) = &checkout {
        let _ = fs::remove_file(&path);
        let python = installed().and_then(|i| i.python).unwrap_or_else(|| "python3".into());
        let ok = std::process::Command::new(&python)
            .arg(c.join("baude_headless.py"))
            .arg("install")
            .status()?
            .success();
        said.push(format!(
            "{} {}: {python} baude_headless.py install",
            if ok { "wrote" } else { "couldn't write" },
            path.display()
        ));
    } else {
        let _ = fs::remove_file(&path);
        said.push(format!(
            "removed {} (no Python launcher to put back: run baude_headless.py install)",
            path.display()
        ));
    }
    let _ = fs::remove_file(dir.join("install.json"));
    said.push("a host process running now goes on till it's quit: `baude-headless quit`".into());
    Ok(said.join("\n"))
}

#[cfg(test)]
mod installed_tests {
    use super::*;

    /// install.json as hosts have written it reads as Installed and is written back as it was.
    #[test]
    fn install_json_reads_and_writes_back_as_it_was() {
        let written = serde_json::json!({
            "follows": "site", "exe": "/x/baude-daemon", "checkout": "/x/Baude", "python": "/usr/bin/python3",
            "version_code": 1054, "version_name": "dff24f3a", "target": "aarch64-apple-darwin",
            "previous": {"version_code": 1045, "version_name": "5b52bd97"},
            "pending": {"version_code": 1054, "started": false}, "rolled_back": 1050, "older": [1, 2]
        });
        let info: Installed = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(info.version_code, 1054);
        assert_eq!(info.pending.as_ref().and_then(|p| p.version_code), Some(1054));
        assert_eq!(serde_json::to_value(&info).unwrap(), written);
        // (this machine's own, if it has one)
        if let Some(home) = std::env::var_os("HOME")
            && let Ok(text) = std::fs::read(Path::new(&home).join(".local/share/baude/daemon/install.json"))
        {
            let kept: Value = serde_json::from_slice(&text).unwrap();
            let info: Installed = crate::given::parse(&text).unwrap();
            assert_eq!(serde_json::to_value(&info).unwrap(), kept);
        }
    }
}
