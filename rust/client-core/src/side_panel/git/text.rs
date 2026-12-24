//! What the Git page says: a commit's marks (its pull requests' pills, its branches and tags), tooltips and short times,
//! and the dock's lines, whose words can be links, bold or faint.

use std::collections::{BTreeMap, BTreeSet};

use jiff::{Timestamp, tz::TimeZone};

use super::{Branch, Commit, Made, Parent, Pull, PullLink, Who};
use crate::copy::{Arg, say};

/// What a commit's mark names: the checkout's branch, another here, a remote's, a tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    Head,
    Local,
    Remote,
    Tag,
}

/// A mark before a commit's title.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    /// A pull request from a branch here: its number in the colour of where it stands, a link to it.
    Pull { pull: Pull, tip: String },
    Ref { text: String, kind: RefKind },
}

/// Words of one of the dock's lines.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Text {
    pub text: String,
    pub bold: bool,
    pub link: Option<String>,
    pub faint: bool,
    pub tone: Option<Tone>,
}

/// A colour with a meaning, each head's own for light and dark (the tokens diff.added, diff.removed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    Added,
    Removed,
}

pub type Line = Vec<Text>;

pub fn plain(text: impl Into<String>) -> Text {
    Text { text: text.into(), ..Text::default() }
}

/// A name's longest before it's cut in the middle (git.chip-chars).
pub const CHIP_CHARS: usize = 24;

/// A long name cut in the middle: its start and end are what tell branches apart.
pub fn middle_cut(name: &str, most: usize) -> String {
    let count = name.chars().count();
    if count <= most {
        return name.to_owned();
    }
    let (head, tail) = (most / 2 - 1, most - most / 2);
    name.chars().take(head).chain(['…']).chain(name.chars().skip(count - tail)).collect()
}

/// The remote a ref's on and its branch there (origin/main), if it's a remote's.
fn remote(name: &str) -> Option<(&str, &str)> {
    name.split_once('/').filter(|(r, _)| matches!(*r, "origin" | "upstream"))
}

/// A ref as git's log names it (HEAD -> main, origin/main, tag: v1): its name and what it is.
fn ref_named(r: &str) -> (&str, RefKind) {
    if let Some(tag) = r.strip_prefix("tag: ") {
        (tag, RefKind::Tag)
    } else if r.starts_with("HEAD") {
        (r.strip_prefix("HEAD -> ").unwrap_or(r), RefKind::Head)
    } else if remote(r).is_some() {
        (r, RefKind::Remote)
    } else {
        (r, RefKind::Local)
    }
}

/// A commit's marks: its branches' pull requests (once each), then the checkout's branch, others here, the remotes' and
/// tags. A remote's copy of a branch marked here is only its remote (origin); its HEAD goes unsaid beside a branch of it.
pub fn marks(c: &Commit, heads: &BTreeMap<String, Pull>, repo: Option<&str>) -> Vec<Mark> {
    let mut seen = BTreeSet::new();
    let pulls = c.refs.iter().filter_map(|r| pull_at(heads, r)).filter(|p| seen.insert(p.number));
    let mut out: Vec<Mark> = pulls.map(|p| Mark::Pull { pull: p.clone(), tip: pr_title(p, repo) }).collect();
    let mut named: Vec<_> = c.refs.iter().map(|r| ref_named(r)).collect();
    named.sort_by_key(|(_, kind)| *kind as u8);
    let here: BTreeSet<&str> =
        named.iter().filter(|(_, k)| matches!(k, RefKind::Head | RefKind::Local)).map(|(n, _)| *n).collect();
    let branched = named.iter().any(|(n, _)| remote(n).is_some_and(|(_, b)| b != "HEAD"));
    for &(name, kind) in &named {
        let text = match remote(name).filter(|_| kind == RefKind::Remote) {
            Some((_, "HEAD")) if branched => continue,
            Some((remote, branch)) if here.contains(branch) => remote.to_owned(),
            _ => middle_cut(name, CHIP_CHARS),
        };
        out.push(Mark::Ref { text, kind });
    }
    out
}

