//! What the Baude site offers to download, the way the Android app updates itself: a feed (JSON) listing packages,
//! each with its target, versionCode, versionName, file (beside the feed, or an absolute URL), size and sha256. The daemon updates itself
//! from baude-daemon.json (daemon-core release.rs) and the desktop apps from baude-apps.json (client-core
//! app_update.rs), each downloaded, checked to be the size and sha256 the feed says, and unpacked the same way here.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde_json::Value;

/// The target triple this was built for: the one a feed's package is picked by.
pub const TARGET: &str = env!("BAUDE_TARGET");

/// A package a feed offers: its version code and name, its address, size and SHA-256 (hex, lower case).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub code: u64,
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    /// The commit its release was cut on (40 hex), where the feed says (BaudeInternal#701; older feeds don't).
    pub commit: Option<String>,
    /// When its release was published (ISO 8601), its page, and what's new in it, where the feed says.
    pub published_at: Option<String>,
    pub release_url: Option<String>,
    pub notes: Option<String>,
}

/// An agent for a feed and its packages: 5 minutes for the whole of a download.
pub fn agent(user_agent: &str) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent(user_agent)
        .build()
        .new_agent()
}

/// The feed at address, read (never a cached copy).
pub fn read(agent: &ureq::Agent, address: &str) -> Option<Value> {
    agent.get(address).header("Cache-Control", "no-cache").call().ok()?.body_mut().read_json().ok()
}

/// The newest package of feed's list (under key) that wanted takes, its file's address resolved against the feed's.
/// A feed's text field, if it says one (trimmed, not empty).
fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

pub fn newest(feed: &Value, address: &str, key: &str, wanted: impl Fn(&Value) -> bool) -> Option<Package> {
    let base = url::Url::parse(address).ok()?;
    feed[key]
        .as_array()?
        .iter()
        .filter(|p| p["target"] == TARGET && wanted(p))
        .filter_map(|p| {
            let sha256 = p["sha256"].as_str()?.to_ascii_lowercase();
            (sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
            Some(Package {
                code: p["versionCode"].as_u64()?,
                name: p["versionName"].as_str().unwrap_or_default().to_owned(),
                url: base.join(p["file"].as_str()?).ok()?.to_string(),
                size: p["size"].as_u64()?,
                sha256,
                commit: p["commit"]
                    .as_str()
                    .map(str::to_ascii_lowercase)
                    .filter(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit())),
                published_at: text(&p["publishedAt"]),
                release_url: text(&p["releaseUrl"]).filter(|u| u.starts_with("https://")),
                notes: text(&p["notes"]),
            })
        })
        .max_by_key(|p| p.code)
}

pub fn sha256_of(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        context.update(&buf[..n]);
    }
    Ok(hex::encode(context.finish()))
}

/// What became of a package downloaded into a folder.
#[derive(Debug, PartialEq, Eq)]
pub enum Got {
    /// Downloaded, the size and sha256 the feed says, and unpacked into the folder.
    Unpacked,
    /// Not the size or sha256 the feed says (a download cut short reads as one too).
    Mismatched,
    /// Its archive wouldn't unpack.
    Unreadable,
    /// Couldn't be downloaded now.
    NotNow,
}

/// Updates this process downloaded and couldn't use, in a row, and when the last was.
static FAILED: Mutex<Option<(u32, Instant)>> = Mutex::new(None);

/// A package downloaded was put to use, or wasn't (download notes its own; what's done with it after, whoever asked).
pub fn note(used: bool) {
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    *failed = (!used).then(|| (failed.map_or(1, |(n, _)| n + 1), Instant::now()));
}

/// Is an automatic look, one every `every`, better left for now? A download that fails starts over, a hundred MB or
/// more: after two in a row the next is three looks away, after more twelve. (Never for one a person asked for.)
pub fn resting(every: Duration) -> bool {
    let failed = *FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.is_some_and(|(n, at)| at.elapsed() < rest(n, every))
}

