//! ☰ → Ongoing Feedback, a page of the main area (GTK's fixes_page): the feedback and where each
//! stands on the left (Ongoing or All, + to send more, read again), the one selected on the right (its note, what's been
//! said on it, each round of its fix with its images before and after), and under it what can be done: Fix here, Merge,
//! Discard, Reopen, Stop, or ask for changes. Read from this machine's host (client_core::fixes_page) while it's shown,
//! every minute, every 15 seconds while a round runs; this machine's saved notes with it.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    fixes_page::{self as fp, FixItem},
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

use crate::link_menu::LinkMenu as _;
use crate::ui::{column, icon, row};

/// An image of a round's (read from the host) or a note's capture (read here), as it's come.
enum Slot {
    Loading(gpui_kit::thumbnail::Visit),
    Ready(Arc<client_core::encoded::Encoded>, std::rc::Rc<std::cell::RefCell<gpui_kit::thumbnail::Visit>>),
    Failed,
}

#[derive(Default)]
pub struct FixesPage {
    repo: Option<String>,
    issues: Vec<FixItem>,
    items: Vec<FixItem>,
    can_write: bool,
    locations: Vec<String>,
    selected: Option<String>,
    show_all: bool,
    loading: bool,
    busy: bool,
    read_at: Option<Instant>,
    error: Option<String>,
    /// Read at least once (its "Loading…" said till then).
    read_once: bool,
    /// The ask-for-changes box, made where there's a window; emptied as it's next drawn once sent.
    reply: Option<Entity<InputState>>,
    reply_clear: bool,
    /// Images by where they're from ("host:" a round's path, "file:" a capture's), read once.
    images: HashMap<String, Slot>,
    /// Reading again while it's shown (fixes_poll), and a read a moment after something's done.
    polling: bool,
    watching: Option<gpui::Task<()>>,
    notes: Vec<fp::LocalNote>,
    notes_epoch: u64,
    again: bool,
    /// The link of an issue to select once it's read (open_issue).
    wanted: Option<String>,
}

impl FixesPage {
    fn current(&self) -> Option<&FixItem> {
        self.items.iter().find(|i| Some(&i.key) == self.selected.as_ref())
    }
}

