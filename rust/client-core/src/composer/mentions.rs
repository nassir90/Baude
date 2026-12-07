//! @'s list over the box (chatinput.ChatRefCompleter, metalook.RefCompleter, baudemeta.MetaNames, lookup.SearchSpace):
//! every host's chats by their titles, then the names the open chat's folder has (its host's catalogue: files,
//! branches, Kubernetes objects, workloads, databases, pull requests and issues), each drawn as one row (widgets.RefRow:
//! its kind's icon or a Bot's picture, its name plain, a dim line saying only where and when), ranked as it's typed,
//! the latest touched first with nothing typed. The rows shown are capped (LIMIT); the count says them all.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use super::text::{chars, in_code};
use crate::copy::say;

/// Rows shown at most; the foot still says how many matched (widgets.PickList.LIMIT).
pub const LIMIT: usize = 100;
/// How lately an item was touched, in steps: within the hour, the day, the week, the month (lookup.RECENT_STEPS).
const RECENT_STEPS: [f64; 4] = [3600.0, 86400.0, 7.0 * 86400.0, 30.0 * 86400.0];

/// One name the list offers (a SearchSpace item).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RefItem {
    /// What's put in as @surface.
    pub surface: String,
    /// What the row says, if not its surface (a pull request's number).
    pub label: Option<String>,
    pub canonical: String,
    /// Its kind's icon key (RefIcon's: "claude" for a chat, "file", "branch", …).
    pub icon: String,
    /// Its kind in words (searched, never shown: the icon says it).
    pub what: String,
    /// The dim line: where it is (and when, for a chat).
    pub summary: String,
    /// What's searched as where it is (a chat's folder).
    pub place: String,
    /// The dim line's tooltip (a chat's whole folder).
    pub tip: Option<String>,
    /// When it was last touched (epoch seconds).
    pub at: Option<f64>,
    /// A place's older version: fainter, listed after.
    pub faint: bool,
    /// A chat's (or Bot's) host key and id; a Bot's picture is drawn in the icon's place.
    pub chat: Option<(String, String)>,
    pub bot: bool,
    /// The host it's from (another host's chats come after this one's).
    pub host: Option<String>,
}

impl RefItem {
    pub fn name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.surface)
    }

    /// One from the host's catalogue (lookup.items' dicts).
    pub fn from_catalogue(item: &Value) -> Option<Self> {
        let surface = item["surface"].as_str()?.to_owned();
        let summary = item["summary"].as_str().unwrap_or("").to_owned();
        let what = item["what"].as_str().unwrap_or("").to_owned();
        let entry = &item["entry"];
        let at = item["at"]
            .as_f64()
            .or_else(|| entry["at"].as_f64())
            .or_else(|| {
                let updated = entry["github"]["updated"].as_str()?;
                let at: jiff::Timestamp = updated.parse().ok()?;
                Some(at.as_millisecond() as f64 / 1000.0)
            });
        Some(Self {
            label: item["label"].as_str().map(str::to_owned),
            canonical: item["canonical"].as_str().unwrap_or("").to_owned(),
            icon: item["icon"].as_str().unwrap_or("file").to_owned(),
            place: item["where"].as_str().unwrap_or(&summary).to_owned(),
            tip: item["tip"].as_str().map(str::to_owned),
            faint: item["faint"] == true,
            host: item["host"].as_str().map(str::to_owned),
            surface,
            summary: if summary == what {
                String::new()
            } else {
                summary
            },
            what,
            at,
            ..Self::default()
        })
    }
}

/// A chat's row (MetaNames._chat_cache): its title (a Bot's name), and a line saying where and when only: its folder's
/// last part, after its host's name when that isn't this one, then how long ago.
pub struct ChatRef<'a> {
    pub host: &'a str,
    /// The host's name as the status bar says it; None for this machine's.
    pub host_name: Option<&'a str>,
    pub id: &'a str,
    pub title: &'a str,
    pub bot: bool,
    /// The folder as it's said (~/projects/x), or None.
    pub folder: Option<String>,
    pub at: f64,
}