fn rest(failures: u32, every: Duration) -> Duration {
    every * match failures {
        0 | 1 => 0,
        2 => 3,
        _ => 12,
    }
}

/// package downloaded into dir (emptied first), checked and unpacked there.
pub fn download(agent: &ureq::Agent, package: &Package, dir: &Path) -> Got {
    let got = downloaded(agent, package, dir);
    note(got == Got::Unpacked);
    got
}

fn downloaded(agent: &ureq::Agent, package: &Package, dir: &Path) -> Got {
    let _ = std::fs::remove_dir_all(dir);
    if std::fs::create_dir_all(dir).is_err() {
        return Got::NotNow;
    }
    let is_zip = package.url.ends_with(".zip");
    let archive = dir.join(if is_zip { "package.zip" } else { "package.tar.gz" });
    let downloaded = (|| {
        use std::io::Read;
        let mut body = agent.get(&package.url).call().ok()?.into_body();
        let mut file = std::fs::File::create(&archive).ok()?;
        // (no more than the feed says, and one byte: a bigger one's caught without reading it all)
        std::io::copy(&mut body.as_reader().take(package.size + 1), &mut file).ok()?;
        file.sync_all().ok()
    })();
    if downloaded.is_none() {
        return Got::NotNow;
    }
    let size = std::fs::metadata(&archive).map_or(0, |m| m.len());
    if size != package.size || sha256_of(&archive).ok().as_deref() != Some(package.sha256.as_str()) {
        return Got::Mismatched;
    }
    let unpacked = if is_zip {
        unpack_zip(&archive, dir)
    } else {
        Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    let _ = std::fs::remove_file(&archive);
    if unpacked { Got::Unpacked } else { Got::Unreadable }
}

/// A zip unpacked into dir, its files' Unix modes kept (a .app's programs stay runnable).
pub fn unpack_zip(archive: &Path, dir: &Path) -> bool {
    let Ok(file) = std::fs::File::open(archive) else {
        return false;
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return false;
    };
    for i in 0..zip.len() {
        let Ok(mut entry) = zip.by_index(i) else {
            return false;
        };
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out = dir.join(&rel);
        if entry.is_dir() {
            if std::fs::create_dir_all(&out).is_err() {
                return false;
            }
            continue;
        }
        if let Some(parent) = out.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            return false;
        }
        // (nothing written through a link: a file whose folders include one is refused)
        if rel.ancestors().skip(1).any(|a| !a.as_os_str().is_empty() && dir.join(a).symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())) {
            return false;
        }
        #[cfg(unix)]
        if entry.is_symlink() {
            use std::io::Read;
            let mut target = String::new();
            if entry.read_to_string(&mut target).is_err() {
                return false;
            }
            // (a link only to somewhere inside the package: not absolute, never above its own folder)
            let target_path = Path::new(&target);
            let base = rel.parent().unwrap_or(Path::new(""));
            let mut depth: i64 = base.components().count() as i64;
            for c in target_path.components() {
                match c {
                    std::path::Component::Normal(_) => depth += 1,
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => depth -= 1,
                    _ => return false,
                }
                if depth < 0 {
                    return false;
                }
            }
            let _ = std::fs::remove_file(&out);
            if std::os::unix::fs::symlink(&target, &out).is_err() {
                return false;
            }
            continue;
        }
        let Ok(mut dst) = std::fs::File::create(&out) else {
            return false;
        };
        if std::io::copy(&mut entry, &mut dst).is_err() {
            return false;
        }
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode & 0o777));
        }
    }
    true
}

