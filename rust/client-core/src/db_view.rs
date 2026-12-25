//! ☰ → Databases with no toolkit: the host's asks (the databases op: servers, schema, rows), how a server
//! is named, which database opens first, the schemas in order, the tables laid out (schema_layout), the diagram's
//! view (zoom and pan as d3-zoom's, kept over the diagram, fitted, a card centred, the minimap), Find's matches, and
//! the status line's summary.

use crate::{
    copy::say,
    wire::types::{Databases, DatabasesOp, DatabasesWhat, DbLink, DbServer, DbTable},
};

/// A named diagram destination. An absent qualifier allows discovery, an explicit one
/// must match so a same-named table in a different database is never substituted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub container: String,
    pub database: String,
    pub schema: String,
    pub table: Option<String>,
    pub column: Option<String>,
}

impl Target {
    /// The server it's on: one that couldn't list its databases too, if it's named.
    pub fn server(&self, servers: &[DbServer], dbs: &std::collections::BTreeMap<String, Vec<String>>) -> Option<usize> {
        servers.iter().position(|s| {
            (self.container.is_empty() || self.container == s.container)
                && (self.database.is_empty() || dbs.get(&s.container).map_or(!self.container.is_empty(), |names| names.contains(&self.database)))
        })
    }

    pub fn matches(&self, t: &DbTable) -> bool {
        self.matches_parts(&t.schema, &t.name, t.columns.iter().flatten().map(|c| c.name.as_str()))
    }

    pub fn matches_parts<'a>(&self, schema: &str, name: &str, mut columns: impl Iterator<Item = &'a str>) -> bool {
        (self.schema.is_empty() || self.schema == schema)
            && match self.table.as_deref() {
                // A column is a highlight within a named table. Losing it
                // should not prevent opening the table itself.
                Some(table) => table == name,
                None => self.column.as_deref().is_none_or(|n| columns.any(|column| column == n)),
            }
    }
}

fn databases(what: DatabasesWhat) -> Databases {
    Databases { op: DatabasesOp::Value, req: None, trace: None, what: Some(what), container: None, database: None, schema: None, table: None, sql: None }
}

/// The host's database servers and each one's databases.
pub fn servers() -> Databases {
    databases(DatabasesWhat::Servers)
}

/// One database's tables and foreign keys.
pub fn schema(container: &str, database: &str) -> Databases {
    Databases { container: Some(container.into()), database: Some(database.into()), ..databases(DatabasesWhat::Schema) }
}

/// A table's first rows.
pub fn rows(container: &str, database: &str, schema: &str, table: &str) -> Databases {
    Databases {
        container: Some(container.into()),
        database: Some(database.into()),
        schema: Some(schema.into()),
        table: Some(table.into()),
        ..databases(DatabasesWhat::Rows)
    }
}

/// A server as its picker lists it: its container, its engine and version.
pub fn server_label(s: &DbServer) -> String {
    let engine = if s.engine.as_deref() == Some("arango") { "ArangoDB" } else { "Postgres" };
    match s.version.as_deref().filter(|v| !v.is_empty()) {
        Some(v) => format!("{} ({engine} {v})", s.container),
        None => s.container.clone(),
    }
}

/// The database a server opens on: its first that isn't "postgres", else its first.
pub fn first_database(names: &[String]) -> Option<String> {
    names.iter().find(|d| *d != "postgres").or_else(|| names.first()).cloned()
}

/// A database's schemas: "public" first, then the rest by name (none: "public").
pub fn schemas(tables: &[DbTable]) -> Vec<String> {
    let mut all: Vec<String> = tables.iter().map(|t| t.schema.clone()).collect();
    all.sort_by(|a, b| (a != "public", a).cmp(&(b != "public", b)));
    all.dedup();
    if all.is_empty() {
        all.push("public".to_owned());
    }
    all
}