/// What a window showing Ongoing Feedback gives it: the page's state, this machine's host, a runtime to reach it on,
/// and its own toasts, confirmations, large view and Send Feedback (Baude's window, Record's).
pub trait FixesHost: Sized + 'static {
    fn fixes(&mut self) -> &mut FixesPage;
    fn fixes_ref(&self) -> &FixesPage;
    /// This machine's host's connection, if it's reached.
    fn fixes_client(&self) -> Option<client_core::connection::Client>;
    fn fixes_runtime(&self) -> tokio::runtime::Handle;
    /// Whether the page is shown (it's read again only while it is).
    fn fixes_shown(&self) -> bool;
    fn fixes_toast(&mut self, said: String, cx: &mut Context<Self>);
    /// Merge or Discard asked first: what (go) is done with act once it's confirmed.
    fn fixes_ask(&mut self, heading: String, body: String, go: String, destructive: bool, what: &'static str, window: &mut Window, cx: &mut Context<Self>);
    /// A round's picture opened large (its bytes, its name, its file here if it's one).
    fn fixes_open_picture(&mut self, data: Arc<client_core::encoded::Encoded>, name: String, path: Option<String>, window: &mut Window, cx: &mut Context<Self>);
    /// + : Send Feedback.
    fn fixes_send_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

fn merge_notes(f: &mut FixesPage) {
    f.items = fp::with_notes(&f.issues, &f.notes, f.repo.as_deref());
    // (what's selected kept; nothing (or gone), the first listed)
    let listed: Vec<String> =
        fp::listed(&f.items, f.show_all, f.selected.as_deref()).into_iter().map(|i| i.key.clone()).collect();
    if f.selected.as_ref().is_none_or(|s| !listed.contains(s)) {
        let first = listed.first().cloned();
        // (what was typed was about the one gone)
        if first != f.selected {
            f.reply_clear = true;
        }
        f.selected = first;
    }
}

/// An issue of the feedback's, by its link, selected on the page (its window shows that first); one that isn't on it
/// once it's read opens on GitHub.
pub fn open_issue<H: FixesHost>(this: &mut H, url: &str, cx: &mut Context<H>) {
    this.fixes().wanted = Some(url.to_owned());
    find_wanted(this, cx);
}

fn find_wanted<H: FixesHost>(this: &mut H, cx: &mut Context<H>) {
    let f = this.fixes();
    let Some(url) = f.wanted.as_deref() else { return };
    let issue = |url: &str| client_core::pull_links::issue_url(url).map(|(repo, n)| (repo.to_lowercase(), n));
    let found = f.items.iter().find(|i| issue(&i.url).is_some_and(|at| Some(at) == issue(url))).map(|i| (i.key.clone(), i.ongoing()));
    match found {
        Some((key, ongoing)) => {
            f.wanted = None;
            f.show_all |= !ongoing;
            fixes_select(this, key, cx);
        }
        None if !f.loading => {
            cx.open_url(url);
            f.wanted = None;
        }
        None => {}
    }
}

/// Called as the window changes tabs. The task owns both the watcher and
/// its receiver, so a hidden page does no work on local edits.
pub fn watch_notes<H: FixesHost>(this: &mut H, cx: &mut Context<H>) {
    if !this.fixes_shown() {
        this.fixes().watching = None;
        return;
    }
    if this.fixes().watching.is_some() {
        return;
    }
    let runtime = this.fixes_runtime();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let watch = runtime.spawn_blocking(move || fp::NotesWatch::start(tx));
    this.fixes().watching = Some(cx.spawn(async move |weak, cx| {
        let Ok(Some(_watch)) = watch.await else { return };
        loop {
            let Ok(notes) = runtime.spawn_blocking(fp::local_notes).await else { break };
            if weak.update(cx, |this, cx| {
                let f = this.fixes();
                f.notes_epoch = f.notes_epoch.wrapping_add(1);
                f.images.retain(|key, _| !key.starts_with("file:"));
                f.notes = notes;
                merge_notes(f);
                cx.notify();
            }).is_err() || rx.recv().await.is_none() {
                break;
            }
        }
    }));
}

/// ☰ → Ongoing Feedback: the page shown, read at once and again while it's shown.
pub fn open<H: FixesHost>(this: &mut H, cx: &mut Context<H>) {
    fixes_refresh(this, cx);
    fixes_poll(this, cx);
}

/// Read again every POLL_WORKING_S while a round runs, every POLL_S otherwise, while the page is shown.
fn fixes_poll<H: FixesHost>(this: &mut H, cx: &mut Context<H>) {
    if this.fixes().polling {
        return;
    }
    this.fixes().polling = true;
    cx.spawn(async move |weak, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(fp::POLL_WORKING_S)).await;
            let go_on = weak
                .update(cx, |this, cx| {
                    if !this.fixes_shown() {
                        this.fixes().polling = false;
                        return false;
                    }
                    let working = this.fixes().items.iter().any(|i| i.status == fp::WORKING);
                    let stale = this.fixes().read_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(fp::POLL_S));
                    if working || stale {
                        fixes_refresh(this, cx);
                    }
                    true
                })
                .unwrap_or(false);
            if !go_on {
                break;
            }
        }
    })
    .detach();
}

