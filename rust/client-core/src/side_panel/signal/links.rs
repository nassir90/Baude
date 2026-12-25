//! Signal's links in a reply (ref_markup): which names in its text are drawn as links, and
//! how (found: plain; several matches: a count after it; looking up: faint; not found: grey; stale: amber and wavy),
//! with the logo a found one has before it. A link's address is baude-ref:<name>#<the reply's hash>.

use super::{State, names, refs::Ref};

pub const SCHEME: &str = "baude-ref:";

/// How a link's drawn, by how far its lookup got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Found,
    Several(usize),
    Pending,
    NotFound,
    Stale,
}

/// A name drawn as a link in a reply's text.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// Where in the reply's text (bytes), its backticks in it for a code span.
    pub start: usize,
    pub end: usize,
    pub code: bool,
    pub surface: String,
    pub href: String,
    pub title: String,
    pub look: Look,
    /// Its logo (REF_ICON_SVG's name), once it's found.
    pub icon: Option<&'static str>,
    /// A pull request's: drawn as its pill.
    pub pull: Option<crate::pull_links::Named>,
}

/// A reply's hash.
pub fn message_key(md: &str) -> String {
    use sha1::{Digest, Sha1};
    let digest = Sha1::digest(md.as_bytes());
    digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()[..16]
        .to_owned()
}

/// A Signal link's address for a name in a reply.
pub fn href(surface: &str, message: &str) -> String {
    let mut enc = String::new();
    for b in surface.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{SCHEME}{enc}#{message}")
}

/// A Signal link's parts: (name, reply's hash); None for any other address (decode_link).
pub fn decode(uri: &str) -> Option<(String, Option<String>)> {
    let rest = uri.strip_prefix(SCHEME)?;
    let (name, message) = rest.split_once('#').unwrap_or((rest, ""));
    let bytes = name.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&name[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some((
        String::from_utf8_lossy(&out).into_owned(),
        (!message.is_empty()).then(|| message.to_owned()),
    ))
}

/// How text's name is linked, if it is (ref_link): a git name Signal knows exactly; else one shown before it's found
/// (backticked, or strong), or found; never a cloud provider's, a plain word, nor code that isn't in the repository.
pub fn link_for(
    state: &State,
    text: &str,
    backticked: bool,
) -> Option<(Look, String, Option<&'static str>, String)> {
    link_in(state, text, backticked, None)
}

/// link_for in a reply (message: its hash): what the reader decided the name is there comes first (ref_decision_markup).
pub fn link_in(
    state: &State,
    text: &str,
    backticked: bool,
    message: Option<&str>,
) -> Option<(Look, String, Option<&'static str>, String)> {
    let key = names::key(text);
    if names::cloud_provider(&key) {
        return None;
    }
    if backticked && (*ISSUE_REF).is_match(&key) {
        return None;
    }
    let exact = state.refs.get(&key).is_some_and(|r| {
        matches!(r.kind.as_str(), "commit" | "branch" | "pr") && r.status == "resolved"
    });
    if !exact && let Some(dec) = message.and_then(|m| state.reader.decision(m, &key)) {
        return decided(&key, dec);
    }
    let r = state.refs.get(&key)?;
    let git = matches!(r.kind.as_str(), "commit" | "branch" | "pr") && r.status == "resolved";
    if !git {
        if !(backticked || state.strong.contains(&r.surface) || r.found()) {
            return None;
        }
        if r.data.plain.unwrap_or(false) {
            return None;
        }
        if !r.found()
            && names::quiet(&r.surface)
            && !(r.kind == "k8s" && state.strong.contains(&r.surface))
        {
            return None;
        }
    }
    Some(look(r))
}

/// A name as the reader placed it in a reply: where it is, or (not in the code) grey with why, an outside tool with
/// its logo; nothing if it's plain English there.
fn decided(
    surface: &str,
    d: &super::reader::Decision,
) -> Option<(Look, String, Option<&'static str>, String)> {
    let why = |w: Option<&str>| match w {
        Some("proposed") => crate::copy::say("references.proposed", &[]),
        Some("external") => crate::copy::say("references.external", &[]),
        Some("elsewhere") => crate::copy::say("references.elsewhere", &[]),
        _ => crate::copy::say("references.not_in_code", &[]),
    };
    match d.verdict.as_str() {
        "plain" => None,
        "not_in_code" => {
            let title = [Some(why(d.why.as_deref())), d.note.clone()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            if d.why.as_deref() == Some("external") {
                Some((Look::Found, title, Some("external"), surface.to_owned()))
            } else {
                Some((Look::NotFound, title, None, surface.to_owned()))
            }
        }
        _ => {
            let at = format!(
                "{}{}",
                d.path.clone().unwrap_or_default(),
                d.line.map(|n| format!(":{n}")).unwrap_or_default()
            );
            let title = [d.note.clone(), Some(at)]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let role = d.role.clone().unwrap_or_default();
            let icon = super::refs::icon(
                d.kind.as_deref().unwrap_or("symbol"),
                &Default::default(),
                &[role.as_str()],
            );
            Some((Look::Found, title, icon, surface.to_owned()))
        }
    }
}

fn look(r: &Ref) -> (Look, String, Option<&'static str>, String) {
    let l = match r.status.as_str() {
        "pending" => Look::Pending,
        "not_found" => Look::NotFound,
        "stale" => Look::Stale,
        "ambiguous" => Look::Several(r.locations.len()),
        _ => Look::Found,
    };
    let title = if r.status == "pending" {
        crate::copy::say("lookup.looking_it_up", &[])
    } else {
        r.summary()
    };
    (
        l,
        title,
        if r.found() { r.icon() } else { None },
        r.surface.clone(),
    )
}

/// The pull request a found name is.
fn pull(state: &State, surface: &str, look: Look) -> Option<crate::pull_links::Named> {
    let r = state.refs.get(surface).filter(|r| look == Look::Found && r.kind == "pr" && r.status == "resolved")?;
    let d = &r.data;
    if d.issue == Some(true) {
        return None;
    }
    let (repo, number) = (d.repo.clone()?, u64::try_from(d.number?).ok()?);
    let url = d.url.clone().filter(|u| !u.is_empty()).unwrap_or_else(|| format!("https://github.com/{repo}/pull/{number}"));
    let state = d.state.as_ref().map(|s| s.to_lowercase()).filter(|s| !s.is_empty());
    Some(crate::pull_links::Named {
        repo,
        pull: super::super::git::Pull { number, title: d.title.clone().unwrap_or_default(), state, url, head: None },
    })
}

/// What a reply's text has by itself, whatever Signal knows: its hash, its code spans and its prose, and in the prose
/// where names may be. Finding these is most of the work of its links, and is done once for a text.
pub struct Scan {
    message: String,
    parts: Vec<Part>,
}

/// A stretch of a reply outside fenced code: where it is in the text (a code span's backticks in it), and for prose what's
/// left alone in it and the names' shapes, from its start.
struct Part {
    start: usize,
    end: usize,
    code: bool,
    skip: Vec<(usize, usize)>,
    shapes: Vec<(usize, usize)>,
}

/// What a line's in, before a code block that starts in it: quotes, a list's item or two.
static FENCE_IN: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:\s|>|[-*+]\s|\d{1,9}[.)]\s)*").unwrap());