/// One schema's tables (by name) and its links among them, as (from table, from column, to table, to column) indices
/// into the tables.
pub fn in_schema(tables: &[DbTable], links: &[DbLink], schema: &str) -> (Vec<DbTable>, Vec<(usize, String, usize, String)>) {
    let mut shown: Vec<DbTable> = tables.iter().filter(|t| t.schema == schema).cloned().collect();
    shown.sort_by(|a, b| a.name.cmp(&b.name));
    let at = |name: &str| shown.iter().position(|t| t.name == name);
    let ours = |s: &Option<String>| s.as_deref().unwrap_or(schema) == schema;
    let joined = links
        .iter()
        .filter(|l| ours(&l.from_schema) && ours(&l.to_schema))
        .filter_map(|l| Some((at(&l.from_table)?, l.from_column.clone().unwrap_or_default(), at(&l.to_table)?, l.to_column.clone().unwrap_or_default())))
        .collect();
    (shown, joined)
}

/// What a card's header says at its right: its rows (a table's), or what it is.
pub fn card_sub(t: &DbTable) -> String {
    match t.kind.as_deref().unwrap_or("r") {
        "r" | "p" => say("databases.rows", &[("n", t.rows.as_ref().and_then(|n| n.as_i64()).unwrap_or(0).into())]),
        "v" => say("databases.view", &[]),
        "m" => say("databases.materialized_view", &[]),
        "f" => say("databases.foreign_table", &[]),
        _ => String::new(),
    }
}

/// Positions for the cards (schema_layout): sizes (w, h); links (child, parent), a child holding a foreign key to its
/// parent. Linked tables in columns, each one column right of the tables it references, ordered to keep links short;
/// tables without links in a grid beside them.
pub fn layout(sizes: &[(f64, f64)], links: &[(usize, usize)], gap: f64) -> Vec<(f64, f64)> {
    let n = sizes.len();
    let mut parents = vec![std::collections::BTreeSet::new(); n];
    let mut children = vec![std::collections::BTreeSet::new(); n];
    for &(c, p) in links {
        if c != p && c < n && p < n {
            parents[c].insert(p);
            children[p].insert(c);
        }
    }
    // (the longest chain of references below each table; a cycle cut where it closes)
    let mut rank: Vec<Option<i64>> = vec![None; n];
    for start in 0..n {
        if rank[start].is_some() {
            continue;
        }
        // (each node's parents taken in order: the same edge cut in a cycle every time)
        let mut stack: Vec<(usize, Vec<usize>)> = vec![(start, parents[start].iter().rev().copied().collect())];
        let mut onpath = std::collections::BTreeSet::from([start]);
        while let Some((node, pending)) = stack.last_mut() {
            let node = *node;
            if let Some(next) = pending.pop() {
                if rank[next].is_none() && !onpath.contains(&next) {
                    onpath.insert(next);
                    stack.push((next, parents[next].iter().rev().copied().collect()));
                }
                continue;
            }
            rank[node] = Some(1 + parents[node].iter().filter_map(|&p| rank[p]).max().unwrap_or(-1));
            onpath.remove(&node);
            stack.pop();
        }
    }
    let linked: Vec<usize> = (0..n).filter(|&i| !parents[i].is_empty() || !children[i].is_empty()).collect();
    let mut columns: std::collections::BTreeMap<i64, Vec<usize>> = Default::default();
    for &i in &linked {
        columns.entry(rank[i].unwrap_or(0)).or_default().push(i);
    }
    let mut pos: Vec<Option<(f64, f64)>> = vec![None; n];
    let mut order: std::collections::HashMap<usize, usize> = Default::default();
    let mut x = 0.0;
    for col in columns.values_mut() {
        col.sort_by(|&a, &b| {
            let key = |i: usize| {
                let avg = if parents[i].is_empty() {
                    -1.0
                } else {
                    parents[i].iter().map(|p| *order.get(p).unwrap_or(&0) as f64).sum::<f64>() / parents[i].len() as f64
                };
                (avg, -(children[i].len() as i64), i)
            };
            let (ka, kb) = (key(a), key(b));
            ka.0.total_cmp(&kb.0).then(ka.1.cmp(&kb.1)).then(ka.2.cmp(&kb.2))
        });
        let mut y = 0.0;
        for (k, &i) in col.iter().enumerate() {
            pos[i] = Some((x, y));
            order.insert(i, k);
            y += sizes[i].1 + gap / 2.0;
        }
        x += col.iter().map(|&i| sizes[i].0).fold(0.0, f64::max) + gap * 1.6;
    }
    let mut rest: Vec<usize> = (0..n).filter(|&i| pos[i].is_none()).collect();
    if !rest.is_empty() {
        // (a grid of columns about as tall as the linked part, or a square, alone)
        let area: f64 = rest.iter().map(|&i| sizes[i].0 * sizes[i].1).sum();
        let linked_h = pos.iter().enumerate().filter_map(|(i, p)| p.map(|p| p.1 + sizes[i].1)).fold(0.0, f64::max);
        let height = rest.iter().map(|&i| sizes[i].1).fold(linked_h.max((area * 0.6).sqrt()), f64::max);
        rest.sort_by(|&a, &b| sizes[b].1.total_cmp(&sizes[a].1));
        let (mut col_w, mut y) = (0.0f64, 0.0);
        for i in rest {
            if y > 0.0 && y + sizes[i].1 > height {
                x += col_w + gap;
                y = 0.0;
                col_w = 0.0;
            }
            pos[i] = Some((x, y));
            y += sizes[i].1 + gap / 2.0;
            col_w = col_w.max(sizes[i].0);
        }
    }
    pos.into_iter().map(|p| p.unwrap_or((0.0, 0.0))).collect()
}