/// What's on this machine's host read again, the notes saved here with it.
fn fixes_refresh<H: FixesHost>(this: &mut H, cx: &mut Context<H>) {
    if this.fixes().loading {
        return;
    }
    let client = this.fixes_client();
    let epoch = this.fixes().notes_epoch;
    this.fixes().loading = true;
    // (an image that couldn't be read tried again: its host reached since, a capture marked since)
    this.fixes().images.retain(|_, slot| !matches!(slot, Slot::Failed));
    let task = this.fixes_runtime().spawn(async move {
        let listed = match client {
            Some(client) => client.fixes_list().await,
            None => Err(say("fixes.not_connected_body", &[])),
        };
        let notes = tokio::task::spawn_blocking(fp::local_notes).await.unwrap_or_default();
        (listed, notes)
    });
    cx.spawn(async move |weak, cx| {
        let Ok((listed, notes)) = task.await else {
            let _ = weak.update(cx, |this, cx| {
                this.fixes().loading = false;
                find_wanted(this, cx);
                cx.notify();
            });
            return;
        };
        let _ = weak.update(cx, |this, cx| {
            let f = this.fixes();
            f.loading = false;
            f.read_once = true;
            f.read_at = Some(Instant::now());
            f.error = match listed {
                Ok(listed) => {
                    f.repo = listed.repo;
                    f.issues = listed.items;
                    f.can_write = listed.can_write;
                    f.locations = listed.locations;
                    None
                }
                Err(why) => Some(why),
            };
            if f.notes_epoch == epoch {
                f.notes = notes;
            }
            merge_notes(f);
            find_wanted(this, cx);
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn fixes_select<H: FixesHost>(this: &mut H, key: String, cx: &mut Context<H>) {
    if this.fixes().selected.as_ref() != Some(&key) {
        // (what was typed was about the other one)
        this.fixes().reply_clear = true;
    }
    this.fixes().selected = Some(key);
    cx.notify();
}

fn fixes_show_all<H: FixesHost>(this: &mut H, all: bool, cx: &mut Context<H>) {
    this.fixes().show_all = all;
    // (asked for: what's finished goes)
    if !all && this.fixes().current().is_some_and(|i| !i.ongoing()) {
        this.fixes().selected = None;
    }
    let f = this.fixes();
    if f.selected.is_none() {
        f.selected = fp::listed(&f.items, f.show_all, None).first().map(|i| i.key.clone());
        f.reply_clear = true;
    }
    cx.notify();
}

/// Merge or Discard, asked first (in the window's own confirmation).
fn fixes_confirm<H: FixesHost>(this: &mut H, what: &'static str, window: &mut Window, cx: &mut Context<H>) {
    let Some(item) = this.fixes().current().cloned() else { return };
    let number = (item.pr.as_ref().map_or(0, |p| p.number) as i64).into();
    let issue = item.github_location();
    let (heading, body, go, destructive) = if what == "merge" {
        (
            say("fixes.merge_heading", &[("issue", issue.as_str().into())]),
            say("fixes.merge_body", &[("number", number)]),
            say("fixes.merge", &[]),
            false,
        )
    } else {
        (
            say("fixes.discard_heading", &[("issue", issue.as_str().into())]),
            say("fixes.discard_body", &[("number", number)]),
            say("common.discard", &[]),
            true,
        )
    };
    this.fixes_ask(heading, body, go, destructive, what, window, cx);
}

/// Something done to the one selected, on the host; then read again, and a moment later too (a round's first
/// comment takes a few seconds).
pub fn act<H: FixesHost>(this: &mut H, what: &'static str, cx: &mut Context<H>) {
    let Some(item) = this.fixes().current().cloned() else { return };
    let text = (what == "reply").then(|| this.fixes().reply.as_ref().map(|r| r.read(cx).value().trim().to_owned()).unwrap_or_default());
    if this.fixes().busy || text.as_deref() == Some("") || what == "reply" && !(item.status == fp::READY && item.ours()) {
        return;
    }
    let Some(client) = this.fixes_client() else { return };
    this.fixes().busy = true;
    let task = this.fixes_runtime().spawn(async move { client.fixes_do(what, &item, text.as_deref()).await });
    cx.spawn(async move |weak, cx| {
        let done = task.await;
        let _ = weak.update(cx, |this, cx| {
            this.fixes().busy = false;
            match done {
                Ok(Err(why)) => this.fixes_toast(why.lines().next().unwrap_or_default().to_owned(), cx),
                Err(why) => this.fixes_toast(why.to_string(), cx),
                Ok(Ok(())) if what == "reply" => this.fixes().reply_clear = true,
                Ok(Ok(())) => {}
            }
            fixes_refresh(this, cx);
            if !this.fixes().again {
                this.fixes().again = true;
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(Duration::from_secs(6)).await;
                    let _ = weak.update(cx, |this, cx| {
                        this.fixes().again = false;
                        fixes_refresh(this, cx);
                    });
                })
                .detach();
            }
        });
    })
    .detach();
    cx.notify();
}

/// An image, read once: a round's from the host, a capture from this machine (its marked copy if there is one).
fn fixes_image<H: FixesHost>(this: &mut H, key: String, visit: gpui_kit::thumbnail::Visit, cx: &mut Context<H>) {
    if !visit.current() {
        return;
    }
    let mut spare = 32 * 1024 * 1024usize;
    this.fixes().images.retain(|_, slot| match slot {
        Slot::Loading(v) => v.current(),
        Slot::Ready(d,v) if !v.borrow().current() => {
            if d.len() > spare { return false; }
            spare -= d.len();
            true
        }
        _ => true,
    });
    if this.fixes().images.contains_key(&key) {
        return;
    }
    this.fixes().images.insert(key.clone(), Slot::Loading(visit.clone()));
    let client = this.fixes_client();
    let epoch = this.fixes().notes_epoch;
    let at = key.clone();
    let task = this.fixes_runtime().spawn(async move {
        if let Some(path) = at.strip_prefix("host:") {
            client?.fixes_shot(path).await.ok()
        } else {
            let path = std::path::PathBuf::from(at.strip_prefix("file:").unwrap_or_default());
            let marked = path.with_file_name(path.file_stem().map(|s| format!("{}-marked.png", s.to_string_lossy())).unwrap_or_default());
            match tokio::fs::read(&marked).await {
                Ok(data) => Some(data),
                Err(_) => tokio::fs::read(&path).await.ok(),
            }
        }
    });
    cx.spawn(async move |weak, cx| {
        let data = task.await.ok().flatten();
        let _ = weak.update(cx, |this, cx| {
            if !visit.current() {
                return;
            }
            if key.starts_with("file:") && epoch != this.fixes().notes_epoch {
                return;
            }
            let slot = match data {
                Some(data) if !data.is_empty() => Slot::Ready(Arc::new(data.into()), std::rc::Rc::new(std::cell::RefCell::new(visit))),
                _ => Slot::Failed,
            };
            this.fixes().images.insert(key, slot);
            cx.notify();
        });
    })
    .detach();
}

/// The page.
pub fn view<H: FixesHost>(this: &mut H, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    let theme = cx.theme().clone();
    let reply = match this.fixes().reply.clone() {
        Some(r) => r,
        None => {
            let r = cx.new(|cx| InputState::new(window, cx).placeholder(say("fixes.ask_for_changes", &[])));
            cx.subscribe_in(&r, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => act(this, "reply", cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            this.fixes().reply = Some(r.clone());
            r
        }
    };
    if std::mem::take(&mut this.fixes().reply_clear) {
        reply.update(cx, |r, cx| r.set_value("", window, cx));
    }
    let list = fixes_list(this, &theme, cx);
    let f = this.fixes_ref();
    // (nothing to show and nothing read: GitHub not connected on the host, or the list unreadable)
    if f.read_once && f.items.is_empty() && (f.error.is_some() || f.repo.is_none()) {
        let not_connected = f.repo.is_none() && f.error.is_none();
        let title = say(if not_connected { "fixes.not_connected" } else { "fixes.unreadable" }, &[]);
        let body = if not_connected { say("fixes.not_connected_body", &[]) } else { f.error.clone().unwrap_or_default() };
        return row()
            .flex_1()
            .h_full()
            .min_h_0()
            .child(list)
            .child(
                column()
                    .flex_1()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(icon("adwaita/mail-send-symbolic.svg").size(px(96.)).text_color(theme.muted_foreground.opacity(0.5)))
                    .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(title))
                    .child(div().max_w(px(420.)).text_color(theme.muted_foreground).child(body)),
            )
            .into_any_element();
    }
    let detail = this.fixes().current().cloned().map(|item| fixes_detail(this, &item, window, cx));
    let bar = fixes_bar(this, &reply, &theme, cx);
    row()
        .flex_1()
        .h_full()
        .min_h_0()
        .child(list)
        .child(div().w(px(1.)).h_full().bg(theme.border))
        .child(
            column()
                .flex_1()
                .h_full()
                .min_w_0()
                .min_h_0()
                .child(
                    div()
                        .id("fixes-detail")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(div().w_full().flex().justify_center().items_start().children(detail)),
                )
                .children(bar),
        )
        .into_any_element()
}

/// The list: Ongoing or All, + and read again; each row's title, pill, where it's filed and how long ago; what it
/// was read from and when at its foot.
fn fixes_list<H: FixesHost>(this: &mut H, theme: &gpui_kit::Theme, cx: &mut Context<H>) -> AnyElement {
    let f = this.fixes_ref();
    let toggle = |id: &'static str, word: String, on: bool, all: bool| {
        div()
            .id(id)
            .px(px(10.))
            .h(px(28.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme.foreground.opacity(0.12)))
            .when(!on, |d| d.hover(|s| s.bg(theme.foreground.opacity(0.06))))
            .child(word)
            .on_click(cx.listener(move |this, _, _, cx| fixes_show_all(this, all, cx)))
    };
    let head = row()
        .gap(px(6.))
        .px(px(10.))
        .py(px(8.))
        .child(toggle("fixes-ongoing", say("fixes.ongoing", &[]), !f.show_all, false))
        .child(toggle("fixes-all", say("fixes.all", &[]), f.show_all, true))
        .child(div().flex_1())
        .child(
            div()
                .id("fixes-send")
                .p(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("fixes.send_feedback", &[])).build(window, cx))
                .child(icon("adwaita/list-add-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(|this, _, window, cx| this.fixes_send_feedback(window, cx))),
        )
        .child(
            div()
                .id("fixes-refresh")
                .p(px(6.))
                .rounded(px(6.))
                .when(f.loading, |d| d.opacity(0.4))
                .when(!f.loading, |d| d.cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.08))))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("common.read_again", &[])).build(window, cx))
                .child(icon("adwaita/view-refresh-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(|this, _, _, cx| fixes_refresh(this, cx))),
        );
    let listed: Vec<FixItem> = fp::listed(&f.items, f.show_all, f.selected.as_deref()).into_iter().cloned().collect();
    let mut rows = column().gap(px(2.)).px(px(6.));
    if listed.is_empty() {
        let said = say(if f.read_once { "fixes.nothing_ongoing" } else { "fixes.loading" }, &[]);
        rows = rows.child(div().pt(px(24.)).flex().justify_center().text_color(theme.muted_foreground).child(said));
    }
    for item in &listed {
        let picked = f.selected.as_ref() == Some(&item.key);
        let key = item.key.clone();
        let location = item.github_location();
        let before = if location.is_empty() { String::new() } else { format!("{location} · ") };
        let captures = item.captures();
        let after = if captures > 0 { say("fixes.captures", &[("n", (captures as i64).into())]) } else { String::new() };
        rows = rows.child(
            column()
                .id(SharedString::from(format!("fix-row:{}", item.key)))
                .gap(px(4.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(picked, |d| d.bg(theme.foreground.opacity(0.1)))
                .when(!picked, |d| d.hover(|s| s.bg(theme.foreground.opacity(0.05))))
                .child(div().line_clamp(2).child(item.title.clone()))
                .child(
                    row()
                        .gap(px(8.))
                        .child(pill(&item.status, theme))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(format!("{before}{}{after}", client_core::when::time_ago(item.updated))),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| fixes_select(this, key.clone(), cx))),
        );
    }
    let note = match (&f.repo, &f.error) {
        _ if !f.read_once => String::new(),
        (None, _) => say("fixes.only_saved_here", &[]),
        (_, Some(why)) => say("fixes.read_failed", &[("why", why.lines().next().unwrap_or_default().into())]),
        (Some(repo), None) => say(
            "fixes.read_from_at",
            &[("where", fp::read_from(&f.locations, Some(repo)).into()), ("time", fp::clock_now().into())],
        ),
    };
    column()
        .w(px(300.))
        .flex_shrink_0()
        .h_full()
        .child(head)
        .child(div().id("fixes-rows").flex_1().min_h_0().overflow_y_scroll().child(rows))
        .child(div().px(px(12.)).py(px(8.)).truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(note))
        .into_any_element()
}

/// The one selected: title, pill, where and from whom, its issue and PR, its note, what's been said, each round with
/// its images, and the notes saved here with their captures.
fn fixes_detail<H: FixesHost>(this: &mut H, item: &FixItem, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    let theme = cx.theme().clone();
    let dim = theme.muted_foreground;
    let mut before: Vec<String> = [item.github_location()].into_iter().filter(|w| !w.is_empty()).collect();
    if !item.author.is_empty() {
        before.push(say("common.from_who", &[("author", item.author.as_str().into())]));
    }
    let before: String = before.iter().map(|w| format!("{w} · ")).collect();
    let link = |id: String, word: String, url: String| {
        div()
            .id(SharedString::from(id))
            .px(px(8.))
            .py(px(2.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
            .child(word)
            .link_menu(url.as_str())
            .on_click(move |_, _, cx| cx.open_url(&url))
    };
    let mut page = column()
        .gap(px(14.))
        .px(px(18.))
        .py(px(14.))
        .w_full()
        .max_w(px(980.))
        .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(item.title.clone()))
        .child(
            row()
                .flex_wrap()
                .gap(px(10.))
                .child(pill(&item.status, &theme))
                .child(div().text_size(px(12.)).text_color(dim).child(format!("{before}{}", client_core::when::time_ago(item.created))))
                .when(!item.url.is_empty(), |el| el.child(link(format!("fix-issue:{}", item.key), say("lookup.issue", &[]), item.url.clone())))
                .when_some(item.pr.clone(), |el, pr| {
                    el.child(link(format!("fix-pr:{}", item.key), say("fixes.pr", &[("number", (pr.number as i64).into())]), pr.url))
                }),
        );
    if !item.body.is_empty() {
        page = page.child(said(&format!("fix-body:{}", item.key), &item.body, window, cx));
    }
    for (n, entry) in item.thread.iter().enumerate() {
        // (a round running is said by the bar, and only while it is)
        if entry.mark.as_ref().is_some_and(|m| m.state == "working") || (entry.mark.is_none() && entry.text.is_empty()) {
            continue;
        }
        page = page.child(fixes_entry(this, item, n, entry, window, cx));
    }
    for (n, note) in item.notes.iter().enumerate() {
        if note.resolution.is_some() || note.captures > 0 {
            page = page.child(fixes_note(this, item, n, note, window, cx));
        }
    }
    page.into_any_element()
}

/// A round of the fix, or something someone said.
fn fixes_entry<H: FixesHost>(this: &mut H, item: &FixItem, n: usize, entry: &fp::Entry, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    let theme = cx.theme().clone();
    let title = entry.mark.as_ref().map_or_else(|| entry.author.clone(), |m| fp::round_word(&m.state));
    let place = entry.mark.as_ref().and_then(|m| m.machine.as_ref()).map(|m| format!(" · {m}")).unwrap_or_default();
    let failed = entry.mark.as_ref().is_some_and(|m| m.state == "failed");
    let mut col = column()
        .gap(px(8.))
        .when(entry.mark.is_some(), |el| {
            el.px(px(12.)).py(px(10.)).rounded(px(8.)).border_1().border_color(if failed { theme.danger } else { theme.border })
        })
        .child(
            row()
                .gap(px(8.))
                .child(div().font_weight(FontWeight::BOLD).truncate().child(title))
                .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(format!("{}{place}", client_core::when::time_ago(entry.at)))),
        );
    if !entry.text.is_empty() {
        col = col.child(said(&format!("fix-said:{}:{n}", item.key), &entry.text, window, cx));
    }
    for (s, shot) in entry.mark.iter().flat_map(|m| m.shots.iter()).enumerate() {
        if !shot.label.is_empty() {
            col = col.child(div().child(shot.label.clone()));
        }
        let mut sides = row().gap(px(12.)).items_start();
        for (side, path, missing) in [
            (say("fixes.before", &[]), &shot.before, say("fixes.not_there_before", &[])),
            (say("fixes.after", &[]), &shot.after, say("fixes.none", &[])),
        ] {
            let mut c = column().flex_1().min_w_0().gap(px(4.)).child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(side));
            c = match path {
                None => c.child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(missing)),
                Some(path) => c.child(fixes_picture(this, format!("host:{path}"), path.clone(), None, &format!("{}:{n}:{s}", item.key), cx)),
            };
            sides = sides.child(c);
        }
        col = col.child(sides);
    }
    col.into_any_element()
}

