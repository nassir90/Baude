//! Pull requests named in what's read (markdownview.pr_pill, refkinds.pr_pill_markup): a link to one, of any repository,
//! reads as a pill, its number after git's merge logo in the colour of where it stands; a bare #12 only where it's known
//! to be one of the chat's own repository's. Where each stands is asked of the chat's host (git pulls), once for every
//! app's window, and kept here.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use regex::Regex;

use crate::{
    connection::Client,
    side_panel::git::{Pull, pulls_of, text::pr_title},
};

/// How long a repository's pull requests are taken as they were read (the host reads GitHub no more often).
const FRESH: Duration = Duration::from_secs(120);

/// A pull request's link as its pill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pill {
    /// What of its text is shortened: each stretch of it, and what's read there.
    pub edits: Vec<(Range<usize>, String)>,
    /// open, draft, changes, merged or closed; None while it isn't known (a link's colour).
    pub state: Option<String>,
    /// owner/name#12 · where it stands · its title.
    pub tip: String,
    /// What copying it gives: its link; a #12 written bare, its number.
    pub copied: String,
}

/// What's known of repositories' pull requests, by owner/name in lower case.
#[derive(Default)]
struct Known {
    repos: HashMap<String, (Option<Instant>, Vec<Pull>)>,
    /// When each host was last asked of a repository, whatever it said: another host may know better.
    asked: HashMap<(String, String), Instant>,
    /// Each host's folder's own repository (owner/name; None: it has none), as it was last asked.
    own: HashMap<(String, String), (Instant, Option<String>)>,
}

static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

fn known<T>(f: impl FnOnce(&mut Known) -> T) -> T {
    f(&mut KNOWN.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The repository and number a link to a pull request (any page of it) names.
pub fn pull_url(url: &str) -> Option<(&str, u64)> {
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^https://github\.com/([\w.-]+/[\w.-]+)/pull/(\d+)(?:[/?#]\S*)?$").expect("a pattern"));
    let c = URL.captures(url)?;
    Some((c.get(1)?.as_str(), c[2].parse().ok()?))
}

/// The repository and number a link to an issue names.
pub fn issue_url(url: &str) -> Option<(&str, u64)> {
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^https://github\.com/([\w.-]+/[\w.-]+)/issues/(\d+)(?:[/?#]\S*)?$").expect("a pattern"));
    let c = URL.captures(url)?;
    Some((c.get(1)?.as_str(), c[2].parse().ok()?))
}

/// Where pull request number is named in said (#12, PR #12, pull request #12, owner/name#12): each reads as the number
/// alone, the logo before it saying what it is.
fn numbered(said: &str, number: u64) -> Vec<(Range<usize>, String)> {
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?:(?:PR|pull request) ?)?(?:[\w.-]+/[\w.-]+)?#(\d+)").expect("a pattern"));
    NAMED
        .captures_iter(said)
        .filter_map(|c| {
            let (all, n) = (c.get(0)?, c.get(1)?);
            if n.as_str().parse() != Ok(number) || said[n.end()..].starts_with(joined) {
                return None;
            }
            // (part of a longer word before it: its #12 alone, if that's a name of its own)
            let start = [all.start(), n.start() - 1].into_iter().find(|at| !said[..*at].ends_with(within))?;
            Some((start..n.end(), n.as_str().to_owned()))
        })
        .collect()
}

fn joined(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

fn within(c: char) -> bool {
    c.is_alphanumeric() || "_&;#/.-".contains(c)
}

/// The pull request a repository has of that number, as last read.
fn read(repo: &str, number: u64) -> Option<Pull> {
    known(|k| k.repos.get(&repo.to_lowercase())?.1.iter().find(|p| p.number == number).cloned())
}

/// A link (its address, what it says) as a pull request's pill; None for any other link. bare: a #12 found in plain
/// text, not a link anyone wrote.
pub fn pill(url: &str, said: &str, bare: bool) -> Option<Pill> {
    let (repo, number) = pull_url(url)?;
    let bare = bare && said.starts_with('#');
    let edits = if pull_url(said).is_some() { vec![(0..said.len(), number.to_string())] } else { numbered(said, number) };
    let pull = read(repo, number).unwrap_or(Pull { number, ..Pull::default() });
    Some(pill_of(repo, pull, edits, if bare { number.to_string() } else { url.to_owned() }))
}

/// A name Signal found to be a pull request (#12, PR #12, owner/name#12), with what it knows of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub repo: String,
    pub pull: Pull,
}

impl Named {
    /// Its pill; None for a bare #12 not known to be one (it may be an issue).
    pub fn pill(&self, said: &str) -> Option<Pill> {
        let number = self.pull.number;
        let bare = said.strip_prefix('#').is_some_and(|n| n.parse() == Ok(number));
        let read = read(&self.repo, number);
        if bare && read.is_none() && self.pull.state.is_none() {
            return None;
        }
        let copied = if bare { number.to_string() } else { self.pull.url.clone() };
        Some(pill_of(&self.repo, read.unwrap_or_else(|| self.pull.clone()), numbered(said, number), copied))
    }
}

fn pill_of(repo: &str, pull: Pull, edits: Vec<(Range<usize>, String)>, copied: String) -> Pill {
    Pill { edits, tip: pr_title(&pull, Some(repo)), state: pull.state, copied }
}

/// The bare #12s and PR #12s in text that are pull requests of repo's, as far as has been read, each with its page.
pub fn bare(text: &str, repo: &str) -> Vec<(Range<usize>, String)> {
    static BARE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?:(?:PR|pull request) )?#(\d{1,7})").expect("a pattern"));
    BARE.captures_iter(text)
        .filter_map(|c| {
            let (all, hash) = (c.get(0)?.range(), c.get(1)?.start() - 1);
            // (not &#12;, owner/name#12 or #12-a)
            let free = |at: usize| !text[..at].ends_with(|c| within(c) && c != ';');
            let start = [all.start, hash].into_iter().find(|at| free(*at))?;
            if text[all.end..].starts_with(joined) {
                return None;
            }
            let at = start..all.end;
            let pull = read(repo, c[1].parse().ok()?)?;
            let url = Some(pull.url).filter(|u| !u.is_empty());
            Some((at, url.unwrap_or_else(|| format!("https://github.com/{repo}/pull/{}", pull.number))))
        })
        .collect()
}