/// A card on the canvas: where it is and how big.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The diagram's view (SchemaCanvas's), as d3-zoom's: the scale and the canvas origin's place in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f64,
    pub ox: f64,
    pub oy: f64,
}

impl Default for View {
    fn default() -> Self {
        Self { scale: 1.0, ox: 40.0, oy: 40.0 }
    }
}

/// Closer is only bigger, no more legible (React Flow's maxZoom).
pub const MAX_SCALE: f64 = 2.0;
/// d3-zoom's wheelDelta: a wheel's notch, a touchpad's pixel.
pub const WHEEL_ZOOM: f64 = 0.2;
pub const PIXEL_ZOOM: f64 = 0.002;
/// Pixels a wheel's notch pans.
pub const WHEEL_PAN: f64 = 50.0;
/// The buttons' and Ctrl +/−'s step.
pub const ZOOM_STEP: f64 = 1.2;

/// The box round the cards, or None.
pub fn bounds(cards: &[Rect]) -> Option<(f64, f64, f64, f64)> {
    let first = cards.first()?;
    Some(cards.iter().fold((first.x, first.y, first.x + first.w, first.y + first.h), |b, c| {
        (b.0.min(c.x), b.1.min(c.y), b.2.max(c.x + c.w), b.3.max(c.y + c.h))
    }))
}

