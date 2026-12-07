//! Edits proposed to the pages of Record's notebooks, on the notebooks' host (Python's notebooktools): proposed,
//! revised, taken back, listed, and accepted or rejected (Edits), as the host does them for edit_propose,
//! edit_revise, edit_withdraw, edit_decide, edit_adopt and edits (notes.edit_op). Nothing here writes a page: an
//! edit's accepted by whoever puts its text in the page (Record). Places in a page are counted in characters, as
//! Python's are.

use serde_json::{Map, Value, json};

use crate::state::now;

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

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn base_name(text: &Value) -> String {
    let text = match text {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        Value::Bool(false) => String::new(),
        other => baude_wire::py::py_str(other),
    };
    baude_wire::py::split(&text).join(" ")
}

fn full_name(notebook: &Value) -> String {
    let name = base_name(&notebook["name"]);
    if name.is_empty() {
        "Untitled".into()
    } else {
        name
    }
}

fn short_page(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, short)) if !short.is_empty() => short,
        _ => name,
    }
}

/// The page of pages a name means: its name, any case, or its own name past its parents'.
fn page_named(pages: &Map<String, Value>, name: &Value) -> Option<String> {
    let name = match name {
        Value::Null => String::new(),
        Value::String(t) => t.clone(),
        other => baude_wire::py::py_str(other),
    };
    let name = baude_wire::py::strip(&name);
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
    let stripped = chars(baude_wire::py::strip(&string(old)));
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
    pub edits: &'a mut Vec<Value>,
    books: &'a [Value],
    pub changed: bool,
}

fn text_of(msg: &Value, key: &str) -> Option<String> {
    match &msg[key] {
        Value::Null => None,
        Value::String(t) => Some(t.clone()),
        other => Some(baude_wire::py::py_str(other)),
    }
}

fn who(by: &Value) -> Option<String> {
    let by = match by {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(t) => t.clone(),
        other => baude_wire::py::py_str(other),
    };
    let by: String = baude_wire::py::split(&by)
        .join(" ")
        .chars()
        .take(80)
        .collect();
    (!by.is_empty()).then_some(by)
}

impl<'a> Edits<'a> {
    pub fn new(edits: &'a mut Vec<Value>, books: &'a [Value]) -> Self {
        Self {
            edits,
            books,
            changed: false,
        }
    }