/// The marks that start or end a code block, if line does with them: ``` or ~~~, or more of them.
fn fence(line: &str) -> Option<&str> {
    let mark = line.chars().next().filter(|c| "`~".contains(*c))?;
    let (marks, after) = line.split_at(line.len() - line.trim_start_matches(mark).len());
    (marks.len() >= 3 && !(mark == '`' && after.contains('`'))).then_some(marks)
}

pub fn scan(md: &str) -> Scan {
    let mut parts = Vec::new();
    let mut at = 0;
    // (its marks, and whether it's in a quote: it ends with that)
    let mut in_fence: Option<(&str, bool)> = None;
    for line in md.split_inclusive('\n') {
        let mut start = at;
        at += line.len();
        let quoted = line.trim_start().starts_with('>');
        if let Some((opened, _)) = in_fence.filter(|(_, in_quote)| quoted || !in_quote) {
            let t = line.trim_matches(|c: char| c == '>' || c.is_whitespace());
            if t.starts_with(opened) && fence(t) == Some(t) {
                in_fence = None;
            }
            continue;
        }
        in_fence = fence(FENCE_IN.find(line).map_or(line, |m| &line[m.end()..])).map(|marks| (marks, quoted));
        if in_fence.is_some() {
            continue;
        }
        for (part, code) in names::code_split(line) {
            let end = start + if code { part.len() + 2 } else { part.len() };
            let (mut skip, mut shapes) = (Vec::new(), Vec::new());
            if !code {
                skip = skipped(&part);
                shapes.extend(TOOL_WORD.find_iter(&part).map(|m| (m.start(), m.end())));
                shapes.extend(names::plain_spans(&part).into_iter().map(|(s, e, _)| (s, e)));
            }
            parts.push(Part { start, end, code, skip, shapes });
            start = end;
        }
    }
    Scan { message: message_key(md), parts }
}