/// A note kept on this machine: how it was resolved and its captures, two to a line.
fn fixes_note<H: FixesHost>(this: &mut H, item: &FixItem, n: usize, note: &fp::LocalNote, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    let theme = cx.theme().clone();
    let mut col = column().gap(px(8.)).px(px(12.)).py(px(10.)).rounded(px(8.)).border_1().border_color(theme.border);
    if let Some(resolution) = &note.resolution {
        let when = note.resolved_at.map(fp::day_and_time).unwrap_or_default();
        col = col.child(div().font_weight(FontWeight::BOLD).child(say("fixes.resolved_at", &[("when", when.into())])));
        if resolution.is_empty() {
            col = col.child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(say("fixes.no_note", &[])));
        } else {
            col = col.child(said(&format!("fix-note:{}:{n}", item.key), resolution, window, cx));
        }
    }
    let paths: Vec<std::path::PathBuf> = (1..=note.captures).map(|c| note.folder.join(format!("capture-{c}.png"))).collect();
    for (p, pair) in paths.chunks(2).enumerate() {
        let mut line = row().gap(px(12.)).items_start();
        for (q, path) in pair.iter().enumerate() {
            let shown = path.to_string_lossy().into_owned();
            line = line.child(div().flex_1().min_w_0().child(fixes_picture(this, 
                format!("file:{shown}"),
                shown.clone(),
                Some(shown),
                &format!("{}:note{n}:{p}:{q}", item.key),
                cx,
            )));
        }
        if pair.len() == 1 {
            line = line.child(div().flex_1());
        }
        col = col.child(line);
    }
    col.into_any_element()
}