    fn book(&self, msg: &Value) -> Result<&'a Value, String> {
        let name = base_name(&msg["notebook"]);
        self.books
            .iter()
            .find(|t| t["id"] == json!(name))
            .or_else(|| {
                self.books
                    .iter()
                    .find(|t| full_name(t).to_lowercase() == name.to_lowercase())
            })
            .ok_or_else(|| {
                format!(
                    "There's no notebook {}: list_notebooks lists them.",
                    baude_wire::py::repr(&json!(name))
                )
            })
    }

    fn page(&self, nb: &Value, name: &Value) -> Result<String, String> {
        let empty = Map::new();
        let pages = nb["pages"].as_object().unwrap_or(&empty);
        page_named(pages, name).ok_or_else(|| {
            let listed: Vec<&str> = sorted_pages(pages.keys().map(String::as_str))
                .into_iter()
                .take(40)
                .collect();
            format!(
                "There's no page {} in {}. Its pages: {}.",
                baude_wire::py::repr(name),
                full_name(nb),
                listed.join(", ")
            )
        })
    }

    fn waiting(&self, nb: &Value) -> Vec<usize> {
        (0..self.edits.len())
            .filter(|&i| {
                self.edits[i]["notebook"] == nb["id"] && self.edits[i]["status"] == "pending"
            })
            .collect()
    }

    fn t(&self, i: usize) -> f64 {
        self.edits[i]["t"].as_f64().unwrap_or(0.0)
    }

    /// The waiting edits on a page, where each is now.
    fn spans(&self, nb: &Value, page: &str) -> (Chars, Vec<Span>) {
        let text = chars(s(&nb["pages"][page]));
        let mut out = Vec::new();
        for i in self.waiting(nb) {
            let p = &self.edits[i];
            if p["page"] != page {
                continue;
            }
            let old = chars(s(&p["old"]));
            let start = p["start"].as_u64().unwrap_or(0) as usize;
            let at = if old.is_empty() {
                Some(text.len())
            } else if slice(&text, start, start + old.len()) == old.as_slice() {
                Some(start)
            } else {
                place_change(&text, &old, p["start"].as_u64().map(|n| n as usize))
                    .ok()
                    .map(|(at, _)| at)
            };
            if let Some(at) = at {
                out.push((at, old, chars(s(&p["new"])), i));
            }
        }
        (text, out)
    }

    fn waiting_named(&self, nb: &Value, msg: &Value) -> Result<usize, String> {
        let want = match &msg["id"] {
            Value::Null => String::new(),
            other => baude_wire::py::py_str(other),
        };
        self.waiting(nb)
            .into_iter()
            .find(|&i| self.edits[i]["id"] == json!(want))
            .ok_or_else(|| {
                format!(
                    "No edit with the id {} is waiting in {}.",
                    baude_wire::py::repr(&msg["id"]),
                    full_name(nb)
                )
            })
    }

    fn done(&mut self, i: usize, took_in: Vec<Value>) -> Value {
        self.changed = true;
        let e = &mut self.edits[i];
        if e["status"] == "pending" && e["old"] == e["new"] {
            e["status"] = json!("withdrawn");
        }
        let mut out = json!({"edit": e.clone()});
        if !took_in.is_empty() {
            out["took_in"] = json!(took_in);
        }
        let decided: Vec<usize> = (0..self.edits.len())
            .filter(|&i| self.edits[i]["status"] != "pending")
            .collect();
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
                let stripped = chars(baude_wire::py::strip(&string(old)));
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

    pub fn propose(&mut self, msg: &Value) -> Result<Value, String> {
        let nb = self.book(msg)?;
        let page = self.page(nb, &msg["page"])?;
        let (text, sp) = self.spans(nb, &page);
        let near = msg["near"].as_u64().map(|n| n as usize);
        let old = chars(&text_of(msg, "old_text").unwrap_or_default());
        let new = chars(&text_of(msg, "new_text").unwrap_or_default());
        let plan = self.plan_propose(&text, &sp, &old, &new, near)?;
        let by = who(&msg["by"]);
        match plan {
            Plan::Add(start, old, new) => {
                let id = uuid::Uuid::new_v4().simple().to_string()[..10].to_owned();
                let mut e = json!({"id": id, "notebook": nb["id"], "page": page, "old": string(&old),
                                   "new": string(&new), "start": start, "status": "pending",
                                   "t": baude_wire::py::float(now())});
                if let Some(by) = by {
                    e["by"] = json!(by);
                }
                self.edits.push(e);
                let i = self.edits.len() - 1;
                Ok(self.done(i, vec![]))
            }
            Plan::Merge(hit, start, old, new) => {
                let mut took_in = Vec::new();
                for &other in &hit[1..] {
                    self.edits[other]["status"] = json!("withdrawn");
                    took_in.push(self.edits[other]["id"].clone());
                }
                let first = &mut self.edits[hit[0]];
                first["old"] = json!(string(&old));
                first["new"] = json!(string(&new));
                first["start"] = json!(start);
                if let Some(by) = by {
                    first["by"] = json!(by);
                }
                Ok(self.done(hit[0], took_in))
            }
        }
    }

    pub fn revise(&mut self, msg: &Value) -> Result<Value, String> {
        let nb = self.book(msg)?;
        let i = self.waiting_named(nb, msg)?;
        let page = s(&self.edits[i]["page"]).to_owned();
        let (text, sp) = self.spans(nb, &page);
        let p = &self.edits[i];
        let mut new = chars(&text_of(msg, "new_text").unwrap_or_default());
        let old_text = text_of(msg, "old_text");
        let p_old = chars(s(&p["old"]));
        if p_old.is_empty()
            && !old_text.as_deref().is_some_and(|o| !o.is_empty())
            && new.first() != Some(&'\n')
        {
            let pt = self.t(i);
            let before: Vec<Span> = sp
                .iter()
                .filter(|x| x.3 != i && (!x.1.is_empty() || self.t(x.3) < pt))
                .cloned()
                .collect();
            let t = |j| self.t(j);
            let view = staged(&text, &before, &t).0;
            if !view.is_empty() && view.last() != Some(&'\n') {
                new.insert(0, '\n');
            }
        }
        let mut fields = None;
        if let Some(old_text) = old_text.filter(|o| chars(o) != p_old) {
            let near = sp
                .iter()
                .find(|x| x.3 == i)
                .map(|x| x.0)
                .or_else(|| p["start"].as_u64().map(|n| n as usize));
            let (at, old) = place_change(&text, &chars(&old_text), near)?;
            if sp
                .iter()
                .any(|x| x.3 != i && x.0 < at + old.len() && x.0 + x.1.len() > at)
            {
                return Err(
                    "That's in the passage another pending edit replaces: revise that one.".into(),
                );
            }
            fields = Some((old, at));
        }
        let e = &mut self.edits[i];
        e["new"] = json!(string(&new));
        if let Some((old, at)) = fields {
            e["old"] = json!(string(&old));
            e["start"] = json!(at);
        }
        if let Some(by) = who(&msg["by"]) {
            e["by"] = json!(by);
        }
        Ok(self.done(i, vec![]))
    }

    pub fn withdraw(&mut self, msg: &Value) -> Result<Value, String> {
        let nb = self.book(msg)?;
        let i = self.waiting_named(nb, msg)?;
        self.edits[i]["status"] = json!("withdrawn");
        Ok(self.done(i, vec![]))
    }

    pub fn decide(&mut self, msg: &Value) -> Result<Value, String> {
        let nb = self.book(msg)?;
        let i = self.waiting_named(nb, msg)?;
        self.edits[i]["status"] = json!(if crate::state::truthy(&msg["accept"]) {
            "accepted"
        } else {
            "rejected"
        });
        Ok(self.done(i, vec![]))
    }

    pub fn adopt(&mut self, msg: &Value) -> Result<Value, String> {
        let mut have: Vec<Value> = self.edits.iter().map(|e| e["id"].clone()).collect();
        let ids: Vec<&Value> = self.books.iter().map(|b| &b["id"]).collect();
        let mut out = Vec::new();
        for e in msg["edits"].as_array().into_iter().flatten() {
            if !e.is_object()
                || have.contains(&e["id"])
                || !ids.contains(&&e["notebook"])
                || !e["page"].is_string()
                || e.get("status").is_some_and(|st| st != "pending")
            {
                continue;
            }
            have.push(e["id"].clone());
            out.push(json!({"id": baude_wire::py::py_str(&e["id"]), "notebook": e["notebook"], "page": e["page"],
                            "old": text_of(e, "old").filter(|t| !t.is_empty()).unwrap_or_default(),
                            "new": text_of(e, "new").filter(|t| !t.is_empty()).unwrap_or_default(),
                            "start": e["start"].as_i64().unwrap_or(0), "status": "pending",
                            "t": e["t"].as_f64().map_or_else(|| baude_wire::py::float(now()), baude_wire::py::float),
                            "by": who(&e["by"]).unwrap_or_else(|| "Meta".into())}));
        }
        if !out.is_empty() {
            self.edits.extend(out.iter().cloned());
            self.changed = true;
        }
        Ok(json!({"edits": out}))
    }

    pub fn listed(&mut self, msg: &Value) -> Result<Value, String> {
        let books: Vec<&Value> = if crate::state::truthy(&msg["notebook"]) {
            vec![self.book(msg)?]
        } else {
            self.books
                .iter()
                .filter(|b| crate::state::truthy(&b["id"]))
                .collect()
        };
        let all = crate::state::truthy(&msg["all"]);
        let (mut out, mut decided) = (Vec::new(), Vec::new());
        for nb in books {
            let waiting = self.waiting(nb);
            let page = if crate::state::truthy(&msg["page"]) {
                Some(self.page(nb, &msg["page"])?)
            } else {
                None
            };
            let pages: Vec<String> = sorted_pages(
                waiting
                    .iter()
                    .map(|&i| s(&self.edits[i]["page"]))
                    .filter(|p| page.as_deref().is_none_or(|want| *p == want)),
            )
            .into_iter()
            .map(str::to_owned)
            .collect();
            for pg in pages {
                let mut sp = self.spans(nb, &pg).1;
                sp.sort_by_key(|x| x.0);
                for (at, old, _new, i) in &sp {
                    let mut e = self.edits[*i].clone();
                    e["old"] = json!(string(old));
                    e["start"] = json!(at);
                    out.push(e);
                }
                for &i in &waiting {
                    if self.edits[i]["page"] == json!(pg) && !sp.iter().any(|x| x.3 == i) {
                        let mut e = self.edits[i].clone();
                        e["gone"] = json!(true);
                        out.push(e);
                    }
                }
            }
            if all {
                decided.extend(
                    self.edits
                        .iter()
                        .filter(|e| e["notebook"] == nb["id"] && e["status"] != "pending")
                        .filter(|e| page.as_deref().is_none_or(|want| e["page"] == want))
                        .cloned(),
                );
            }
        }
        let mut answer = json!({"edits": out});
        if all {
            answer["decided"] = json!(decided);
        }
        Ok(answer)
    }
}

