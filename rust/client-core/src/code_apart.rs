//! This app and this machine's host process running different code (Python's client.code_apart and meshui.HostApart):
//! which of them is older, said in the line over the box once it's lasted, with the restart that puts them together.

use std::{path::Path, time::Duration};

use baude_wire::types::Info;

use crate::{
    app_update::{BuildInfo, BuildSource, git_in},
    copy::say,
    rt::Instant,
};

/// How long they differ before it's said, for a checkout's builds: one has picked up an update the other's about to.
const APART: Duration = Duration::from_secs(90);
/// The same for the site's packages, each looking for its update once an hour.
const APART_SITE: Duration = Duration::from_secs(2 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Older {
    App,
    Daemon,
    /// Neither is what's checked out.
    Both,
    /// The host process is another checkout's.
    Elsewhere,
}

/// Which of them is older, as far as can be told (git: off the main thread); None if they're the same.
pub fn older(app: &BuildInfo, host: &Info) -> Option<Older> {
    let (mine, its) = (app.commit.as_deref()?, host.commit.as_ref()?.as_deref()?);
    if mine.eq_ignore_ascii_case(its) {
        return None;
    }
    let BuildSource::Checkout { top, .. } = &app.source else {
        // (packages all come from the one line of releases: the later commit's the newer)
        let (mine, its) = (app.built_at?, host.made.as_ref()?.as_ref()?.as_number().as_i64()?);
        return match mine.cmp(&its) {
            std::cmp::Ordering::Less => Some(Older::App),
            std::cmp::Ordering::Greater => Some(Older::Daemon),
            std::cmp::Ordering::Equal => None,
        };
    };
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    if let Some(at) = host.checkout.as_ref().and_then(Option::as_deref)
        && real(Path::new(at)) != real(top)
    {
        return Some(Older::Elsewhere);
    }
    // (yes, no, or git couldn't tell)
    let yes = |args: &[&str]| match git_in(top, args)?.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    };
    if !git_in(top, &["cat-file", "-e", &format!("{its}^{{commit}}")])?.status.success() {
        return Some(Older::Elsewhere);
    }
    if yes(&["merge-base", "--is-ancestor", mine, its])? {
        return Some(Older::App);
    }
    if yes(&["merge-base", "--is-ancestor", its, mine])? {
        return Some(Older::Daemon);
    }
    let head = git_in(top, &["rev-parse", "HEAD"]).filter(|o| o.status.success())?;
    let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    Some(if head == mine {
        Older::Daemon
    } else if head == its {
        Older::App
    } else {
        Older::Both
    })
}

/// A host process, by its pid and code: looked at once each.
type Key = (Option<i64>, Option<String>);

fn key(host: &Info) -> Key {
    (host.pid.as_ref().and_then(|p| p.as_number().as_i64()), host.commit.clone().flatten())
}

#[derive(Debug)]
struct Found {
    key: Key,
    older: Option<Older>,
    folder: Option<String>,
    since: Instant,
    lasts: Duration,
    done: bool,
}

/// What an app knows of it: looked at as the host process changes, said once it's lasted, till it's dealt with.
#[derive(Debug, Default)]
pub struct Watch {
    looking: Option<Key>,
    found: Option<Found>,
}

impl Watch {
    /// Whether the host process is one not looked at yet: it's being looked at from now (older, then looked).
    pub fn wants(&mut self, host: &Info) -> bool {
        let key = key(host);
        if self.looking.as_ref() == Some(&key) || self.found.as_ref().is_some_and(|f| f.key == key) {
            return false;
        }
        self.looking = Some(key);
        true
    }

    /// What older said of it. How long till it's said, if it's to be.
    pub fn looked(&mut self, app: &BuildInfo, host: &Info, older: Option<Older>) -> Option<Duration> {
        let key = key(host);
        if self.looking.as_ref() != Some(&key) {
            return None;
        }
        self.looking = None;
        let lasts = match older {
            Some(Older::Elsewhere) => Duration::ZERO,
            _ if matches!(app.source, BuildSource::Checkout { .. }) => APART,
            _ => APART_SITE,
        };
        let folder = host.checkout.clone().flatten();
        self.found = Some(Found { key, older, folder, since: Instant::now(), lasts, done: false });
        older.map(|_| lasts)
    }

