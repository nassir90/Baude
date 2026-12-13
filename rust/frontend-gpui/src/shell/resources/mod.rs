//! What ☰ → Docker (and, next, ☰ → Kubernetes) are made of (kubeview.ResourceView, GTK's resources::Frame), over the
//! window as ☰'s views are: the top bar (the title, the host, the view's pickers, a filter, Refresh, close), the
//! sidebar of pages, a page's objects in a table (sorted by any column, column filters, its status line; or why it
//! can't be read, or what's missing on the host), the object selected shown beside it, logs and shells in the dock
//! under them. Esc closes the picked dock tab, then what's beside the table, then the view. client_core::resources
//! holds what isn't drawing: rows, sort order, filters, the status line's words.

pub(in crate::shell) mod dock;
pub(in crate::shell) mod docker;

use std::{collections::BTreeMap, rc::Rc, time::Instant};

use client_core::{
    copy::say,
    resources::{self, Column, Filters, Row},
    wire::types::Dep,
};

/// A row of the sidebar: a category's heading, or a page (nested under a heading, or a category of its own).
pub(in crate::shell) enum Side {
    Head { title: String, icon: String },
    Page { key: String, title: String, icon: Option<String>, nested: bool },
}

/// What's in the table's place.
#[derive(Default)]
pub(in crate::shell) enum Body {
    /// Nothing read yet.
    #[default]
    Empty,
    Table,
    /// Why it can't be read: what went wrong, the command that fixes it, all its tool wrote (shown folded).
    Error { title: String, why: String, fix: String, said: String, more: bool },
    /// Its tool isn't on the host.
    Missing(Box<Dep>),
}

/// A page's table: its columns, the rows read, how they're sorted and filtered, the one selected.
pub(in crate::shell) struct Table {
    pub page: String,
    pub what: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Rc<Row>>,
    /// The column sorted by and whether it's ascending.
    pub sort: (usize, bool),
    pub filters: Filters,
    pub selected: Option<String>,
    /// The column whose funnel's list is open.
    pub funnel: Option<usize>,
    pub scroll: gpui::UniformListScrollHandle,
}

impl Table {
    /// The rows shown, in order: those the filter box and the column filters keep, sorted.
    pub fn shown(&self, query: &str) -> Vec<Rc<Row>> {
        let mut rows: Vec<Rc<Row>> = self.rows.iter().filter(|r| r.shows(query) && self.filters.keeps(r, None)).cloned().collect();
        let (col, asc) = self.sort;
        rows.sort_by(|a, b| {
            let o = resources::order(a.key(col), b.key(col));
            if asc { o } else { o.reverse() }
        });
        rows
    }
}

/// The frame's state: everything drawn but the view's own pickers and what it asks of its host.
#[derive(Default)]
pub(in crate::shell) struct Frame {
    pub side: Vec<Side>,
    pub page: String,
    pub body: Body,
    pub table: Option<Table>,
    pub status: String,
    note: Option<(String, Instant)>,
    /// A read's under way (the spinner, unless quiet); the table faded while another page or context comes.
    pub loading: bool,
    pub spinning: bool,
    pub faded: bool,
    /// What's beside the table: its title, its text and file (its language), being read again.
    pub details: Option<Details>,
    pub dock: dock::Dock,
}

pub(in crate::shell) struct Details {
    pub title: String,
    pub text: String,
    pub file: String,
    pub reading: bool,
}

impl Frame {
    pub fn say(&mut self, text: impl Into<String>) {
        self.status = text.into();
    }

    /// A read begun: the spinner (unless quiet), the table faded if it's another context or page (switch).
    pub fn reading(&mut self, quiet: bool, switch: bool, said: &str) {
        self.loading = true;
        self.faded |= switch;
        if !quiet {
            self.say(said);
            self.spinning = true;
        }
    }

    /// A read done (whatever it brought).
    pub fn read(&mut self) {
        self.loading = false;
        self.spinning = false;
        self.faded = false;
    }

    /// Said first in the status line for a while, through the refreshes meanwhile (what an action did).
    pub fn set_note(&mut self, text: &str, query: &str) {
        self.note = Some((text.to_owned(), Instant::now() + std::time::Duration::from_secs(30)));
        if self.table.is_some() {
            self.update_status(query);
        } else {
            self.say(text);
        }
    }

    pub fn update_status(&mut self, query: &str) {
        let Some(t) = &self.table else { return };
        let fresh = self.note.as_ref().filter(|(_, until)| *until > Instant::now()).map(|(n, _)| n.clone());
        let shown = t.shown(query).len();
        self.status = resources::status(fresh.as_deref(), shown, t.rows.len(), &t.what, "");
    }

    /// The page can't be read: why, instead of the table, and its title in the status line.
    pub fn show_error(&mut self, context: &str, title: &str, why: &str, fix: &str, said: &str) {
        self.read();
        self.body = Body::Error { title: title.to_owned(), why: why.to_owned(), fix: fix.to_owned(), said: said.to_owned(), more: false };
        self.say(format!("{context}: {title}"));
    }

    /// Its tool isn't on the host: what's missing and how it's installed, in the table's place.
    pub fn show_missing(&mut self, dep: &Dep) {
        self.read();
        if let Some(t) = &mut self.table {
            t.rows.clear();
        }
        self.body = Body::Missing(Box::new(dep.clone()));
        self.say("");
    }

    /// Another host: nothing of the last one's kept.
    pub fn forget(&mut self) -> Vec<gpui::Entity<frontend_gpui::term::Terminal>> {
        let terms = self.dock.close_all();
        self.details = None;
        self.table = None;
        self.body = Body::Empty;
        terms
    }

    /// The rows read for a page (what: what it lists, for the count): its table made anew if its page or columns
    /// changed (its filters as kept); the row selected kept selected.
    pub fn show_rows(&mut self, page: &str, what: &str, columns: Vec<Column>, rows: Vec<Row>, saved: Option<&BTreeMap<String, Vec<String>>>, query: &str) {
        self.read();
        self.body = Body::Table;
        let rebuild = self.table.as_ref().is_none_or(|t| t.page != page || t.columns != columns);
        if rebuild {
            let first = columns.iter().position(|c| c.kind.as_deref() == Some("name")).unwrap_or(0);
            self.table = Some(Table {
                page: page.to_owned(),
                what: what.to_owned(),
                filters: Filters::new(columns.clone(), saved),
                columns,
                rows: Vec::new(),
                sort: (first, true),
                selected: None,
                funnel: None,
                scroll: gpui::UniformListScrollHandle::new(),
            });
        }
        if let Some(t) = &mut self.table {
            t.what = what.to_owned();
            t.rows = rows.into_iter().map(Rc::new).collect();
        }
        self.update_status(query);
    }

    /// The page the table's built for.
    pub fn table_page(&self) -> Option<String> {
        self.table.as_ref().map(|t| t.page.clone())
    }

    pub fn first_id(&self, query: &str) -> Option<String> {
        self.table.as_ref()?.shown(query).first().map(|r| r.id.clone())
    }

    /// What's beside the table hidden (its row no longer selected).
    pub fn hide_details(&mut self) {
        self.details = None;
        if let Some(t) = &mut self.table {
            t.selected = None;
        }
    }
}

/// The words the view's tool wrote, its heading (docker.output).
pub(in crate::shell) fn output_label(output: &str) -> String {
    say(output, &[])
}