impl View {
    pub fn to_canvas(&self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.ox) / self.scale, (y - self.oy) / self.scale)
    }

    /// The scale at which the cards just fit the view (w, h), 30 px clear of its edges.
    pub fn fit_scale(cards: &[Rect], w: f64, h: f64) -> f64 {
        bounds(cards).map_or(1.0, |b| ((w - 60.0) / (b.2 - b.0).max(1.0)).min((h - 60.0) / (b.3 - b.1).max(1.0)).max(0.01))
    }

    /// As far out as it zooms: 0.5, or for a diagram too big for that, a little smaller than fitting it.
    pub fn min_scale(cards: &[Rect], w: f64, h: f64) -> f64 {
        0.5f64.min(0.8 * Self::fit_scale(cards, w, h))
    }

    /// Zoomed to scale (within the limits) about the view's point (px, py): the canvas point at (or `at`) stays there.
    pub fn zoom_to(&mut self, cards: &[Rect], w: f64, h: f64, scale: f64, px: f64, py: f64, at: Option<(f64, f64)>) {
        let (cx, cy) = at.unwrap_or_else(|| self.to_canvas(px, py));
        self.scale = scale.clamp(Self::min_scale(cards, w, h), MAX_SCALE);
        self.ox = px - cx * self.scale;
        self.oy = py - cy * self.scale;
        self.constrain(cards, w, h);
    }

    pub fn pan_by(&mut self, cards: &[Rect], w: f64, h: f64, dx: f64, dy: f64) {
        self.ox += dx;
        self.oy += dy;
        self.constrain(cards, w, h);
    }

    /// Kept over the diagram (d3-zoom's constrain, the cards' box grown by half the view): the view's middle stays
    /// over the box; an axis the view is wider than it, centred.
    pub fn constrain(&mut self, cards: &[Rect], w: f64, h: f64) {
        let Some(b) = bounds(cards) else { return };
        let k = self.scale;
        let dx0 = -self.ox / k - (b.0 - w / 2.0 / k);
        let dx1 = (w - self.ox) / k - (b.2 + w / 2.0 / k);
        let dy0 = -self.oy / k - (b.1 - h / 2.0 / k);
        let dy1 = (h - self.oy) / k - (b.3 + h / 2.0 / k);
        let fix = |lo: f64, hi: f64| if hi > lo { (lo + hi) / 2.0 } else if lo < 0.0 { lo } else { hi.max(0.0) };
        self.ox += k * fix(dx0, dx1);
        self.oy += k * fix(dy0, dy1);
    }

    /// Zoomed and panned so the cards fill the view (a few small ones: no closer than 1.2).
    pub fn fit(&mut self, cards: &[Rect], w: f64, h: f64) {
        let Some(b) = bounds(cards) else { return };
        self.scale = 1.2f64.min(Self::fit_scale(cards, w, h));
        self.ox = (w - (b.2 - b.0) * self.scale) / 2.0 - b.0 * self.scale;
        self.oy = (h - (b.3 - b.1) * self.scale) / 2.0 - b.1 * self.scale;
        self.constrain(cards, w, h);
    }

    /// A card centred, zoomed in enough to read (its head a third down).
    pub fn focus(&mut self, cards: &[Rect], w: f64, h: f64, card: Rect, head: f64) {
        self.scale = self.scale.max(0.9).min(MAX_SCALE);
        self.ox = w / 2.0 - (card.x + card.w / 2.0) * self.scale;
        self.oy = h / 3.0 - (card.y + head) * self.scale;
        self.constrain(cards, w, h);
    }
}

/// Where the minimap is: (mx, my, mw, mh, k, bx, by), a canvas point (x, y) drawn at (mx + (x − bx)·k, my + (y − by)·k);
/// None without cards or in a small view.
pub fn minimap(cards: &[Rect], w: f64, h: f64, most_w: f64, most_h: f64, pad: f64) -> Option<(f64, f64, f64, f64, f64, f64, f64)> {
    if w < 360.0 || h < 260.0 {
        return None;
    }
    let (x0, y0, x1, y1) = bounds(cards)?;
    let m = 0.04 * (x1 - x0).max(y1 - y0);
    let (x0, y0, x1, y1) = (x0 - m, y0 - m, x1 + m, y1 + m);
    let k = (most_w / (x1 - x0).max(1.0)).min(most_h / (y1 - y0).max(1.0));
    let (mw, mh) = ((x1 - x0) * k, (y1 - y0) * k);
    Some((w - pad - mw, h - pad - mh, mw, mh, k, x0, y0))
}

/// Find's matches in the tables (any case, substring): (table, None for its name or Some(its column's index)).
pub fn matches(tables: &[DbTable], q: &str) -> Vec<(usize, Option<usize>)> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (i, t) in tables.iter().enumerate() {
        if t.name.to_lowercase().contains(&q) {
            out.push((i, None));
        }
        for (k, c) in t.columns.iter().flatten().enumerate() {
            if c.name.to_lowercase().contains(&q) {
                out.push((i, Some(k)));
            }
        }
    }
    out
}

/// The status line's summary: database · schema · tables · foreign keys · read-only · read in (a fresh read's).
pub fn summary(database: &str, schema: &str, tables: usize, links: usize, took: f64) -> String {
    let mut parts = vec![
        database.to_owned(),
        schema.to_owned(),
        say("databases.tables", &[("n", (tables as i64).into())]),
        say("databases.foreign_keys", &[("n", (links as i64).into())]),
        say("databases.read_only", &[]),
    ];
    if took > 0.0 {
        parts.push(say("databases.read_in", &[("seconds", format!("{took:.2}").into())]));
    }
    parts.join(" · ")
}