/// Whether text may name a pull request without a link.
pub fn may_be_bare(text: &str) -> bool {
    text.as_bytes().windows(2).any(|w| w[0] == b'#' && w[1].is_ascii_digit())
}

/// The repository host's folder is a checkout of, once it's been asked.
pub fn own(host: &str, folder: &str) -> Option<String> {
    known(|k| k.own.get(&(host.to_owned(), folder.to_owned()))?.1.clone())
}

/// What's to be asked of a chat's host.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Wanted {
    /// A repository's pull requests (owner/name).
    Repo(String),
    /// The folder's own repository, and its.
    Own,
}

/// Whether it's time to ask: a repository's not asked for lately, or a folder's own.
pub fn stale(wanted: &Wanted, host: &str, folder: &str) -> bool {
    let old = |at: Option<Instant>| at.is_none_or(|at| at.elapsed() >= FRESH);
    known(|k| match wanted {
        Wanted::Repo(repo) => {
            let repo = repo.to_lowercase();
            old(k.repos.get(&repo).and_then(|(at, _)| *at)) && old(k.asked.get(&(host.to_owned(), repo)).copied())
        }
        Wanted::Own => old(k.own.get(&(host.to_owned(), folder.to_owned())).map(|(at, _)| *at)),
    })
}

/// Asked of a chat's host (folder: the chat's, on it): true if anything drawn may read differently for it.
pub async fn ask(wanted: Wanted, host: &str, client: &Client, folder: &str) -> bool {
    let repo = match &wanted {
        Wanted::Repo(repo) => Some(repo.as_str()),
        Wanted::Own => None,
    };
    // (asked: not again till it's stale, whatever it says)
    known(|k| match &wanted {
        Wanted::Repo(repo) => {
            k.asked.insert((host.to_owned(), repo.to_lowercase()), Instant::now());
        }
        Wanted::Own => k.own.entry((host.to_owned(), folder.to_owned())).or_insert_with(|| (Instant::now(), None)).0 = Instant::now(),
    });
    // (no gh there, signed out, or the host lost: what was read before is kept)
    let Ok((of, pulls)) = pulls_of(client, folder, repo).await else { return false };
    let mut changed = false;
    if wanted == Wanted::Own {
        changed |= known(|k| {
            let was = k.own.insert((host.to_owned(), folder.to_owned()), (Instant::now(), of.clone()));
            was.is_none_or(|(_, repo)| repo != of)
        });
    }
    if let (Some(repo), Some(pulls)) = (of.or_else(|| repo.map(str::to_owned)), pulls) {
        changed |= took(&repo, pulls);
    }
    changed
}

/// A repository's pull requests, read: true if they're not as they were.
pub fn took(repo: &str, pulls: Vec<Pull>) -> bool {
    known(|k| {
        let entry = k.repos.entry(repo.to_lowercase()).or_default();
        entry.0 = Some(Instant::now());
        let changed = entry.1 != pulls;
        entry.1 = pulls;
        changed
    })
}

