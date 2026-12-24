//! ⌘K (pickers.RefPalette), Baude's and Record's: every name the window searches (what its @ list has, and Record's
//! notes), searched as you type (each word, any order, best first), each in the row @'s list has (ref_list::ref_row);
//! Up/Down/Page keys pick, Enter or a click opens it where it is (the window's own: a chat, a page, a file…), Esc
//! closes; "matched out of total" at its foot.

use std::rc::Rc;

use client_core::{
    copy::say,
    ref_search::{self, RefItem},
};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, ScrollStrategy,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, px, uniform_list,
};
use gpui_kit::input::{Enter, Escape, Input, InputState, MoveDown, MovePageDown, MovePageUp, MoveUp};

use crate::{
    prefs_kit::{self as kit, Look},
    ref_list::{AtHost, Row, ref_row},
};

/// ⌘K open: its search, what it searches, what it shows now.
pub struct Palette {
    query: Entity<InputState>,
    loading: Option<std::time::Instant>,
    names_task: Option<gpui::Task<()>>,
    refresh: bool,
    navigated: bool,
    items: Rc<Vec<RefItem>>,
    host: String,
    /// What was searched for last (None: not yet).
    typed: Option<String>,
    shown: Rc<Vec<Row>>,
    matched: usize,
    pick: usize,
    scroll: UniformListScrollHandle,
}

impl Palette {
    /// Replace the project's cached rows, keeping the query and keyboard selection.
    pub fn replace_items(&mut self, items: Vec<RefItem>, host: String) {
        self.items = Rc::new(items);
        self.host = host;
        self.refresh = true;
    }
}

/// The window ⌘K is open over: where it keeps it, what it searches (its @ list's, by default), how a name picked
/// opens, and the dialogs' stack it's kept in (Baude's).
pub trait PaletteHost: AtHost {
    fn palette(&mut self) -> &mut Option<Palette>;
    fn palette_ref(&self) -> Option<&Palette>;
    /// What ⌘K searches.
    fn palette_space(&self) -> (Vec<RefItem>, String) {
        self.at_space()
    }
    /// An optional local glossary is fetched after the in-memory rows appear.
    fn initial_palette(&self) -> (Vec<RefItem>, String, Option<String>) {
        let (items, host) = self.palette_space();
        (items, host, None)
    }
    fn palette_progress(&self, _since: std::time::Instant, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
    /// A name picked, opened where it is.
    fn palette_open(&mut self, item: &RefItem, window: &mut Window, cx: &mut Context<Self>);
    /// ⌘K opened or closed.
    fn palette_shown(&mut self, _open: bool, _cx: &mut Context<Self>) {}
}

/// ⌘K's opening, keys and dialog, for every PaletteHost.
pub trait PaletteOps: PaletteHost {
    /// ⌘K / Ctrl+K: every name, searched as you type (each word, any order, best first), Up/Down/Page keys pick,
    /// Enter or a click opens it, Esc closes; "matched out of total" at its foot (pickers.RefPalette).
    fn open_palette(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        // (one at a time: ⌘K in it again just leaves it be)
        if self.palette_ref().is_some() {
            return;
        }
        *self.at_list() = None;
        let (items, host, folder) = self.initial_palette();
        let input = crate::host_pages::input(&say("common.search", &[]), query, window, cx);
        input.update(cx, |i, cx| i.focus(window, cx));
        *self.palette() = Some(Palette {
            query: input.clone(),
            refresh: false,
            navigated: false,
            names_task: None,
            loading: folder.as_ref().map(|_| std::time::Instant::now()),
            items: Rc::new(items),
            host: host.clone(),
            typed: None,
            shown: Rc::default(),
            matched: 0,
            pick: 0,
            scroll: UniformListScrollHandle::new(),
        });
        if let Some(folder) = folder {
            let query = input.entity_id();
            let task = cx.spawn(async move |weak, cx| {
                let mut initial = None;
                loop {
                    let (folder, host) = (folder.clone(), host.clone());
                    let (names, watch) = cx.background_executor().spawn(async move {
                        ref_search::watched_palette_names(&folder, &host)
                    }).await;
                    let active = weak.update(cx, |this, cx| {
                        let Some(p) = this.palette().as_mut().filter(|p| p.query.entity_id() == query) else { return false };
                        p.loading = None;
                        let count = *initial.get_or_insert(p.items.len());
                        let items = Rc::make_mut(&mut p.items);
                        items.truncate(count);
                        items.extend(names);
                        p.refresh = true;
                        cx.notify();
                        true
                    });
                    if !matches!(active, Ok(true)) { break; }
                    let Some(mut watch) = watch else { break };
                    watch.changed().await;
                }
            });
            if let Some(p) = self.palette().as_mut() { p.names_task = Some(task); }
        }
        self.palette_shown(true, cx);
        cx.notify();
    }

