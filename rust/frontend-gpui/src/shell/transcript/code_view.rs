//! A file read as code in a tab beside the chat, in GPUI (CodeView.page; codeview.CodePage, CodeView, FindInText), as
//! GTK's code_view.rs draws it: the bar on the frame's grey (its folder, find, wrap, Download for a host's, Show in
//! Files, Open in your editor), Python's crumbs and class card, a note for a version or a host's file, the find bar,
//! then the code highlighted with line numbers, the wanted line marked and its class shaded. Each line's text is
//! selectable as a paragraph is (SelText). What it shows is client-core's code_view.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

use client_core::{
    code_view::{self, Fetched, Find, Page, Read, Remote},
    copy::say,
    shortcuts::{Shortcut, Zoom},
    tabs::CHAT,
    transcript::highlight::Tok,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, HighlightStyle, Hsla, InteractiveElement, IntoElement,
    ListAlignment, ListHorizontalSizingBehavior, ListState, ParentElement, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, list, prelude::FluentBuilder, px, svg,
    uniform_list,
};
use gpui_component::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

use super::{Ctx, SelText, code_highlights};

/// One code tab: its page, its lines' places, their colours once they're read, its find and scroll.
struct Code {
    page: Page,
    /// Each line's bytes in the text.
    lines: Rc<Vec<Range<usize>>>,
    /// Each line's tokens (line-relative), once coloured.
    spans: Rc<Vec<Vec<(Range<usize>, Tok)>>>,
    find: Find,
    input: Option<Entity<InputState>>,
    folded: bool,
    scroll: UniformListScrollHandle,
    /// The wrapped lines' list (wrap on).
    wrapped: ListState,
    generation: u64,
}

thread_local! {
    static CODES: RefCell<HashMap<String, Code>> = RefCell::new(HashMap::new());
    /// Every code tab's text size ("code_zoom"), and long lines wrapped ("code_wrap").
    static ZOOM: RefCell<Option<Zoom>> = const { RefCell::new(None) };
    static WRAP: RefCell<Option<bool>> = const { RefCell::new(None) };
    static GENERATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn icon_path(name: &str) -> SharedString {
    if name.starts_with("baude-") { format!("baude/{name}.svg").into() } else { format!("adwaita/{name}.svg").into() }
}

fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for l in text.split('\n') {
        out.push(at..at + l.len());
        at += l.len() + 1;
    }
    out
}

/// The marked line's and the class's backgrounds (CodeView.restyle).
fn marks(dark: bool) -> (Hsla, Hsla) {
    let c = |r: f32, g: f32, b: f32, a: f32| Hsla::from(gpui::Rgba { r: r / 255., g: g / 255., b: b / 255., a });
    if dark { (c(255., 214., 102., 0.20), c(120., 160., 255., 0.08)) } else { (c(255., 200., 0., 0.22), c(53., 132., 228., 0.06)) }
}

/// A match's colour and the current one's (the tokens' found.*).
fn tints(dark: bool) -> (Hsla, Hsla) {
    let theme = baude_theme::Theme::from_files("Default", None, None).ok();
    let mode = if dark { baude_theme::Mode::Dark } else { baude_theme::Mode::Light };
    let get = |name: &str| {
        theme.as_ref().and_then(|t| t.color(mode, &format!("found.{name}"))).map_or(gpui::hsla(0.13, 1., 0.5, 0.35), |c| {
            let [r, g, b, a] = c.0;
            Hsla::from(gpui::Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a: a as f32 / 255. })
        })
    };
    (get("match"), get("current"))
}

pub(crate) fn is_code(key: &str) -> bool {
    CODES.with_borrow(|c| c.contains_key(key))
}

/// Its tab closed: its page let go.
pub(crate) fn closed(key: &str) {
    CODES.with_borrow_mut(|c| c.remove(key));
}

