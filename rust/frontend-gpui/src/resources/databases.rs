//! ☰ → Databases (as GTK's resources/databases.rs): the running databases of the host picked,
//! read-only, a schema's tables drawn as a diagram (a card per table, a curve per foreign key, a minimap), a table's
//! first rows in a pane under it. The bar: the title, the host, the server, database and schema pickers, Find (tables
//! and columns by name: Enter the next, Shift+Enter the one before), Rows, zoom out, in and fit, close. Drag a card to
//! move it, the background to pan; scroll pans, ⌘/Ctrl+scroll zooms (about the pointer); click a card to select it (its
//! links and the tables they join light up), double-click for its rows. client_core::db_view does the maths.

use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::Instant};

use client_core::{
    copy::say,
    db_view::{self, Rect, View},
    wire::types::{DatabasesReply, DbLink, DbServer, DbTable, Dep},
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, PathBuilder, Pixels, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, TextRun, Window, canvas, div, fill, point, prelude::FluentBuilder, px, size,
};
use gpui_kit::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};

use super::ResourcesHost;
use super::{DockerOps, ResCore};

/// A card: its table, where it is, what's written on it.
#[derive(Clone)]
struct Card {
    table: DbTable,
    rect: Rect,
    sub: String,
    /// Its columns: name, type (? when nullable), primary key, foreign key, not null.
    cols: Vec<(String, String, bool, bool, bool)>,
}

#[derive(Clone, Copy)]
enum Drag {
    Mini,
    Card(usize, f64, f64, f64, f64),
    Pan(f64, f64, f64, f64),
}

/// A table's first rows read: its title, its columns, its cells (text, NULL).
struct Rows {
    title: String,
    cols: Vec<String>,
    cells: Vec<Vec<(String, bool)>>,
}

pub struct DbView {
    host: String,
    host_name: String,
    servers: Vec<DbServer>,
    dbs: BTreeMap<String, Vec<String>>,
    server: Option<usize>,
    database: Option<String>,
    tables: Vec<DbTable>,
    links_all: Vec<DbLink>,
    namespace: String,
    spaces: Vec<String>,
    cards: Vec<Card>,
    links: Vec<(usize, String, usize, String)>,
    /// A schema's tables waiting to be measured (as it's next drawn: text's widths need the window) and laid out.
    pending: Option<(Vec<DbTable>, Vec<(usize, String, usize, String)>, f64)>,
    selected: Option<usize>,
    view: View,
    query: String,
    matches: Vec<(usize, Option<usize>)>,
    match_at: Option<usize>,
    mark_column: Option<String>,
    summary: String,
    status: String,
    /// What the host needs for them and hasn't (Docker), shown in the diagram's place.
    missing: Option<Box<Dep>>,
    faded: bool,
    generation: u64,
    rows_generation: u64,
    drag: Option<Drag>,
    pointer: (f64, f64),
    rows: Option<Rows>,
    rows_open: bool,
    rows_loading: bool,
    find: Entity<InputState>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    focus: gpui::FocusHandle,
    head_h: f64,
    row_h: f64,
    fit_next: bool,
    /// The sample scene's: no host asked (its made-up schema stands).
    sample: bool,
    target: Option<db_view::Target>,
}

impl DbView {
    /// Its cards are in (a scene's ask may go ahead).
    pub fn host(&self) -> &str { &self.host }

    pub fn has_cards(&self) -> bool {
        !self.cards.is_empty()
    }

    /// dep isn't on the host: shown in the diagram's place, what was read before (its pickers, cards and rows) gone.
    fn lacks(&mut self, dep: Dep) {
        self.missing = Some(Box::new(dep));
        // (nor what's still being read shown over it)
        self.generation += 1;
        self.rows_generation += 1;
        self.servers.clear();
        self.dbs.clear();
        (self.server, self.database, self.selected, self.pending) = (None, None, None, None);
        self.tables.clear();
        self.links_all.clear();
        self.spaces.clear();
        self.cards.clear();
        self.links.clear();
        self.matches.clear();
        self.match_at = None;
        self.mark_column = None;
        self.summary.clear();
        (self.rows, self.rows_open) = (None, false);
    }
}

pub trait DatabasesOps: ResCore {
    /// ☰ → Databases (or its host caret): shown on host (else the one picked beside New session, else this machine's).
    fn open_databases(&mut self, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_databases_on(host, false, window, cx)
    }

    fn open_databases_on(&mut self, host: Option<String>, sample: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_diagram(host, sample, None, window, cx);
    }