/// A title's pull request apart from its words: "#12 A feature" is (#12, A feature).
pub fn numbered(title: &str) -> (Option<String>, String) {
    let number = title.split_once(' ').filter(|(n, rest)| {
        !rest.is_empty() && n.strip_prefix('#').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    match number {
        Some((number, rest)) => (Some(number.to_owned()), rest.to_owned()),
        None => (None, title.to_owned()),
    }
}

/// {branch: the pull request from it}, the latest where there are several (git_pull_heads).
pub fn pull_heads(prs: &[Pull]) -> BTreeMap<String, Pull> {
    let mut sorted: Vec<&Pull> = prs.iter().collect();
    sorted.sort_by_key(|p| p.number);
    sorted
        .into_iter()
        .filter_map(|p| Some((p.head.clone().filter(|h| !h.is_empty())?, p.clone())))
        .collect()
}

/// The pull request from the branch a log row's ref names (its local name, or a remote's copy's) (GitPage.pull_at).
pub fn pull_at<'a>(heads: &'a BTreeMap<String, Pull>, r: &str) -> Option<&'a Pull> {
    let (name, kind) = ref_named(r);
    if heads.is_empty() || kind == RefKind::Tag || name == "HEAD" {
        return None;
    }
    let name = remote(name).map_or(name, |(_, branch)| branch);
    heads.get(name)
}

/// The pull requests a chat touches (git_touched_pulls): those from the branches it worked on and those it opened,
/// the latest first, then those its replies name, the last named first.
pub fn touched_pulls(
    prs: &[Pull],
    repo: Option<&str>,
    heads: &[String],
    opened: &[u64],
    links: &[PullLink],
) -> Vec<Pull> {
    let by: BTreeMap<u64, &Pull> = prs.iter().map(|p| (p.number, p)).collect();
    let heads: BTreeSet<&str> = heads.iter().map(String::as_str).collect();
    let mut own: BTreeSet<u64> = opened
        .iter()
        .copied()
        .filter(|n| by.contains_key(n))
        .collect();
    own.extend(
        prs.iter()
            .filter(|p| p.head.as_deref().is_some_and(|h| heads.contains(h)))
            .map(|p| p.number),
    );
    let mut out: Vec<Pull> = own.iter().rev().map(|n| by[n].clone()).collect();
    let mut seen = own;
    let repo = repo.unwrap_or("").to_lowercase();
    for link in links.iter().rev() {
        let ours = link
            .repo
            .as_deref()
            .is_none_or(|r| r.to_lowercase() == repo);
        if ours && by.contains_key(&link.number) && seen.insert(link.number) {
            out.push(by[&link.number].clone());
        }
    }
    out
}

/// Where a pull request stands, said.
pub fn pr_state(state: Option<&str>) -> Option<String> {
    let key = match state? {
        "open" => "common.open",
        "draft" => "references.pr_draft",
        "changes" => "references.pr_changes_requested",
        "merged" => "references.pr_merged",
        "closed" => "references.pr_closed_unmerged",
        _ => return None,
    };
    Some(say(key, &[]))
}