impl super::super::Shell {
    fn code_zoom(&self) -> f32 {
        ZOOM.with_borrow_mut(|z| z.get_or_insert_with(|| Zoom::code(&self.chrome.settings())).zoom as f32)
    }

    fn code_wrap(&self) -> bool {
        WRAP.with_borrow_mut(|w| *w.get_or_insert_with(|| code_view::wrap_on(&self.chrome.settings())))
    }

    /// A file link opened as code (markdownview.open_code): this machine's read here, a host's chat's fetched from its
    /// host ("on <host>"); false if it isn't to read here (the viewer off, a folder, binary, huge): its app opens it.
    pub(crate) fn open_code(&mut self, path: &str, line: Option<u32>, cx: &mut Context<Self>) -> bool {
        if !code_view::viewer_on(&self.chrome.settings()) {
            return false;
        }
        let item = self.view.selected_chat.clone();
        let mine = item.as_ref().is_none_or(|i| self.frame.local.as_deref() == Some(i.host.as_str()));
        let root = self.current().and_then(|c| c.cwd.clone().flatten()).or(self.cwd.clone());
        let line = line.map(|l| l as usize);
        if mine {
            return match code_view::read_local(path) {
                Read::Text(text) => {
                    self.show_code(Page::new(path, text, line, None, None, root.as_deref(), self.home.as_deref()), cx);
                    true
                }
                Read::Elsewhere => false,
            };
        }
        let Some(item) = item else { return false };
        let Some(client) = self.network.client(&item.host) else { return false };
        let (host_name, home) = self.network.read(|app| {
            let r = app.hosts.remotes.get(&item.host);
            (r.and_then(|r| r.label().map(str::to_owned)).unwrap_or_default(), r.and_then(|r| r.info.as_ref()?.home.clone()))
        });
        let remote = Remote { host: item.host.clone(), session: Some(item.id.clone()), host_name };
        let (p, r) = (path.to_owned(), remote.clone());
        let task = self.runtime.spawn(async move { code_view::fetch(&client, &p, &r).await });
        let path = path.to_owned();
        cx.spawn(async move |weak, cx| {
            let Ok(fetched) = task.await else { return };
            let _ = weak.update(cx, |this, cx| match fetched {
                Fetched::Text(text) => {
                    let note = code_view::on_host(&remote.host_name);
                    this.show_code(Page::new(&path, text, line, Some(note), Some(remote), root.as_deref(), home.as_deref()), cx);
                }
                Fetched::Download { first, size } => this.save_remote(path, remote, first, size, cx),
                Fetched::Unreadable(said) => {
                    this.chrome.toast(said, None, 4);
                    cx.notify();
                }
            });
        })
        .detach();
        true
    }