    fn palette_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(p) = self.palette().as_mut()
            && !p.shown.is_empty()
        {
            p.navigated = true;
            p.pick = (p.pick as isize + step).clamp(0, p.shown.len() as isize - 1) as usize;
            p.scroll.scroll_to_item(p.pick, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn palette_choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.palette_ref().and_then(|p| p.shown.get(at).cloned()) else { return };
        *self.palette() = None;
        self.palette_shown(false, cx);
        self.palette_open(&row.item, window, cx);
        cx.notify();
    }

    /// ⌘K's dialog, searched again when what's typed has changed.
    fn palette_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = self.palette_ref() else { return div().into_any_element() };
        let q = p.query.read(cx).value().to_string();
        let changed = p.typed.as_deref() != Some(q.as_str());
        if changed || p.refresh {
            let (found, matched) = ref_search::search(&p.items, &q, ref_search::SEARCH_LIMIT, &p.host);
            // Keep a keyboard selection on the same item as folder names arrive.
            let keep = if p.navigated && !changed { p.shown.get(p.pick) } else { None };
            let pick = ref_search::refreshed_pick(keep.map(|row| &row.item), p.pick, &found);
            let navigated = keep.is_some();
            let rows = self.at_rows(found);
            if let Some(p) = self.palette().as_mut() {
                p.shown = Rc::new(rows);
                p.matched = matched;
                p.navigated = navigated;
                p.refresh = false;
                p.pick = pick;
                p.typed = Some(q.clone());
                p.scroll.scroll_to_item(pick, ScrollStrategy::Top);
            }
        }
        let Some(p) = self.palette_ref() else { return div().into_any_element() };
        let words: Rc<Vec<String>> = Rc::new(q.split_whitespace().map(str::to_owned).collect());
        let (shown, pick) = (p.shown.clone(), p.pick);
        let me = cx.entity().downgrade();
        let list = uniform_list("palette-list", shown.len(), move |range, _, cx| {
            range
                .map(|i| {
                    let s = me.clone();
                    let item = shown[i].item.clone();
                    let key = match &item.target {
                        ref_search::RefTarget::Chat { item, .. } => format!("palette-chat-{}:{}:{}", item.host.len(), item.host, item.id),
                        ref_search::RefTarget::Name { .. } => format!("palette-name-{i}-{}", item.surface),
                    };
                    ref_row(&shown[i], &words, i == pick, cx)
                        .id(gpui::SharedString::from(key))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            let _ = s.update(cx, |this, cx| {
                                if let Some(at) = this.palette_ref().and_then(|p| p.shown.iter().position(|row| row.item == item)) {
                                    this.palette_choose(at, window, cx);
                                }
                            });
                        })
                })
                .collect()
        })
        .track_scroll(&p.scroll)
        .flex_1();
        let count = say("glossary.count", &[("matched", (p.matched as i64).into()), ("total", (p.items.len() as i64).into())]);
        let progress = p.loading.and_then(|since| self.palette_progress(since, cx));
        let body = kit::column()
            .size_full()
            .gap(px(4.))
            .px(px(6.))
            .pt(px(8.))
            .pb(px(6.))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.palette_step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.palette_step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageUp, _, cx| {
                this.palette_step(-10, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageDown, _, cx| {
                this.palette_step(10, cx);
                cx.stop_propagation();
            }))
            // (Esc closes it, the search's own Esc not first emptying it)
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                *this.palette() = None;
                this.palette_shown(false, cx);
                cx.notify();
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                let at = this.palette_ref().map_or(0, |p| p.pick);
                this.palette_choose(at, window, cx);
                cx.stop_propagation();
            }))
            .child(Input::new(&p.query))
            .child(div().flex_1().min_h_0().flex().flex_col().child(list))
            .child(div().w_full().flex().text_size(px(12.)).text_color(look.dim)
                .children(progress).child(div().flex_1()).child(count));
        // (no title over it: the search is its top, as the owner has it)
        kit::dialog("palette", 760., Some(520.), div(), body.into_any_element(), look).into_any_element()
    }
}

impl<T: PaletteHost> PaletteOps for T {}