/// A cell of a table's rows as the pane shows it: NULL, JSON for an object or a list, else its text, cut at 120.
pub fn cell(v: &serde_json::Value) -> (String, bool) {
    let text = match v {
        serde_json::Value::Null => return (say("databases.null", &[]), true),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if text.chars().count() > 120 { (format!("{}…", text.chars().take(120).collect::<String>()), false) } else { (text, false) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagram_target_matches_only_the_requested_server_database_and_schema() {
        let servers = ["alpha", "beta"].map(|s| DbServer { container: s.into(), engine: None, version: None });
        let dbs = servers.iter().map(|s| (s.container.clone(), vec!["shop".into()])).collect();
        let mut target = Target { container: "beta".into(), database: "shop".into(), schema: "sales".into(), table: Some("orders".into()), column: None };
        assert_eq!(target.server(&servers, &dbs), Some(1));
        target.database = "gone".into();
        assert_eq!(target.server(&servers, &dbs), None);
        let table = |ns: &str| DbTable { schema: ns.into(), name: "orders".into(), ..Default::default() };
        assert!(!target.matches(&table("public")));
        assert!(target.matches(&table("sales")));
        target.column = Some("missing".into());
        assert!(target.matches(&table("sales")));
        target.table = None;
        assert!(!target.matches(&table("sales")));
    }

    #[test]
    fn linked_tables_go_in_columns_by_what_they_reference() {
        // (orders → users, items → orders; tags alone)
        let sizes = [(100.0, 50.0), (100.0, 80.0), (100.0, 60.0), (100.0, 40.0)];
        let pos = layout(&sizes, &[(1, 0), (2, 1)], 56.0);
        assert!(pos[0].0 < pos[1].0 && pos[1].0 < pos[2].0, "each one column right of what it references");
        assert!(pos[3].0 > pos[2].0, "the unlinked beside them");
    }

    #[test]
    fn the_view_fits_and_stays_over_the_diagram() {
        let cards = [Rect { x: 0.0, y: 0.0, w: 200.0, h: 100.0 }, Rect { x: 400.0, y: 300.0, w: 200.0, h: 100.0 }];
        let mut v = View::default();
        v.fit(&cards, 800.0, 600.0);
        assert!(v.scale <= 1.2);
        v.pan_by(&cards, 800.0, 600.0, -100_000.0, 0.0);
        let (cx, _) = v.to_canvas(400.0, 300.0);
        assert!(cx <= 600.0 + 1e-6, "the view's middle stays over the cards");
        v.zoom_to(&cards, 800.0, 600.0, 99.0, 400.0, 300.0, None);
        assert_eq!(v.scale, MAX_SCALE);
    }

    #[test]
    fn servers_named_and_the_first_database_isnt_postgres() {
        let s = DbServer { container: "db".into(), engine: Some("postgres".into()), version: Some("17".into()) };
        assert_eq!(server_label(&s), "db (Postgres 17)");
        assert_eq!(first_database(&["postgres".into(), "app".into()]).as_deref(), Some("app"));
    }

    #[test]
    fn diagram_links_follow_sorted_tables_without_crossing_schemas() {
        let table = |schema: &str, name: &str| DbTable { schema: schema.into(), name: name.into(), ..Default::default() };
        let tables = [table("public", "orders"), table("public", "accounts"), table("audit", "accounts")];
        let link = DbLink {
            from_table: "orders".into(), from_column: Some("buyer".into()),
            to_table: "accounts".into(), to_column: Some("id".into()), ..Default::default()
        };
        let external = DbLink { to_schema: Some("audit".into()), ..link.clone() };
        let (shown, edges) = in_schema(&tables, &[link, external], "public");
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].name, "accounts");
        assert_eq!(edges, vec![(1, "buyer".to_owned(), 0, "id".to_owned())]);
        assert_eq!(say("window.database_schemas", &[]), "Databases");
    }

}