/// How long ago, in short: just now, 5m ago, 3h ago, 2d ago, 3w ago, 5mo ago, 2y ago (widgets.time_ago).
pub fn ago(at: f64, now: f64) -> String {
    let secs = (now - at).max(0.0) as u64;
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

/// A folder's last part ("~/projects/x" → "x").
pub fn folder_leaf(folder: &str) -> &str {
    folder
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(folder)
}

pub fn chat_item(chat: &ChatRef, now: f64) -> RefItem {
    let mut place = chat
        .folder
        .clone()
        .unwrap_or_else(|| say("chats.no_folder", &[]));
    let mut leaf = folder_leaf(&place).to_owned();
    if let Some(name) = chat.host_name {
        place = format!("{name} · {place}");
        leaf = format!("{name} · {leaf}");
    }
    RefItem {
        surface: chat.title.to_owned(),
        icon: "claude".into(),
        what: if chat.bot {
            say("sidebar.bot", &[])
        } else {
            say("chats.chat", &[])
        },
        summary: format!("{leaf} · {}", ago(chat.at, now)),
        tip: Some(place.clone()),
        place,
        at: Some(chat.at),
        chat: Some((chat.host.to_owned(), chat.id.to_owned())),
        bot: chat.bot,
        host: Some(chat.host.to_owned()),
        ..RefItem::default()
    }
}

fn recency(at: Option<f64>, now: f64) -> usize {
    match at {
        None => RECENT_STEPS.len(),
        Some(at) => {
            let age = now - at;
            RECENT_STEPS
                .iter()
                .position(|step| age < *step)
                .unwrap_or(RECENT_STEPS.len())
        }
    }
}

fn at_word_start(name: &str, i: usize) -> bool {
    let before = name[..i].chars().last();
    let at = name[i..].chars().next();
    match before {
        None => true,
        Some(c) if ".-/_: ".contains(c) => true,
        Some(c) => c.is_lowercase() && at.is_some_and(char::is_uppercase),
    }
}

/// How well one typed word matches a name (lower is better), or None (lookup.ref_palette_word).
fn word_rank(name: &str, original: &str, canon: &str, extra: &str, w: &str) -> Option<u8> {
    if let Some(i) = name.find(w) {
        if i == 0 {
            return Some(0);
        }
        // (a capital starts a word in the name as written)
        let start = at_word_start(name, i)
            || original
                .get(i..)
                .is_some_and(|s| s.starts_with(char::is_uppercase));
        return Some(if start { 1 } else { 2 });
    }
    if !canon.is_empty() && canon.contains(w) {
        return Some(3);
    }
    let mut it = name.chars();
    if w.chars().all(|c| it.any(|n| n == c)) {
        return Some(4);
    }
    if extra.contains(w) {
        return Some(5);
    }
    None
}

/// The items, lowercased once for each keystroke's search (lookup.SearchSpace._build_rows): made again only as the
/// chats or the catalogue change, never with each key (#534).
#[derive(Default)]
pub struct Space {
    items: Vec<RefItem>,
    rows: Vec<(String, String, String, String)>,
    /// The open chat's host: other hosts' chats come after its names.
    pub host: Option<String>,
    /// More of the catalogue is coming (the list's dots).
    pub busy: bool,
}

/// (chats first with nothing typed, faint, another host's, then the match's own rank).
type Key = (u8, bool, bool, (u8, u8, u8, u8, usize, i64, usize));

impl Space {
    pub fn new(items: Vec<RefItem>, host: Option<String>, busy: bool) -> Self {
        let rows = items
            .iter()
            .map(|it| {
                (
                    it.name().to_lowercase(),
                    it.canonical.to_lowercase(),
                    format!("{} {}", it.place, it.what).to_lowercase(),
                    it.surface.to_lowercase(),
                )
            })
            .collect();
        Self {
            items,
            rows,
            host,
            busy,
        }
    }

    pub fn items(&self) -> &[RefItem] {
        &self.items
    }

    /// The items matching q, best first, at most limit, and how many matched (SearchSpace.search with MetaNames'
    /// later): nothing typed, the latest touched first, chats before other names (P283); typed, every word must match
    /// and the worst decides, then all together, the whole name, the words in order, recency, the shorter name.
    pub fn search(&self, q: &str, limit: usize, now: f64) -> (Vec<&RefItem>, usize) {
        let q = q.trim().to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let joined = words.join(" ");
        let mut ranked: Vec<(Key, &str, usize)> = Vec::new();
        for (i, (it, (name, canon, extra, surface))) in
            self.items.iter().zip(&self.rows).enumerate()
        {
            let later = it.host.is_some() && it.host != self.host;
            let step = recency(it.at, now);
            let key: Key = if words.is_empty() {
                let when = if step < RECENT_STEPS.len() {
                    -(it.at.unwrap_or(0.0) as i64)
                } else {
                    0
                };
                (
                    u8::from(it.chat.is_none()),
                    it.faint,
                    later,
                    (0, 0, 0, 0, step, when, chars(name)),
                )
            } else {
                let Some(ranks) = words
                    .iter()
                    .map(|w| word_rank(name, it.name(), canon, extra, w))
                    .collect::<Option<Vec<u8>>>()
                else {
                    continue;
                };
                let at: Vec<Option<usize>> = words.iter().map(|w| name.find(w)).collect();
                let in_order =
                    at.iter().all(Option::is_some) && at.windows(2).all(|p| p[0] <= p[1]);
                let rank = (
                    *ranks.iter().max().unwrap(),
                    ranks.iter().sum(),
                    u8::from(*name != joined),
                    u8::from(!in_order),
                    step,
                    0,
                    chars(name),
                );
                (0, it.faint, later, rank)
            };
            ranked.push((key, surface, i));
        }
        let matched = ranked.len();
        ranked.sort();
        ranked.truncate(limit);
        (
            ranked.into_iter().map(|(_, _, i)| &self.items[i]).collect(),
            matched,
        )
    }

    /// The item called exactly surface, or None.
    pub fn find(&self, surface: &str) -> Option<&RefItem> {
        let key = ref_key(surface);
        self.items
            .iter()
            .find(|it| it.surface == surface || it.surface == key)
    }
}

/// A name as written: trimmed, its spaces one, an ellipsised hash without its dots (lookup.ref_key).
pub fn ref_key(text: &str) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    static HASH: OnceLock<Regex> = OnceLock::new();
    HASH.get_or_init(|| Regex::new(r"([0-9a-f]{7})(?:…|\.\.\.)$").unwrap())
        .replace(&t, "$1")
        .into_owned()
}

