//! What ⌘K and the @ list search, and how: every
//! host's chats by their titles (the open chat's host's first), then the names the open chat's folder's glossary has,
//! ranked as you type. One list of rows for both, drawn by one row (the heads' RefRow), so
//! the two never drift apart.

use crate::{copy::say, catalogue::{Entry, Listed}, state::AppState, state::HostItem, when};

/// One name a list shows: its name, its logo (a link's SVG name) or a Bot's face, its kind's word, a dim line on
/// where it is, its full place under the pointer, when it was last touched, and what opening it does.
#[derive(Clone, Debug, PartialEq)]
pub struct RefItem {
    pub surface: String,
    /// What a row says in place of the name (a pull request's #12: its repository's the folder's).
    pub label: Option<String>,
    pub canonical: String,
    /// Its logo: one of schema/icons/links (claude for a chat).
    pub icon: Option<String>,
    /// Its kind in words (the logo says it: not shown).
    pub what: String,
    pub summary: String,
    /// What it's searched by besides its name (a chat's folder, not how long ago).
    pub place: String,
    pub tip: Option<String>,
    /// When it was last touched (seconds since 1970).
    pub at: Option<f64>,
    pub faint: bool,
    /// The host it's on (a chat's, or the open chat's for a name).
    pub host: String,
    pub target: RefTarget,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RefTarget {
    /// A chat: opened. A Bot's shows its face (its picture's stamp, to fetch it).
    Chat { item: HostItem, bot_picture: Option<String> },
    /// A name of the open chat's folder's, looked up or only listed: opened as its link is. found: as its host's
    /// catalogue has it (another host's is opened by that).
    Name { kind: String, found: Option<Box<Entry>> },
}

/// Only the most recent palette choice may open a delayed viewer.
#[derive(Default)]
pub struct Picks {
    generation: u64,
    pending: bool,
}

impl Picks {
    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = false;
    }

    pub fn begin(&mut self) -> u64 {
        self.invalidate();
        self.pending = true;
        self.generation
    }

    pub fn waiting(&self, id: u64) -> bool {
        self.pending && self.generation == id
    }

    pub fn finish(&mut self, id: u64) -> bool {
        if !self.waiting(id) { return false; }
        self.pending = false;
        true
    }
}

#[test]
fn late_schema_cannot_replace_the_newer_palette_choice() {
    let mut picks = Picks::default();
    let user = picks.begin();
    let forecast = picks.begin();
    assert!(!picks.finish(user));
    assert!(picks.finish(forecast));
    assert!(!picks.finish(user));
    let user = picks.begin();
    picks.invalidate(); // note or chat
    assert!(!picks.finish(user));
}

/// A keyboard pick follows its item across an asynchronous refresh. If it
/// vanished, stay at the same position, bounded by the new list.
pub fn refreshed_pick(previous: Option<&RefItem>, index: usize, found: &[RefItem]) -> usize {
    let Some(old) = previous else { return 0 };
    found.iter().position(|new| match (&old.target, &new.target) {
        (RefTarget::Chat { item: a, .. }, RefTarget::Chat { item: b, .. }) => a == b,
        (RefTarget::Name { kind: a, .. }, RefTarget::Name { kind: b, .. }) => {
            a == b && old.host == new.host && old.surface == new.surface && old.canonical == new.canonical
        }
        _ => false,
    }).unwrap_or_else(|| index.min(found.len().saturating_sub(1)))
}

/// Rows shown at most: ⌘K's (the @ list shows fewer: its own limit).
pub const SEARCH_LIMIT: usize = 400;