/// The names linked in a reply: code spans as a whole, and in its prose the
/// shapes rarely ordinary words and the "X tool"s; fenced code, links and addresses left alone.
pub fn links(state: &State, md: &str) -> Vec<Link> {
    links_in(state, md, &scan(md))
}

/// links, the text scanned already.
pub fn links_in(state: &State, md: &str, scan: &Scan) -> Vec<Link> {
    let message = &scan.message;
    let mut out = Vec::new();
    // (the names known that aren't one of the shapes, and those the reader linked in this reply's prose ("the job
    // runner"): only those the reply writes)
    let mut written: Vec<&str> = state
        .refs
        .keys()
        .filter(|k| md.contains(k.as_str()) && (k.contains(' ') || names::catalogue_shaped(k)))
        .map(String::as_str)
        .collect();
    let decided: std::collections::BTreeSet<&str> =
        state.reader.decisions.values().map(|d| d.surface.as_str()).collect();
    written.extend(decided.into_iter().filter(|k| {
        k.len() >= 3
            && md.contains(k)
            && state.reader.decision(message, k).is_some_and(|d| d.verdict != "plain")
    }));
    for part in &scan.parts {
        let text = &md[part.start..part.end];
        if part.code {
            if let Some((look, title, icon, surface)) =
                link_in(state, &text[1..text.len() - 1], true, Some(message))
            {
                out.push(Link {
                    start: part.start,
                    end: part.end,
                    code: true,
                    href: href(&surface, message),
                    pull: pull(state, &surface, look),
                    surface,
                    title,
                    look,
                    icon,
                });
            }
            continue;
        }
        let mut found = part.shapes.clone();
        for k in &written {
            found.extend(text.match_indices(k).map(|(i, _)| (i, i + k.len())));
        }
        found.sort_by_key(|(s, e)| (*s, std::cmp::Reverse(*e)));
        let mut taken: Vec<(usize, usize)> = Vec::new();
        for (s, e) in found {
            if part.skip.iter().chain(&taken).any(|(a, b)| s < *b && e > *a) || !word_edges(text, s, e) {
                continue;
            }
            if let Some((look, title, icon, surface)) =
                link_in(state, &text[s..e], false, Some(message))
            {
                taken.push((s, e));
                out.push(Link {
                    start: part.start + s,
                    end: part.start + e,
                    code: false,
                    href: href(&surface, message),
                    pull: pull(state, &surface, look),
                    surface,
                    title,
                    look,
                    icon,
                });
            }
        }
    }
    out.sort_by_key(|l| l.start);
    out
}

/// Replies' links as last found, for a frontend that asks at every draw: a text is scanned once, and its links looked
/// for again only once what Signal knows changed.
#[derive(Default)]
pub struct Kept(std::collections::HashMap<String, KeptReply>);

struct KeptReply {
    scan: Scan,
    /// What Signal knew (State::generation) when links was found.
    at: u64,
    links: std::rc::Rc<Vec<Link>>,
}

impl Kept {
    /// How many replies' links are kept: far more than a window shows.
    const MOST: usize = 256;

    /// The links in md (message: its message_key), by what's known now.
    pub fn links(&mut self, state: &State, md: &str, message: &str) -> std::rc::Rc<Vec<Link>> {
        if let Some(kept) = self.0.get_mut(message) {
            if kept.at != state.generation {
                kept.links = std::rc::Rc::new(links_in(state, md, &kept.scan));
                kept.at = state.generation;
            }
            return kept.links.clone();
        }
        if self.0.len() >= Self::MOST {
            self.0.clear();
        }
        let scan = scan(md);
        let links = std::rc::Rc::new(links_in(state, md, &scan));
        self.0.insert(message.to_owned(), KeptReply { scan, at: state.generation, links: links.clone() });
        links
    }