/// A name as plain @ has it: @name, or @{name} when it has characters a bare one can't (meta.plain_ref).
pub fn plain_ref(surface: &str) -> String {
    static BARE: OnceLock<Regex> = OnceLock::new();
    let bare = BARE.get_or_init(|| Regex::new(r"^(?:[\w][\w./:\-]*[\w/]|\w)$").unwrap());
    if bare.is_match(surface) {
        format!("@{surface}")
    } else {
        format!("@{{{surface}}}")
    }
}

/// The @names in a text (meta.REF_RE: @name or @{a name}, not after a word character or another @): (start, end,
/// the name), in characters.
pub fn refs(text: &str) -> Vec<(usize, usize, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"@(?:\{([^}\n]+)\}|([\w][\w./:\-]*[\w/]|\w))").unwrap());
    re.captures_iter(text)
        .filter(|m| {
            let start = m.get(0).unwrap().start();
            !text[..start]
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '@')
        })
        .map(|m| {
            let all = m.get(0).unwrap();
            let name = m.get(1).or(m.get(2)).unwrap().as_str().to_owned();
            (
                super::text::char_at(text, all.start()),
                super::text::char_at(text, all.end()),
                name,
            )
        })
        .collect()
}

/// Whether an @ typed at offset `at` (a one-character insert of "@") starts a search: at a line's start, or after a
/// space or an opening bracket or quote (RefCompleter._inserting).
pub fn starts_search(text: &str, at: usize) -> bool {
    match at.checked_sub(1).and_then(|b| text.chars().nth(b)) {
        None => true,
        Some(c) => c == '\n' || c.is_whitespace() || "([{\"'".contains(c),
    }
}

/// (where its @ is, what's typed after it) while @'s search is on (RefCompleter.word, ChatRefCompleter.word): the @
/// at `at`, the caret past it, no new line between, not in code; None once it's over.
pub fn word(text: &str, at: usize, caret: usize, slash_open: bool) -> Option<(usize, String)> {
    if slash_open || caret <= at {
        return None;
    }
    let typed: String = text.chars().skip(at).take(caret - at).collect();
    if !typed.starts_with('@') || typed.contains('\n') || in_code(text, at) {
        return None;
    }
    Some((at, typed[1..].trim_start_matches('{').to_owned()))
}

/// Whether Enter takes the picked row (ChatRefCompleter.handle_key): once an arrow's moved, or while one word's typed;
/// several words typed and no arrow moved, it's a new line.
pub fn enter_picks(query: &str, moved: bool) -> bool {
    moved || !query.trim().contains(' ')
}

/// The spans of text the @ list colours (RefCompleter.mark): the @names the space knows, and the search being typed.
pub fn marks(text: &str, space: &Space, search: Option<(usize, &str)>) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = refs(text)
        .into_iter()
        .filter(|(_, _, name)| space.find(name).is_some())
        .map(|(a, b, _)| (a, b))
        .collect();
    if let Some((at, q)) = search {
        out.push((at, at + 1 + chars(q)));
    }
    out
}

