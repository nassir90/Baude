//! Signal's links in a reply (markdownview.ref_link, ref_markup): which names in its text are drawn as links, and
//! how (found: plain; several matches: a count after it; looking up: faint; not found: grey; stale: amber and wavy),
//! with the logo a found one has before it. A link's address is baude-ref:<name>#<the reply's hash>, as the Python's.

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
}

/// A reply's hash, as the Python's REF_MESSAGE has it (markdownview.message_key).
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

/// The names linked in a reply (markdownview._inline's Signal part): code spans as a whole, and in its prose the
/// shapes rarely ordinary words and the "X tool"s; fenced code, links and addresses left alone.
pub fn links(state: &State, md: &str) -> Vec<Link> {
    let message = message_key(md);
    let mut out = Vec::new();
    let mut at = 0;
    let mut in_fence = false;
    for line in md.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut pos = 0;
        for (part, code) in names::code_split(line) {
            let here = start + pos;
            let len = if code { part.len() + 2 } else { part.len() };
            if code {
                if let Some((look, title, icon, surface)) =
                    link_in(state, &part, true, Some(&message))
                {
                    out.push(Link {
                        start: here,
                        end: here + len,
                        code: true,
                        href: href(&surface, &message),
                        surface,
                        title,
                        look,
                        icon,
                    });
                }
            } else {
                let skip = skipped(&part);
                let mut taken: Vec<(usize, usize)> = Vec::new();
                let tool = &*TOOL_WORD;
                let mut found: Vec<(usize, usize, String)> = tool
                    .find_iter(&part)
                    .map(|m| (m.start(), m.end(), m.as_str().to_owned()))
                    .collect();
                found.extend(names::plain_spans(&part));
                for k in state
                    .refs
                    .keys()
                    .filter(|k| k.contains(' ') || names::catalogue_shaped(k))
                {
                    for (i, _) in part.match_indices(k.as_str()) {
                        found.push((i, i + k.len(), k.clone()));
                    }
                }
                // (and the names the reader linked in this reply's prose: "the job runner")
                let decided: std::collections::BTreeSet<&String> = state
                    .reader
                    .decisions
                    .values()
                    .map(|d| &d.surface)
                    .collect();
                for k in decided {
                    if k.len() >= 3
                        && state
                            .reader
                            .decision(&message, k)
                            .is_some_and(|d| d.verdict != "plain")
                    {
                        for (i, _) in part.match_indices(k.as_str()) {
                            found.push((i, i + k.len(), k.clone()));
                        }
                    }
                }
                found.sort_by_key(|(s, e, _)| (*s, std::cmp::Reverse(*e)));
                for (s, e, name) in found {
                    if skip.iter().any(|(a, b)| s < *b && e > *a)
                        || taken.iter().any(|(a, b)| s < *b && e > *a)
                    {
                        continue;
                    }
                    if !word_edges(&part, s, e) {
                        continue;
                    }
                    if let Some((look, title, icon, surface)) =
                        link_in(state, &name, false, Some(&message))
                    {
                        taken.push((s, e));
                        out.push(Link {
                            start: here + s,
                            end: here + e,
                            code: false,
                            href: href(&surface, &message),
                            surface,
                            title,
                            look,
                            icon,
                        });
                    }
                }
            }
            pos += len;
        }
    }
    out.sort_by_key(|l| l.start);
    out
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
