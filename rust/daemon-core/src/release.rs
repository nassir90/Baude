//! Updates from releases, for a daemon installed to follow them (install.rs: follows "release"): the newest
//! `rust-v0.1.N` release of nassir90/Baude (BAUDE_RELEASES: another releases API address, a test's) with a daemon
//! tarball for this target, downloaded, unpacked, tried (it must run `--version`), then put in place of the installed
//! binary for the restart to start. A release that won't run is never tried again.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use serde_json::Value;

use crate::install;

const RELEASES: &str = "https://api.github.com/repos/nassir90/Baude/releases?per_page=30";
/// How often releases are looked at (GitHub's API allows 60 an hour without a token).
pub(crate) const CHECK_S: u64 = 30 * 60;

static BROKEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// "0.1.12" as (0, 1, 12), for ordering; None if it isn't one.
fn version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split('.').map(|p| p.parse::<u64>().ok());
    let out = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(out)
}

/// The release installed now (install.json's, else this binary's own).
pub(crate) fn installed() -> Option<String> {
    install::installed()
        .and_then(|i| i["release"].as_str().map(str::to_owned))
        .or(install::RELEASE.map(str::to_owned))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent("baude-daemon")
        .build()
        .new_agent()
}

/// The newest release with a daemon for this target: (its version, its tarball's address).
fn newest() -> Option<(String, String)> {
    let url = std::env::var("BAUDE_RELEASES")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| RELEASES.into());
    let list: Value = agent().get(&url).call().ok()?.body_mut().read_json().ok()?;
    list.as_array()?
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| {
            let v = r["tag_name"].as_str()?.strip_prefix("rust-v")?.to_owned();
            let name = format!("baude-daemon-{v}-{}.tar.gz", install::TARGET);
            let asset = r["assets"]
                .as_array()?
                .iter()
                .find(|a| a["name"] == name.as_str())?;
            Some((
                version(&v)?,
                v,
                asset["browser_download_url"].as_str()?.to_owned(),
            ))
        })
        .max_by_key(|(n, _, _)| *n)
        .map(|(_, v, u)| (v, u))
}

/// Download, unpack and try it: the binary, in folder/new-<version>/, if it runs.
fn fetch(version: &str, url: &str, folder: &Path) -> Option<PathBuf> {
    let dir = folder.join(format!("new-{version}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let tarball = dir.join("daemon.tar.gz");
    let mut body = agent().get(url).call().ok()?.into_body();
    let mut file = std::fs::File::create(&tarball).ok()?;
    std::io::copy(&mut body.as_reader(), &mut file).ok()?;
    let unpacked = Command::new("tar")
        .arg("-xzf")
        .arg(&tarball)
        .arg("-C")
        .arg(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?
        .success();
    let exe = dir
        .join(format!("baude-daemon-{version}-{}", install::TARGET))
        .join("baude-daemon");
    if !unpacked || !exe.is_file() {
        return None;
    }
    runs(&exe).then_some(exe)
}

/// Does it run (`--version`, in 10 s)?
fn runs(exe: &Path) -> bool {
    let Ok(mut child) = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return false,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// One look: (the release to restart onto, its binary put in place), or (None, why) as selfupdate::check says it:
/// "broken" if the newest won't run, (None, None) if there's nothing newer (or releases can't be read now).
pub(crate) fn check() -> (Option<String>, Option<&'static str>) {
    let Some((newest, url)) = newest() else {
        return (None, None);
    };
    let have = installed();
    if have.as_deref().and_then(version) >= version(&newest) {
        return (None, None);
    }
    if BROKEN.lock().unwrap().contains(&newest) {
        return (None, Some("broken"));
    }
    let folder = install::folder();
    let Some(exe) = fetch(&newest, &url, &folder) else {
        BROKEN.lock().unwrap().insert(newest);
        return (None, Some("broken"));
    };
    let to = folder.join("baude-daemon");
    if install::put(&exe, &to).is_err() {
        return (None, None);
    }
    let _ = std::fs::remove_dir_all(folder.join(format!("new-{newest}")));
    if let Some(mut info) = install::installed() {
        info["release"] = Value::String(newest.clone());
        let _ = std::fs::write(
            folder.join("install.json"),
            serde_json::to_string_pretty(&info).unwrap(),
        );
    }
    crate::selfupdate::set_restart_exe(to);
    (Some(format!("rust-v{newest}")), None)
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn versions_order_by_number() {
        assert!(version("0.1.10") > version("0.1.9"));
        assert_eq!(version("0.1.2-dev"), None);
        assert_eq!(version("0.1"), None);
    }
}