    /// A page shown in its tab (show_code): opened, or its open tab shown at the new line; coloured off the main
    /// thread.
    fn show_code(&mut self, page: Page, cx: &mut Context<Self>) {
        let tab = page.tab();
        let key = tab.key.clone();
        let line = page.line;
        let generation = GENERATIONS.get() + 1;
        GENERATIONS.set(generation);
        let lines = Rc::new(line_ranges(&page.text));
        let count = lines.len();
        CODES.with_borrow_mut(|codes| {
            let code = codes.entry(key.clone()).or_insert_with(|| Code {
                page: page.clone(),
                lines: Rc::clone(&lines),
                spans: Rc::new(Vec::new()),
                find: Find::default(),
                input: None,
                folded: false,
                scroll: UniformListScrollHandle::new(),
                wrapped: ListState::new(count, ListAlignment::Top, px(800.)),
                generation,
            });
            code.page = page.clone();
            code.lines = lines;
            code.spans = Rc::new(Vec::new());
            code.generation = generation;
            code.wrapped.reset(count);
        });
        self.chrome.tabs.open(tab, line.map(|l| l as u32));
        self.code_go_to(&key, line);
        let text = page.clone();
        let task = self.runtime.spawn_blocking(move || {
            let lines = line_ranges(&text.text);
            let mut out: Vec<Vec<(Range<usize>, Tok)>> = vec![Vec::new(); lines.len()];
            for (r, tok) in text.spans() {
                let at = lines.partition_point(|l| l.end < r.start);
                if let Some(l) = lines.get(at) {
                    let end = r.end.min(l.end);
                    if r.start >= l.start && end > r.start {
                        out[at].push((r.start - l.start..end - l.start, tok));
                    }
                }
            }
            for l in &mut out {
                l.sort_by_key(|(r, _)| r.start);
            }
            out
        });
        cx.spawn(async move |weak, cx| {
            let Ok(spans) = task.await else { return };
            CODES.with_borrow_mut(|codes| {
                if let Some(code) = codes.get_mut(&key).filter(|c| c.generation == generation) {
                    code.spans = Rc::new(spans);
                }
            });
            let _ = weak.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// A line marked and scrolled to (CodeView.mark: about a third down; here the middle).
    fn code_go_to(&mut self, key: &str, line: Option<usize>) {
        let wrap = self.code_wrap();
        CODES.with_borrow_mut(|codes| {
            let Some(code) = codes.get_mut(key) else { return };
            if let Some(l) = line {
                code.page.go(l);
                if wrap {
                    code.wrapped.scroll_to_reveal_item(l.saturating_sub(1));
                } else {
                    code.scroll.scroll_to_item(l.saturating_sub(1), ScrollStrategy::Center);
                }
            }
        });
    }

    /// Back or forward went to a code tab's place: its line marked again.
    pub(crate) fn code_went(&mut self, key: &str, line: Option<u32>) {
        if line.is_some() {
            self.code_go_to(key, line.map(|l| l as usize));
        }
    }

    /// The code tab shown, if one is, taking a key (⌘F, Esc, the code's zoom). Whether it did.
    pub(crate) fn code_key(&mut self, shortcut: Shortcut, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = self.chrome.tabs.selected.clone();
        if key == CHAT || !is_code(&key) {
            return false;
        }
        match shortcut {
            Shortcut::Find => {
                self.code_open_find(&key, window, cx);
                true
            }
            Shortcut::Escape if CODES.with_borrow(|c| c.get(&key).is_some_and(|c| c.find.open)) => {
                CODES.with_borrow_mut(|c| {
                    if let Some(c) = c.get_mut(&key) {
                        c.find.close();
                    }
                });
                true
            }
            Shortcut::ZoomIn | Shortcut::ZoomOut | Shortcut::ZoomReset => {
                let saved = ZOOM.with_borrow_mut(|z| {
                    let z = z.get_or_insert_with(|| Zoom::code(&self.chrome.settings()));
                    z.key(shortcut).then(|| z.saved())
                });
                if let Some(saved) = saved {
                    let _ = self.chrome.save(saved);
                }
                true
            }
            _ => false,
        }
    }

    fn code_open_find(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = CODES.with_borrow(|c| c.get(key).and_then(|c| c.input.clone()));
        let input = input.unwrap_or_else(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(say("code_view.find", &[])));
            let k = key.to_owned();
            cx.subscribe_in(&input, window, move |this, input, event, _, cx| match event {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    this.code_search(&k, &q);
                    cx.notify();
                }
                InputEvent::PressEnter { secondary } => {
                    this.code_step(&k, if *secondary { -1 } else { 1 });
                    cx.notify();
                }
                _ => {}
            })
            .detach();
            CODES.with_borrow_mut(|c| {
                if let Some(c) = c.get_mut(key) {
                    c.input = Some(input.clone());
                }
            });
            input
        });
        CODES.with_borrow_mut(|c| {
            if let Some(c) = c.get_mut(key) {
                c.find.open(None);
            }
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    fn code_search(&mut self, key: &str, query: &str) {
        let wrap = self.code_wrap();
        CODES.with_borrow_mut(|c| {
            let Some(c) = c.get_mut(key) else { return };
            let top = c.page.line.map_or(0, |l| c.page.offset_of_line(l));
            let text = c.page.text.clone();
            c.find.search(&text, query, top);
            reveal(c, wrap);
        });
    }

    fn code_step(&mut self, key: &str, by: isize) {
        let wrap = self.code_wrap();
        CODES.with_borrow_mut(|c| {
            let Some(c) = c.get_mut(key) else { return };
            let text = c.page.text.clone();
            c.find.step(&text, by);
            reveal(c, wrap);
        });
    }

    /// A host's file saved here (download_remote_file): asked where, "Downloading <name>…", then "Saved <name>".
    fn save_remote(&mut self, path: String, remote: Remote, first: Vec<u8>, size: Option<u64>, cx: &mut Context<Self>) {
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        let Some(client) = self.network.client(&remote.host) else { return };
        let dir = dirs_downloads();
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        let runtime = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(dest))) = chosen.await else { return };
            let _ = weak.update(cx, |this, cx| {
                this.chrome.toast(say("file_view.downloading", &[("name", name.as_str().into())]), None, 4);
                cx.notify();
            });
            let task = runtime.spawn(async move { code_view::download(&client, &path, &remote, &dest, first, size).await });
            let said = match task.await {
                Ok(Ok(())) => say("file_view.saved", &[("name", name.as_str().into())]),
                Ok(Err(why)) => say("file_view.download_failed", &[("name", name.as_str().into()), ("why", why.into())]),
                Err(e) => say("file_view.download_failed", &[("name", name.as_str().into()), ("why", e.to_string().into())]),
            };
            let _ = weak.update(cx, |this, cx| {
                this.chrome.toast(said, None, 4);
                cx.notify();
            });
        })
        .detach();
    }

    fn code_editor(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some((path, line)) = CODES.with_borrow(|c| c.get(key).map(|c| (c.page.path.clone(), c.page.line))) else { return };
        let on_path = |name: &str| which(name);
        let cmd = code_view::editor_command(&self.chrome.settings(), &path, line, on_path);
        let launched = cmd.is_some_and(|cmd| {
            std::process::Command::new(&cmd[0])
                .args(&cmd[1..])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .is_ok()
        });
        if !launched {
            cx.open_with_system(std::path::Path::new(&path));
        }
    }

    /// The shown code tab drawn, if the tab shown is one.
    pub(crate) fn code_page(&self, ctx: &Ctx, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.chrome.tabs.selected.clone();
        if key == CHAT {
            return None;
        }
        let (page, lines, spans, find, input, folded, scroll, wrapped) = CODES.with_borrow(|c| {
            let c = c.get(&key)?;
            Some((
                c.page.clone(),
                Rc::clone(&c.lines),
                Rc::clone(&c.spans),
                c.find.clone(),
                c.input.clone(),
                c.folded,
                c.scroll.clone(),
                c.wrapped.clone(),
            ))
        })?;
        let theme = cx.theme().clone();
        let look = &ctx.look;
        let zoom = self.code_zoom();
        let wrap = self.code_wrap();
        let caption = look.mono_size.max(12.) * 0.85;
        let button = |id: &str, name: &str, tip: String, on: bool| {
            div()
                .id(SharedString::from(format!("code-{id}")))
                .p(px(5.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(on, |el| el.bg(look.fg.opacity(0.12)))
                .hover(|el| el.bg(look.fg.opacity(0.08)))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .child(svg().path(icon_path(name)).size(px(16.)).text_color(look.fg))
        };
        let remote = page.remote.is_some();
        let k = key.clone();
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(8.))
            .py(px(3.))
            .bg(look.frame)
            .border_b_1()
            .border_color(look.rule)
            .child(div().flex_1().min_w_0().overflow_hidden().text_size(px(caption)).text_color(look.dim).child(start_cut(&page.folder, 120)))
            .child(button("find", "edit-find-symbolic", say("code_view.find_tip", &[]), false).on_click(cx.listener({
                let k = k.clone();
                move |this, _, window, cx| this.code_open_find(&k, window, cx)
            })))
            .child(button("wrap", "baude-wrap-symbolic", say("code_view.wrap", &[]), wrap).on_click(cx.listener(|this, _, _, cx| {
                let on = !this.code_wrap();
                WRAP.with_borrow_mut(|w| *w = Some(on));
                let mut change = serde_json::Map::new();
                change.insert("code_wrap".into(), on.into());
                let _ = this.chrome.save(change);
                cx.notify();
            })));
        if remote {
            let (path, r) = (page.path.clone(), page.remote.clone().unwrap());
            bar = bar.child(button("download", "go-bottom-symbolic", say("file_view.download", &[]), false).on_click(cx.listener(
                move |this, _, _, cx| this.save_remote(path.clone(), r.clone(), Vec::new(), None, cx),
            )));
        } else {
            let path = page.path.clone();
            bar = bar
                .child(button("files", "folder-symbolic", say("code_view.show_in_files", &[]), false).on_click(cx.listener(
                    move |_, _, _, cx| {
                        // (the side panel's Files page isn't in this app yet: the file's folder in the file manager)
                        if let Some(dir) = std::path::Path::new(&path).parent() {
                            cx.open_with_system(dir);
                        }
                    },
                )))
                .child(button("editor", "document-edit-symbolic", say("code_view.open_in_editor", &[]), false).on_click(
                    cx.listener({
                        let k = k.clone();
                        move |this, _, _, cx| this.code_editor(&k, cx)
                    }),
                ));
        }
        let mut col = div().flex().flex_col().flex_1().min_h_0().bg(look.bg).child(bar);
        // (Python's crumbs: the file's name, then each class or def around the line, each a link)
        if !page.crumbs.is_empty() {
            let mut crumbs = div().flex().flex_row().flex_wrap().gap(px(4.)).mx(px(10.)).mt(px(6.)).text_size(px(caption)).child(page.crumb_head());
            for (i, c) in page.crumbs.iter().enumerate() {
                let line = c.line;
                let k = k.clone();
                crumbs = crumbs.child(" › ").child(
                    div()
                        .id(("crumb", i))
                        .text_color(look.link)
                        .cursor_pointer()
                        .hover(|el| el.underline())
                        .child(format!("{} {}", c.kind, c.name))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.code_go_to(&k, Some(line));
                            cx.notify();
                        })),
                );
            }
            col = col.child(crumbs);
        }
        if let Some(note) = &page.note {
            col = col.child(div().mx(px(10.)).text_size(px(caption)).text_color(look.warning).child(note.clone()));
        }
        if let (Some(class), Some((what, deco, name, bases, lines_said))) = (&page.class, page.class_heading()) {
            let k2 = k.clone();
            let heading = div()
                .id("code-class-head")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .child(svg().path(icon_path(if folded { "pan-end-symbolic" } else { "pan-down-symbolic" })).size(px(12.)).text_color(look.fg))
                .child(format!("{what}: "))
                .child(div().font_family(look.mono.clone()).child(deco))
                .child(div().font_family(look.mono.clone()).font_weight(FontWeight::BOLD).child(name))
                .child(div().font_family(look.mono.clone()).child(bases))
                .child(div().ml(px(8.)).opacity(0.6).child(lines_said))
                .on_click(cx.listener(move |_, _, _, cx| {
                    CODES.with_borrow_mut(|c| {
                        if let Some(c) = c.get_mut(&k2) {
                            c.folded = !c.folded;
                        }
                    });
                    cx.notify();
                }));
            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .mx(px(10.))
                .mt(px(4.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(look.rule)
                .child(heading);
            if !folded {
                if !class.doc.is_empty() {
                    card = card.child(div().text_size(px(caption)).max_w(px(640.)).child(class.doc.clone()));
                }
                let mut members = div().flex().flex_row().flex_wrap().gap(px(2.));
                for (i, b) in page.buttons().into_iter().enumerate() {
                    let (line, tip, k) = (b.line, b.tip.clone(), k.clone());
                    members = members.child(
                        div()
                            .id(("member", i))
                            .px(px(6.))
                            .py(px(1.))
                            .min_h(px(22.))
                            .rounded(px(6.))
                            .font_family(look.mono.clone())
                            .text_size(px(look.mono_size * 0.85))
                            .cursor_pointer()
                            .when(b.current, |el| el.bg(look.accent_bg.opacity(0.18)))
                            .hover(|el| el.bg(look.fg.opacity(0.08)))
                            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                            .child(b.name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.code_go_to(&k, Some(line));
                                cx.notify();
                            })),
                    );
                }
                card = card.child(members);
            }
            col = col.child(card);
        }
        if find.open
            && let Some(input) = input
        {
            let (k1, k2, k3) = (k.clone(), k.clone(), k.clone());
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .mt(px(6.))
                    .px(px(10.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(look.rule)
                    .child(div().flex_1().child(Input::new(&input)))
                    .child(div().w(px(72.)).text_right().text_size(px(caption)).text_color(look.dim).child(find.count()))
                    .child(button("prev", "go-up-symbolic", say("find.previous", &[]), false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.code_step(&k1, -1);
                            cx.notify();
                        },
                    )))
                    .child(button("next", "go-down-symbolic", say("find.next", &[]), false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.code_step(&k2, 1);
                            cx.notify();
                        },
                    )))
                    .child(button("close", "window-close-symbolic", say("common.close", &[]), false).on_click(cx.listener(
                        move |_, _, _, cx| {
                            CODES.with_borrow_mut(|c| {
                                if let Some(c) = c.get_mut(&k3) {
                                    c.find.close();
                                }
                            });
                            cx.notify();
                        },
                    ))),
            );
        }
        // (the code: a row a line, its number in the gutter, the marked line and the class's lines shaded)
        let size = look.mono_size * zoom;
        let digits = lines.len().max(1).to_string().len();
        let gutter = size * 0.62 * (digits + 2) as f32;
        let (line_bg, range_bg) = marks(look.dark);
        let (match_bg, current_bg) = tints(look.dark);
        let marked = page.line;
        let shade = page.shade();
        let text: SharedString = page.text.clone().into();
        let current = find.current_match();
        let found = Rc::new(find.matches.clone());
        let ctx = ctx.clone();
        let dim = look.dim;
        let fg = look.fg;
        let mono = look.mono.clone();
        let row = move |ix: usize| -> AnyElement {
            let r = lines[ix].clone();
            let n = ix + 1;
            let line_text = text[r.clone()].to_owned();
            let mut hl = spans.get(ix).map(|s| code_highlights(&line_text, s, ctx.look.dark)).unwrap_or_default();
            // (finds over the tokens: every match, the current one more)
            let a = found.partition_point(|m| m.end <= r.start);
            for m in found[a..].iter().take_while(|m| m.start < r.end) {
                let (s, e) = (m.start.max(r.start) - r.start, m.end.min(r.end) - r.start);
                if s < e && line_text.is_char_boundary(s) && line_text.is_char_boundary(e) {
                    let bg = if Some(*m) == current { current_bg } else { match_bg };
                    hl.push((s..e, HighlightStyle { background_color: Some(bg), ..Default::default() }));
                }
            }
            let hl = merge(hl);
            let bg = if marked == Some(n) {
                Some(line_bg)
            } else if shade.is_some_and(|(a, z)| (a..=z).contains(&n)) && !line_text.trim().is_empty() {
                // (the class's lines shaded, its blank ones between its members left clear, as GTK's tag draws it)
                Some(range_bg)
            } else {
                None
            };
            div()
                .flex()
                .flex_row()
                .w_full()
                // (on each row too: the list measures a row by itself, its height every row's)
                .text_size(px(size))
                .line_height(gpui::relative(1.2))
                .when_some(bg, |el, bg| el.bg(bg))
                .child(
                    div()
                        .w(px(gutter))
                        .flex_shrink_0()
                        .pr(px(8.))
                        .text_right()
                        .text_color(if marked == Some(n) { fg } else { dim.opacity(0.45) })
                        .when(marked == Some(n), |el| el.font_weight(FontWeight::BOLD))
                        .child(n.to_string()),
                )
                .child(
                    div()
                        .pl(px(10.))
                        .pr(px(10.))
                        .when(wrap, |el| el.flex_1().min_w_0())
                        .when(!wrap, |el| el.whitespace_nowrap())
                        .child(
                            SelText::new(
                                SharedString::from(format!("code/{n}")),
                                line_text,
                                hl,
                                Vec::new(),
                                Vec::new(),
                                // (each line a row of its own, after any chat's, copied a line apart)
                                &Ctx { row: super::CODE_ROWS + n, ..ctx.clone() },
                            )
                            .joint(client_core::transcript::selection::Joint::Diff { block: usize::MAX }),
                        ),
                )
                .into_any_element()
        };
        let body: AnyElement = if wrap {
            let row = Rc::new(row);
            list(wrapped, move |ix, _, _| row(ix)).flex_1().min_h_0().w_full().into_any_element()
        } else {
            let count = page.line_count();
            let row = Rc::new(row);
            uniform_list("code-lines", count, move |range, _, _| range.map(|ix| row(ix)).collect::<Vec<_>>())
                .track_scroll(scroll)
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .flex_1()
                .min_h_0()
                .w_full()
                .into_any_element()
        };
        col = col.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .mt(px(6.))
                .pt(px(6.))
                .font_family(mono)
                .text_size(px(size))
                // (lines as close as the code view's text view sets them: not GPUI's roomier default)
                .line_height(gpui::relative(1.2))
                .child(body),
        );
        let _ = theme;
        Some(col.into_any_element())
    }
}