/// A pull request's tooltip: owner/name#12 · where it stands · its name (pr_title).
pub fn pr_title(p: &Pull, repo: Option<&str>) -> String {
    let said = pr_state(p.state.as_deref());
    [
        Some(format!("{}#{}", repo.unwrap_or(""), p.number)),
        said,
        Some(p.title.clone()).filter(|t| !t.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// A pull request's colour (widgets.PR_COLORS): green open, grey draft or closed, red changes asked for, purple
/// merged; None while not known.
pub fn pr_color(state: Option<&str>) -> Option<&'static str> {
    let path = match state? {
        "open" => "git.pr-open",
        "draft" => "git.pr-draft",
        "closed" => "git.pr-closed",
        "changes" => "git.pr-changes",
        "merged" => "git.pr-merged",
        _ => return None,
    };
    crate::prefs::token_hex(path)
}

/// 2 commits ahead, 1 commit behind (either left out at 0; nothing at all if both are).
pub fn ahead_behind(ahead: u64, behind: u64) -> String {
    let mut parts = Vec::new();
    if ahead > 0 {
        parts.push(say("git.ahead", &[("n", ahead.into())]));
    }
    if behind > 0 {
        parts.push(say("git.behind", &[("n", behind.into())]));
    }
    parts.join(", ")
}

/// What a branch tracks and where it stands beside it, if it tracks one.
pub fn tracks(b: &Branch) -> Option<String> {
    let said = if b.gone { say("git.gone_from_remote", &[]) } else { stands(b.ahead, b.behind) };
    let up = b.upstream.as_deref()?;
    Some(say("git.tracks", &[("upstream", up.into()), ("track", said.into())]))
}

/// The branch one came from, at which commit, and where it stands beside it.
pub fn came_from(p: &Parent) -> String {
    let sha: String = p.base.chars().take(7).collect();
    let args: [(&str, Arg); 3] =
        [("branch", p.name.as_str().into()), ("sha", sha.into()), ("track", stands(p.ahead, p.behind).into())];
    say("git.from_branch", &args)
}

fn stands(ahead: u64, behind: u64) -> String {
    Some(ahead_behind(ahead, behind)).filter(|t| !t.is_empty()).unwrap_or_else(|| say("git.up_to_date", &[]))
}

/// A branch's tooltip: its name in full, and what it tracks.
pub fn branch_tip(b: &Branch) -> String {
    std::iter::once(b.label.clone()).chain(tracks(b)).collect::<Vec<_>>().join("\n")
}

/// +12 −3, each in its colour; a side with none left out.
pub fn delta(added: u64, removed: u64) -> Line {
    let part = |key, n: u64, tone| Text { tone: Some(tone), ..plain(say(key, &[("n", n.into())])) };
    let mut line = Line::new();
    if added > 0 {
        line.push(part("git.added", added, Tone::Added));
    }
    if removed > 0 {
        line.extend((added > 0).then(|| plain(" ")));
        line.push(part("git.removed", removed, Tone::Removed));
    }
    line
}

/// How long ago a time was: just now, 5m ago, … 2y ago (widgets.time_ago).
pub fn time_ago(at: i64, now: i64) -> String {
    let keys = ["years_ago", "months_ago", "weeks_ago", "days_ago", "hours_ago", "minutes_ago", "just_now"];
    since(at, now, keys)
}

/// How long ago, shorter still, for a column of them: now, 5m, … 2y.
pub fn time_short(at: i64, now: i64) -> String {
    since(at, now, ["years", "months", "weeks", "days", "hours", "minutes", "now"])
}

fn since(at: i64, now: i64, keys: [&str; 7]) -> String {
    let secs = (now - at).max(0);
    let units = [365 * 86400, 30 * 86400, 7 * 86400, 86400, 3600, 60];
    match units.iter().position(|n| secs >= *n) {
        Some(i) => say(&format!("time.{}", keys[i]), &[("n", (secs / units[i]).into())]),
        None => say(&format!("time.{}", keys[6]), &[]),
    }
}

/// A time in full, local: 00:00 Mon 4th May 2020 (lookup.full_time).
pub fn full_time(at: i64) -> String {
    let Ok(ts) = Timestamp::from_second(at) else {
        return String::new();
    };
    let z = ts.to_zoned(TimeZone::system());
    format!(
        "{} {} {}",
        z.strftime("%H:%M %a"),
        say("time.day_of_month", &[("day", i64::from(z.day()).into())]),
        z.strftime("%B %Y")
    )
}

/// Now, epoch seconds.
pub fn now() -> i64 {
    Timestamp::now().as_second()
}

/// A log row's tooltip: <sha9> · <title>, its own subject under a pull request's name, what in the chat made it, who
/// and how much, when in full, and what names it.
pub fn commit_tip(c: &Commit, made: Option<&Made>) -> String {
    let mut lines = vec![format!("{} · {}", &c.sha[..c.sha.len().min(9)], c.title)];
    if c.title != c.subject {
        lines.push(c.subject.clone());
    }
    lines.extend(made.map(|m| say("git.made_by_chat", &[("subject", m.subject.as_str().into())])));
    let mut who = vec![together(&c.author, &c.co)];
    if c.files > 0 {
        let changed: String = delta(c.added, c.removed).into_iter().map(|t| t.text).collect();
        who.push(format!("{changed} {}", say("git.in_files", &[("n", c.files.into())])));
    }
    lines.push(who.join(" · "));
    lines.push(full_time(c.at));
    lines.push(c.refs.join(", "));
    lines.retain(|l| !l.is_empty());
    lines.join("\n")
}

/// "with Claude and Bo Sample".
pub fn with(co: &[Who]) -> String {
    let names: Vec<&str> = co.iter().map(|w| w.name.as_str()).collect();
    match names.split_last() {
        Some((last, [])) => say("git.with_one", &[("name", (*last).into())]),
        Some((last, rest)) => say("git.with_several", &[("names", rest.join(", ").into()), ("last", (*last).into())]),
        None => String::new(),
    }
}

/// An author, and who they made it with.
pub fn together(author: &str, co: &[Who]) -> String {
    [author.to_owned(), with(co)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A commit's message without the Co-Authored-By lines of those pictured with it, nor the rule GitHub puts over them.
pub fn without_co(message: &str, pictured: &[Who]) -> String {
    let is_co = |l: &&str| {
        let trailer = l.trim_start().get(..15).is_some_and(|start| start.eq_ignore_ascii_case("co-authored-by:"));
        let email = || l.trim_end().strip_suffix('>').and_then(|l| l.rsplit_once('<')).map(|(_, email)| email);
        trailer && email().is_some_and(|email| pictured.iter().any(|w| w.email.eq_ignore_ascii_case(email)))
    };
    let mut lines: Vec<&str> = message.lines().collect();
    let rule = lines.iter().position(|l| is_co(l)).and_then(|at| lines[..at].iter().rposition(|l| !l.trim().is_empty()));
    if let Some(rule) = rule.filter(|n| *n > 0 && lines[*n].len() > 2 && lines[*n].bytes().all(|b| b == b'-')) {
        lines.remove(rule);
    }
    lines.retain(|l| !is_co(l));
    lines.join("\n").trim().to_owned()
}

/// Someone's initials, as Adw.Avatar draws them: the first letters of their first and last words.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let first = |w: &str| {
        w.chars()
            .next()
            .map(|c| c.to_uppercase().collect::<String>())
    };
    match words.as_slice() {
        [] => String::new(),
        [one] => first(one).unwrap_or_default(),
        [a, .., b] => format!(
            "{}{}",
            first(a).unwrap_or_default(),
            first(b).unwrap_or_default()
        ),
    }
}

/// The colours Adw.Avatar puts initials on (its 14, picked by the name's g_str_hash): its gradient's top and bottom,
/// and the initials' (libadwaita's _avatar.scss).
pub fn avatar_colors(name: &str) -> (&'static str, &'static str, &'static str) {
    const COLORS: [(&str, &str, &str); 14] = [
        ("#83b6ec", "#337fdc", "#cfe1f5"),
        ("#7ad9f1", "#0f9ac8", "#caeaf2"),
        ("#8de6b1", "#29ae74", "#cef8d8"),
        ("#b5e98a", "#6ab85b", "#e6f9d7"),
        ("#f8e359", "#d29d09", "#f9f4e1"),
        ("#ffcb62", "#d68400", "#ffead1"),
        ("#ffa95a", "#ed5b00", "#ffe5c5"),
        ("#f78773", "#e62d42", "#f8d2ce"),
        ("#e973ab", "#e33b6a", "#fac7de"),
        ("#cb78d4", "#9945b5", "#e7c2e8"),
        ("#9e91e8", "#7a59ca", "#d5d2f5"),
        ("#e3cf9c", "#b08952", "#f2eade"),
        ("#be916d", "#785336", "#e5d6ca"),
        ("#c0bfbc", "#6e6d71", "#d8d7d3"),
    ];
    // (g_str_hash: djb2, as GLib has it)
    let mut h: u32 = 5381;
    for b in name.bytes() {
        h = h.wrapping_mul(33).wrapping_add(u32::from(b));
    }
    COLORS[(h % COLORS.len() as u32) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(n: u64, head: Option<&str>) -> Pull {
        Pull {
            number: n,
            title: format!("PR {n}"),
            state: Some("open".into()),
            url: format!("https://github.com/o/r/pull/{n}"),
            head: head.map(Into::into),
        }
    }

    fn said(refs: &[&str], heads: &[Pull]) -> Vec<(String, Option<RefKind>)> {
        let c = Commit { refs: refs.iter().map(|r| (*r).into()).collect(), ..Commit::default() };
        let mark = |m| match m {
            Mark::Pull { pull, .. } => (pull.number.to_string(), None),
            Mark::Ref { text, kind } => (text, Some(kind)),
        };
        marks(&c, &pull_heads(heads), None).into_iter().map(mark).collect()
    }

    #[test]
    fn a_commits_marks() {
        let refs = ["tag: v1", "origin/HEAD", "origin/feat", "HEAD -> feat", "me/x"];
        let mark = |t: &str, k| (t.to_owned(), Some(k));
        assert_eq!(
            said(&refs, &[pull(5, Some("feat"))]),
            [
                ("5".into(), None),
                mark("feat", RefKind::Head),
                mark("me/x", RefKind::Local),
                // (the one here's copy: only where it is)
                mark("origin", RefKind::Remote),
                mark("v1", RefKind::Tag),
            ]
        );
        assert_eq!(said(&["origin/main"], &[]), [mark("origin/main", RefKind::Remote)]);
        let cut = middle_cut("a-very-long-branch-name-that-goes-on", CHIP_CHARS);
        assert_eq!(cut.chars().count(), CHIP_CHARS);
        assert!(cut.starts_with("a-very-long") && cut.ends_with("that-goes-on"));
    }

    #[test]
    fn a_titles_number() {
        assert_eq!(numbered("#12 A feature"), (Some("#12".into()), "A feature".into()));
        assert_eq!(numbered("#nothing to it").0, None);
        assert_eq!(numbered("Fix #12"), (None, "Fix #12".into()));
    }

    #[test]
    fn pulls_at_refs() {
        let heads = pull_heads(&[pull(3, Some("feat")), pull(5, Some("feat")), pull(4, None)]);
        assert_eq!(heads.len(), 1);
        assert_eq!(pull_at(&heads, "origin/feat").unwrap().number, 5);
        assert_eq!(pull_at(&heads, "HEAD -> feat").unwrap().number, 5);
        assert!(pull_at(&heads, "tag: feat").is_none());
    }

    #[test]
    fn touched_order() {
        let prs = [
            pull(1, Some("a")),
            pull(2, Some("b")),
            pull(3, None),
            pull(4, None),
        ];
        let links = [
            PullLink {
                repo: None,
                number: 3,
            },
            PullLink {
                repo: Some("O/R".into()),
                number: 4,
            },
            PullLink {
                repo: Some("x/y".into()),
                number: 1,
            },
        ];
        let got: Vec<u64> = touched_pulls(&prs, Some("o/r"), &["a".into()], &[2], &links)
            .iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(got, vec![2, 1, 4, 3]);
    }

    #[test]
    fn ages() {
        assert_eq!(time_ago(100, 100), time_ago(100, 50));
        assert_ne!(time_ago(0, 7200), time_ago(0, 30));
        assert_eq!((time_ago(0, 7200), time_short(0, 7200)), ("2h ago".into(), "2h".into()));
        assert_eq!(time_short(0, 45 * 86400), "1mo");
    }

    #[test]
    fn initials_of() {
        assert_eq!(initials("Ada Lovelace King"), "AK");
        assert_eq!(initials("ada"), "A");
        assert_eq!(initials(""), "");
    }
}
