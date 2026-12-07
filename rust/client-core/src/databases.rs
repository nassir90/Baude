//! The Databases view (schemaview.SchemaView, BaudeInternal#15, #360, #490): the host's running databases, read-only:
//! a server, a database and a schema picked; its tables as a diagram (SchemaCanvas: a card per table, a curve per
//! foreign key, laid out by schema_layout, panned and zoomed as d3-zoom does, Find over names); a table's first rows
//! below it. No I/O: each step gives the `databases` request to send, and takes the host's reply.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{copy::say, resources::Ask, resources::Step};

/// A card's measures (schema.* tokens): head, row, padding, widest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    pub head: f64,
    pub row: f64,
    pub pad: f64,
    pub max_w: f64,
}

impl Default for Measures {
    fn default() -> Self {
        Self {
            head: 34.,
            row: 24.,
            pad: 12.,
            max_w: 380.,
        }
    }
}

/// React Flow's zoomIn and zoomOut.
pub const ZOOM_STEP: f64 = 1.2;
/// React Flow's maxZoom.
pub const MAX_SCALE: f64 = 2.0;
/// d3-zoom's wheel: a notch's, and a pixel's.
pub const WHEEL_ZOOM: f64 = 0.2;
pub const PIXEL_ZOOM: f64 = 0.002;
/// Pixels a wheel's notch pans.
pub const WHEEL_PAN: f64 = 50.;

#[derive(Clone, Debug, PartialEq)]
pub struct DbColumn {
    pub name: String,
    pub kind: String,
    pub null: bool,
    pub pk: bool,
    pub fk: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub kind: String,
    pub rows: u64,
    pub columns: Vec<DbColumn>,
}

impl Table {
    /// The head's second text: its rows, or what it is (a view…).
    pub fn sub(&self) -> String {
        match self.kind.as_str() {
            "r" | "p" => say("databases.rows", &[("n", self.rows.into())]),
            "v" => say("databases.view", &[]),
            "m" => say("databases.materialized_view", &[]),
            "f" => say("databases.foreign_table", &[]),
            _ => String::new(),
        }
    }
}

/// A table's card on the diagram's canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub table: Table,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A foreign key: (from card, its column, to card, the column referenced).
pub type Link = (usize, String, usize, String);

