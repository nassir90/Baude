//! What the Git page says, as pieces both frontends draw: plain text (bold, monospace, a link, faint, coloured), a
//! ref's chip (refkinds.chip_markup) and a pull request's pill (pr_pill_markup), in one wrapping line.

use std::collections::{BTreeMap, BTreeSet};

use jiff::{Timestamp, tz::TimeZone};

use super::{Commit, Made, Pull, PullLink};
use crate::copy::{Arg, say};

/// A chip's kind, as .git-ref's are: a local branch, the checkout's (bold), a remote's, a tag, this chat's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChipKind {
    Local,
    Head,
    Remote,
    Tag,
    Chat,
}

/// One piece of a line.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Piece {
    Text(Text),
    Chip {
        text: String,
        kind: ChipKind,
    },
    /// A pull request's pill: git's merge logo and its number, in the colour of where it stands; a link to it.
    Pill(PillPiece),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Text {
    pub text: String,
    pub bold: bool,
    pub mono: bool,
    pub link: Option<String>,
    /// Said at 70% (a card's notes).
    pub faint: bool,
    /// #rrggbb (a diff's added and removed counts).
    pub color: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PillPiece {
    pub number: u64,
    pub url: String,
    pub state: Option<String>,
    /// Its tooltip (pr_title).
    pub tip: String,
}

pub type Line = Vec<Piece>;

pub fn plain(text: impl Into<String>) -> Piece {
    Piece::Text(Text {
        text: text.into(),
        ..Text::default()
    })
}

pub fn styled(text: impl Into<String>, style: impl FnOnce(&mut Text)) -> Piece {
    let mut t = Text {
        text: text.into(),
        ..Text::default()
    };
    style(&mut t);
    Piece::Text(t)
}

/// The plain text of a line (tooltips, tests).
pub fn line_text(line: &[Piece]) -> String {
    line.iter()
        .map(|p| match p {
            Piece::Text(t) => t.text.clone(),
            Piece::Chip { text, .. } => text.clone(),
            Piece::Pill(p) => p.number.to_string(),
        })
        .collect::<Vec<_>>()
        .join("")
}

/// A message said with some of its arguments as pieces of their own (bold names, monospace shas, links), the rest
/// as text: the message's words around them plain.
pub fn say_rich(key: &str, args: &[(&str, Arg)], rich: Vec<(&str, Piece)>) -> Line {
    let mut all: Vec<(&str, Arg)> = args.to_vec();
    for (i, (name, _)) in rich.iter().enumerate() {
        all.push((name, Arg::Text(format!("\u{E000}{i}\u{E001}"))));
    }
    let said = say(key, &all);
    let mut out = Vec::new();
    let mut rest = said.as_str();
    let mut rich: Vec<Option<Piece>> = rich.into_iter().map(|(_, p)| Some(p)).collect();
    while let Some(at) = rest.find('\u{E000}') {
        if at > 0 {
            out.push(plain(&rest[..at]));
        }
        let after = &rest[at + '\u{E000}'.len_utf8()..];
        let Some(end) = after.find('\u{E001}') else {
            break;
        };
        if let Some(piece) = after[..end]
            .parse::<usize>()
            .ok()
            .and_then(|i| rich.get_mut(i)?.take())
        {
            out.push(piece);
        }
        rest = &after[end + '\u{E001}'.len_utf8()..];
    }
    if !rest.is_empty() {
        out.push(plain(rest));
    }
    out
}

/// A chip's name's longest before it's cut in the middle (git.chip-chars).
pub const CHIP_CHARS: usize = 24;

/// A ref as git's log names it (HEAD -> main, origin/main, tag: v1) as a chip: its name (a long one cut in the middle,
/// its start and end what tell branches apart) and kind (git_ref_chip).
pub fn ref_chip(r: &str) -> (String, ChipKind) {
    let name = r.strip_prefix("tag: ").unwrap_or(r).replace("HEAD -> ", "");
    let kind = if r.starts_with("tag: ") {
        ChipKind::Tag
    } else if r.starts_with("HEAD") {
        ChipKind::Head
    } else if r.contains('/') && matches!(r.split('/').next(), Some("origin" | "upstream")) {
        ChipKind::Remote
    } else {
        ChipKind::Local
    };
    let chars: Vec<char> = name.chars().collect();
    let name = if chars.len() > CHIP_CHARS {
        let head = CHIP_CHARS / 2 - 1;
        let tail = CHIP_CHARS - CHIP_CHARS / 2;
        format!(
            "{}…{}",
            chars[..head].iter().collect::<String>(),
            chars[chars.len() - tail..].iter().collect::<String>()
        )
    } else {
        name
    };
    (name, kind)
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
    let mut name = r.replace("HEAD -> ", "");
    if heads.is_empty() || r.starts_with("tag: ") || name == "HEAD" {
        return None;
    }
    if name.contains('/') && matches!(name.split('/').next(), Some("origin" | "upstream")) {
        name = name
            .split_once('/')
            .map(|(_, n)| n.to_owned())
            .unwrap_or(name);
    }
    heads.get(&name)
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

/// A pull request's tooltip: owner/name#12 · where it stands · its name (pr_title).
pub fn pr_title(p: &Pull, repo: Option<&str>) -> String {
    let said = match p.state.as_deref() {
        Some("open") => Some(say("common.open", &[])),
        Some("draft") => Some(say("references.pr_draft", &[])),
        Some("changes") => Some(say("references.pr_changes_requested", &[])),
        Some("merged") => Some(say("references.pr_merged", &[])),
        Some("closed") => Some(say("references.pr_closed_unmerged", &[])),
        _ => None,
    };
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

pub fn pill(p: &Pull, repo: Option<&str>) -> Piece {
    Piece::Pill(PillPiece {
        number: p.number,
        url: p.url.clone(),
        state: p.state.clone(),
        tip: pr_title(p, repo),
    })
}

/// A log row's line (GitPage.line_markup): its refs' chips, a pull request's pill before its branch's (once each),
/// this chat's chip if it made it, then the subject.
pub fn commit_line(
    c: &Commit,
    made: bool,
    heads: &BTreeMap<String, Pull>,
    repo: Option<&str>,
) -> Line {
    let mut out = Vec::new();
    let mut done = BTreeSet::new();
    for r in &c.refs {
        if let Some(p) = pull_at(heads, r)
            && done.insert(p.number)
        {
            out.push(pill(p, repo));
            out.push(plain(" "));
        }
        let (text, kind) = ref_chip(r);
        out.push(Piece::Chip { text, kind });
        out.push(plain(" "));
    }
    if made {
        out.push(Piece::Chip {
            text: say("git.this_chat", &[]),
            kind: ChipKind::Chat,
        });
        out.push(plain(" "));
    }
    out.push(plain(c.title.clone()));
    out
}

/// A diff's added and removed lines' colours (diff.added, diff.removed: the light theme's, light and dark).
pub const ADDED: &str = "#26a269";
pub const REMOVED: &str = "#c01c28";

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

/// +12 −3, each in its colour.
pub fn delta(added: u64, removed: u64) -> Line {
    vec![
        styled(say("git.added", &[("n", added.into())]), |t| {
            t.color = Some(ADDED)
        }),
        plain(" "),
        styled(say("git.removed", &[("n", removed.into())]), |t| {
            t.color = Some(REMOVED)
        }),
    ]
}

/// A log row's caption: how long ago, then " · +12 −3" (nothing for a commit that changed nothing).
pub fn commit_meta(c: &Commit, now: i64) -> Line {
    let mut out = vec![plain(time_ago(c.at, now))];
    if c.files > 0 {
        out.push(plain(" · "));
        out.extend(delta(c.added, c.removed));
    }
    out
}

/// How long ago a time was, in short: just now, 5m ago, … 2y ago (widgets.time_ago).
pub fn time_ago(at: i64, now: i64) -> String {
    let secs = (now - at).max(0);
    for (n, key) in [
        (365 * 86400, "time.years_ago"),
        (30 * 86400, "time.months_ago"),
        (7 * 86400, "time.weeks_ago"),
        (86400, "time.days_ago"),
        (3600, "time.hours_ago"),
        (60, "time.minutes_ago"),
    ] {
        if secs >= n {
            return say(key, &[("n", (secs / n).into())]);
        }
    }
    say("time.just_now", &[])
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

/// A log row's tooltip: <sha9> · <title>, its own subject under a pull request's name, and what made it.
pub fn commit_tip(c: &Commit, made: Option<&Made>) -> String {
    let mut tip = format!("{} · {}", &c.sha[..c.sha.len().min(9)], c.title);
    if c.title != c.subject {
        tip.push('\n');
        tip.push_str(&c.subject);
    }
    if let Some(m) = made {
        tip.push('\n');
        tip.push_str(&say(
            "git.made_by_chat",
            &[("subject", m.subject.as_str().into())],
        ));
    }
    tip
}

/// Who made it, and how many files (the row's tooltip but its time's).
pub fn commit_who(c: &Commit) -> String {
    let mut parts = vec![c.author.clone()];
    if c.files > 0 {
        parts.push(say("git.in_files", &[("n", c.files.into())]));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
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

    #[test]
    fn chips() {
        assert_eq!(ref_chip("HEAD -> main"), ("main".into(), ChipKind::Head));
        assert_eq!(
            ref_chip("origin/main"),
            ("origin/main".into(), ChipKind::Remote)
        );
        assert_eq!(ref_chip("tag: v1"), ("v1".into(), ChipKind::Tag));
        assert_eq!(ref_chip("me/x").1, ChipKind::Local);
        let (cut, _) = ref_chip("a-very-long-branch-name-that-goes-on");
        assert_eq!(cut.chars().count(), CHIP_CHARS);
        assert!(cut.starts_with("a-very-long") && cut.ends_with("that-goes-on"));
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
    fn rich_splits() {
        let line = say_rich(
            "git.tracks",
            &[("track", "x".into())],
            vec![("upstream", styled("origin/main", |t| t.bold = true))],
        );
        assert!(
            line.iter()
                .any(|p| matches!(p, Piece::Text(t) if t.bold && t.text == "origin/main"))
        );
        assert!(!line_text(&line).contains('\u{E000}'));
    }

    #[test]
    fn ages() {
        assert_eq!(time_ago(100, 100), time_ago(100, 50));
        assert_ne!(time_ago(0, 7200), time_ago(0, 30));
    }

    #[test]
    fn initials_of() {
        assert_eq!(initials("Ada Lovelace King"), "AK");
        assert_eq!(initials("ada"), "A");
        assert_eq!(initials(""), "");
    }
}