/// An image's place: a spinner while it's read, then the picture (a click opens it large), or why not.
fn fixes_picture<H: FixesHost>(this: &mut H, key: String, name: String, path: Option<String>, id: &str, cx: &mut Context<H>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let data = match this.fixes_ref().images.get(&key) {
        Some(Slot::Ready(data, ticket)) => Some((Arc::clone(data), ticket.clone())),
        _ => None,
    };
    let failed = matches!(this.fixes_ref().images.get(&key), Some(Slot::Failed));
    let open = data.as_ref().map(|(data, _)| data.clone());
    let label = name.clone();
    let size = open.as_ref().and_then(crate::picture::size);
    let image = gpui_kit::thumbnail::visible(crate::ui::hash(("fix", &key)), move |visit, window, cx| {
        if failed {
            return div()
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground)
                .child(say("fixes.image_unreadable", &[]))
                .into_any_element();
        }
        if let Some((data, ticket)) = data {
            ticket.replace(visit);
            return gpui_kit::thumbnail::image(crate::picture::source_in(&data, px(360.)), &label, gpui::ObjectFit::Contain, px(0.), window, cx);
        }
        cx.defer(move |cx| {
            let _ = weak.update(cx, |this, cx| fixes_image(this, key, visit, cx));
        });
        crate::picture::loading(cx)()
    });
    let thumb = div()
        .id(SharedString::from(format!("fix-shot:{id}")))
        .border_1()
        .border_color(cx.theme().border)
        // Match img().w_full().max_h(...) on main: the natural height
        // (capped at 360) determines the box, with the picture contained.
        .when_some(size, |d,(_,h)| d.h(px(h.min(360) as f32 + 2.)))
        .when(size.is_none(), |d| d.h(px(120.)))
        .w_full()
        .child(image.h_full().when_some(size, |d,(w,h)| {
            d.w(px(w as f32 * (360. / h.max(1) as f32).min(1.))).max_w(gpui::relative(1.))
        }).when(size.is_none(), |d| d.w_full()));
    thumb
        .when_some(open, |d, data| {
            d.cursor(gpui_kit::text::PICTURE_CURSOR).on_click(
                cx.listener(move |this, _, window, cx| this.fixes_open_picture(data.clone(), name.clone(), path.clone(), window, cx)),
            )
        })
        .into_any_element()
}

