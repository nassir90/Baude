//! Edits proposed to the pages of Record's notebooks, on the notebooks' host (Python's notebooktools): proposed,
//! revised, taken back, listed, and accepted or rejected (Edits), as the host does them for edit_propose,
//! edit_revise, edit_withdraw, edit_decide, edit_adopt and edits (notes.edit_op). Nothing here writes a page: an
//! edit's accepted by whoever puts its text in the page (Record). Places in a page are counted in characters, as
//! Python's are.

use std::collections::BTreeMap;

use baude_notesync::Book;
use baude_wire::types::{self as wire, Edit, EditStatus};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::{now, number};

const HOME: &str = "Home";
const DECIDED_KEPT: usize = 200;

type Chars = Vec<char>;

fn chars(text: &str) -> Chars {
    text.chars().collect()
}

fn string(text: &[char]) -> String {
    text.iter().collect()
}

/// text[a:b] as Python slices it (out of range: cut to the text).
fn slice(text: &[char], a: usize, b: usize) -> &[char] {
    let b = b.min(text.len());
    &text[a.min(b)..b]
}

fn base_name(text: &str) -> String {
    crate::text::words(text).join(" ")
}

fn full_name(notebook: &Book) -> String {
    let name = base_name(&notebook.name);
    if name.is_empty() { "Untitled".into() } else { name }
}

/// An edit's place, or None if it hasn't one (or it's before the page).
fn place(start: Option<&baude_wire::Integer>) -> Option<usize> {
    start.and_then(baude_wire::Integer::as_i64).and_then(|n| usize::try_from(n).ok())
}

fn integer(n: usize) -> baude_wire::Integer {
    (n as i64).into()
}

fn short_page(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, short)) if !short.is_empty() => short,
        _ => name,
    }
}

/// The page of pages a name means: its name, any case, or its own name past its parents'.
fn page_named(pages: &BTreeMap<String, String>, name: &str) -> Option<String> {
    let name = name.trim();
    if pages.contains_key(name) {
        return Some(name.to_owned());
    }
    let low = name.to_lowercase();
    for test in [
        &(|p: &str| p.to_lowercase() == low) as &dyn Fn(&str) -> bool,
        &|p: &str| short_page(p).to_lowercase() == low,
    ] {
        let found: Vec<&String> = pages.keys().filter(|p| test(p)).collect();
        if found.len() == 1 {
            return Some(found[0].clone());
        }
    }
    None
}

fn sorted_pages<'a>(pages: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut out: Vec<&str> = pages.into_iter().collect();
    out.sort_by_key(|p| (*p != HOME, p.to_lowercase()));
    out.dedup();
    out
}

/// A waiting edit as it is on its page now: (start, old, new, which edit).
type Span = (usize, Chars, Chars, usize);
/// A piece of a page's staged text: (its start and end there, its start and end in the page's own, its edit).
type Piece = (usize, usize, usize, usize, Option<usize>);

/// A page's text as it reads with edits applied, and its pieces. t: an edit's time, by its index.
fn staged(text: &[char], spans: &[Span], t: &dyn Fn(usize) -> f64) -> (Chars, Vec<Piece>) {
    let mut sorted: Vec<&Span> = spans.iter().collect();
    sorted.sort_by(|x, y| {
        (x.0, !x.1.is_empty())
            .cmp(&(y.0, !y.1.is_empty()))
            .then(t(x.3).total_cmp(&t(y.3)))
    });
    let (mut out, mut pieces, mut at, mut pos) = (Chars::new(), Vec::new(), 0usize, 0usize);
    for (start, old, new, edit) in sorted {
        let start = *start;
        if start < at {
            continue;
        }
        if start > at {
            out.extend_from_slice(slice(text, at, start));
            pieces.push((pos, pos + start - at, at, start, None));
            pos += start - at;
        }
        out.extend_from_slice(new);
        pieces.push((pos, pos + new.len(), start, start + old.len(), Some(*edit)));
        pos += new.len();
        at = start + old.len();
    }
    out.extend_from_slice(slice(text, at, text.len()));
    pieces.push((
        pos,
        pos + text.len().saturating_sub(at),
        at,
        text.len(),
        None,
    ));
    (out, pieces)
}