    fn open_diagram(&mut self, host: Option<String>, sample: bool, target: Option<db_view::Target>, window: &mut Window, cx: &mut Context<Self>) {
        let host = if sample { Some("local".to_owned()) } else { host };
        let Some(key) = host.or_else(|| self.res_host_for_new()).or_else(|| self.res_local().clone()) else { return };
        let fresh = target.is_some() || self.views().databases.as_ref().is_none_or(|d| d.host != key || d.sample != sample || d.target.is_some());
        if fresh {
            // (the reads' numbers carried on from the Shell's: a late answer from before isn't taken for this one's)
            self.views_mut().db_generation += 1;
            let generation = self.views_mut().db_generation;
            let find = cx.new(|cx| InputState::new(window, cx).placeholder(say("common.search", &[])));
            cx.subscribe(&find, |this, find, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let q = find.read(cx).value().to_string();
                    this.db_find(&q, cx);
                }
                // (Shift+Enter, the one before: the box's wrapper's)
                InputEvent::PressEnter { .. } => this.db_next(1, cx),
                _ => {}
            })
            .detach();
            let host_name = self.res_host_name(&key);
            self.views_mut().databases = Some(Box::new(DbView {
                host: key,
                host_name,
                servers: Vec::new(),
                dbs: BTreeMap::new(),
                server: None,
                database: None,
                tables: Vec::new(),
                links_all: Vec::new(),
                namespace: "public".into(),
                spaces: Vec::new(),
                cards: Vec::new(),
                links: Vec::new(),
                pending: None,
                selected: None,
                view: View::default(),
                query: String::new(),
                matches: Vec::new(),
                match_at: None,
                mark_column: None,
                summary: String::new(),
                status: String::new(),
                missing: None,
                faded: false,
                generation,
                rows_generation: generation,
                drag: None,
                pointer: (0., 0.),
                rows: None,
                rows_open: false,
                rows_loading: false,
                find,
                bounds: Rc::new(Cell::new(Bounds::default())),
                focus: cx.focus_handle(),
                head_h: crate::theme::number_or("schema.head-h", 34., cx) as f64,
                row_h: crate::theme::number_or("schema.row-h", 24., cx) as f64,
                fit_next: false,
                sample,
                target,
            }));
        }
        self.res_close_menu();
        // (its keys its own: Esc, ⌘F, ⌘ +/−/0)
        if let Some(d) = self.views().databases.as_ref() {
            window.focus(&d.focus, cx);
        }
        self.db_discover(cx);
        cx.notify();
    }

    fn db_close(&mut self, cx: &mut Context<Self>) {
        self.views_mut().databases = None;
        cx.notify();
    }

    fn db_say(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(d) = self.views_mut().databases.as_mut() {
            d.status = text;
            d.faded = false;
        }
        cx.notify();
    }

    /// The host's database servers and their databases; the first server's first database read.
    fn db_discover(&mut self, cx: &mut Context<Self>) {
        if self.views().databases.as_ref().is_some_and(|d| d.sample) {
            return;
        }
        let Some((host, generation)) = self.views().databases.as_ref().map(|d| (d.host.clone(), d.generation)) else { return };
        // (asked again: what was missing goes, for what's said meanwhile to be seen)
        if let Some(d) = self.views_mut().databases.as_mut() {
            d.missing = None;
        }
        let Some(client) = self.res_network().client(&host) else {
            return self.db_say(say("host_status.connection_dropped", &[]), cx);
        };
        if let Some(d) = self.views_mut().databases.as_mut() {
            d.status = say("databases.looking_for_servers", &[]);
        }
        let task = self.res_runtime().spawn(async move { client.call_or_error::<_, DatabasesReply>(&db_view::servers()).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |this, cx| {
                if this.views().databases.as_ref().is_none_or(|d| d.host != host || d.generation != generation) {
                    return;
                }
                let r = match reply {
                    Ok(Ok(Ok(r))) => r,
                    Ok(Ok(Err(e))) => return this.db_say(e.error, cx),
                    Ok(Err(e)) => return this.db_say(e.to_string(), cx),
                    Err(e) => return this.db_say(e.to_string(), cx),
                };
                if let Some(dep) = r.missing {
                    if let Some(d) = this.views_mut().databases.as_mut() {
                        d.lacks(dep);
                    }
                    return this.db_say(String::new(), cx);
                }
                if let Some(e) = r.error.clone().filter(|e| !e.is_empty()) {
                    return this.db_say(e, cx);
                }
                let servers = r.servers.unwrap_or_default();
                if servers.is_empty() {
                    return this.db_say(say("databases.no_postgres", &[]), cx);
                }
                let keep = this.views().databases.as_ref().and_then(|d| d.server).filter(|&i| i < servers.len()).unwrap_or(0);
                if let Some(d) = this.views_mut().databases.as_mut() {
                    d.servers = servers;
                    d.dbs = r.databases.unwrap_or_default();
                }
                if let Some(d) = this.views().databases.as_ref() && let Some(target) = &d.target {
                    let Some(server) = target.server(&d.servers, &d.dbs) else {
                        let name = target.table.as_deref().unwrap_or(&target.database);
                        return this.db_say(say("databases.no_table_here", &[("table", name.into())]), cx);
                    };
                    let db = target.database.clone();
                    if !db.is_empty() && let Some(d) = this.views_mut().databases.as_mut() {
                        d.database = Some(db);
                    }
                    this.db_pick_server(server, cx);
                } else {
                    this.db_pick_server(keep, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn db_pick_server(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let Some(server) = d.servers.get(i) else { return };
        let container = server.container.clone();
        let listed = d.dbs.get(&container).cloned();
        let names = listed.clone().unwrap_or_default();
        d.server = Some(i);
        // (one with no list: the database a link names is tried all the same)
        let named = d.database.clone().filter(|n| names.contains(n) || (listed.is_none() && d.target.as_ref().is_some_and(|t| t.database == *n)));
        if let Some(db) = named.or_else(|| db_view::first_database(&names)) {
            self.db_load(&db, cx);
        } else if listed.is_none() {
            let why = say("lookup.database_no_list", &[]);
            self.db_say(format!("{container}: {why}"), cx);
        }
    }

    /// A database's schema read; its first schema (or the one shown) drawn.
    fn db_load(&mut self, database: &str, cx: &mut Context<Self>) {
        let Some(host) = self.views().databases.as_ref().map(|d| d.host.clone()) else { return };
        let Some(client) = self.res_network().client(&host) else {
            return self.db_say(say("host_status.connection_dropped", &[]), cx);
        };
        self.views_mut().db_generation += 1;
        let next = self.views_mut().db_generation;
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let Some(container) = d.server.and_then(|i| d.servers.get(i)).map(|s| s.container.clone()) else { return };
        d.database = Some(database.to_owned());
        d.generation = next;
        d.rows_generation = next;
        d.faded = true;
        d.rows_open = false;
        d.status = say("databases.reading", &[("database", database.into())]);
        let (seq, database) = (d.generation, database.to_owned());
        let started = Instant::now();
        let ask = db_view::schema(&container, &database);
        let task = self.res_runtime().spawn(async move { client.call_or_error::<_, DatabasesReply>(&ask).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |this, cx| {
                let Some(d) = this.views_mut().databases.as_mut().filter(|d| d.generation == seq) else { return };
                d.faded = false;
                let r = match reply {
                    Ok(Ok(Ok(r))) => r,
                    Ok(Ok(Err(e))) => return this.db_say(format!("{database}: {}", e.error), cx),
                    Ok(Err(e)) => return this.db_say(format!("{database}: {e}"), cx),
                    Err(e) => return this.db_say(format!("{database}: {e}"), cx),
                };
                if let Some(e) = r.error.clone().filter(|e| !e.is_empty()) {
                    return this.db_say(format!("{database}: {e}"), cx);
                }
                let took = r.took.as_ref().and_then(serde_json::Number::as_f64).unwrap_or_else(|| started.elapsed().as_secs_f64());
                let tables = r.tables.unwrap_or_default();
                let spaces = db_view::schemas(&tables);
                d.tables = tables;
                d.links_all = r.links.unwrap_or_default();
                let ns = if let Some(target) = &d.target {
                    let Some(table) = d.tables.iter().find(|t| target.matches(t)) else {
                        let error = if let (None, Some(name)) = (&target.table, &target.column) {
                            say("databases.no_column_here", &[("column", name.as_str().into())])
                        } else {
                            say("databases.no_table_here", &[("table", target.table.as_deref().unwrap_or(&database).into())])
                        };
                        return this.db_say(error, cx);
                    };
                    table.schema.clone()
                } else if spaces.contains(&d.namespace) { d.namespace.clone() } else { spaces[0].clone() };
                d.spaces = spaces;
                this.db_show_namespace(&ns, took);
                cx.notify();
            });
        })
        .detach();
    }

    /// One schema's tables put to be measured and laid out as it's next drawn.
    fn db_show_namespace(&mut self, ns: &str, took: f64) {
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let (tables, links) = db_view::in_schema(&d.tables, &d.links_all, ns);
        d.namespace = ns.to_owned();
        d.pending = Some((tables, links, took));
        d.selected = None;
        d.drag = None;
    }

    /// The pending schema's cards measured (their text's widths) and laid out, fitted (or its first match shown).
    fn db_lay_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let Some((tables, links, took)) = d.pending.take() else { return };
        let pad = crate::theme::number_or("schema.pad", 10., cx) as f64;
        let max_w = crate::theme::number_or("schema.max-w", 360., cx) as f64;
        // (at the size and in the font they're painted in: 13 px at a scale of 1)
        let font_size = px(13.);
        let font = window.text_style().font();
        let measure = |text: &str, bold: bool| -> f64 {
            if text.is_empty() {
                return 0.;
            }
            let mut f = font.clone();
            if bold {
                f.weight = FontWeight::BOLD;
            }
            let run = TextRun { len: text.len(), font: f, color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            f64::from(f32::from(window.text_system().shape_line(SharedString::from(text.to_owned()), font_size, &[run], None).width))
        };
        let (head_h, row_h) = (d.head_h, d.row_h);
        let mut cards: Vec<Card> = tables
            .into_iter()
            .map(|t| {
                let sub = db_view::card_sub(&t);
                let cols: Vec<(String, String, bool, bool, bool)> = t
                    .columns
                    .iter()
                    .flatten()
                    .map(|c| {
                        let notnull = c.null == Some(false);
                        let ty = format!("{}{}", c.r#type.clone().unwrap_or_default(), if notnull { "" } else { "?" });
                        (c.name.clone(), ty, c.pk == Some(true), c.fk.clone().flatten().is_some(), notnull)
                    })
                    .collect();
                let widest = cols.iter().map(|(n, ty, ..)| measure(n, false) + measure(ty, false) + 64.).fold(measure(&t.name, true) + measure(&sub, false) + 24., f64::max);
                let h = head_h + row_h * cols.len().max(1) as f64 + 6.;
                Card { table: t, rect: Rect { x: 0., y: 0., w: max_w.min(widest + 2. * pad), h }, sub, cols }
            })
            .collect();
        let sizes: Vec<(f64, f64)> = cards.iter().map(|c| (c.rect.w, c.rect.h)).collect();
        let pairs: Vec<(usize, usize)> = links.iter().map(|(a, _, b, _)| (*a, *b)).collect();
        for (card, (x, y)) in cards.iter_mut().zip(db_view::layout(&sizes, &pairs, 56.)) {
            card.rect.x = x;
            card.rect.y = y;
        }
        d.summary = db_view::summary(d.database.as_deref().unwrap_or_default(), &d.namespace, cards.len(), links.len(), took);
        d.status = d.summary.clone();
        d.cards = cards;
        d.links = links;
        if let Some(target) = d.target.take()
            && (target.table.is_some() || target.column.is_some())
            && let Some(i) = d.cards.iter().position(|c| target.matches(&c.table))
        {
            d.mark_column = target.column.filter(|name| d.cards[i].table.columns.iter().flatten().any(|c| &c.name == name));
            d.fit_next = false;
            return self.db_focus(i, cx);
        }
        let q = d.query.clone();
        d.fit_next = q.trim().is_empty();
        if !q.trim().is_empty() {
            self.db_find(&q, cx);
        }
    }

    fn db_size(&self) -> (f64, f64) {
        let b = self.views().databases.as_ref().map(|d| d.bounds.get()).unwrap_or_default();
        let (w, h) = (f64::from(f32::from(b.size.width)), f64::from(f32::from(b.size.height)));
        (if w > 0. { w } else { 800. }, if h > 0. { h } else { 600. })
    }

    fn db_rects(&self) -> Vec<Rect> {
        self.views().databases.as_ref().map(|d| d.cards.iter().map(|c| c.rect).collect()).unwrap_or_default()
    }

    /// The buttons' and ⌘ +/−/0's zoom: in (1), out (−1), fitted (0).
    fn db_zoom(&mut self, steps: i32, cx: &mut Context<Self>) {
        let (w, h) = self.db_size();
        let rects = self.db_rects();
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        if steps == 0 {
            d.view.fit(&rects, w, h);
        } else {
            let k = d.view.scale * db_view::ZOOM_STEP.powi(steps);
            d.view.zoom_to(&rects, w, h, k, w / 2., h / 2., None);
        }
        cx.notify();
    }

    fn db_select(&mut self, i: Option<usize>, cx: &mut Context<Self>) {
        if let Some(d) = self.views_mut().databases.as_mut() {
            d.selected = i;
        }
        cx.notify();
    }

    /// A card selected and centred (zoomed in enough to read).
    fn db_focus(&mut self, i: usize, cx: &mut Context<Self>) {
        let (w, h) = self.db_size();
        let rects = self.db_rects();
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let Some(card) = rects.get(i).copied() else { return };
        d.selected = Some(i);
        let head = d.head_h;
        d.view.focus(&rects, w, h, card, head);
        cx.notify();
    }

    /// Find's text: every match lit, the first shown (a table named just so before any).
    fn db_find(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let q = text.trim().to_lowercase();
        let tables: Vec<DbTable> = d.cards.iter().map(|c| c.table.clone()).collect();
        d.matches = db_view::matches(&tables, &q);
        d.query = q.clone();
        d.match_at = None;
        d.mark_column = None;
        if q.is_empty() {
            d.status = d.summary.clone();
            return cx.notify();
        }
        if d.matches.is_empty() {
            d.status = say("glossary.count", &[("matched", 0i64.into()), ("total", 0i64.into())]);
            return cx.notify();
        }
        let exact = d.matches.iter().position(|(i, row)| row.is_none() && d.cards[*i].table.name.to_lowercase() == q).unwrap_or(0);
        d.match_at = exact.checked_sub(1).or(Some(d.matches.len() - 1));
        self.db_next(1, cx);
    }

    /// The next match (1) or the one before (−1), round the end: its table centred, a column's row marked.
    fn db_next(&mut self, step: i64, cx: &mut Context<Self>) {
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        if d.matches.is_empty() {
            return;
        }
        let n = d.matches.len() as i64;
        let at = (d.match_at.map_or(-1, |a| a as i64) + step).rem_euclid(n) as usize;
        d.match_at = Some(at);
        let (i, row) = d.matches[at];
        d.mark_column = row.and_then(|r| d.cards[i].table.columns.as_ref()?.get(r).map(|c| c.name.clone()));
        d.status = say("glossary.count", &[("matched", (at as i64 + 1).into()), ("total", n.into())]);
        self.db_focus(i, cx);
    }

    /// A table's first rows, in the pane under the diagram.
    fn db_load_rows(&mut self, i: usize, cx: &mut Context<Self>) {
        self.views_mut().db_generation += 1;
        let next = self.views_mut().db_generation;
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        d.rows_generation = next;
        let Some(container) = d.server.and_then(|k| d.servers.get(k)).map(|s| s.container.clone()) else { return };
        let Some(table) = d.cards.get(i).map(|c| c.table.clone()) else { return };
        let (seq, host, database) = (d.rows_generation, d.host.clone(), d.database.clone().unwrap_or_default());
        let label = format!("{}.{}", table.schema, table.name);
        d.rows = Some(Rows { title: format!("{label}: {}", say("databases.reading_rows", &[])), cols: Vec::new(), cells: Vec::new() });
        d.rows_open = true;
        d.rows_loading = true;
        cx.notify();
        let Some(client) = self.res_network().client(&host) else { return };
        let ask = db_view::rows(&container, &database, &table.schema, &table.name);
        let task = self.res_runtime().spawn(async move { client.call_or_error::<_, DatabasesReply>(&ask).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |this, cx| {
                let Some(d) = this.views_mut().databases.as_mut().filter(|d| d.rows_generation == seq) else { return };
                d.rows_loading = false;
                let r = match reply {
                    Ok(Ok(Ok(r))) => r,
                    Ok(Ok(Err(e))) => {
                        d.rows = Some(Rows { title: format!("{label}: {}", e.error), cols: Vec::new(), cells: Vec::new() });
                        return cx.notify();
                    }
                    Ok(Err(e)) => {
                        d.rows = Some(Rows { title: format!("{label}: {e}"), cols: Vec::new(), cells: Vec::new() });
                        return cx.notify();
                    }
                    Err(e) => {
                        d.rows = Some(Rows { title: format!("{label}: {e}"), cols: Vec::new(), cells: Vec::new() });
                        return cx.notify();
                    }
                };
                if let Some(e) = r.error.clone().filter(|e| !e.is_empty()) {
                    d.rows = Some(Rows { title: format!("{label}: {e}"), cols: Vec::new(), cells: Vec::new() });
                    return cx.notify();
                }
                let rows = r.rows.unwrap_or_default();
                let mut cols: Vec<String> = table.columns.iter().flatten().map(|c| c.name.clone()).filter(|n| rows.iter().any(|r| r.contains_key(n))).collect();
                if cols.is_empty() {
                    cols = rows.first().map(|r| r.keys().cloned().collect()).unwrap_or_default();
                }
                let cells = rows.iter().map(|row| cols.iter().map(|n| db_view::cell(row.get(n).unwrap_or(&serde_json::Value::Null))).collect()).collect();
                d.rows = Some(Rows { title: format!("{label}: {}", say("databases.first_rows", &[("n", (rows.len() as i64).into())])), cols, cells });
                cx.notify();
            });
        })
        .detach();
    }

    fn db_card_at(&self, x: f64, y: f64) -> Option<usize> {
        let d = self.views().databases.as_ref()?;
        let (cx, cy) = d.view.to_canvas(x, y);
        d.cards.iter().rposition(|c| c.rect.x <= cx && cx <= c.rect.x + c.rect.w && c.rect.y <= cy && cy <= c.rect.y + c.rect.h)
    }

    fn db_mini(&self, cx: &mut Context<Self>) -> Option<(f64, f64, f64, f64, f64, f64, f64)> {
        let (w, h) = self.db_size();
        db_view::minimap(
            &self.db_rects(),
            w,
            h,
            crate::theme::number_or("schema.mini-w", 200., cx) as f64,
            crate::theme::number_or("schema.mini-h", 140., cx) as f64,
            crate::theme::number_or("schema.mini-pad", 12., cx) as f64,
        )
    }

    fn db_mini_centre(&mut self, x: f64, y: f64, cx: &mut Context<Self>) {
        let Some((mx, my, mw, mh, k, bx, by)) = self.db_mini(cx) else { return };
        let (w, h) = self.db_size();
        let rects = self.db_rects();
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let cx_ = bx + (x.clamp(mx, mx + mw) - mx) / k;
        let cy_ = by + (y.clamp(my, my + mh) - my) / k;
        d.view.ox = w / 2. - cx_ * d.view.scale;
        d.view.oy = h / 2. - cy_ * d.view.scale;
        d.view.constrain(&rects, w, h);
        cx.notify();
    }

    /// The canvas's point of a window position.
    fn db_local(&self, p: gpui::Point<Pixels>) -> (f64, f64) {
        let b = self.views().databases.as_ref().map(|d| d.bounds.get()).unwrap_or_default();
        (f64::from(f32::from(p.x - b.origin.x)), f64::from(f32::from(p.y - b.origin.y)))
    }

    fn db_pressed(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let (x, y) = self.db_local(ev.position);
        if let Some((mx, my, mw, mh, ..)) = self.db_mini(cx)
            && mx - 4. <= x && x <= mx + mw + 4. && my - 4. <= y && y <= my + mh + 4.
        {
            if let Some(d) = self.views_mut().databases.as_mut() {
                d.drag = Some(Drag::Mini);
            }
            return self.db_mini_centre(x, y, cx);
        }
        let hit = self.db_card_at(x, y);
        if ev.click_count > 2 {
            return;
        }
        if ev.click_count == 2 {
            if let Some(i) = hit {
                self.db_select(Some(i), cx);
                self.db_load_rows(i, cx);
            }
            return;
        }
        self.db_select(hit, cx);
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        d.drag = Some(match hit {
            Some(i) => Drag::Card(i, d.cards[i].rect.x, d.cards[i].rect.y, x, y),
            None => Drag::Pan(d.view.ox, d.view.oy, x, y),
        });
    }

    fn db_moved(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (x, y) = self.db_local(ev.position);
        let pressed = ev.pressed_button == Some(MouseButton::Left);
        let (w, h) = self.db_size();
        let rects = self.db_rects();
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        d.pointer = (x, y);
        let Some(drag) = d.drag.filter(|_| pressed) else {
            d.drag = None;
            return;
        };
        match drag {
            Drag::Mini => return self.db_mini_centre(x, y, cx),
            Drag::Card(i, cx0, cy0, x0, y0) => {
                let k = d.view.scale;
                if let Some(card) = d.cards.get_mut(i) {
                    card.rect.x = cx0 + (x - x0) / k;
                    card.rect.y = cy0 + (y - y0) / k;
                }
            }
            Drag::Pan(ox, oy, x0, y0) => {
                d.view.ox = ox;
                d.view.oy = oy;
                d.view.pan_by(&rects, w, h, x - x0, y - y0);
            }
        }
        cx.notify();
    }

    /// The wheel: pans; with ⌘/Ctrl, zooms about the pointer, as d3-zoom's.
    fn db_scrolled(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let (w, h) = self.db_size();
        let rects = self.db_rects();
        let (px_, py_) = self.db_local(ev.position);
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        let (dx, dy, pixels) = match ev.delta {
            ScrollDelta::Pixels(p) => (f64::from(f32::from(p.x)), f64::from(f32::from(p.y)), true),
            ScrollDelta::Lines(p) => (f64::from(p.x), f64::from(p.y), false),
        };
        if ev.modifiers.platform || ev.modifiers.control {
            let k = d.view.scale * 2f64.powf(dy * if pixels { db_view::PIXEL_ZOOM } else { db_view::WHEEL_ZOOM });
            d.view.zoom_to(&rects, w, h, k, px_, py_, None);
        } else {
            let step = if pixels { 1. } else { db_view::WHEEL_PAN };
            d.view.pan_by(&rects, w, h, dx * step, dy * step);
        }
        cx.notify();
    }

    /// ☰ → Databases over the window, while it's open.
    fn databases_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.views().databases.as_ref()?;
        if self.views().databases.as_ref().is_some_and(|d| d.pending.is_some()) {
            self.db_lay_out(window, cx);
        }
        if self.views().databases.as_ref().is_some_and(|d| d.fit_next && d.bounds.get().size.width > px(0.)) {
            if let Some(d) = self.views_mut().databases.as_mut() {
                d.fit_next = false;
            }
            self.db_zoom(0, cx);
        } else {
            // (a smaller view, the rows opened under it: still over the diagram)
            let (w, h) = self.db_size();
            let rects = self.db_rects();
            if let Some(d) = self.views_mut().databases.as_mut() {
                d.view.constrain(&rects, w, h);
            }
        }
        let theme = cx.theme().clone();
        let entity = cx.entity().downgrade();
        let fg = theme.foreground;
        let tok = |path: &str, fallback: Hsla| crate::theme::token_or(path, fallback, cx);
        let colours = Colours {
            fg,
            card: tok("schema.card", gpui::hsla(0.67, 0.03, 0.17, 1.)),
            head: tok("schema.head", fg.opacity(0.05)),
            border: tok("schema.border", fg.opacity(0.14)),
            pk: tok("schema.pk", gpui::rgb(0xe6a60a).into()),
            fk: tok("schema.fk", gpui::rgb(0x33a666).into()),
            accent: theme.primary,
            find: gpui::rgb(0xf5d42e).into(),
            dark: theme.mode.is_dark(),
        };
        let mini = self.db_mini(cx);
        let d = self.views().databases.as_ref()?;
        let snapshot = Snapshot {
            cards: d.cards.clone(),
            links: d.links.clone(),
            view: d.view,
            selected: d.selected,
            query: d.query.clone(),
            mark: d.mark_column.clone(),
            found: d.matches.iter().map(|(i, _)| *i).collect(),
            head_h: d.head_h,
            row_h: d.row_h,
            pad: crate::theme::number_or("schema.pad", 10., cx) as f64,
            grid: crate::theme::number_or("schema.grid", 20., cx) as f64,
            mini,
        };
        let bounds_cell = Rc::clone(&d.bounds);
        let diagram = canvas(
            // (its size as laid out: drawn again once it changes, the fit or the view kept over it following)
            move |bounds, window, _| {
                if bounds_cell.get().size != bounds.size {
                    bounds_cell.set(bounds);
                    window.refresh();
                } else {
                    bounds_cell.set(bounds);
                }
            },
            move |bounds, _, window, cx| paint(&snapshot, &colours, bounds, window, cx),
        )
        .size_full();
        // the bar's pickers: the server, the database, the schema
        let picker = |id: &'static str, words: String, items: Vec<(String, String)>, kind: u8| {
            let entity = entity.clone();
            Button::new(id)
                .small()
                .outline()
                .label(words)
                .icon(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg"))
                .dropdown_menu(move |mut menu, _, _| {
                    for (i, (value, label)) in items.iter().enumerate() {
                        let (entity, value) = (entity.clone(), value.clone());
                        menu = menu.item(PopupMenuItem::new(label.clone()).on_click(move |_, _, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                if let Some(d) = this.views_mut().databases.as_mut() { d.target = None; }
                                match kind {
                                    0 => this.db_pick_server(i, cx),
                                    1 => this.db_load(&value, cx),
                                    _ => this.db_show_namespace(&value, 0.),
                                }
                                cx.notify();
                            });
                        }));
                    }
                    menu
                })
        };
        let servers: Vec<(String, String)> = d.servers.iter().map(|s| (s.container.clone(), db_view::server_label(s))).collect();
        let server_words = d.server.and_then(|i| servers.get(i)).map(|s| s.1.clone()).unwrap_or_else(|| say("databases.server_tip", &[]));
        let names: Vec<(String, String)> = d.server.and_then(|i| d.servers.get(i)).and_then(|s| d.dbs.get(&s.container)).map(|v| v.iter().map(|n| (n.clone(), n.clone())).collect()).unwrap_or_default();
        let db_words = d.database.clone().unwrap_or_else(|| say("databases.database", &[]));
        let spaces: Vec<(String, String)> = d.spaces.iter().map(|n| (n.clone(), n.clone())).collect();
        let icon = |id: &'static str, path: &'static str, tip: String| {
            Button::new(id).ghost().small().icon(gpui_kit::Icon::empty().path(path)).tooltip(tip)
        };
        let detached = self.res_detached();
        let bar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(if detached { 0. } else if cfg!(target_os = "macos") { 92. } else { 12. }))
            .pr(px(10.))
            .py(px(6.))
            .child(div().font_weight(FontWeight::BOLD).child(say("window.database_schemas", &[])))
            .child(div().text_color(theme.muted_foreground).child(d.host_name.clone()))
            .when(!servers.is_empty(), |el| el.child(picker("db-server", server_words, servers.clone(), 0)))
            .when(!names.is_empty(), |el| el.child(picker("db-database", db_words, names.clone(), 1)))
            .when(!spaces.is_empty(), |el| el.child(picker("db-schema", d.namespace.clone(), spaces.clone(), 2)))
            .child(
                div()
                    .w(px(220.))
                    .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "enter" && ev.keystroke.modifiers.shift {
                            this.db_next(-1, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(Input::new(&d.find)),
            )
            .child(div().flex_1())
            .child(
                Button::new("db-rows")
                    .small()
                    .label(say("databases.rows_button", &[]))
                    .tooltip(say("databases.rows_tip", &[]))
                    .map(|b| gpui_kit::Disableable::disabled(b, d.selected.is_none()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(i) = this.views().databases.as_ref().and_then(|d| d.selected) {
                            this.db_load_rows(i, cx);
                        }
                    })),
            )
            .child(icon("db-out", "adwaita/zoom-out-symbolic.svg", say("databases.zoom_out_tip", &[])).on_click(cx.listener(|this, _, _, cx| this.db_zoom(-1, cx))))
            .child(icon("db-in", "adwaita/zoom-in-symbolic.svg", say("databases.zoom_in_tip", &[])).on_click(cx.listener(|this, _, _, cx| this.db_zoom(1, cx))))
            .child(icon("db-fit", "adwaita/zoom-fit-best-symbolic.svg", say("databases.fit_tip", &[])).on_click(cx.listener(|this, _, _, cx| this.db_zoom(0, cx))))
            .when(self.res_can_move_out(), |bar| bar.child(
                icon("db-move", "adwaita/window-new-symbolic.svg", say("common.move_out", &[]))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let Some(d) = this.views().databases.as_ref() else { return };
                        let kind = super::ResourceWindow::Databases { sample: d.sample };
                        match this.res_open_view_window(kind, d.host.clone(), window, cx) {
                            Ok(()) => {} // Closed on successful window creation.
                            Err(error) => this.res_toast(error, cx),
                        }
                    })),
            ))
            .when(!detached, |bar| bar.child(icon("db-close", "adwaita/window-close-symbolic.svg", say("images.close", &[]))
                .on_click(cx.listener(|this, _, _, cx| this.db_close(cx)))));
        let bar = if detached {
            crate::header::Header::new().start(bar).into_any_element()
        } else { bar.into_any_element() };
        let missing = d.missing.as_deref().map(|dep| {
            crate::missing::missing(
                dep,
                "window.database_schemas",
                cx.listener(|this, _, _, cx| this.res_toast(say("deps.copied_try_again", &[]), cx)),
                cx.listener(|this, _, _, cx| this.db_discover(cx)),
                cx,
            )
        });
        let stage = div()
            .id("db-stage")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when(d.faded, |el| el.opacity(0.4))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                if let Some(d) = this.views().databases.as_ref() {
                    window.focus(&d.focus, cx);
                }
                this.db_pressed(ev, cx)
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.db_moved(ev, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| {
                if let Some(d) = this.views_mut().databases.as_mut() {
                    d.drag = None;
                }
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.db_scrolled(ev, cx)))
            .child(diagram)
            .child(div().absolute().left(px(12.)).bottom(px(10.)).text_size(px(12.)).text_color(theme.muted_foreground).child(d.status.clone()));
        let rows_pane = d.rows.as_ref().filter(|_| d.rows_open).map(|rows| {
            let mut grid = div().flex().flex_col().px(px(12.)).pb(px(12.)).text_size(px(12.));
            if !rows.cols.is_empty() {
                grid = grid.child(div().flex().children(rows.cols.iter().map(|c| div().w(px(160.)).flex_shrink_0().px(px(6.)).py(px(4.)).font_weight(FontWeight::BOLD).bg(theme.foreground.opacity(0.06)).truncate().child(c.clone()))));
                for row in &rows.cells {
                    grid = grid.child(div().flex().border_b_1().border_color(colours_border(&theme)).children(row.iter().map(|(text, null)| {
                        div().w(px(160.)).flex_shrink_0().px(px(6.)).py(px(4.)).truncate().when(*null, |el| el.text_color(theme.muted_foreground)).child(text.clone())
                    })));
                }
            }
            div()
                .flex()
                .flex_col()
                .h(px(260.))
                .flex_shrink_0()
                .border_t_1()
                .border_color(colours_border(&theme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(12.))
                        .py(px(6.))
                        .child(div().flex_1().font_weight(FontWeight::BOLD).truncate().child(rows.title.clone()))
                        .child(icon("db-rows-hide", "adwaita/window-close-symbolic.svg", say("databases.hide_rows", &[])).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = this.views_mut().databases.as_mut() {
                                d.rows_open = false;
                            }
                            cx.notify();
                        }))),
                )
                .child(div().id("db-rows-scroll").flex_1().min_h_0().overflow_scroll().when(d.rows_loading, |el| el.opacity(0.5)).child(grid))
        });
        let find = d.find.clone();
        let focus = d.focus.clone();
        Some(
            div()
                .id("databases-view")
                .track_focus(&focus)
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .bg(theme.sidebar)
                .text_color(theme.foreground)
                .occlude()
                // (Esc closes, ⌘/Ctrl+F finds, ⌘/Ctrl +/−/0 zoom)
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    let key = &ev.keystroke;
                    let cmd = key.modifiers.platform || key.modifiers.control;
                    match key.key.as_str() {
                        "escape" if this.res_detached() => window.remove_window(),
                        "escape" => this.db_close(cx),
                        "f" if cmd => find.update(cx, |s, cx| s.focus(window, cx)),
                        "=" | "+" if cmd => this.db_zoom(1, cx),
                        "-" if cmd => this.db_zoom(-1, cx),
                        "0" if cmd => this.db_zoom(0, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                .child(bar)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .mx(px(6.))
                        .mb(px(6.))
                        .rounded(px(8.))
                        .bg(theme.background)
                        .overflow_hidden()
                        .map(|el| match missing {
                            Some(missing) => el.child(div().flex_1().min_h_0().child(missing)),
                            None => el.child(stage),
                        })
                        .children(rows_pane),
                )
                .into_any_element(),
        )
    }

    /// The sample scene's schema (databases:sample): a few tables and their foreign keys, as a host's answer gives
    /// them, laid out as a read one is (no server needed for a shot).
    fn databases_sample(&mut self) {
        // (`nullable`: in json! a bare null is JSON's)
        let col = |name: &str, ty: &str, pk: bool, fk: Option<&str>, nullable: bool| {
            let mut c = serde_json::json!({"name": name, "type": ty, "pk": pk, "null": nullable});
            if let Some(fk) = fk {
                c["fk"] = fk.into();
            }
            c
        };
        let table = |name: &str, rows: i64, cols: Vec<serde_json::Value>| serde_json::json!({"schema": "public", "name": name, "kind": "r", "rows": rows, "columns": cols});
        let tables: Vec<DbTable> = serde_json::from_value(serde_json::json!([
            table("accounts", 12, vec![col("id", "uuid", true, None, false), col("name", "text", false, None, false), col("plan", "text", false, None, true)]),
            table("users", 340, vec![col("id", "uuid", true, None, false), col("account_id", "uuid", false, Some("accounts.id"), false), col("email", "text", false, None, false), col("last_seen", "timestamptz", false, None, true)]),
            table("orders", 2210, vec![col("id", "bigint", true, None, false), col("user_id", "uuid", false, Some("users.id"), false), col("total", "numeric", false, None, false), col("placed_at", "timestamptz", false, None, false)]),
            table("items", 8800, vec![col("id", "bigint", true, None, false), col("order_id", "bigint", false, Some("orders.id"), false), col("sku", "text", false, None, false), col("qty", "integer", false, None, false)]),
            table("audit_log", 51000, vec![col("id", "bigint", true, None, false), col("at", "timestamptz", false, None, false), col("what", "jsonb", false, None, true)]),
        ]))
        .unwrap_or_else(|e| {
            eprintln!("databases sample: {e}");
            Vec::new()
        });
        let links: Vec<DbLink> = serde_json::from_value(serde_json::json!([
            {"from_table": "users", "from_column": "account_id", "to_table": "accounts", "to_column": "id"},
            {"from_table": "orders", "from_column": "user_id", "to_table": "users", "to_column": "id"},
            {"from_table": "items", "from_column": "order_id", "to_table": "orders", "to_column": "id"},
        ]))
        .unwrap_or_default();
        let Some(d) = self.views_mut().databases.as_mut() else { return };
        d.sample = true;
        d.generation += 1;
        d.database = Some("shop".into());
        d.spaces = vec!["public".into()];
        d.tables = tables;
        d.links_all = links;
        self.db_show_namespace("public", 0.12);
    }

    /// The scene's ask once its cards are in: select (the first card selected), rows (its rows), find:TEXT.
    fn databases_scene(&mut self, ask: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.views().databases.as_ref().is_some_and(|d| !d.cards.is_empty());
        if !ready {
            return;
        }
        match ask {
            "select" => self.db_select(Some(0), cx),
            "rows" => {
                self.db_select(Some(0), cx);
                self.db_load_rows(0, cx);
            }
            q if q.starts_with("find:") => {
                if let Some(find) = self.views().databases.as_ref().map(|d| d.find.clone()) {
                    find.update(cx, |s, cx| s.set_value(q[5..].to_owned(), window, cx));
                }
            }
            _ => {}
        }
    }
}