    /// What to say now: what's older, the words, its button. Nothing where an Update button says it already (updating:
    /// this app has a newer version waiting; the host process's is in its info).
    pub fn now(&self, host: Option<&Info>, updating: bool) -> Option<(Older, String, String)> {
        let host = host?;
        let found = self.found.as_ref().filter(|f| !f.done && f.key == key(host) && f.since.elapsed() >= f.lasts)?;
        let its = host.update.as_ref().is_some_and(Option::is_some);
        let older = match found.older? {
            Older::Both if updating => Older::Daemon,
            Older::Both if its => Older::App,
            older => older,
        };
        if older == Older::App && updating || older == Older::Daemon && its {
            return None;
        }
        let app = [("app", "Baude".into())];
        let (text, button) = match older {
            Older::App => (say("code_apart.app_older", &app), say("code_apart.restart_app", &app)),
            Older::Daemon => (say("code_apart.daemon_older", &app), say("code_apart.restart_daemon", &[])),
            Older::Both => (say("code_apart.both_old", &app), say("code_apart.restart_both", &[])),
            Older::Elsewhere => (
                match &found.folder {
                    Some(folder) => {
                        let folder = crate::desktop::pretty_path(folder, host.home.as_deref());
                        say("code_apart.elsewhere_folder", &[("folder", folder.into())])
                    }
                    None => say("code_apart.elsewhere", &[]),
                },
                say("code_apart.dismiss", &[]),
            ),
        };
        Some((older, text, button))
    }

    /// Its button pressed: no more said of this one.
    pub fn done(&mut self) {
        if let Some(found) = &mut self.found {
            found.done = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(commit: &str, made: i64, more: &str) -> Info {
        serde_json::from_str(&format!(r#"{{"id":"h","pid":7,"commit":"{commit}","made":{made}{more}}}"#)).unwrap()
    }

    fn package(commit: &str, at: i64) -> BuildInfo {
        BuildInfo {
            source: BuildSource::Packaged { code: 1002, name: "0.1.2".into() },
            commit: Some(commit.into()),
            built_at: Some(at),
            program: None,
        }
    }

    #[test]
    fn packages_are_weighed_by_when_their_commits_were_made() {
        let app = package("aa", 100);
        assert_eq!(older(&app, &host("aa", 100, "")), None);
        assert_eq!(older(&app, &host("bb", 200, "")), Some(Older::App));
        assert_eq!(older(&app, &host("bb", 50, "")), Some(Older::Daemon));
        let unknown: Info = serde_json::from_str(r#"{"id":"h"}"#).unwrap();
        assert_eq!(older(&app, &unknown), None);
    }

    #[test]
    fn a_checkouts_builds_are_weighed_by_its_history() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let args = [&["-c", "user.name=T", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"], args].concat();
            let out = git_in(dir.path(), &args).unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        git(&["init", "-q"]);
        let commit = |name: &str| {
            git(&["commit", "-q", "--allow-empty", "-m", name]);
            git(&["rev-parse", "HEAD"])
        };
        let (first, second) = (commit("one"), commit("two"));
        git(&["checkout", "-q", "-b", "side", &first]);
        let side = commit("side");
        let app = |commit: &str| BuildInfo {
            source: BuildSource::Checkout { top: dir.path().to_owned(), dirty: false },
            commit: Some(commit.into()),
            built_at: None,
            program: None,
        };
        let its = |commit: &str| host(commit, 1, &format!(r#","checkout":{:?}"#, dir.path()));
        assert_eq!(older(&app(&second), &its(&second)), None);
        assert_eq!(older(&app(&first), &its(&second)), Some(Older::App));
        assert_eq!(older(&app(&second), &its(&first)), Some(Older::Daemon));
        assert_eq!(older(&app(&second), &its(&side)), Some(Older::App), "what's checked out is the daemon's");
        assert_eq!(older(&app(&side), &its(&second)), Some(Older::Daemon));
        assert_eq!(older(&app(&second), &its(&"0".repeat(40))), Some(Older::Elsewhere));
        assert_eq!(older(&app(&second), &host(&first, 1, r#","checkout":"/elsewhere""#)), Some(Older::Elsewhere));
    }

    #[test]
    fn it_is_said_once_it_lasts_and_not_where_an_update_says_it() {
        let app = package("aa", 100);
        let newer = host("bb", 200, "");
        let mut watch = Watch::default();
        assert!(watch.wants(&newer));
        assert!(!watch.wants(&newer), "being looked at");
        assert_eq!(watch.looked(&app, &newer, Some(Older::App)), Some(APART_SITE));
        assert!(watch.now(Some(&newer), false).is_none(), "not yet");
        watch.found.as_mut().unwrap().lasts = Duration::ZERO;
        let (what, text, button) = watch.now(Some(&newer), false).unwrap();
        assert_eq!((what, text.as_str(), button.as_str()), (Older::App, "Baude is older than its daemon", "Restart Baude"));
        assert!(watch.now(Some(&newer), true).is_none(), "its Update button's there");
        assert!(watch.now(Some(&host("cc", 300, "")), false).is_none(), "another daemon by now");
        watch.done();
        assert!(watch.now(Some(&newer), false).is_none());
        assert!(watch.wants(&host("cc", 300, "")));
    }
}