/// Positions for table cards (sizes; links: (child, parent)): linked tables in columns, each one column right of the
/// tables it references, ordered to keep links short; tables without links in a grid beside them (schema_layout).
pub fn layout(sizes: &[(f64, f64)], links: &[(usize, usize)], gap: f64) -> Vec<(f64, f64)> {
    let n = sizes.len();
    let mut parents = vec![BTreeSet::new(); n];
    let mut children = vec![BTreeSet::new(); n];
    for &(c, p) in links {
        if c != p && c < n && p < n {
            parents[c].insert(p);
            children[p].insert(c);
        }
    }
    // the longest chain of references below each table (iteratively)
    let mut rank: Vec<Option<i64>> = vec![None; n];
    for start in 0..n {
        let mut stack: Vec<(usize, Vec<usize>)> =
            vec![(start, parents[start].iter().copied().collect())];
        let mut onpath = BTreeSet::from([start]);
        while let Some((node, rest)) = stack.last_mut() {
            let node = *node;
            if let Some(pos) = rest
                .iter()
                .position(|p| rank[*p].is_none() && !onpath.contains(p))
            {
                let next = rest.remove(pos);
                stack.push((next, parents[next].iter().copied().collect()));
                onpath.insert(next);
                continue;
            }
            rank[node] = Some(
                1 + parents[node]
                    .iter()
                    .filter_map(|p| rank[*p])
                    .max()
                    .unwrap_or(-1),
            );
            onpath.remove(&node);
            stack.pop();
        }
    }
    let mut columns: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for i in (0..n).filter(|&i| !parents[i].is_empty() || !children[i].is_empty()) {
        columns.entry(rank[i].unwrap_or(0)).or_default().push(i);
    }
    let mut pos: Vec<Option<(f64, f64)>> = vec![None; n];
    let mut order: BTreeMap<usize, f64> = BTreeMap::new();
    let mut x = 0.;
    for col in columns.values_mut() {
        col.sort_by(|&a, &b| {
            let avg = |i: usize| {
                if parents[i].is_empty() {
                    -1.
                } else {
                    parents[i]
                        .iter()
                        .map(|p| order.get(p).copied().unwrap_or(0.))
                        .sum::<f64>()
                        / parents[i].len() as f64
                }
            };
            avg(a)
                .total_cmp(&avg(b))
                .then(children[b].len().cmp(&children[a].len()))
                .then(a.cmp(&b))
        });
        let mut y = 0.;
        for (k, &i) in col.iter().enumerate() {
            pos[i] = Some((x, y));
            order.insert(i, k as f64);
            y += sizes[i].1 + gap / 2.;
        }
        x += col.iter().map(|&i| sizes[i].0).fold(0., f64::max) + gap * 1.6;
    }
    let mut rest: Vec<usize> = (0..n).filter(|&i| pos[i].is_none()).collect();
    if !rest.is_empty() {
        let area: f64 = rest.iter().map(|&i| sizes[i].0 * sizes[i].1).sum();
        let linked_h = pos
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.map(|p| p.1 + sizes[i].1))
            .fold(0., f64::max);
        let height = rest
            .iter()
            .map(|&i| sizes[i].1)
            .fold(linked_h.max((area * 0.6).sqrt()), f64::max);
        rest.sort_by(|&a, &b| sizes[b].1.total_cmp(&sizes[a].1));
        let (mut col_w, mut y) = (0., 0.);
        for i in rest {
            if y > 0. && y + sizes[i].1 > height {
                x += col_w + gap;
                y = 0.;
                col_w = 0.;
            }
            pos[i] = Some((x, y));
            y += sizes[i].1 + gap / 2.;
            col_w = f64::max(col_w, sizes[i].0);
        }
    }
    pos.into_iter().map(|p| p.unwrap_or_default()).collect()
}

/// The diagram: its cards, links, the view onto it (scale and offset, as d3-zoom keeps them), the card picked, and
/// Find's matches.
#[derive(Clone, Debug, Default)]
pub struct Diagram {
    pub cards: Vec<Card>,
    pub links: Vec<Link>,
    pub selected: Option<usize>,
    /// A column to mark in the selected card (the one Find or a link named).
    pub mark_column: Option<String>,
    pub query: String,
    /// [(card, row)], row None for a table's name.
    pub matches: Vec<(usize, Option<usize>)>,
    /// Which match is shown.
    pub match_at: Option<usize>,
    pub scale: f64,
    pub ox: f64,
    pub oy: f64,
    pub size: (f64, f64),
    pub m: Measures,
}

impl Diagram {
    /// The cards of tables, each sized by its text (measure(text, bold): its width in px), laid out.
    pub fn new(
        tables: Vec<Table>,
        links: &[((String, String), String, (String, String), String)],
        m: Measures,
        measure: &dyn Fn(&str, bool) -> f64,
    ) -> Self {
        let mut index = BTreeMap::new();
        let mut cards = vec![];
        for t in tables {
            index.insert((t.schema.clone(), t.name.clone()), cards.len());
            let head = measure(&t.name, true) + measure(&t.sub(), false) + 24.;
            let widest = t
                .columns
                .iter()
                .map(|c| measure(&c.name, false) + measure(&type_text(c), false) + 64.)
                .fold(head, f64::max);
            let h = m.head + m.row * t.columns.len().max(1) as f64 + 6.;
            cards.push(Card {
                w: m.max_w.min(widest + 2. * m.pad),
                h,
                x: 0.,
                y: 0.,
                table: t,
            });
        }
        let links: Vec<Link> = links
            .iter()
            .filter_map(|(a, ac, b, bc)| {
                Some((*index.get(a)?, ac.clone(), *index.get(b)?, bc.clone()))
            })
            .collect();
        let pos = layout(
            &cards.iter().map(|c| (c.w, c.h)).collect::<Vec<_>>(),
            &links
                .iter()
                .map(|(a, _, b, _)| (*a, *b))
                .collect::<Vec<_>>(),
            56.,
        );
        for (c, (x, y)) in cards.iter_mut().zip(pos) {
            c.x = x;
            c.y = y;
        }
        Self {
            cards,
            links,
            scale: 1.,
            ox: 40.,
            oy: 40.,
            size: (800., 600.),
            m,
            ..Self::default()
        }
    }