/// What can be done with the one selected, by where it stands; none (and no bar) when there's nothing to say or do.
fn fixes_bar<H: FixesHost>(this: &mut H, reply: &Entity<InputState>, theme: &gpui_kit::Theme, cx: &mut Context<H>) -> Option<AnyElement> {
    let f = this.fixes_ref();
    let item = f.current()?;
    let status = item.status.as_str();
    let writes = f.can_write && !f.busy;
    let replies = status == fp::READY && f.can_write && item.ours();
    let hint = fp::hint_for(item, f.can_write, f.repo.as_deref());
    // (each by where it stands: decided here from the state, not from what's shown)
    let fix = f.can_write && status == fp::OPEN;
    let merge = f.can_write && status == fp::READY;
    let reopen = f.can_write && status == fp::REJECTED;
    let stop = f.can_write && status == fp::WORKING && item.here;
    if hint.is_empty() && !f.busy && !replies && !(fix || merge || reopen || stop) {
        return None;
    }
    let pr_number = (item.pr.as_ref().map_or(0, |p| p.number) as i64).into();
    let merge_tip = say("fixes.merge_tip", &[("number", pr_number)]);
    let fix_tip = say("fixes.fix_tip", &[("key", item.key.as_str().into())]);
    let typed = !reply.read(cx).value().trim().is_empty();
    let button = |id: &'static str, word: String, tip: Option<String>, look: Look, act: Act| {
        let (bg, fg): (Option<Hsla>, Hsla) = match look {
            Look::Suggested => (Some(theme.primary), theme.primary_foreground),
            Look::Destructive => (Some(theme.danger.opacity(0.18)), theme.danger),
            Look::Plain => (Some(theme.foreground.opacity(0.1)), theme.foreground),
        };
        div()
            .id(id)
            .h(px(32.))
            .px(px(14.))
            .flex()
            .items_center()
            .rounded(px(8.))
            .font_weight(FontWeight::BOLD)
            .when_some(bg, |d, bg| d.bg(bg))
            .text_color(fg)
            .when(!writes, |d| d.opacity(0.5))
            .when_some(tip, |d, tip| d.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
            .when(writes, |d| {
                d.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| match act {
                    Act::Do(what) => crate::fixes_ui::act(this, what, cx),
                    Act::Confirm(what) => fixes_confirm(this, what, window, cx),
                }))
            })
            .child(word)
    };
    let mut line = row().gap(px(8.));
    if replies {
        line = line.child(div().flex_1().child(Input::new(reply).disabled(!writes))).child(
            button("fixes-reply", say("common.send", &[]), Some(say("fixes.send_tip", &[])), Look::Plain, Act::Do("reply"))
                .when(!typed, |d| d.opacity(0.5)),
        );
    } else {
        line = line.child(div().flex_1());
    }
    if f.busy {
        line = line.child(gpui_kit::spinner::Spinner::new().color(theme.muted_foreground));
    }
    if stop {
        line = line.child(button("fixes-stop", say("common.stop", &[]), Some(say("fixes.stop_tip", &[])), Look::Plain, Act::Do("stop")));
    }
    if reopen {
        line = line.child(button("fixes-reopen", say("fixes.reopen", &[]), Some(say("fixes.reopen_tip", &[])), Look::Plain, Act::Do("reopen")));
    }
    if merge {
        line = line
            .child(button("fixes-discard", say("common.discard", &[]), Some(say("fixes.discard_tip", &[])), Look::Destructive, Act::Confirm("discard")))
            .child(button("fixes-merge", say("fixes.merge", &[]), Some(merge_tip), Look::Suggested, Act::Confirm("merge")));
    }
    if fix {
        line = line.child(button("fixes-fix", say("fixes.fix_here", &[]), Some(fix_tip), Look::Suggested, Act::Do("fix")));
    }
    Some(
        column()
            .gap(px(8.))
            .px(px(14.))
            .pt(px(8.))
            .pb(px(10.))
            .border_t_1()
            .border_color(theme.border)
            .when(!hint.is_empty(), |el| el.child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(hint)))
            .child(line)
            .into_any_element(),
    )
}