fn staged_at(pieces: &[Piece], at: usize) -> usize {
    for &(ss, _se, ks, ke, edit) in pieces {
        if ks <= at && at <= ke {
            return if edit.is_none() { ss + (at - ks) } else { ss };
        }
    }
    at
}

fn kept_at(pieces: &[Piece], at: usize, last: bool) -> Option<usize> {
    let mut places = Vec::new();
    for &(ss, se, ks, ke, edit) in pieces {
        if edit.is_none() && ss <= at && at <= se {
            places.push(ks + (at - ss));
        } else if edit.is_some() && (at == ss || at == se) {
            if at == ss {
                places.push(ks);
            }
            if at == se {
                places.push(ke);
            }
        }
    }
    if last {
        places.into_iter().max()
    } else {
        places.into_iter().min()
    }
}

/// Every place want starts in text, not overlapping (re.finditer of it escaped).
fn find_all(text: &[char], want: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0;
    while !want.is_empty() && i + want.len() <= text.len() {
        if &text[i..i + want.len()] == want {
            out.push(i);
            i += want.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Where a proposed change goes: (offset, the text it replaces), or why not.
fn place_change(
    text: &[char],
    old: &[char],
    near: Option<usize>,
) -> Result<(usize, Chars), String> {
    if old.is_empty() {
        return Ok((text.len(), Chars::new()));
    }
    let stripped = chars(str::trim(&string(old)));
    let mut wants = vec![old.to_vec()];
    if stripped != old {
        wants.push(stripped);
    }
    for want in wants {
        if want.is_empty() {
            continue;
        }
        let at = find_all(text, &want);
        if at.len() == 1 || !at.is_empty() && near.is_some() {
            let pick = match near {
                Some(near) => *at
                    .iter()
                    .min_by_key(|i| (**i as i64 - near as i64).abs())
                    .unwrap(),
                None => at[0],
            };
            return Ok((pick, want));
        }
        if at.len() > 1 {
            return Err(format!(
                "old_text is in the page {} times: give more of what's around it, so it's there once.",
                at.len()
            ));
        }
    }
    Err(
        "old_text isn't in the page as it is now: copy it exactly from the page as it is now."
            .into(),
    )
}

enum Plan {
    Add(usize, Chars, Chars),
    Merge(Vec<usize>, Option<usize>, Chars, Chars),
}

pub(crate) struct Edits<'a> {
    pub edits: &'a mut Vec<Edit>,
    books: &'a [Book],
    pub changed: bool,
}

fn who(by: Option<&str>) -> Option<String> {
    let by: String = crate::text::words(by.unwrap_or_default()).join(" ").chars().take(80).collect();
    (!by.is_empty()).then_some(by)
}

impl<'a> Edits<'a> {
    pub fn new(edits: &'a mut Vec<Edit>, books: &'a [Book]) -> Self {
        Self { edits, books, changed: false }
    }

    fn book(&self, notebook: &str) -> Result<&'a Book, String> {
        let name = base_name(notebook);
        self.books
            .iter()
            .find(|t| t.id == name)
            .or_else(|| self.books.iter().find(|t| full_name(t).to_lowercase() == name.to_lowercase()))
            .ok_or_else(|| format!("There's no notebook {}: list_notebooks lists them.", crate::text::json_str(&json!(name))))
    }

    fn page(&self, nb: &Book, name: &str) -> Result<String, String> {
        page_named(nb.pages(), name).ok_or_else(|| {
            let listed: Vec<&str> = sorted_pages(nb.pages().keys().map(String::as_str)).into_iter().take(40).collect();
            format!(
                "There's no page {} in {}. Its pages: {}.",
                crate::text::json_str(&json!(name)),
                full_name(nb),
                listed.join(", ")
            )
        })
    }

    fn waiting(&self, nb: &Book) -> Vec<usize> {
        (0..self.edits.len())
            .filter(|&i| self.edits[i].notebook == nb.id && self.edits[i].status == EditStatus::Pending)
            .collect()
    }

    fn t(&self, i: usize) -> f64 {
        self.edits[i].t.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.0)
    }

    /// The waiting edits on a page, where each is now.
    fn spans(&self, nb: &Book, page: &str) -> (Chars, Vec<Span>) {
        let text = chars(nb.pages().get(page).map_or("", String::as_str));
        let mut out = Vec::new();
        for i in self.waiting(nb) {
            let p = &self.edits[i];
            if p.page != page {
                continue;
            }
            let old = chars(&p.old);
            let start = place(p.start.as_ref());
            let first = start.unwrap_or(0);
            let at = if old.is_empty() {
                Some(text.len())
            } else if slice(&text, first, first + old.len()) == old.as_slice() {
                Some(first)
            } else {
                place_change(&text, &old, start).ok().map(|(at, _)| at)
            };
            if let Some(at) = at {
                out.push((at, old, chars(&p.new), i));
            }
        }
        (text, out)
    }

    fn waiting_named(&self, nb: &Book, id: &str) -> Result<usize, String> {
        self.waiting(nb).into_iter().find(|&i| self.edits[i].id == id).ok_or_else(|| {
            format!("No edit with the id {} is waiting in {}.", crate::text::json_str(&json!(id)), full_name(nb))
        })
    }

    fn done(&mut self, i: usize, took_in: Vec<String>) -> wire::EditReply {
        self.changed = true;
        let e = &mut self.edits[i];
        if e.status == EditStatus::Pending && e.old == e.new {
            e.status = EditStatus::Withdrawn;
        }
        let out = wire::EditReply {
            edit: e.clone(),
            took_in: (!took_in.is_empty()).then_some(took_in),
            ..Default::default()
        };
        let decided: Vec<usize> =
            (0..self.edits.len()).filter(|&i| self.edits[i].status != EditStatus::Pending).collect();
        let drop = decided.len().saturating_sub(DECIDED_KEPT);
        for &i in decided[..drop].iter().rev() {
            self.edits.remove(i);
        }
        out
    }
    fn plan_propose(
        &self,
        text: &[char],
        spans: &[Span],
        old: &[char],
        new: &[char],
        near: Option<usize>,
    ) -> Result<Plan, String> {
        if old == new {
            return Err("new_text is old_text: that changes nothing.".into());
        }
        let t = |i| self.t(i);
        let (view, pieces) = staged(text, spans, &t);
        if old.is_empty() {
            let mut new = new.to_vec();
            if !view.is_empty() && view.last() != Some(&'\n') && new.first() != Some(&'\n') {
                new.insert(0, '\n');
            }
            return Ok(Plan::Add(text.len(), Chars::new(), new));
        }
        let placed = place_change(&view, old, near.map(|n| staged_at(&pieces, n)));
        let (at, found) = match placed {
            Ok(p) => p,
            Err(found) => {
                let stripped = chars(str::trim(&string(old)));
                if [old.to_vec(), stripped]
                    .iter()
                    .any(|w| !w.is_empty() && !find_all(&view, w).is_empty())
                {
                    return Err(found);
                }
                let (k, kept_found) = place_change(text, old, near).map_err(|_| found)?;
                let end = k + kept_found.len();
                let hit: Vec<&Span> = spans
                    .iter()
                    .filter(|x| x.0 < end && x.0 + x.1.len() > k)
                    .collect();
                if hit.is_empty() {
                    return Ok(Plan::Add(k, kept_found, new.to_vec()));
                }
                let k0 = k.min(hit[0].0);
                let k1 = end.max(hit.iter().map(|x| x.0 + x.1.len()).max().unwrap());
                let mut merged = slice(text, k0, k).to_vec();
                merged.extend_from_slice(new);
                merged.extend_from_slice(slice(text, end, k1));
                return Ok(Plan::Merge(
                    hit.iter().map(|x| x.3).collect(),
                    Some(k0),
                    slice(text, k0, k1).to_vec(),
                    merged,
                ));
            }
        };
        let end = at + found.len();
        let hit: Vec<&Piece> = pieces
            .iter()
            .filter(|p| {
                p.4.is_some() && (p.0 < end && p.1 > at || p.0 == p.1 && at < p.0 && p.0 < end)
            })
            .collect();
        let cut = |a: Option<usize>, b: Option<usize>| {
            slice(text, a.unwrap_or(0), b.unwrap_or(text.len())).to_vec()
        };
        if hit.is_empty() {
            let (k0, k1) = (kept_at(&pieces, at, true), kept_at(&pieces, end, false));
            return Ok(Plan::Add(k0.unwrap_or(0), cut(k0, k1), new.to_vec()));
        }
        let s0 = at.min(hit[0].0);
        let s1 = end.max(hit[hit.len() - 1].1);
        let k0 = if s0 == hit[0].0 {
            Some(hit[0].2)
        } else {
            kept_at(&pieces, at, true)
        };
        let k1 = if s1 == hit[hit.len() - 1].1 {
            Some(hit[hit.len() - 1].3)
        } else {
            kept_at(&pieces, end, false)
        };
        let mut merged = slice(&view, s0, at).to_vec();
        merged.extend_from_slice(new);
        merged.extend_from_slice(slice(&view, end, s1));
        Ok(Plan::Merge(
            hit.iter().map(|p| p.4.unwrap()).collect(),
            k0,
            cut(k0, k1),
            merged,
        ))
    }

    pub fn propose(&mut self, m: &wire::EditPropose) -> Result<wire::EditReply, String> {
        let nb = self.book(&m.notebook)?;
        let page = self.page(nb, &m.page)?;
        let (text, sp) = self.spans(nb, &page);
        let near = place(m.near.as_ref());
        let old = chars(m.old_text.as_deref().unwrap_or_default());
        let new = chars(&m.new_text);
        let plan = self.plan_propose(&text, &sp, &old, &new, near)?;
        let by = who(Some(&m.by));
        match plan {
            Plan::Add(start, old, new) => {
                self.edits.push(Edit {
                    id: uuid::Uuid::new_v4().simple().to_string()[..10].to_owned(),
                    notebook: nb.id.clone(),
                    page,
                    old: string(&old),
                    new: string(&new),
                    start: Some(integer(start)),
                    status: EditStatus::Pending,
                    t: Some(number(now())),
                    by,
                    gone: None,
                });
                let i = self.edits.len() - 1;
                Ok(self.done(i, vec![]))
            }
            Plan::Merge(hit, start, old, new) => {
                let mut took_in = Vec::new();
                for &other in &hit[1..] {
                    self.edits[other].status = EditStatus::Withdrawn;
                    took_in.push(self.edits[other].id.clone());
                }
                let first = &mut self.edits[hit[0]];
                first.old = string(&old);
                first.new = string(&new);
                first.start = start.map(integer);
                if by.is_some() {
                    first.by = by;
                }
                Ok(self.done(hit[0], took_in))
            }
        }
    }

    pub fn revise(&mut self, m: &wire::EditRevise) -> Result<wire::EditReply, String> {
        let nb = self.book(&m.notebook)?;
        let i = self.waiting_named(nb, &m.id)?;
        let page = self.edits[i].page.clone();
        let (text, sp) = self.spans(nb, &page);
        let p = &self.edits[i];
        let mut new = chars(&m.new_text);
        let old_text = m.old_text.clone();
        let p_old = chars(&p.old);
        if p_old.is_empty() && !old_text.as_deref().is_some_and(|o| !o.is_empty()) && new.first() != Some(&'\n') {
            let pt = self.t(i);
            let before: Vec<Span> =
                sp.iter().filter(|x| x.3 != i && (!x.1.is_empty() || self.t(x.3) < pt)).cloned().collect();
            let t = |j| self.t(j);
            let view = staged(&text, &before, &t).0;
            if !view.is_empty() && view.last() != Some(&'\n') {
                new.insert(0, '\n');
            }
        }
        let mut fields = None;
        if let Some(old_text) = old_text.filter(|o| chars(o) != p_old) {
            let near = sp.iter().find(|x| x.3 == i).map(|x| x.0).or_else(|| place(p.start.as_ref()));
            let (at, old) = place_change(&text, &chars(&old_text), near)?;
            if sp.iter().any(|x| x.3 != i && x.0 < at + old.len() && x.0 + x.1.len() > at) {
                return Err("That's in the passage another pending edit replaces: revise that one.".into());
            }
            fields = Some((old, at));
        }
        let e = &mut self.edits[i];
        e.new = string(&new);
        if let Some((old, at)) = fields {
            e.old = string(&old);
            e.start = Some(integer(at));
        }
        if let Some(by) = who(Some(&m.by)) {
            e.by = Some(by);
        }
        Ok(self.done(i, vec![]))
    }

    pub fn withdraw(&mut self, m: &wire::EditWithdraw) -> Result<wire::EditReply, String> {
        let nb = self.book(&m.notebook)?;
        let i = self.waiting_named(nb, &m.id)?;
        self.edits[i].status = EditStatus::Withdrawn;
        Ok(self.done(i, vec![]))
    }

    pub fn decide(&mut self, m: &wire::EditDecide) -> Result<wire::EditReply, String> {
        let nb = self.book(&m.notebook)?;
        let i = self.waiting_named(nb, &m.id)?;
        self.edits[i].status = if m.accept { EditStatus::Accepted } else { EditStatus::Rejected };
        Ok(self.done(i, vec![]))
    }

    /// Edits made elsewhere (Meta's), taken in: those waiting, on a notebook here, not here already.
    pub fn adopt(&mut self, m: &wire::EditAdopt) -> wire::EditsReply {
        let mut have: Vec<String> = self.edits.iter().map(|e| e.id.clone()).collect();
        let mut out = Vec::new();
        for e in &m.edits {
            if have.contains(&e.id) || !self.books.iter().any(|b| b.id == e.notebook) || e.status != EditStatus::Pending {
                continue;
            }
            have.push(e.id.clone());
            out.push(Edit {
                start: Some(e.start.clone().unwrap_or_default()),
                t: Some(e.t.clone().unwrap_or_else(|| number(now()))),
                by: Some(who(e.by.as_deref()).unwrap_or_else(|| "Meta".into())),
                gone: None,
                ..e.clone()
            });
        }
        if !out.is_empty() {
            self.edits.extend(out.iter().cloned());
            self.changed = true;
        }
        wire::EditsReply { edits: out, ..Default::default() }
    }

    pub fn listed(&mut self, m: &wire::Edits) -> Result<wire::EditsReply, String> {
        let books: Vec<&Book> = match m.notebook.as_deref().filter(|n| !n.is_empty()) {
            Some(notebook) => vec![self.book(notebook)?],
            None => self.books.iter().filter(|b| !b.id.is_empty()).collect(),
        };
        let all = m.all == Some(true);
        let (mut out, mut decided) = (Vec::new(), Vec::new());
        for nb in books {
            let waiting = self.waiting(nb);
            let page = match m.page.as_deref().filter(|p| !p.is_empty()) {
                Some(page) => Some(self.page(nb, page)?),
                None => None,
            };
            let pages: Vec<String> = sorted_pages(
                waiting
                    .iter()
                    .map(|&i| self.edits[i].page.as_str())
                    .filter(|p| page.as_deref().is_none_or(|want| *p == want)),
            )
            .into_iter()
            .map(str::to_owned)
            .collect();
            for pg in pages {
                let mut sp = self.spans(nb, &pg).1;
                sp.sort_by_key(|x| x.0);
                for (at, old, _new, i) in &sp {
                    out.push(Edit { old: string(old), start: Some(integer(*at)), ..self.edits[*i].clone() });
                }
                for &i in &waiting {
                    if self.edits[i].page == pg && !sp.iter().any(|x| x.3 == i) {
                        out.push(Edit { gone: Some(true), ..self.edits[i].clone() });
                    }
                }
            }
            if all {
                decided.extend(
                    self.edits
                        .iter()
                        .filter(|e| e.notebook == nb.id && e.status != EditStatus::Pending)
                        .filter(|e| page.as_deref().is_none_or(|want| e.page == want))
                        .cloned(),
                );
            }
        }
        Ok(wire::EditsReply { edits: out, decided: all.then_some(decided), ..Default::default() })
    }
}