/// The edits waiting in records.json (its JSON), from before they were the host's.
pub(crate) fn imported(saved: &Value) -> Vec<Value> {
    let books: Vec<&Value> = saved["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t.is_object() && crate::state::truthy(&t["id"]))
        .collect();
    let ids: Vec<&Value> = books.iter().map(|t| &t["id"]).collect();
    let mut sources: Vec<(Value, &Value)> = books
        .iter()
        .map(|t| (t["id"].clone(), &t["messages"]))
        .collect();
    sources.push((Value::Null, &saved["meta"]["messages"]));
    let (mut out, mut seen) = (Vec::new(), Vec::new());
    for (nb_id, messages) in sources {
        for m in messages.as_array().into_iter().flatten() {
            for p in m["proposals"].as_array().into_iter().flatten() {
                if !p.is_object() || p["status"] != "pending" || seen.contains(&p["id"]) {
                    continue;
                }
                let book_id = p.get("notebook").cloned().unwrap_or_else(|| nb_id.clone());
                if !ids.contains(&&book_id) || !p["page"].is_string() {
                    continue;
                }
                seen.push(p["id"].clone());
                out.push(json!({"id": baude_wire::py::py_str(&p["id"]), "notebook": book_id, "page": p["page"],
                                "old": text_of(p, "old").unwrap_or_default(), "new": text_of(p, "new").unwrap_or_default(),
                                "start": p["start"].as_i64().unwrap_or(0), "status": "pending",
                                "t": baude_wire::py::float(p["t"].as_f64().unwrap_or_else(now)),
                                "by": who(&p["by"]).unwrap_or_else(|| "Meta".into())}));
            }
        }
    }
    out
}