/// Where what was typed is in a row's text, to light it (lookup.find_spans): (start, end) in characters, merged;
/// letters: a word not found whole is found letter by letter in order (as ⌘K and @ light a name).
pub fn find_spans(text: &str, words: &[&str], letters: bool) -> Vec<(usize, usize)> {
    let low: Vec<char> = text.to_lowercase().chars().collect();
    let mut spans = Vec::new();
    for w in words {
        let w: Vec<char> = w.to_lowercase().chars().collect();
        if w.is_empty() {
            continue;
        }
        let mut found = false;
        let mut start = 0;
        while start + w.len() <= low.len() {
            if low[start..start + w.len()] == w[..] {
                spans.push((start, start + w.len()));
                start += w.len();
                found = true;
            } else {
                start += 1;
            }
        }
        if !found && letters {
            let mut at = Vec::new();
            let mut pos = 0;
            for c in &w {
                match low[pos..].iter().position(|l| l == c) {
                    Some(i) => {
                        at.push((pos + i, pos + i + 1));
                        pos += i + 1;
                    }
                    None => {
                        at.clear();
                        break;
                    }
                }
            }
            spans.extend(at);
        }
    }
    spans.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (a, b) in spans {
        match merged.last_mut() {
            Some((_, end)) if a <= *end => *end = (*end).max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(surface: &str, at: Option<f64>, chat: bool) -> RefItem {
        RefItem {
            surface: surface.into(),
            icon: if chat { "claude" } else { "file" }.into(),
            at,
            chat: chat.then(|| ("h".into(), surface.into())),
            host: chat.then(|| "h".into()),
            ..RefItem::default()
        }
    }

    #[test]
    fn nothing_typed_lists_latest_first_chats_first() {
        let now = 1_000_000.0;
        let space = Space::new(
            vec![
                item("old.rs", Some(now - 40.0 * 86400.0), false),
                item("new.rs", Some(now - 10.0), false),
                item("A chat", Some(now - 7200.0), true),
            ],
            Some("h".into()),
            false,
        );
        let (shown, n) = space.search("", 10, now);
        let names: Vec<&str> = shown.iter().map(|i| i.surface.as_str()).collect();
        assert_eq!(names, ["A chat", "new.rs", "old.rs"]);
        assert_eq!(n, 3);
    }

    #[test]
    fn typed_words_rank_by_match_then_recency() {
        let now = 1_000_000.0;
        let space = Space::new(
            vec![
                item("relay_gen_job.py", None, false),
                item("src/relay.rs", Some(now), false),
                item("unrelated.md", None, false),
            ],
            None,
            false,
        );
        let (shown, n) = space.search("relay", 10, now);
        assert_eq!(n, 2);
        assert_eq!(shown[0].surface, "relay_gen_job.py");
        let (shown, _) = space.search("job relay", 10, now);
        assert_eq!(shown.len(), 1);
        let (shown, n) = space.search("re", 1, now);
        assert_eq!((shown.len(), n), (1, 3));
    }

    #[test]
    fn refs_and_their_words() {
        assert_eq!(plain_ref("src/app.rs"), "@src/app.rs");
        assert_eq!(plain_ref("A chat"), "@{A chat}");
        let found = refs("see @src/app.rs and @{A chat}, not a@b");
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].2, "A chat");
        assert!(starts_search("x (", 3) && !starts_search("ab", 2));
        assert_eq!(word("say @rel", 4, 8, false), Some((4, "rel".into())));
        assert_eq!(word("say @rel\nx", 4, 10, false), None);
        assert_eq!(word("`@x", 1, 3, false), None);
        assert!(enter_picks("one", false) && !enter_picks("two words", false));
        assert_eq!(find_spans("Relay Job", &["job"], false), [(6, 9)]);
        assert_eq!(find_spans("relay", &["ry"], true), [(0, 1), (4, 5)]);
    }
}

/// What @ lists in a chat's box (MetaNames): every host's chats by their titles, then the names the chat's folder has
/// (its host's catalogue reply), and whether more of the catalogue is coming.
pub fn box_names(app: &crate::state::AppState, catalogue: &Value, now: f64) -> (Vec<RefItem>, bool) {
    let mut items: Vec<RefItem> = crate::glossary::chats(app, now)
        .into_iter()
        .map(|n| n.item)
        .collect();
    items.extend(
        catalogue["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(RefItem::from_catalogue),
    );
    (items, catalogue["busy"] == true)
}