/// The file named name an unpacked package in dir holds: at its top, in bin/, or one folder down (either way).
pub fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    for candidate in [dir.join(name), dir.join("bin").join(name)] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .flat_map(|e| [e.path().join(name), e.path().join("bin").join(name)])
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_that_keeps_failing_is_tried_less_often() {
        let every = Duration::from_secs(300);
        assert_eq!([0, 1, 2, 3, 9].map(|n| rest(n, every).as_secs() / 60), [0, 0, 15, 60, 60]);
        assert!(!resting(every));
        note(false);
        assert!(!resting(every), "one failure: the next look tries again");
        note(false);
        assert!(resting(every));
        note(true);
        assert!(!resting(every), "one that's used: looked for as ever");
    }

    #[test]
    fn the_newest_for_this_target_resolved_beside_the_feed() {
        let sha = "a".repeat(64);
        let feed = serde_json::json!({"apps": [
            {"app": "gtk", "target": TARGET, "versionCode": 3, "file": "old.zip", "size": 1, "sha256": sha},
            {"app": "gtk", "target": TARGET, "versionCode": 5, "versionName": "0.1.5", "file": "new.zip", "size": 2, "sha256": sha},
            {"app": "gpui", "target": TARGET, "versionCode": 9, "file": "other.zip", "size": 2, "sha256": sha},
            {"app": "gtk", "target": "elsewhere", "versionCode": 7, "file": "x.zip", "size": 2, "sha256": sha},
        ]});
        let got = newest(&feed, "https://e.com/apps/baude/baude-apps.json", "apps", |p| p["app"] == "gtk").unwrap();
        assert_eq!((got.code, got.url.as_str(), got.name.as_str()), (5, "https://e.com/apps/baude/new.zip", "0.1.5"));
        // (an older feed: none of what's said of its release)
        assert_eq!((got.commit, got.published_at, got.release_url, got.notes), (None, None, None, None));
    }

    #[test]
    fn what_a_feed_says_of_its_release_is_read_where_it_says_it() {
        let sha = "b".repeat(64);
        let commit = "ECABC44B3AB708DAB0D18FB9FC73017C6B9080B9";
        let feed = serde_json::json!({"apps": [
            {"app": "gtk", "target": TARGET, "versionCode": 1056, "versionName": "0.1.56", "file": "a.zip", "size": 1,
             "sha256": sha, "commit": commit, "publishedAt": "2026-12-16T14:00:00Z",
             "releaseUrl": "https://github.com/nassir90/Baude/releases/tag/rust-v0.1.56", "notes": " Faster updates \n"},
            {"app": "gpui", "target": TARGET, "versionCode": 1056, "file": "b.zip", "size": 1, "sha256": sha,
             "commit": "not a commit", "releaseUrl": "http://insecure", "notes": "  "},
        ]});
        let gtk = newest(&feed, "https://e.com/f.json", "apps", |p| p["app"] == "gtk").unwrap();
        assert_eq!(gtk.commit.as_deref(), Some(commit.to_ascii_lowercase().as_str()));
        assert_eq!(gtk.published_at.as_deref(), Some("2026-12-16T14:00:00Z"));
        assert_eq!(gtk.release_url.as_deref(), Some("https://github.com/nassir90/Baude/releases/tag/rust-v0.1.56"));
        assert_eq!(gtk.notes.as_deref(), Some("Faster updates"));
        let gpui = newest(&feed, "https://e.com/f.json", "apps", |p| p["app"] == "gpui").unwrap();
        assert_eq!((gpui.commit, gpui.release_url, gpui.notes), (None, None, None));
    }

    #[test]
    fn daemon_feed_keeps_absolute_github_release_urls() {
        let sha = "c".repeat(64);
        let url = format!(
            "https://github.com/nassir90/Baude/releases/download/rust-v0.1.126/baude-daemon-0.1.126-{TARGET}.tar.gz"
        );
        let feed = serde_json::json!({"daemons": [
            {"target": TARGET, "versionCode": 1885, "versionName": "abcdef123", "file": url, "size": 26_762_151, "sha256": sha},
        ]});
        let got = newest(&feed, "https://mpts.ie/apps/baude/baude-daemon.json", "daemons", |_| true).unwrap();
        assert_eq!(got.code, 1885);
        assert_eq!(got.name, "abcdef123");
        assert_eq!(got.url, url);
        assert_eq!(got.size, 26_762_151);
        assert_eq!(got.sha256, sha);
    }
}