#[derive(Clone, Copy)]
enum Look {
    Plain,
    Suggested,
    Destructive,
}

#[derive(Clone, Copy)]
enum Act {
    Do(&'static str),
    Confirm(&'static str),
}

/// Where it stands, as a pill (GTK's .fix-status): working in the accent, ready amber, merged or resolved green,
/// rejected red, the rest faint.
fn pill(status: &str, theme: &gpui_kit::Theme) -> AnyElement {
    let amber = crate::settings_ui::accent_hsla(Some("yellow")).unwrap_or(theme.warning);
    let (bg, fg) = match status {
        fp::WORKING => (theme.primary.opacity(0.14), crate::theme::accent_text_of(theme)),
        fp::READY => (amber.opacity(0.16), amber),
        fp::MERGED | fp::RESOLVED => (theme.success.opacity(0.14), theme.success),
        fp::REJECTED => (theme.danger.opacity(0.14), theme.danger),
        _ => (theme.foreground.opacity(0.08), theme.foreground.opacity(0.7)),
    };
    div()
        .flex_shrink_0()
        .px(px(5.))
        .rounded(px(4.))
        .text_size(px(11.))
        .bg(bg)
        .text_color(fg)
        .child(fp::status_word(status))
        .into_any_element()
}

/// What someone wrote, as Markdown, its images as links: an issue's writer doesn't get a picture fetched or a file of
/// this machine's drawn on their word.
fn said<H: FixesHost>(id: &str, text: &str, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    gpui_kit::text::TextView::markdown(SharedString::from(id.to_owned()), fp::unpictured(text), window, cx).into_any_element()
}