    pub fn to_canvas(&self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.ox) / self.scale, (y - self.oy) / self.scale)
    }

    pub fn card_at(&self, x: f64, y: f64) -> Option<usize> {
        let (cx, cy) = self.to_canvas(x, y);
        (0..self.cards.len()).rev().find(|&i| {
            let c = &self.cards[i];
            c.x <= cx && cx <= c.x + c.w && c.y <= cy && cy <= c.y + c.h
        })
    }

    fn bounds(&self, only: Option<usize>) -> Option<(f64, f64, f64, f64)> {
        let cards: Vec<&Card> = match only {
            Some(i) => self.cards.get(i).into_iter().collect(),
            None => self.cards.iter().collect(),
        };
        if cards.is_empty() {
            return None;
        }
        Some((
            cards.iter().map(|c| c.x).fold(f64::MAX, f64::min),
            cards.iter().map(|c| c.y).fold(f64::MAX, f64::min),
            cards.iter().map(|c| c.x + c.w).fold(f64::MIN, f64::max),
            cards.iter().map(|c| c.y + c.h).fold(f64::MIN, f64::max),
        ))
    }

    fn fit_scale(&self) -> f64 {
        let Some(b) = self.bounds(None) else {
            return 1.;
        };
        let (w, h) = self.size;
        ((w - 60.) / (b.2 - b.0).max(1.))
            .min((h - 60.) / (b.3 - b.1).max(1.))
            .max(0.01)
    }

    fn min_scale(&self) -> f64 {
        0.5f64.min(0.8 * self.fit_scale())
    }

    /// Keep the diagram on the screen: d3-zoom's constrain, with a translateExtent of the cards' box grown by half
    /// the view.
    pub fn constrain(&mut self) {
        let Some(b) = self.bounds(None) else { return };
        let (w, h) = self.size;
        let k = self.scale;
        let dx0 = -self.ox / k - (b.0 - w / 2. / k);
        let dx1 = (w - self.ox) / k - (b.2 + w / 2. / k);
        let dy0 = -self.oy / k - (b.1 - h / 2. / k);
        let dy1 = (h - self.oy) / k - (b.3 + h / 2. / k);
        let pick = |d0: f64, d1: f64| {
            if d1 > d0 {
                (d0 + d1) / 2.
            } else if d0.min(0.) != 0. {
                d0.min(0.)
            } else {
                d1.max(0.)
            }
        };
        self.ox += k * pick(dx0, dx1);
        self.oy += k * pick(dy0, dy1);
    }

    /// The view's size changed.
    pub fn resize(&mut self, w: f64, h: f64) {
        if (w, h) != self.size && w > 0. && h > 0. {
            self.size = (w, h);
            self.constrain();
        }
    }

    /// Zoom to scale (within the limits) about (px, py) in the view: the canvas point under it stays there.
    pub fn zoom_to(&mut self, scale: f64, px: f64, py: f64) {
        let (cx, cy) = self.to_canvas(px, py);
        self.scale = MAX_SCALE.min(self.min_scale().max(scale));
        self.ox = px - cx * self.scale;
        self.oy = py - cy * self.scale;
        self.constrain();
    }

    /// The buttons and Ctrl +/−: by a step about the middle (out −1, in +1); 0 fits everything.
    pub fn zoom(&mut self, steps: i32) {
        if steps == 0 {
            return self.fit();
        }
        let (w, h) = self.size;
        self.zoom_to(self.scale * ZOOM_STEP.powi(steps), w / 2., h / 2.);
    }

    /// Ctrl+scroll: by 2^(−dy × factor) about the pointer (pixels: a touchpad's stream, else a wheel's notches).
    pub fn wheel_zoom(&mut self, dy: f64, pixels: bool, px: f64, py: f64) {
        self.zoom_to(
            self.scale * 2f64.powf(-dy * if pixels { PIXEL_ZOOM } else { WHEEL_ZOOM }),
            px,
            py,
        );
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        self.ox += dx;
        self.oy += dy;
        self.constrain();
    }

    /// Zoom and pan so every card fills the view (no closer than 1.2).
    pub fn fit(&mut self) {
        let Some((x0, y0, x1, y1)) = self.bounds(None) else {
            return;
        };
        let (w, h) = self.size;
        self.scale = 1.2f64.min(self.fit_scale());
        self.ox = (w - (x1 - x0) * self.scale) / 2. - x0 * self.scale;
        self.oy = (h - (y1 - y0) * self.scale) / 2. - y0 * self.scale;
        self.constrain();
    }

    /// Select a card and centre it, zoomed in enough to read.
    pub fn focus(&mut self, i: usize) {
        let Some(c) = self.cards.get(i) else { return };
        let (cx, cy) = (c.x + c.w / 2., c.y + self.m.head);
        self.selected = Some(i);
        self.scale = MAX_SCALE.min(self.scale.max(0.9));
        self.ox = self.size.0 / 2. - cx * self.scale;
        self.oy = self.size.1 / 3. - cy * self.scale;
        self.constrain();
    }

    /// A card dragged to a canvas point (from where it was when the drag began, by the pointer's move).
    pub fn move_card(&mut self, i: usize, from: (f64, f64), dx: f64, dy: f64) {
        if let Some(c) = self.cards.get_mut(i) {
            c.x = from.0 + dx / self.scale;
            c.y = from.1 + dy / self.scale;
        }
    }

    /// The cards linked to the one selected (their edges lit), and it.
    pub fn near(&self) -> BTreeSet<usize> {
        let Some(s) = self.selected else {
            return BTreeSet::new();
        };
        let mut out = BTreeSet::from([s]);
        for (a, _, b, _) in &self.links {
            if *a == s {
                out.insert(*b);
            }
            if *b == s {
                out.insert(*a);
            }
        }
        out
    }

    fn row_y(&self, card: &Card, column: &str) -> f64 {
        card.table
            .columns
            .iter()
            .position(|c| c.name == column)
            .map_or(card.y + self.m.head / 2., |k| {
                card.y + self.m.head + k as f64 * self.m.row + self.m.row / 2.
            })
    }

    /// A link's curve on the canvas: its start, its two control points and its end.
    pub fn link_curve(&self, link: &Link) -> [(f64, f64); 4] {
        let (a, ac, b, bc) = link;
        let (ca, cb) = (&self.cards[*a], &self.cards[*b]);
        let (ya, yb) = (self.row_y(ca, ac), self.row_y(cb, bc));
        let (xa, xb, d) = if ca.x + ca.w / 2. >= cb.x + cb.w / 2. {
            (ca.x, cb.x + cb.w, -1.)
        } else {
            (ca.x + ca.w, cb.x, 1.)
        };
        if a == b {
            return [(xa, ya), (xa + 60., ya), (xa + 60., yb), (xa, yb)];
        }
        let bend = 40f64.max((xb - xa).abs() / 2.);
        [(xa, ya), (xa + d * bend, ya), (xb - d * bend, yb), (xb, yb)]
    }

    /// Find: text (any case) in the tables' names and their columns'; the matches, in the cards' order.
    pub fn set_query(&mut self, text: &str) {
        self.query = text.trim().to_lowercase();
        self.matches.clear();
        if self.query.is_empty() {
            return;
        }
        for (i, c) in self.cards.iter().enumerate() {
            if c.table.name.to_lowercase().contains(&self.query) {
                self.matches.push((i, None));
            }
            for (k, col) in c.table.columns.iter().enumerate() {
                if col.name.to_lowercase().contains(&self.query) {
                    self.matches.push((i, Some(k)));
                }
            }
        }
    }

    /// The next match shown (step 1) or the one before (−1), round the end: its table selected and centred, a
    /// column's row marked. What the status line says ("2 of 5").
    pub fn next_match(&mut self, step: i64) -> Option<String> {
        if self.matches.is_empty() {
            return None;
        }
        let n = self.matches.len() as i64;
        let at = (self.match_at.map_or(-1, |a| a as i64) + step).rem_euclid(n) as usize;
        self.match_at = Some(at);
        let (i, row) = self.matches[at];
        self.mark_column = row.map(|k| self.cards[i].table.columns[k].name.clone());
        self.focus(i);
        Some(say(
            "glossary.count",
            &[
                ("matched", (at + 1).into()),
                ("total", self.matches.len().into()),
            ],
        ))
    }

    /// Find's text changed (find_changed): every match lit and the first shown (a table named just so before any);
    /// what the status line says, None for the summary again.
    pub fn find(&mut self, text: &str) -> Option<String> {
        self.set_query(text);
        self.match_at = None;
        if self.query.is_empty() {
            self.mark_column = None;
            return None;
        }
        if self.matches.is_empty() {
            return Some(say(
                "glossary.count",
                &[("matched", 0.into()), ("total", 0.into())],
            ));
        }
        let exact = self
            .matches
            .iter()
            .position(|(i, row)| {
                row.is_none() && self.cards[*i].table.name.to_lowercase() == self.query
            })
            .unwrap_or(0);
        self.match_at = exact.checked_sub(1);
        self.next_match(1)
    }

    /// The minimap (bottom right; mini: its width, height and inset): where it is, and that a canvas point (x, y) is
    /// drawn at (mx + (x − bx)·k, my + (y − by)·k) in it. None without tables, or in a small view.
    pub fn mini(&self, mini: (f64, f64, f64)) -> Option<Mini> {
        let (w, h) = self.size;
        if w < 360. || h < 260. {
            return None;
        }
        let (x0, y0, x1, y1) = self.bounds(None)?;
        let m = 0.04 * (x1 - x0).max(y1 - y0);
        let (x0, y0, x1, y1) = (x0 - m, y0 - m, x1 + m, y1 + m);
        let k = (mini.0 / (x1 - x0).max(1.)).min(mini.1 / (y1 - y0).max(1.));
        let (mw, mh) = ((x1 - x0) * k, (y1 - y0) * k);
        Some(Mini {
            x: w - mini.2 - mw,
            y: h - mini.2 - mh,
            w: mw,
            h: mh,
            k,
            bx: x0,
            by: y0,
        })
    }

    /// Whether (x, y) in the view is on the minimap.
    pub fn in_mini(&self, mini: (f64, f64, f64), x: f64, y: f64) -> bool {
        self.mini(mini).is_some_and(|g| {
            g.x - 4. <= x && x <= g.x + g.w + 4. && g.y - 4. <= y && y <= g.y + g.h + 4.
        })
    }

    /// The view centred on the canvas point under (x, y) in the minimap.
    pub fn mini_centre(&mut self, mini: (f64, f64, f64), x: f64, y: f64) {
        let Some(g) = self.mini(mini) else { return };
        let cx = g.bx + (x.clamp(g.x, g.x + g.w) - g.x) / g.k;
        let cy = g.by + (y.clamp(g.y, g.y + g.h) - g.y) / g.k;
        self.ox = self.size.0 / 2. - cx * self.scale;
        self.oy = self.size.1 / 2. - cy * self.scale;
        self.constrain();
    }

    pub fn name_matches(&self, i: usize) -> bool {
        !self.query.is_empty()
            && self.cards[i]
                .table
                .name
                .to_lowercase()
                .contains(&self.query)
    }

    pub fn column_matches(&self, i: usize, k: usize) -> bool {
        !self.query.is_empty()
            && self.cards[i].table.columns[k]
                .name
                .to_lowercase()
                .contains(&self.query)
    }
}