/// The find's current match brought into view.
fn reveal(c: &mut Code, wrap: bool) {
    if let Some(m) = c.find.current_match() {
        let line = c.page.line_of(m.start).saturating_sub(1);
        if wrap {
            c.wrapped.scroll_to_reveal_item(line);
        } else {
            c.scroll.scroll_to_item(line, ScrollStrategy::Center);
        }
    }
}

/// Highlights sorted and made not to overlap (StyledText wants them so): a find's background split in over the tokens'.
fn merge(mut hl: Vec<(Range<usize>, HighlightStyle)>) -> Vec<(Range<usize>, HighlightStyle)> {
    if hl.is_empty() {
        return hl;
    }
    let mut cuts: Vec<usize> = hl.iter().flat_map(|(r, _)| [r.start, r.end]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    hl.sort_by_key(|(r, _)| r.start);
    for w in cuts.windows(2) {
        let (a, z) = (w[0], w[1]);
        let mut style: Option<HighlightStyle> = None;
        for (r, s) in &hl {
            if r.start <= a && z <= r.end {
                style = Some(match style {
                    None => *s,
                    Some(t) => t.highlight(*s),
                });
            }
        }
        if let Some(s) = style {
            out.push((a..z, s));
        }
    }
    out
}

/// A long folder cut at its start, so the nearest folder stays (ellipsized at its start).
fn start_cut(text: &str, most: usize) -> String {
    let n = text.chars().count();
    if n <= most {
        return text.to_owned();
    }
    format!("…{}", text.chars().skip(n - most + 1).collect::<String>())
}

fn which(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join(name).is_file()))
}

fn dirs_downloads() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let d = home.join("Downloads");
    if d.is_dir() { d } else { home }
}