    /// Forgotten: another chat, or another folder's Signal.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Whether a name stands alone in text (no word character either side, nor a path's / or a - after it).
fn word_edges(text: &str, s: usize, e: usize) -> bool {
    let before = text[..s].chars().next_back();
    let after = text[e..].chars().next();
    !before.is_some_and(|c| c.is_alphanumeric() || "_/.@`$-".contains(c))
        && !after.is_some_and(|c| c.is_alphanumeric() || "_/-".contains(c))
}

/// Where a markdown link or a web address is, in a stretch of prose: left alone.
fn skipped(text: &str) -> Vec<(usize, usize)> {
    let re = &*LINK_OR_URL;
    re.find_iter(text).map(|m| (m.start(), m.end())).collect()
}

/// A reply's markdown with its Signal links made markdown links ([`name`](baude-ref:…)), for a frontend whose
/// markdown view draws them; the links that can't be written so (a ] or a newline in them) left as they are.
pub fn linked_markdown(md: &str, links: &[Link]) -> String {
    let mut out = String::with_capacity(md.len() + links.len() * 40);
    let mut at = 0;
    for l in links {
        if l.start < at || l.end > md.len() {
            continue;
        }
        let text = &md[l.start..l.end];
        if text.contains(['[', ']', '\n']) {
            continue;
        }
        out.push_str(&md[at..l.start]);
        out.push('[');
        out.push_str(text);
        out.push_str("](");
        out.push_str(&l.href);
        out.push(')');
        at = l.end;
    }
    out.push_str(&md[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        let mut st = State::default();
        let mut found = Ref::new("STALE_AFTER", "constant", "resolved");
        found
            .locations
            .push(super::super::Loc::new("defined", "loop.py", Some(11)));
        st.refs.insert("STALE_AFTER".into(), found);
        let mut missing = Ref::new("SVC_PREVIEW_PORT", "env", "not_found");
        missing.reason = "not in any file".into();
        st.refs.insert("SVC_PREVIEW_PORT".into(), missing);
        st.refs.insert(
            "Cloudflare".into(),
            Ref::new("Cloudflare", "external", "resolved"),
        );
        st.refs.insert(
            "SVC_RUNNER_KEY".into(),
            Ref::new("SVC_RUNNER_KEY", "env", "pending"),
        );
        st
    }

    #[test]
    fn code_is_left_alone_wherever_its_written_and_whats_after_it_isnt() {
        let names = |md: &str| links(&state(), md).len();
        assert_eq!(names("1. ```sh\n   STALE_AFTER `STALE_AFTER`\n   ```\n\n`STALE_AFTER`"), 1);
        assert_eq!(names("> ```\n> `STALE_AFTER`\n> ```\n> `STALE_AFTER`"), 1);
        assert_eq!(names("> - ```\n>   `STALE_AFTER`\n\n`STALE_AFTER`"), 1);
        assert_eq!(names("````\n```\n`STALE_AFTER`\n````\n`STALE_AFTER`"), 1);
        assert_eq!(names("```a``` `STALE_AFTER`"), 1);
    }

    #[test]
    fn names_in_a_reply() {
        let st = state();
        let md = "Waits `STALE_AFTER`; not `SVC_PREVIEW_PORT`, SVC_RUNNER_KEY plain, Cloudflare.\n```\nSTALE_AFTER\n```\n";
        let found = links(&st, md);
        let names: Vec<_> = found.iter().map(|l| (l.surface.as_str(), l.look)).collect();
        assert_eq!(
            names,
            vec![
                ("STALE_AFTER", Look::Found),
                ("SVC_PREVIEW_PORT", Look::NotFound)
            ]
        );
        assert_eq!(&md[found[0].start..found[0].end], "`STALE_AFTER`");
        let out = linked_markdown(md, &found);
        assert!(out.starts_with("Waits [`STALE_AFTER`](baude-ref:STALE_AFTER#"));
    }

    #[test]
    fn kept_links_are_found_again_when_what_is_known_changes() {
        let mut st = state();
        let md = "Waits `STALE_AFTER`. See https://x.test/STALE_AFTER and the Bash tool, then SVC_RUNNER_KEY é `STALE_AFTER`\n";
        let mut kept = Kept::default();
        let message = message_key(md);
        let first = kept.links(&st, md, &message);
        assert_eq!(*first, links(&st, md));
        assert_eq!(first.len(), 2);
        assert!(std::rc::Rc::ptr_eq(&first, &kept.links(&st, md, &message)));
        // (found since: linked in the prose too, the same as a text never seen)
        let mut key = Ref::new("SVC_RUNNER_KEY", "env", "resolved");
        key.locations.push(super::super::Loc::new("defined", "env.py", Some(3)));
        st.refs.insert("SVC_RUNNER_KEY".into(), key);
        st.generation += 1;
        let second = kept.links(&st, md, &message);
        assert_eq!(*second, links(&st, md));
        assert_eq!(second.len(), 3);
        assert_eq!(&md[second[1].start..second[1].end], "SVC_RUNNER_KEY");
    }

    #[test]
    fn addresses_round_trip() {
        let h = href("POST /v1/x", "abc");
        assert_eq!(decode(&h), Some(("POST /v1/x".into(), Some("abc".into()))));
        assert_eq!(decode("https://x"), None);
    }
}

static ISSUE_REF: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^#\d+$").unwrap());

static TOOL_WORD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\b([A-Z][A-Za-z]+|mcp__[\w-]+) tool\b").unwrap()
});

static LINK_OR_URL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\[[^\]]*\]\([^)\s]*\)|(?:https?|file)://\S+").unwrap()
});