/// A scene's: a host's folder of repo's, and its pull requests (each one's number, where it stands).
#[cfg(feature = "meta-scenes")]
pub fn scene(host: &str, folder: &str, repo: &str, pulls: &[(u64, &str)]) {
    known(|k| k.own.insert((host.to_owned(), folder.to_owned()), (Instant::now(), Some(repo.to_owned()))));
    let pulls = pulls.iter().map(|(number, state)| Pull { number: *number, state: Some((*state).into()), ..Pull::default() });
    took(repo, pulls.collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(number: u64, state: &str, title: &str) -> Pull {
        Pull { number, state: Some(state.into()), title: title.into(), ..Pull::default() }
    }

    fn reads(said: &str, edits: &[(Range<usize>, String)]) -> String {
        let mut out = said.to_owned();
        for (at, to) in edits.iter().rev() {
            out.replace_range(at.clone(), to);
        }
        out
    }

    #[test]
    fn a_link_reads_as_its_number() {
        let url = "https://github.com/acme/links-a/pull/12";
        for (said, read) in [
            (url, "12"),
            ("#12", "12"),
            ("PR #12", "12"),
            ("Pull request #12", "12"),
            ("acme/links-a#12", "12"),
            ("the totals (#12)", "the totals (12)"),
            ("the totals", "the totals"),
            ("#123", "#123"),
            ("#12-a", "#12-a"),
            ("a.b#12", "a.b#12"),
            ("xPR #12", "xPR 12"),
        ] {
            let pill = pill(url, said, false).unwrap();
            assert_eq!(reads(said, &pill.edits), read, "{said}");
            assert_eq!(pill.copied, url);
            assert_eq!(pill.state, None);
        }
        assert!(pill("https://github.com/acme/links-a/issues/12", "#12", false).is_none());
        assert!(pill("https://example.org/acme/links-a/pull/12", "#12", false).is_none());
        let deep = "https://github.com/acme/links-a/pull/12/files#diff-1";
        assert_eq!(pill(deep, deep, true).unwrap().copied, deep);
    }

    #[test]
    fn where_it_stands_comes_later() {
        let url = "https://github.com/Acme/links-b/pull/7";
        assert_eq!(pill(url, url, true).unwrap().tip, "Acme/links-b#7");
        assert!(took("acme/Links-B", vec![pull(7, "merged", "Totals by week")]));
        assert!(!took("acme/links-b", vec![pull(7, "merged", "Totals by week")]));
        let known = pill(url, url, true).unwrap();
        assert_eq!((known.state.as_deref(), known.tip.as_str()), (Some("merged"), "Acme/links-b#7 · Merged · Totals by week"));
    }

    #[test]
    fn a_bare_number_only_if_its_known() {
        took("acme/links-c", vec![pull(12, "open", "")]);
        let text = "#12, not #13, &#12; other/repo#12, #12-a; and (#12)";
        let found = bare(text, "acme/links-c");
        assert_eq!(found.iter().map(|(at, _)| at.start).collect::<Vec<_>>(), [0, text.len() - 4]);
        assert_eq!(found[0].1, "https://github.com/acme/links-c/pull/12");
        let said = "in PR #12, pull request #12 and xPR #12";
        let found_in = bare(said, "acme/links-c");
        assert_eq!(found_in.iter().map(|(at, _)| &said[at.clone()]).collect::<Vec<_>>(), ["PR #12", "pull request #12", "#12"]);
        // (copied as its number: nobody wrote a link)
        assert_eq!(pill(&found[0].1, "#12", true).unwrap().copied, "12");
        let named = |number| Named {
            repo: "acme/links-c".into(),
            pull: Pull { number, url: format!("https://github.com/acme/links-c/pull/{number}"), ..Pull::default() },
        };
        assert_eq!(named(12).pill("#12").unwrap().copied, "12");
        assert_eq!(named(12).pill("PR #12").unwrap().copied, found[0].1);
        // (one not among those read: an issue, or an old one)
        assert_eq!(named(3).pill("#3"), None);
        assert_eq!(named(3).pill("PR #3").unwrap().state, None);
    }

    #[test]
    fn asked_again_once_its_old() {
        // (a host that couldn't say doesn't stop another being asked)
        let other = Wanted::Repo("acme/links-e".into());
        known(|k| k.asked.insert(("a".into(), "acme/links-e".into()), Instant::now()));
        assert!(!stale(&other, "a", "/x") && stale(&other, "b", "/x"));
        let repo = Wanted::Repo("acme/links-d".into());
        assert!(stale(&repo, "", ""));
        took("Acme/links-d", Vec::new());
        assert!(!stale(&repo, "another", "/folder"));
        assert!(stale(&Wanted::Own, "a", "/links-d"));
    }
}