impl<H: ResourcesHost> DatabasesOps for H {}

fn colours_border(theme: &gpui_kit::Theme) -> Hsla {
    theme.foreground.opacity(0.12)
}

struct Colours {
    fg: Hsla,
    card: Hsla,
    head: Hsla,
    border: Hsla,
    pk: Hsla,
    fk: Hsla,
    accent: Hsla,
    find: Hsla,
    dark: bool,
}

struct Snapshot {
    cards: Vec<Card>,
    links: Vec<(usize, String, usize, String)>,
    view: View,
    selected: Option<usize>,
    query: String,
    mark: Option<String>,
    found: std::collections::HashSet<usize>,
    head_h: f64,
    row_h: f64,
    pad: f64,
    grid: f64,
    mini: Option<(f64, f64, f64, f64, f64, f64, f64)>,
}

/// The diagram drawn: a dotted canvas, the links, the cards, the minimap (SchemaCanvas.draw).
fn paint(s: &Snapshot, c: &Colours, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut gpui::App) {
    let o = bounds.origin;
    let (w, h) = (f64::from(f32::from(bounds.size.width)), f64::from(f32::from(bounds.size.height)));
    let at = |x: f64, y: f64| point(o.x + px(x as f32), o.y + px(y as f32));
    let rect = |x: f64, y: f64, rw: f64, rh: f64| Bounds::new(at(x, y), size(px(rw.max(0.) as f32), px(rh.max(0.) as f32)));
    let k = s.view.scale;
    let to_view = |x: f64, y: f64| (s.view.ox + x * k, s.view.oy + y * k);
    // (a dotted canvas, as the zoom's spacing allows)
    let step = s.grid * k;
    if step >= 12. {
        let (x0, y0) = (s.view.ox.rem_euclid(step), s.view.oy.rem_euclid(step));
        let mut x = x0;
        while x < w {
            let mut y = y0;
            while y < h {
                window.paint_quad(fill(rect(x, y, 1.5, 1.5), c.fg.opacity(0.06)));
                y += step;
            }
            x += step;
        }
    }
    let near: std::collections::HashSet<usize> = match s.selected {
        Some(sel) => s.links.iter().filter_map(|(a, _, b, _)| if *a == sel { Some(*b) } else if *b == sel { Some(*a) } else { None }).chain(std::iter::once(sel)).collect(),
        None => Default::default(),
    };
    let row_y = |i: usize, column: &str| {
        let card = &s.cards[i];
        card.cols.iter().position(|col| col.0 == column).map_or(card.rect.y + s.head_h / 2., |r| card.rect.y + s.head_h + r as f64 * s.row_h + s.row_h / 2.)
    };
    // the links: a curve each, from the column's row to the one it references
    for (a, ac, b, bc) in &s.links {
        let (Some(ca), Some(cb)) = (s.cards.get(*a), s.cards.get(*b)) else { continue };
        let hot = s.selected.is_some_and(|sel| sel == *a || sel == *b);
        let (ya, yb) = (row_y(*a, ac), row_y(*b, bc));
        let (ra, rb) = (ca.rect, cb.rect);
        let (xa, xb, dir) = if ra.x + ra.w / 2. >= rb.x + rb.w / 2. { (ra.x, rb.x + rb.w, -1.) } else { (ra.x + ra.w, rb.x, 1.) };
        let mut p = PathBuilder::stroke(px(((if hot { 2.2 } else { 1.3 }) * k) as f32));
        let (sx, sy) = to_view(xa, ya);
        let (ex, ey) = to_view(xb, yb);
        p.move_to(at(sx, sy));
        if a == b {
            let (c1x, c1y) = to_view(xa + 60., ya);
            let (c2x, c2y) = to_view(xa + 60., yb);
            let (tx, ty) = to_view(xa, yb);
            p.cubic_bezier_to(at(tx, ty), at(c1x, c1y), at(c2x, c2y));
        } else {
            let bend = 40f64.max((xb - xa).abs() / 2.);
            let (c1x, c1y) = to_view(xa + dir * bend, ya);
            let (c2x, c2y) = to_view(xb - dir * bend, yb);
            p.cubic_bezier_to(at(ex, ey), at(c1x, c1y), at(c2x, c2y));
        }
        let colour = if hot { c.accent } else { c.fg.opacity(0.32) };
        if let Ok(path) = p.build() {
            window.paint_path(path, colour);
        }
        window.paint_quad(fill(rect(ex - 3. * k, ey - 3. * k, 6. * k, 6. * k), colour));
    }
    // the cards (only those in view)
    let font = window.text_style().font();
    let font_size = px((13. * k) as f32);
    let line = |text: &str, bold: bool, colour: Hsla, window: &mut Window| {
        let mut f = font.clone();
        if bold {
            f.weight = FontWeight::BOLD;
        }
        let run = TextRun { len: text.len(), font: f, color: colour, background_color: None, underline: None, strikethrough: None };
        window.text_system().shape_line(SharedString::from(text.to_owned()), font_size, &[run], None)
    };
    let text_h = f64::from(f32::from(font_size)) * 1.3;
    for (i, card) in s.cards.iter().enumerate() {
        let r = card.rect;
        let (vx, vy) = to_view(r.x, r.y);
        let (vw, vh) = (r.w * k, r.h * k);
        if vx > w || vx + vw < 0. || vy > h || vy + vh < 0. {
            continue;
        }
        let selected = s.selected == Some(i);
        let radius = px((8. * k) as f32);
        let card_bounds = rect(vx, vy, vw, vh);
        window.paint_quad(gpui::quad(rect(vx, vy, vw, vh), radius, c.card, px(0.), gpui::transparent_black(), gpui::BorderStyle::Solid));
        let hh = s.head_h * k;
        window.paint_quad(gpui::quad(rect(vx, vy, vw, hh), gpui::Corners { top_left: radius, top_right: radius, bottom_left: px(0.), bottom_right: px(0.) }, c.head, px(0.), gpui::transparent_black(), gpui::BorderStyle::Solid));
        window.paint_quad(fill(rect(vx, vy + hh, vw, 1.), c.border));
        // (what's on it kept inside it, as GTK's clip)
        window.with_content_mask(Some(gpui::ContentMask { bounds: card_bounds }), |window| {
        let q = &s.query;
        if !q.is_empty() && card.table.name.to_lowercase().contains(q.as_str()) {
            window.paint_quad(fill(rect(vx, vy, vw, hh), c.find.opacity(0.22)));
        }
        let pad = s.pad * k;
        let head = line(&card.table.name, true, c.fg, window);
        let _ = head.paint(at(vx + pad, vy + (hh - text_h) / 2.), px(text_h as f32), gpui::TextAlign::Left, None, window, cx);
        let sub = line(&card.sub, false, c.fg.opacity(0.55), window);
        let sw = f64::from(f32::from(sub.width));
        let _ = sub.paint(at(vx + vw - pad - sw, vy + (hh - text_h) / 2.), px(text_h as f32), gpui::TextAlign::Left, None, window, cx);
        let rh = s.row_h * k;
        for (n, (name, ty, pk, fk, notnull)) in card.cols.iter().enumerate() {
            let ry = vy + hh + n as f64 * rh;
            if !q.is_empty() && name.to_lowercase().contains(q.as_str()) {
                window.paint_quad(fill(rect(vx, ry, vw, rh), c.find.opacity(0.16)));
            }
            if selected && s.mark.as_deref() == Some(name.as_str()) {
                window.paint_quad(fill(rect(vx, ry, vw, rh), c.accent.opacity(0.2)));
            }
            if n > 0 {
                window.paint_quad(fill(rect(vx + pad, ry, vw - 2. * pad, 0.6), c.fg.opacity(0.18)));
            }
            let mut bx = vx + pad;
            for (flag, colour) in [(*pk, c.pk), (*fk, c.fk)] {
                if flag {
                    window.paint_quad(fill(rect(bx, ry + rh / 2. - 3. * k, 6. * k, 6. * k), colour));
                    bx += 9. * k;
                }
            }
            let ink = c.fg.opacity(if *notnull || *pk { 1. } else { 0.55 });
            let name_line = line(name, false, ink, window);
            let _ = name_line.paint(at(vx + pad + 20. * k, ry + (rh - text_h) / 2.), px(text_h as f32), gpui::TextAlign::Left, None, window, cx);
            let ty_line = line(ty, false, c.fg.opacity(0.55), window);
            let tw = f64::from(f32::from(ty_line.width));
            let _ = ty_line.paint(at(vx + vw - pad - tw, ry + (rh - text_h) / 2.), px(text_h as f32), gpui::TextAlign::Left, None, window, cx);
        }
        });
        let edge = if selected { c.accent } else if near.contains(&i) { c.fk } else { c.border };
        let width = if selected || near.contains(&i) { 2. } else { 1. };
        window.paint_quad(gpui::quad(rect(vx, vy, vw, vh), radius, gpui::transparent_black(), px(width), edge, gpui::BorderStyle::Solid));
    }
    // the minimap: every table small, the part in view a clear cutout in a greyed map
    let Some((mx, my, mw, mh, mk, bx, by)) = s.mini else { return };
    window.paint_quad(gpui::quad(rect(mx - 4., my - 4., mw + 8., mh + 8.), px(6.), c.card.opacity(0.94), px(1.), c.border, gpui::BorderStyle::Solid));
    for (i, card) in s.cards.iter().enumerate() {
        let colour = if s.selected == Some(i) { c.accent } else if s.found.contains(&i) { c.find } else { c.fg.opacity(0.38) };
        window.paint_quad(fill(rect(mx + (card.rect.x - bx) * mk, my + (card.rect.y - by) * mk, (card.rect.w * mk).max(1.5), (card.rect.h * mk).max(1.5)), colour));
    }
    let (vx0, vy0) = s.view.to_canvas(0., 0.);
    let (vx1, vy1) = s.view.to_canvas(w, h);
    let (cx0, cy0) = ((mx - 4.).max(mx + (vx0 - bx) * mk), (my - 4.).max(my + (vy0 - by) * mk));
    let (cx1, cy1) = ((mx + mw + 4.).min(mx + (vx1 - bx) * mk), (my + mh + 4.).min(my + (vy1 - by) * mk));
    let shade = gpui::black().opacity(if c.dark { 0.45 } else { 0.28 });
    let (l, t, rr, bb) = (mx - 4., my - 4., mx + mw + 4., my + mh + 4.);
    if cx1 <= cx0 || cy1 <= cy0 {
        window.paint_quad(fill(rect(l, t, rr - l, bb - t), shade));
    } else {
        for (x, y, ww, hh) in [(l, t, rr - l, cy0 - t), (l, cy1, rr - l, bb - cy1), (l, cy0, cx0 - l, cy1 - cy0), (cx1, cy0, rr - cx1, cy1 - cy0)] {
            if ww > 0. && hh > 0. {
                window.paint_quad(fill(rect(x, y, ww, hh), shade));
            }
        }
        window.paint_quad(gpui::quad(rect(cx0, cy0, cx1 - cx0, cy1 - cy0), px(2.), gpui::transparent_black(), px(1.5), c.accent, gpui::BorderStyle::Solid));
    }
}