/// The folder's GitHub issues and pull requests in its catalogue (signal::live::catalogue_entries, of kinds issue and pr)
/// as #'s list draws them: #123 (what's written), its title, its logo by kind and state; the newest number first.
pub fn issue_items(
    entries: &std::collections::BTreeMap<String, Entry>,
    host: &str,
) -> Vec<RefItem> {
    let mut items: Vec<(i64, RefItem)> = entries
        .iter()
        .filter(|(_, e)| matches!(e.kind.as_str(), "issue" | "pr"))
        .filter_map(|(surface, e)| {
            let gh = e.github.as_ref();
            let number = gh.and_then(|g| g.number).or_else(|| surface.trim_start_matches('#').parse().ok())?;
            let state = gh.and_then(|g| g.state.clone()).unwrap_or_default().to_lowercase();
            let pr = e.kind == "pr";
            let icon = match (pr, state.as_str()) {
                (true, "merged") => "pr_merged",
                (true, "closed") => "pr_closed",
                (true, _) => "pr_open",
                (false, "closed") => "issue_closed",
                (false, _) => "issue",
            };
            let title = gh.and_then(|g| g.title.clone()).or_else(|| e.hint.clone()).unwrap_or_default();
            Some((
                number,
                RefItem {
                    surface: format!("#{number}"),
                    label: None,
                    canonical: format!("#{number}"),
                    icon: Some(icon.to_owned()),
                    what: say(if pr { "lookup.pull_request" } else { "lookup.issue" }, &[]),
                    summary: title.clone(),
                    place: title,
                    tip: gh.and_then(|g| g.url.clone()),
                    at: None,
                    faint: state == "closed" || state == "merged",
                    host: host.to_owned(),
                    target: RefTarget::Name { kind: e.kind.clone(), found: None },
                },
            ))
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().map(|(_, i)| i).collect()
}

/// #'s list for what's typed after the #: a number, those it starts; words, those whose title has each.
pub fn issue_search(items: &[RefItem], q: &str) -> Vec<RefItem> {
    let q = q.trim().to_lowercase();
    if q.chars().all(|c| c.is_ascii_digit()) {
        return items.iter().filter(|i| i.surface[1..].starts_with(&q)).cloned().collect();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    items.iter().filter(|i| words.iter().all(|w| i.place.to_lowercase().contains(w))).cloned().collect()
}

/// The marks a box's list comes up for: @ (names), + (a notebook's pages), # (GitHub's issues and pull requests).
/// Whether mark, just typed at byte at of value, starts its list: @ and + at a word's start, # anywhere (what's typed
/// after it says if it asks: issue_query).
pub fn mark_starts(value: &str, at: usize, mark: char) -> bool {
    mark == '#' || value[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c))
}

/// What's been typed after the list's mark at byte at, the caret at caret, if it's still asking (else the list goes):
/// @'s word (at_word); +'s page name (letters, digits, . - _ :); #'s query where issue_query says it asks, on its line.
pub fn mark_word(value: &str, at: usize, caret: usize, mark: char) -> Option<String> {
    match mark {
        '+' => {
            let typed = value.get(at + 1..caret.max(at + 1))?;
            (caret > at && value.get(at..at + 1) == Some("+") && typed.chars().all(|c| c.is_alphanumeric() || "_.-:".contains(c)))
                .then(|| typed.to_owned())
        }
        '#' => {
            let line_start = value[..at].rfind('\n').map_or(0, |n| n + 1);
            let before = value.get(line_start..caret)?;
            (value.get(at..at + 1) == Some("#") && caret > at)
                .then(|| issue_query(before, at - line_start))
                .flatten()
        }
        _ => at_word(value, at, caret),
    }
}

/// What a # at byte at of a line asks GitHub's list for, the line typed as far as the caret (before); None if it asks
/// for nothing: it isn't at the line's start (past its quote and list marks) or after a space or
/// an opening bracket (C#, an address's, &#39;); a space or another # follows it (a heading's); it's in a heading; or
/// it's a number and a space after it (#1 priority: said, and on to what's next).
pub fn issue_query(before: &str, at: usize) -> Option<String> {
    let rest = before.get(at + 1..)?;
    let opened = before[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{<".contains(c));
    if !opened || rest.starts_with(char::is_whitespace) || rest.starts_with('#') {
        return None;
    }
    let lead = issue_lead(before);
    let heading = {
        let from = &before[lead..];
        let hashes = from.chars().take_while(|c| *c == '#').count();
        (1..=6).contains(&hashes) && from[hashes..].starts_with(char::is_whitespace)
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if (at > lead && heading) || (digits > 0 && rest[digits..].starts_with(char::is_whitespace)) {
        return None;
    }
    Some(rest.to_owned())
}

/// Where a line's text starts past its quote marks, its list marker and a task's box: a #
/// there is first on its line.
fn issue_lead(line: &str) -> usize {
    let mut at = line.len() - line.trim_start().len();
    while line[at..].starts_with('>') {
        at += 1;
        at += line[at..].len() - line[at..].trim_start().len();
    }
    let rest = &line[at..];
    let marker = if rest.starts_with(['-', '*', '+']) {
        1
    } else {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(['.', ')']) { digits + 1 } else { 0 }
    };
    if marker > 0 && rest[marker..].starts_with(char::is_whitespace) {
        at += marker;
        at += line[at..].len() - line[at..].trim_start().len();
        let boxed = &line[at..];
        if boxed.len() >= 3 && boxed.starts_with('[') && matches!(&boxed[1..3], " ]" | "x]" | "X]") && boxed[3..].starts_with(char::is_whitespace) {
            at += 3;
            at += line[at..].len() - line[at..].trim_start().len();
        }
    }
    at
}

/// A line's first # with nothing typed after it yet: its list waits to see (a heading's, as like as not).
pub fn issue_waits(value: &str, at: usize, typed: &str) -> bool {
    typed.is_empty() && value[value[..at].rfind('\n').map_or(0, |n| n + 1)..at].trim().is_empty()
}

/// +'s list as rows (crate::record::pages::link_items): each item's canonical the link it's written as.
#[cfg(not(target_arch = "wasm32"))]
pub fn page_items(pages: &std::collections::BTreeMap<String, String>, page: &str, query: &str) -> Vec<RefItem> {
    crate::record::pages::link_items(pages, page, query)
        .into_iter()
        .map(|p| RefItem {
            surface: p.name.clone(),
            label: None,
            canonical: p.link,
            icon: Some("page".to_owned()),
            what: p.what.to_owned(),
            summary: p.summary,
            place: p.name,
            tip: None,
            at: None,
            faint: false,
            host: String::new(),
            target: RefTarget::Name { kind: "page".to_owned(), found: None },
        })
        .collect()
}

/// How many pages +'s list has (not counting a new one), for its foot.
pub fn pages_found(items: &[RefItem]) -> usize {
    let new = say("record.new_sub_page", &[]);
    items.iter().filter(|p| p.what != new).count()
}

/// A list's foot: +'s, how many pages, or that none's named that yet (recordnotes'); the rest, matched out of all.
pub fn list_foot(mark: char, matched: usize, total: usize) -> String {
    match (mark, matched) {
        ('+', 0) => say("record.no_page_named", &[]),
        ('+', n) => say("record.page_count", &[("n", n.into())]),
        _ => say("glossary.count", &[("matched", (matched as i64).into()), ("total", (total as i64).into())]),
    }
}

/// What a pick from mark's list writes in place of what was typed: a page, its link ([[+Ideas]]); an issue, its
/// number; a name, @name (mention). A space after each.
pub fn written(mark: char, item: &RefItem) -> String {
    match mark {
        '+' => format!("[[{}]] ", item.canonical),
        '#' => format!("{} ", item.canonical),
        _ => mention(item),
    }
}

/// A name's card's line under its row: what it is and its full place.
pub fn card_about(item: &RefItem) -> String {
    [item.what.as_str(), item.tip.as_deref().unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

const RECENT_STEPS: [f64; 4] = [3600.0, 86400.0, 7.0 * 86400.0, 30.0 * 86400.0];
const WORD_SEPS: &str = "./_-: \t\n\r";

/// Every host's chats, newest first (MetaNames._chat_cache).
pub fn chat_items(app: &AppState) -> Vec<RefItem> {
    let mut out = Vec::new();
    for (key, remote) in &app.hosts.remotes {
        let here = remote.mine();
        let host_name = remote.label().map(str::to_owned).unwrap_or_else(|| key.clone());
        for chat in &remote.chats {
            let name = crate::desktop::chat_title(chat);
            if name.is_empty() || chat.draft == Some(true) {
                continue;
            }
            let folder = chat.cwd.clone().flatten().unwrap_or_default();
            let mut place = if folder.is_empty() { say("chats.no_folder", &[]) } else { folder.clone() };
            let mut leaf = place.trim_end_matches('/').rsplit('/').next().unwrap_or(&place).to_owned();
            if !here {
                place = format!("{host_name} · {place}");
                leaf = format!("{host_name} · {leaf}");
            }
            let at = chat.updated.clone().flatten().and_then(|n| n.as_f64());
            let ago = at.map(when::time_ago).unwrap_or_default();
            let bot = chat.bot.clone().flatten();
            out.push(RefItem {
                surface: name,
                label: None,
                canonical: String::new(),
                icon: Some("claude".into()),
                what: say(if bot.is_some() { "sidebar.bot" } else { "chats.chat" }, &[]),
                summary: if ago.is_empty() { leaf } else { format!("{leaf} · {ago}") },
                place: place.clone(),
                tip: Some(place),
                at,
                faint: false,
                host: key.clone(),
                target: RefTarget::Chat {
                    item: HostItem { host: key.clone(), id: chat.id.clone() },
                    bot_picture: bot.and_then(|b| b.picture.flatten()).map(|p| p.to_string()),
                },
            });
        }
    }
    out.sort_by(|a, b| b.at.partial_cmp(&a.at).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Every host's chats, and the host ranked first: the open chat's, else this machine's (the folder's names:
/// folder_names).
pub fn chats_space(app: &AppState, open: Option<&HostItem>) -> (Vec<RefItem>, String) {
    let host = open.map(|i| i.host.clone()).or_else(|| mine(app)).unwrap_or_default();
    (chat_items(app), host)
}

/// This machine's host.
pub fn mine(app: &AppState) -> Option<String> {
    app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone())
}

/// The open chat's folder, as its host lists it (or as it's attached there).
pub fn open_folder(app: &AppState, open: &HostItem) -> Option<String> {
    app.session(open)?.cwd.clone().flatten().filter(|f| !f.is_empty())
}

/// The text an item goes in the box as: @name, or @{a name} when it has spaces; a space after.
/// A name as it's written: @name, or @{a name} with spaces (no space after).
pub fn mention_text(surface: &str) -> String {
    if surface.contains(char::is_whitespace) { format!("@{{{surface}}}") } else { format!("@{surface}") }
}

pub fn mention(item: &RefItem) -> String {
    format!("{} ", mention_text(&item.surface))
}

/// The @word the caret is in, if a list's on: `at` (where its @ is, a byte offset in text) still an @ at or before
/// the caret, no new line between, not in code; what's typed after it (a { opening a spaced name dropped).
pub fn at_word(text: &str, at: usize, caret: usize) -> Option<String> {
    let typed = text.get(at..caret.max(at))?;
    let chars = text[..at].chars().count();
    (caret > at && typed.starts_with('@') && !typed.contains('\n') && !in_code(text, chars))
        .then(|| typed[1..].trim_start_matches('{').to_owned())
}

/// Whether an @ just typed at byte `at` starts a word (a line's start, after a space or an opening bracket or quote):
/// only then does the @ list come up.
pub fn at_starts_word(text: &str, at: usize) -> bool {
    text.get(at..).is_some_and(|t| t.starts_with('@'))
        && text[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c))
}

/// A folder's names on this machine as they're known now: those its glossary looked up, and the catalogue Signal last
/// read of it, if it has. Reads the disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn palette_names(folder: &str, host: &str) -> Vec<RefItem> {
    palette_names_at(crate::side_panel::signal::glossary::place(folder), host)
}

/// Record also retains the resolved checkout for the Signal reader.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn palette_names_at(place: crate::side_panel::signal::glossary::Place, host: &str) -> Vec<RefItem> {
    use crate::side_panel::signal::{Signal, glossary};
    let signal = Signal::cached(&place);
    let root = place.top.clone().unwrap_or_default();
    let saved = glossary::Glossary::new(place).load_all();
    let mut saved: std::collections::BTreeMap<_, _> = saved.into_iter().filter(|r| r.found()).map(|r| (r.surface.clone(), r)).collect();
    let listed: Vec<_> = signal.iter().flat_map(|s| s.palette_refs()).collect();
    // (one looked up that GitHub's list has too is there by the list's: "#12" is acme/garden#12)
    let on_github: std::collections::HashSet<_> = listed.iter().filter(|(_, e)| e.github.is_some()).map(|(r, _)| r.surface.clone()).collect();
    saved.retain(|_, r| !on_github.contains(&r.canonical));
    let mut names = Vec::new();
    for (active, entry) in listed {
        let kept = preferred_name(saved.remove(&active.surface), active);
        names.push(if kept.data.catalogue == Some(true) {
            entry_item(&kept.surface, "", entry, host)
        } else {
            let at = entry.at;
            let item = saved_item(&kept, &root, host);
            RefItem { at: item.at.or(at), ..item }
        });
    }
    names.extend(saved.values().map(|r| saved_item(r, &root, host)));
    name_repositories(&mut names);
    names
}

/// With pull requests and issues of more than one repository, each says which it's of: #12 may be in both.
fn name_repositories(names: &mut [RefItem]) {
    let repo = |item: &RefItem| {
        item.label.as_ref()?;
        Some(item.surface.rsplit_once('#')?.0.to_owned())
    };
    let repos: std::collections::HashSet<_> = names.iter().filter_map(repo).collect();
    if repos.len() < 2 {
        return;
    }
    for item in names {
        if let Some(repo) = repo(item) {
            item.summary = format!("{} · {repo}", item.summary);
        }
    }
}

/// A running object takes precedence over its saved manifest, but not an unrelated symbol.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn preferred_name(
    saved: Option<crate::side_panel::signal::refs::Ref>,
    active: crate::side_panel::signal::refs::Ref,
) -> crate::side_panel::signal::refs::Ref {
    let running = active.kind == "k8s" && active.data.name.is_some() && active.data.kind.is_some();
    saved.filter(|r| !running || (r.kind != "k8s" && r.status != "stale")).unwrap_or(active)
}

/// A name looked up: its line, and when the file it's in last changed.
#[cfg(not(target_arch = "wasm32"))]
fn saved_item(r: &crate::side_panel::signal::refs::Ref, root: &str, host: &str) -> RefItem {
    let file = r.locations.iter().find(|l| !l.path.is_empty()).map(|l| std::path::Path::new(root).join(&l.path));
    let changed = |p: &std::path::PathBuf| Some(p.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64());
    RefItem {
        what: crate::side_panel::signal::refs::kind_word(&r.kind),
        summary: r.line(),
        place: r.line(),
        canonical: r.canonical.clone(),
        icon: r.icon().map(str::to_owned),
        surface: r.surface.clone(),
        label: None,
        tip: file.as_ref().map(|p| p.to_string_lossy().into_owned()),
        at: file.as_ref().and_then(changed),
        faint: false,
        host: host.to_owned(),
        target: RefTarget::Name { kind: r.kind.clone(), found: None },
    }
}

/// A name of a host's catalogue: its logo, where it is (a file, its folder), when it last changed; a pull request or
/// an issue, #12 and its title.
fn entry_item(surface: &str, canonical: &str, entry: Entry, host: &str) -> RefItem {
    let github = entry.github.as_ref().filter(|_| matches!(entry.kind.as_str(), "issue" | "pr"));
    let label = github.and_then(|g| g.number).map(|n| format!("#{n}"));
    let title = github.and_then(|g| g.title.clone());
    let (what, place) = entry.sources.first().cloned().unwrap_or_default();
    let icon = entry.icon.clone().or_else(|| Some(match entry.kind.as_str() {
        "branch" => "git",
        "symbol" => "code",
        kind => kind,
    }.to_owned()));
    RefItem {
        surface: surface.to_owned(),
        label,
        canonical: canonical.to_owned(),
        icon,
        what,
        place: title.clone().unwrap_or_else(|| if place.is_empty() { entry.summary.clone() } else { place }),
        summary: title.unwrap_or_else(|| entry.summary.clone()),
        tip: entry.path.clone().or_else(|| github.and_then(|g| g.url.clone())),
        at: entry.at,
        faint: false,
        host: host.to_owned(),
        target: RefTarget::Name { kind: entry.kind.clone(), found: Some(Box::new(entry)) },
    }
}

/// A host's catalogue as @ and ⌘K list it.
pub fn listed_items(listed: Vec<Listed>, host: &str) -> Vec<RefItem> {
    let mut names: Vec<_> = listed.into_iter().map(|l| entry_item(&l.surface, &l.canonical, l.entry, host)).collect();
    name_repositories(&mut names);
    names
}

fn at_word_start(name: &str, w: &str, mut i: usize) -> bool {
    loop {
        if i == 0 || name[..i].chars().next_back().is_some_and(|c| WORD_SEPS.contains(c)) {
            return true;
        }
        // (past the char it was found at, whole: a byte in the middle of one is no place to slice)
        let next = i + name[i..].chars().next().map_or(1, char::len_utf8);
        match name[next..].find(w) {
            Some(j) => i = next + j,
            None => return false,
        }
    }
}

/// How well one typed word matches a name, lower better, or None.
fn word_rank(name: &str, canon: &str, extra: &str, w: &str) -> Option<u8> {
    if let Some(i) = name.find(w) {
        return Some(if i == 0 { 0 } else if at_word_start(name, w, i) { 1 } else { 2 });
    }
    if !canon.is_empty() && canon.contains(w) {
        return Some(3);
    }
    let mut it = name.chars();
    if w.chars().all(|ch| it.any(|c| c == ch)) {
        return Some(4);
    }
    extra.contains(w).then_some(5)
}

fn recency(at: Option<f64>, now: f64) -> usize {
    match at {
        None => RECENT_STEPS.len(),
        Some(when) => RECENT_STEPS.iter().position(|step| now - when < *step).unwrap_or(RECENT_STEPS.len()),
    }
}

/// An item's rank for what's typed, lower better, or None.
fn rank(item: &RefItem, words: &[&str], joined: &str, now: f64) -> Option<(u8, u32, u8, u8, usize, i64, usize)> {
    // (a pull request by its number: its repository's name is in every one's, and found last)
    let name = match item.label.as_deref() {
        Some(label) if joined.starts_with('#') => label.to_lowercase(),
        Some(label) => label.trim_start_matches('#').to_lowercase(),
        None => item.surface.to_lowercase(),
    };
    if words.is_empty() {
        let step = recency(item.at, now);
        let newest = if step < RECENT_STEPS.len() { -(item.at.unwrap_or(0.0) as i64) } else { 0 };
        return Some((0, 0, 0, 0, step, newest, name.chars().count()));
    }
    let canon = if item.canonical.is_empty() && item.label.is_some() { &item.surface } else { &item.canonical }.to_lowercase();
    let extra = format!("{} {}", item.place, item.what).to_lowercase();
    let mut ranks = Vec::new();
    for w in words {
        ranks.push(word_rank(&name, &canon, &extra, w)?);
    }
    let at: Vec<Option<usize>> = words.iter().map(|w| name.find(w)).collect();
    let in_order = at.iter().all(Option::is_some) && at.windows(2).all(|p| p[0] <= p[1]);
    Some((
        *ranks.iter().max().unwrap_or(&0),
        ranks.iter().map(|r| u32::from(*r)).sum(),
        u8::from(name != joined),
        u8::from(!in_order),
        recency(item.at, now),
        0,
        name.chars().count(),
    ))
}

/// The items matching what's typed, best first (the open chat's host's first, a fainter one last), at most limit; and
/// how many matched (SearchSpace.search with MetaNames.later).
pub fn search<'a>(items: impl IntoIterator<Item = &'a RefItem>, q: &str, limit: usize, host: &str) -> (Vec<RefItem>, usize) {
    let q = q.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let joined = words.join(" ");
    let now = when::now();
    let mut ranked: Vec<_> = items
        .into_iter()
        .filter_map(|it| {
            let r = rank(it, &words, &joined, now)?;
            Some(((it.faint, it.host != host, r, it.surface.to_lowercase()), it))
        })
        .collect();
    let matched = ranked.len();
    ranked.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    (ranked.into_iter().take(limit).map(|(_, it)| it.clone()).collect(), matched)
}

/// Where what was typed is in text (any case), as character ranges, merged; letters: a word not in
/// it whole found letter by letter, in order (as ⌘K matches).
pub fn find_spans(text: &str, words: &[&str], letters: bool) -> Vec<(usize, usize)> {
    // (a char for a char, so the spans index the text's own chars: "İ" lowercases to two)
    let lower = |t: &str| -> Vec<char> { t.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect() };
    let low = lower(text);
    let mut spans = Vec::new();
    for w in words {
        let w = lower(w);
        if w.is_empty() {
            continue;
        }
        let mut found = false;
        let mut i = 0;
        while i + w.len() <= low.len() {
            if low[i..i + w.len()] == w[..] {
                spans.push((i, i + w.len()));
                i += w.len();
                found = true;
            } else {
                i += 1;
            }
        }
        if !found && letters {
            let (mut at, mut pos) = (Vec::new(), 0);
            let all = w.iter().all(|ch| match low[pos..].iter().position(|c| c == ch) {
                Some(p) => {
                    at.push((pos + p, pos + p + 1));
                    pos += p + 1;
                    true
                }
                None => false,
            });
            if all {
                spans.extend(at);
            }
        }
    }
    spans.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in spans {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    #[test]
    fn issues_listed_newest_first_and_searched_by_number_or_title() {
        use crate::side_panel::signal::{live::Entry, refs::RefPr};
        let entry = |kind: &str, n: i64, title: &str, state: &str| Entry {
            kind: kind.into(),
            github: Some(RefPr { number: Some(n), title: Some(title.into()), state: Some(state.into()), ..Default::default() }),
            ..Default::default()
        };
        let entries = std::collections::BTreeMap::from([
            ("#7".to_owned(), entry("issue", 7, "Crash on start", "open")),
            ("#12".to_owned(), entry("pr", 12, "Fix the crash", "merged")),
            ("main".to_owned(), Entry { kind: "branch".into(), ..Default::default() }),
        ]);
        let items = issue_items(&entries, "h");
        assert_eq!(items.iter().map(|i| i.surface.as_str()).collect::<Vec<_>>(), ["#12", "#7"]);
        assert_eq!(items[0].icon.as_deref(), Some("pr_merged"));
        assert_eq!(issue_search(&items, "1").len(), 1);
        assert_eq!(issue_search(&items, "crash").len(), 2);
        assert_eq!(issue_search(&items, "fix crash")[0].surface, "#12");
    }

    use super::*;

    fn item(name: &str, at: Option<f64>, host: &str) -> RefItem {
        RefItem {
            surface: name.into(),
            label: None,
            canonical: String::new(),
            icon: None,
            what: "Chat".into(),
            summary: String::new(),
            place: String::new(),
            tip: None,
            at,
            faint: false,
            host: host.into(),
            target: RefTarget::Name { kind: "x".into(), found: None },
        }
    }

    #[test]
    fn at_pick_follows_the_third_name_when_a_name_arrives_above_it() {
        let mut found = ["Birch", "Elm", "Fir", "Oak"].map(|s| item(s, None, "local")).to_vec();
        let old = found[2].clone();
        found.insert(0, item("Ash", None, "local"));
        let pick = refreshed_pick(Some(&old), 2, &found);
        assert_eq!(pick, 3);
        assert_eq!(found[pick].surface, "Fir");
        found.remove(pick);
        assert_eq!(refreshed_pick(Some(&old), 2, &found), 2);
        assert_eq!(refreshed_pick(Some(&old), 2, &found[..2]), 1);
        assert_eq!(refreshed_pick(Some(&old), 2, &[]), 0);
    }

    #[test]
    fn palette_pick_follows_the_third_page_when_a_page_arrives_above_it() {
        let page = |name| RefItem {
            target: RefTarget::Name { kind: "page".into(), found: None },
            ..item(name, None, "")
        };
        let mut found = ["Brief", "Draft", "Plan", "Review"].map(page).to_vec();
        let old = found[2].clone();
        found.insert(0, page("Agenda"));
        let pick = refreshed_pick(Some(&old), 2, &found);
        assert_eq!(pick, 3);
        assert_eq!(found[pick].surface, "Plan");
        assert_eq!(refreshed_pick(None, 2, &found), 0);
    }

    #[test]
    fn ranks_as_python_did() {
        let items = vec![item("relay_gen_job", None, "h"), item("job relay", None, "h"), item("prelayed", None, "h"), item("Relay", None, "other")];
        let (shown, n) = search(&items, "relay job", 10, "h");
        assert_eq!(n, 2);
        assert_eq!(shown[0].surface, "relay_gen_job", "every word at a word's start, in order");
        let (shown, _) = search(&items, "relay", 10, "h");
        assert_eq!(shown.last().unwrap().surface, "Relay", "another host's after the open chat's host's");
        assert_eq!(find_spans("Relay gen job", &["job", "rgj"], true), vec![(0, 1), (6, 7), (10, 13)]);
    }
}

/// Whether char offset `at` in text is in code (a ``` block, or a `span` on its line): an @ there is a decorator's,
/// an address's, not a name's (tildes not counted).
pub fn in_code(text: &str, at: usize) -> bool {
    let before: String = text.chars().take(at).collect();
    let mut fenced = false;
    let mut line = "";
    for l in before.split('\n') {
        if l.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        line = l;
    }
    fenced || line.matches('`').count() % 2 == 1
}

#[cfg(test)]
mod code_tests {
    use super::*;

    #[test]
    fn glossary_search_counts_all_matches_and_keeps_the_open_host_first() {
        let row = |host: &str| RefItem {
            surface: "Deploy API".into(), label: None, canonical: String::new(), icon: None,
            what: "service".into(), summary: String::new(), place: "sandbox".into(),
            tip: None, at: None, faint: false, host: host.into(),
            target: RefTarget::Name { kind: "service".into(), found: None },
        };
        let items = [row("other"), row("open")];
        let (shown, count) = search(&items, "api sandbox DEPLOY", 1, "open");
        assert_eq!(count, 2);
        assert_eq!(shown, [items[1].clone()]);
        assert_eq!(search(&items, "API missing", 1, "open").1, 0);
        assert_eq!(find_spans("Deploy API", &["api", "deploy"], true), [(0, 6), (7, 10)]);
    }

    #[test]
    fn non_ascii_names_dont_panic() {
        assert!(word_rank("xéé", "", "", "é").is_some());
        let spans = find_spans("İstanbul İzmir", &["iz"], true);
        assert!(spans.iter().all(|&(_, b)| b <= "İstanbul İzmir".chars().count()));
    }

    #[test]
    fn code_is_code() {
        assert!(in_code("```\n@x", 6));
        assert!(!in_code("```\na\n```\n@x", 12));
        assert!(in_code("a `@x", 4));
        assert!(!in_code("a @x", 3));
    }

    #[test]
    fn an_at_word_is_what_is_typed_after_its_at_till_a_new_line_or_code() {
        assert!(at_starts_word("hi @", 3));
        assert!(at_starts_word("@", 0));
        assert!(at_starts_word("(@", 1));
        assert!(!at_starts_word("me@", 2));
        assert_eq!(at_word("hi @ba", 3, 6).as_deref(), Some("ba"));
        assert_eq!(at_word("hi @{a b", 3, 8).as_deref(), Some("a b"));
        assert_eq!(at_word("hi @ba\nx", 3, 8), None);
        assert_eq!(at_word("hi @ba", 3, 3), None);
        assert_eq!(at_word("`x @ba", 3, 6), None);
    }
}