/// Text, from any JSON that's one value (a number's digits); none from null.
fn any_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::String(t) => Some(t),
        other => Some(crate::text::str_of(&other)),
    })
}

/// An edit Record proposed in a notebook's conversation (records.json's messages), from before edits were the host's.
#[derive(Deserialize)]
struct Proposal {
    #[serde(default, deserialize_with = "any_text")]
    id: Option<String>,
    #[serde(default)]
    notebook: Option<String>,
    page: String,
    #[serde(default, deserialize_with = "any_text")]
    old: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    new: Option<String>,
    #[serde(default)]
    start: Option<serde_json::Number>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    t: Option<f64>,
    #[serde(default, deserialize_with = "any_text")]
    by: Option<String>,
}

/// One of those messages: what it proposed.
#[derive(Default, Deserialize)]
struct Said {
    /// (those that read as proposals: one that doesn't is let go of, the rest still read)
    #[serde(default, deserialize_with = "crate::given::each")]
    proposals: Vec<Proposal>,
}

/// Each proposal in messages (a list of them as Record keeps it) that reads as one.
fn proposals(messages: Option<&Value>) -> Vec<Proposal> {
    let messages = messages.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    messages
        .iter()
        .filter_map(|m| serde_json::from_value::<Said>(m.clone()).ok())
        .flat_map(|said| said.proposals)
        .collect()
}