/// The minimap's place: its box in the view, and its scale and origin on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mini {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub k: f64,
    pub bx: f64,
    pub by: f64,
}

/// A column's type as its card shows it: nullable ones end in ?.
pub fn type_text(c: &DbColumn) -> String {
    format!("{}{}", c.kind, if c.null { "?" } else { "" })
}

/// A server as its picker lists it: its container, engine and version.
pub fn server_label(s: &Value) -> String {
    let container = s["container"].as_str().unwrap_or_default();
    let engine = if s["engine"] == "arango" {
        "ArangoDB"
    } else {
        "Postgres"
    };
    match s["version"].as_str().filter(|v| !v.is_empty()) {
        Some(v) => format!("{container} ({engine} {v})"),
        None => container.to_owned(),
    }
}

/// The view's state.
#[derive(Clone, Debug, Default)]
pub struct Databases {
    pub servers: Vec<Value>,
    pub dbs: BTreeMap<String, Vec<String>>,
    pub server: Option<usize>,
    pub database: Option<String>,
    /// The schema read: its tables and links, all its namespaces.
    pub tables: Vec<Table>,
    pub links: Vec<((String, String), String, (String, String), String)>,
    pub namespace: String,
    pub diagram: Diagram,
    pub status: String,
    summary: String,
    pub missing: Option<Value>,
    /// A table's first rows: its title, the columns, the rows' cells (None: NULL).
    pub rows: Option<(String, Vec<String>, Vec<Vec<Option<String>>>)>,
    generation: u64,
    rows_generation: u64,
    pub m: Measures,
    /// The diagram's laid out and waits to be fitted to its view.
    pub fit_pending: bool,
}