/// The edits waiting in records.json (its notebooks, and what else it keeps), from before they were the host's.
pub(crate) fn imported(books: &[Book], rest: &serde_json::Map<String, Value>) -> Vec<Edit> {
    let books: Vec<&Book> = books.iter().filter(|t| !t.id.is_empty()).collect();
    let mut sources: Vec<(Option<&str>, Vec<Proposal>)> =
        books.iter().map(|t| (Some(t.id.as_str()), proposals(t.rest.get("messages")))).collect();
    sources.push((None, proposals(rest.get("meta").and_then(|m| m.get("messages")))));
    let (mut out, mut seen) = (Vec::<Edit>::new(), Vec::new());
    for (nb_id, said) in sources {
        for p in said {
            if p.status.as_deref() != Some("pending") || seen.contains(&p.id) {
                continue;
            }
            let Some(book_id) = p.notebook.clone().or(nb_id.map(str::to_owned)) else {
                continue;
            };
            if !books.iter().any(|b| b.id == book_id) {
                continue;
            }
            seen.push(p.id.clone());
            out.push(Edit {
                id: p.id.unwrap_or_default(),
                notebook: book_id,
                page: p.page,
                old: p.old.unwrap_or_default(),
                new: p.new.unwrap_or_default(),
                start: Some(p.start.and_then(|n| n.as_i64()).unwrap_or(0).into()),
                status: EditStatus::Pending,
                t: Some(number(p.t.unwrap_or_else(now))),
                by: Some(who(p.by.as_deref()).unwrap_or_else(|| "Meta".into())),
                gone: None,
            });
        }
    }
    out
}