fn dbs(v: &Value) -> Value {
    json!({"op": "databases", "what": v})
}

impl Databases {
    pub fn new(m: Measures) -> Self {
        Self {
            m,
            namespace: "public".into(),
            ..Self::default()
        }
    }

    pub fn title() -> String {
        say("window.database_schemas", &[])
    }

    /// The host's servers looked for.
    pub fn look(&mut self) -> Ask {
        self.status = say("databases.looking_for_servers", &[]);
        self.missing = None;
        self.generation += 1;
        Ask {
            generation: self.generation,
            step: Step::Contexts,
            request: dbs(&json!("servers")),
        }
    }

    pub fn server_labels(&self) -> Vec<String> {
        self.servers.iter().map(server_label).collect()
    }

    pub fn container(&self) -> Option<String> {
        self.servers.get(self.server?)?["container"]
            .as_str()
            .map(str::to_owned)
    }

    pub fn database_names(&self) -> Vec<String> {
        self.container()
            .and_then(|c| self.dbs.get(&c).cloned())
            .unwrap_or_default()
    }

    /// The schemas of the database read: public first.
    pub fn namespaces(&self) -> Vec<String> {
        let mut s: Vec<String> = self
            .tables
            .iter()
            .map(|t| t.schema.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        s.sort_by_key(|n| (n != "public", n.clone()));
        if s.is_empty() {
            s.push("public".into());
        }
        s
    }

    /// A server picked: its first database (not postgres, if it has another) read.
    pub fn pick_server(&mut self, i: usize) -> Option<Ask> {
        self.server = Some(i);
        let names = self.database_names();
        let db = names
            .iter()
            .find(|d| *d != "postgres")
            .or(names.first())?
            .clone();
        Some(self.load(&db))
    }

    /// A database read: its schema.
    pub fn load(&mut self, database: &str) -> Ask {
        self.database = Some(database.to_owned());
        self.status = say("databases.reading", &[("database", database.into())]);
        self.generation += 1;
        Ask {
            generation: self.generation,
            step: Step::List,
            request: json!({"op": "databases", "what": "schema", "container": self.container(), "database": database}),
        }
    }

    /// A schema picked: its tables drawn.
    pub fn show_namespace(
        &mut self,
        ns: &str,
        measure: &dyn Fn(&str, bool) -> f64,
        took: Option<f64>,
    ) {
        self.namespace = ns.to_owned();
        let mut tables: Vec<Table> = self
            .tables
            .iter()
            .filter(|t| t.schema == ns)
            .cloned()
            .collect();
        tables.sort_by(|a, b| a.name.cmp(&b.name));
        let links: Vec<_> = self
            .links
            .iter()
            .filter(|l| l.0.0 == ns && l.2.0 == ns)
            .cloned()
            .collect();
        let size = self.diagram.size;
        let query = self.diagram.query.clone();
        self.diagram = Diagram::new(tables, &links, self.m, measure);
        self.diagram.size = size;
        self.diagram.set_query(&query);
        self.fit_pending = true;
        let mut parts = vec![
            self.database.clone().unwrap_or_default(),
            ns.to_owned(),
            say(
                "databases.tables",
                &[("n", self.diagram.cards.len().into())],
            ),
            say("databases.foreign_keys", &[("n", links.len().into())]),
            say("databases.read_only", &[]),
        ];
        if let Some(t) = took.filter(|t| *t > 0.) {
            parts.push(say(
                "databases.read_in",
                &[("seconds", format!("{t:.2}").into())],
            ));
        }
        self.summary = parts.join(" · ");
        self.status = self.summary.clone();
    }

    /// The summary again (Find cleared).
    pub fn show_summary(&mut self) {
        self.status = self.summary.clone();
    }

    /// A table's first rows asked for (its card double-clicked, Rows).
    pub fn load_rows(&mut self, card: usize) -> Option<Ask> {
        let t = self.diagram.cards.get(card)?.table.clone();
        self.rows_generation += 1;
        self.rows = Some((
            format!(
                "{}.{}: {}",
                t.schema,
                t.name,
                say("databases.reading_rows", &[])
            ),
            t.columns.iter().map(|c| c.name.clone()).collect(),
            vec![],
        ));
        Some(Ask {
            generation: self.rows_generation,
            step: Step::Details(format!("{}.{}", t.schema, t.name)),
            request: json!({"op": "databases", "what": "rows", "container": self.container(),
                            "database": self.database, "schema": t.schema, "table": t.name}),
        })
    }

    /// A reply to ask: the view as it says; the next request, if there's one.
    pub fn answer(
        &mut self,
        ask: &Ask,
        reply: &Value,
        measure: &dyn Fn(&str, bool) -> f64,
    ) -> Option<Ask> {
        match &ask.step {
            Step::Details(name) => {
                if ask.generation != self.rows_generation {
                    return None;
                }
                let (_, cols, _) = self.rows.clone()?;
                let rows: Vec<Vec<Option<String>>> = reply["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        cols.iter()
                            .map(|c| match &r[c.as_str()] {
                                Value::Null => None,
                                Value::String(s) => Some(clip(s)),
                                other => Some(clip(&other.to_string())),
                            })
                            .collect()
                    })
                    .collect();
                let said = reply["error"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| say("databases.first_rows", &[("n", rows.len().into())]));
                self.rows = Some((format!("{name}: {said}"), cols, rows));
                None
            }
            _ if ask.generation != self.generation => None,
            Step::Contexts => {
                if let Some(dep) = reply.get("missing").filter(|d| d.is_object()) {
                    self.missing = Some(dep.clone());
                    self.status.clear();
                    return None;
                }
                self.servers = reply["servers"].as_array().cloned().unwrap_or_default();
                self.dbs = reply["databases"]
                    .as_object()
                    .map(|o| {
                        o.iter()
                            .map(|(k, v)| {
                                (
                                    k.clone(),
                                    v.as_array()
                                        .into_iter()
                                        .flatten()
                                        .filter_map(|d| d.as_str().map(str::to_owned))
                                        .collect(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(e) = reply["error"].as_str().filter(|e| !e.is_empty()) {
                    self.status = e.to_owned();
                    return None;
                }
                if self.servers.is_empty() {
                    self.status = say("databases.no_postgres", &[]);
                    return None;
                }
                self.pick_server(0)
            }
            Step::List => {
                let database = self.database.clone().unwrap_or_default();
                if let Some(e) = reply["error"].as_str().filter(|e| !e.is_empty()) {
                    self.status = format!("{database}: {e}");
                    return None;
                }
                self.tables = reply["tables"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|t| Table {
                        schema: t["schema"].as_str().unwrap_or_default().into(),
                        name: t["name"].as_str().unwrap_or_default().into(),
                        kind: t["kind"].as_str().unwrap_or("r").into(),
                        rows: t["rows"].as_u64().unwrap_or(0),
                        columns: t["columns"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|c| DbColumn {
                                name: c["name"].as_str().unwrap_or_default().into(),
                                kind: c["type"].as_str().unwrap_or_default().into(),
                                null: c["null"].as_bool().unwrap_or(false),
                                pk: c["pk"].as_bool().unwrap_or(false),
                                fk: !c["fk"].is_null() && c["fk"] != false,
                            })
                            .collect(),
                    })
                    .collect();
                self.links = reply["links"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| {
                        let s = |k: &str| l[k].as_str().unwrap_or_default().to_owned();
                        (
                            (s("from_schema"), s("from_table")),
                            s("from_column"),
                            (s("to_schema"), s("to_table")),
                            s("to_column"),
                        )
                    })
                    .collect();
                let spaces = self.namespaces();
                let ns = if spaces.contains(&self.namespace) {
                    self.namespace.clone()
                } else {
                    spaces[0].clone()
                };
                self.show_namespace(&ns, measure, reply["took"].as_f64());
                None
            }
            _ => None,
        }
    }
}

fn clip(s: &str) -> String {
    if s.chars().count() > 120 {
        format!("{}…", s.chars().take(120).collect::<String>())
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width(s: &str, _bold: bool) -> f64 {
        7. * s.chars().count() as f64
    }

    #[test]
    fn a_schema_is_laid_out_parents_left_of_children() {
        let mut d = Databases::new(Measures::default());
        let ask = d.look();
        let ask = d
            .answer(
                &ask,
                &json!({"servers": [{"container": "pg", "version": "16.2"}],
                                  "databases": {"pg": ["postgres", "shop"]}}),
                &width,
            )
            .unwrap();
        assert_eq!(ask.request["database"], "shop");
        assert_eq!(d.server_labels(), ["pg (Postgres 16.2)"]);
        d.answer(&ask, &json!({"took": 0.12, "tables": [
                {"schema": "public", "name": "orders", "kind": "r", "rows": 3, "columns": [
                    {"name": "id", "type": "int", "pk": true}, {"name": "user_id", "type": "int", "fk": "users.id", "null": true}]},
                {"schema": "public", "name": "users", "kind": "r", "rows": 2, "columns": [{"name": "id", "type": "int", "pk": true}]},
                {"schema": "public", "name": "notes", "kind": "v", "columns": [{"name": "body", "type": "text"}]}],
            "links": [{"from_schema": "public", "from_table": "orders", "from_column": "user_id",
                       "to_schema": "public", "to_table": "users", "to_column": "id"}]}), &width);
        let cards = &d.diagram.cards;
        let at = |n: &str| cards.iter().find(|c| c.table.name == n).unwrap();
        assert!(at("users").x < at("orders").x);
        assert!(at("notes").x > at("orders").x);
        assert_eq!(
            d.status,
            "shop · public · 3 tables · 1 foreign key · read-only · read in 0.12 s"
        );
        d.diagram.set_query("user");
        assert_eq!(d.diagram.matches.len(), 2);
        d.diagram.size = (800., 600.);
        d.diagram.fit();
        assert!(d.diagram.scale <= 1.2);
        let c = d.diagram.link_curve(&d.diagram.links[0]);
        assert!(c[0].0 < c[3].0 || c[0].0 > c[3].0);
        let rows = d.load_rows(0).unwrap();
        d.answer(&rows, &json!({"rows": [{"body": null}]}), &width);
        assert_eq!(d.rows.as_ref().unwrap().2, vec![vec![None]]);
    }
}
