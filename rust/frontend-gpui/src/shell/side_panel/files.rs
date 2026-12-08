//! The Files page (codeview.FilesPage, schema/ui/Files.panel.json): the chat's folder as a tree (closed and open folder
//! icons, no expanders; joined tree lines from each open folder to its last row; what git ignores dimmed; the system's
//! thumbnails), or one folder at a time as a gallery (its folders as buttons, then its pictures in justified rows).
//! What's read and laid out is client_core::side_panel::files'.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use client_core::{
    side_panel::files::{self as core, ChatFiles, Copy, Entry, GalleryRow, thumbs},
    state::HostItem,
};
use gpui::{
    AnyElement, ClipboardItem, Context, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    prelude::FluentBuilder, px,
};
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable, tooltip::Tooltip};

use super::{
    super::{
        Shell,
        skin::Skin,
        view::{Metrics, column, flat, icon, row},
    },
    PANEL_WIDTH,
};

/// A row's height (rows.row, its padding and the space between).
const ROW_H: f32 = 26. + 2. + 1.;
/// How far in a level is (rows.indent), and a row's line from the list's edge (rows.margin + rows.pad-h).
const INDENT: f32 = 18.;
const ROW_X: f32 = 6. + 8.;

/// What the page keeps while another is shown: each chat's place, what's been read of the folders, the thumbnails.
#[derive(Default)]
pub struct State {
    chat: Option<HostItem>,
    chats: HashMap<HostItem, ChatFiles>,
    now: ChatFiles,
    /// Each folder's entries as last read (shown while it's read again).
    listed: HashMap<String, Vec<Entry>>,
    /// The folders read since the page was last read again, and those being read now (off the main loop).
    fresh: HashSet<String>,
    listing: HashSet<String>,
    /// Folders drawn that want reading.
    wanted: Vec<String>,
    ignored: BTreeSet<String>,
    asked_ignored: HashSet<String>,
    thumbs: HashMap<(String, u32), Option<Arc<gpui::Image>>>,
    gallery_entries: Option<(String, Vec<Entry>, Vec<(Entry, f32, bool)>)>,
    reading: Option<String>,
    /// A row's menu open: its path, where it was asked for.
    menu: Option<(String, gpui::Point<gpui::Pixels>)>,
    /// "Path copied", while it shows.
    copied: Option<std::time::Instant>,
    /// The large view: its pictures and the one shown.
    lightbox: Option<(Vec<String>, usize)>,
    scened: BTreeSet<String>,
}

/// An icon's asset path: Adwaita's where it's here, else the generic file's.
fn icon_asset(name: &str) -> &'static str {
    let path = format!("adwaita/{name}.svg");
    if crate::assets::icon(&path).is_some() {
        Box::leak(path.into_boxed_str())
    } else if name.starts_with("video") {
        "adwaita/image-x-generic-symbolic.svg"
    } else {
        "adwaita/text-x-generic-symbolic.svg"
    }
}

impl State {
    /// folder's entries as last read (none if it hasn't been yet); it's wanted if it's not been read since the page
    /// was last read again (list_wanted reads it).
    fn children(&mut self, folder: &str) -> Vec<Entry> {
        if !self.fresh.contains(folder) && !self.listing.contains(folder) {
            self.wanted.push(folder.to_owned());
        }
        self.listed.get(folder).cloned().unwrap_or_default()
    }

    fn open_set(&self) -> BTreeSet<String> {
        self.now.open.iter().cloned().collect()
    }
}

/// path's thumbnail at px, if it's made: else asked for, the page drawn again once it is.
fn thumb(
    shell: &mut Shell,
    path: &str,
    px: u32,
    cx: &mut Context<Shell>,
) -> Option<Arc<gpui::Image>> {
    let key = (path.to_owned(), px);
    if let Some(hit) = shell.side.files.thumbs.get(&key) {
        return hit.clone();
    }
    shell.side.files.thumbs.insert(key.clone(), None);
    let (tx, rx) = futures::channel::oneshot::channel();
    thumbs::thumbnail(
        path,
        px,
        move |t| {
            let _ = tx.send(t);
        },
        None,
    );
    cx.spawn(async move |weak, cx| {
        if let Ok(Some(t)) = rx.await {
            let image = Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                t.png.clone(),
            ));
            let _ = weak.update(cx, |this, cx| {
                this.side.files.thumbs.insert(key, Some(image));
                cx.notify();
            });
        }
    })
    .detach();
    None
}

/// The folders drawn that want reading read off the main loop, the page drawn again as each comes.
fn list_wanted(shell: &mut Shell, cx: &mut Context<Shell>) {
    let state = &mut shell.side.files;
    for folder in std::mem::take(&mut state.wanted) {
        if !state.listing.insert(folder.clone()) {
            continue;
        }
        cx.spawn(async move |weak, cx| {
            let read = folder.clone();
            let entries = cx
                .background_executor()
                .spawn(async move { core::children(&read) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let state = &mut this.side.files;
                state.listing.remove(&folder);
                state.fresh.insert(folder.clone());
                state.listed.insert(folder, entries);
                cx.notify();
            });
        })
        .detach();
    }
}

/// The folders listed now asked about git's ignores, off the main loop.
fn mark_ignored(shell: &mut Shell, folders: Vec<String>, cx: &mut Context<Shell>) {
    let state = &mut shell.side.files;
    let mut paths = Vec::new();
    for folder in folders {
        if state.fresh.contains(&folder)
            && let Some(entries) = state.listed.get(&folder)
            && state.asked_ignored.insert(folder.clone())
        {
            paths.extend(entries.iter().map(|e| e.path.clone()));
        }
    }
    if paths.is_empty() {
        return;
    }
    cx.spawn(async move |weak, cx| {
        let hits = cx
            .background_executor()
            .spawn(async move { core::ignored(&paths) })
            .await;
        if !hits.is_empty() {
            let _ = weak.update(cx, |this, cx| {
                this.side.files.ignored.extend(hits);
                cx.notify();
            });
        }
    })
    .detach();
}

/// folder's gallery read (shapes off the main loop), the page drawn again once it is.
fn read_gallery(shell: &mut Shell, folder: &str, cx: &mut Context<Shell>) {
    if shell.side.files.reading.as_deref() == Some(folder) {
        return;
    }
    shell.side.files.reading = Some(folder.to_owned());
    let folder = folder.to_owned();
    cx.spawn(async move |weak, cx| {
        let f = folder.clone();
        let (folders, files) = cx
            .background_executor()
            .spawn(async move { core::gallery_entries(&f) })
            .await;
        let _ = weak.update(cx, |this, cx| {
            this.side.files.reading = None;
            this.side.files.gallery_entries = Some((folder, folders, files));
            cx.notify();
        });
    })
    .detach();
}

fn keep(state: &mut State) {
    if let Some(chat) = state.chat.clone() {
        state.chats.insert(chat, state.now.clone());
    }
}

fn show_gallery(shell: &mut Shell, on: bool, folder: Option<String>, save: bool) {
    let state = &mut shell.side.files;
    if save {
        // Free-form user preferences stored in settings.json.
        core::set_setting(core::GALLERY_KEY, serde_json::Value::Bool(on));
    }
    state.now.gallery = if on {
        folder.or_else(|| state.now.root.clone())
    } else {
        None
    };
    keep(state);
}

fn reveal(state: &mut State, path: &str) {
    state.now.gallery = None;
    let roots: Vec<&str> = state.now.root.as_deref().into_iter().collect();
    let root = core::root_for(path, &roots);
    if state.now.root.as_deref() != Some(root.as_str()) {
        state.now.root = Some(root.clone());
        state.now.open.clear();
    }
    for folder in core::reveal(&root, path) {
        if !state.now.open.contains(&folder) {
            state.now.open.push(folder);
        }
    }
    state.now.selected = Some(path.to_owned());
    keep(state);
}

/// A file clicked: a picture large with its folder's others; anything else in its app (no Code page here yet).
pub(super) fn open_file(shell: &mut Shell, path: &str) {
    if core::is_picture(path) {
        shell.side.files.lightbox = Some(core::pictures_beside(path));
    } else {
        core::launch(path, false);
    }
}

pub fn render(
    shell: &mut Shell,
    _skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let home = std::env::var("HOME").ok();
    // (the chat before's place kept, this one's shown as it was left, or its folder the first time)
    let item = shell.view.selected_chat.clone();
    if shell.side.files.chat != item || shell.side.files.now.root.is_none() {
        keep(&mut shell.side.files);
        let cwd = shell
            .current()
            .and_then(|c| c.cwd.clone().flatten())
            .or_else(|| shell.cwd.clone())
            .unwrap_or_else(|| ".".into());
        let state = &mut shell.side.files;
        state.chat = item.clone();
        let mut kept = item
            .as_ref()
            .and_then(|i| state.chats.get(i).cloned())
            .unwrap_or_default();
        if kept.root.is_none() {
            kept.root = Some(core::root_for_chat(&cwd));
            if core::setting(core::GALLERY_KEY).and_then(|v| v.as_bool()) == Some(true) {
                kept.gallery = kept.root.clone();
            }
        }
        state.now = kept;
    }
    let root = shell.side.files.now.root.clone().unwrap_or_default();
    // (the scenes' asks: files-open:PATH, files-gallery, files-gallery:PATH)
    for ask in shell.side.scene.clone() {
        if !shell.side.files.scened.insert(ask.clone()) {
            continue;
        }
        if let Some(path) = ask.strip_prefix("files-open:") {
            reveal(&mut shell.side.files, &core::join(&root, path));
        } else if ask == "files-gallery" {
            show_gallery(shell, true, None, false);
        } else if let Some(path) = ask.strip_prefix("files-gallery:") {
            show_gallery(shell, true, Some(core::join(&root, path)), false);
        } else if let Some(path) = ask.strip_prefix("files-tip:") {
            shell.side.files.now.selected = Some(core::join(&root, path));
        }
    }
    let gallery = shell.side.files.now.gallery.clone();
    let (title, where_) = core::header(gallery.as_deref().unwrap_or(&root), home.as_deref());
    let at_root = gallery
        .as_deref()
        .is_none_or(|g| g.trim_end_matches('/') == root.trim_end_matches('/'));
    let dim = theme.muted_foreground;
    let head = row()
        .gap(px(6.))
        .pl(px(10.))
        .pr(px(8.))
        .pt(px(8.))
        .pb(px(4.))
        .when(gallery.is_some(), |el| {
            el.child(
                flat("files-up")
                    .tooltip(Copy::up())
                    .disabled(at_root)
                    .child(icon("adwaita/go-up-symbolic.svg").text_color(theme.foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let state = &mut this.side.files;
                        if let (Some(g), Some(r)) =
                            (state.now.gallery.clone(), state.now.root.clone())
                            && g.trim_end_matches('/') != r.trim_end_matches('/')
                        {
                            state.now.gallery = Some(core::parent(&g));
                            keep(state);
                        }
                        cx.notify();
                    })),
            )
        })
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(
                    row().w_full().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title),
                    ),
                )
                .child(
                    div()
                        .text_size(px(metrics.caption))
                        .text_color(dim)
                        .truncate()
                        .child(where_),
                ),
        )
        .child(
            flat("files-mode")
                .tooltip(if gallery.is_some() {
                    Copy::show_tree()
                } else {
                    Copy::show_gallery()
                })
                .selected(gallery.is_some())
                .child(
                    icon(if gallery.is_some() {
                        "adwaita/view-list-symbolic.svg"
                    } else {
                        "adwaita/view-grid-symbolic.svg"
                    })
                    .text_color(theme.foreground),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let on = this.side.files.now.gallery.is_none();
                    show_gallery(this, on, None, true);
                    cx.notify();
                })),
        )
        .child(
            flat("files-refresh")
                .tooltip(Copy::read_again())
                .child(icon("adwaita/view-refresh-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(|this, _, _, cx| {
                    let state = &mut this.side.files;
                    state.fresh.clear();
                    state.ignored.clear();
                    state.asked_ignored.clear();
                    state.gallery_entries = None;
                    cx.notify();
                })),
        )
        .child(
            flat("files-manager")
                .tooltip(Copy::file_manager())
                .child(icon("adwaita/folder-open-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(|this, _, _, _| {
                    let now = &this.side.files.now;
                    if let Some(p) = now
                        .gallery
                        .clone()
                        .or(now.selected.clone())
                        .or(now.root.clone())
                    {
                        core::launch(&p, true);
                    }
                })),
        );
    let body = match gallery {
        Some(folder) => gallery_view(shell, &folder, metrics, window, cx),
        None => tree_view(shell, &root, metrics, cx),
    };
    let mut page = column().size_full().relative().child(head).child(body);
    if let Some((path, at)) = shell.side.files.menu.clone() {
        page = page.child(menu(shell, &path, at, cx));
    }
    if shell
        .side
        .files
        .copied
        .is_some_and(|t| t.elapsed().as_secs_f32() < 2.5)
    {
        page = page.child(
            div()
                .absolute()
                .bottom(px(16.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(18.))
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .child(Copy::path_copied()),
                ),
        );
    }
    page.into_any_element()
}

fn tree_view(
    shell: &mut Shell,
    root: &str,
    metrics: Metrics,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let open = shell.side.files.open_set();
    let mut listed_now = Vec::new();
    let rows = {
        let state = &mut shell.side.files;
        let mut list = |f: &str| {
            listed_now.push(f.to_owned());
            state.children(f)
        };
        core::tree_rows(root, &open, &mut list)
    };
    list_wanted(shell, cx);
    mark_ignored(shell, listed_now, cx);
    let line = theme.foreground.opacity(0.3);
    let selected = shell.side.files.now.selected.clone();
    let mut list = column().px(px(6.)).py(px(4.));
    let home = std::env::var("HOME").ok();
    for (i, r) in rows.iter().enumerate() {
        let path = r.entry.path.clone();
        let x0 = ROW_X - 6.; // (inside the row's highlight)
        let icon_x = x0 + r.depth as f32 * INDENT;
        let mid = ROW_H / 2. - 0.5;
        let mut lines: Vec<AnyElement> = Vec::new();
        let at = |j: usize| x0 + j as f32 * INDENT + core::THUMB as f32 / 2.;
        for j in 0..r.depth.saturating_sub(1) {
            if r.passing.get(j + 1).copied().unwrap_or(false) {
                lines.push(
                    div()
                        .absolute()
                        .left(px(at(j)))
                        .top_0()
                        .h(px(ROW_H))
                        .w(px(1.))
                        .bg(line)
                        .into_any_element(),
                );
            }
        }
        if r.depth > 0 {
            let x = at(r.depth - 1);
            let down = if r.last { mid } else { ROW_H };
            lines.push(
                div()
                    .absolute()
                    .left(px(x))
                    .top_0()
                    .h(px(down + 1.))
                    .w(px(1.))
                    .bg(line)
                    .into_any_element(),
            );
            lines.push(
                div()
                    .absolute()
                    .left(px(x + 1.))
                    .top(px(mid))
                    .w(px((icon_x - 4. - x - 1.).max(0.)))
                    .h(px(1.))
                    .bg(line)
                    .into_any_element(),
            );
        }
        if r.open && r.has_open_children {
            let top = mid + core::THUMB as f32 / 2. + 1.;
            lines.push(
                div()
                    .absolute()
                    .left(px(at(r.depth)))
                    .top(px(top))
                    .h(px(ROW_H - top))
                    .w(px(1.))
                    .bg(line)
                    .into_any_element(),
            );
        }
        let name = r.entry.name.clone();
        let face: AnyElement = if r.entry.is_dir {
            icon(icon_asset(core::folder_icon(r.open)))
                .text_color(theme.foreground)
                .into_any_element()
        } else if thumbs::wanted(&path)
            && let Some(image) = thumb(shell, &path, core::THUMB * 2, cx)
        {
            img(image)
                .size(px(core::THUMB as f32))
                .rounded(px(3.))
                .into_any_element()
        } else {
            icon(icon_asset(core::file_icon(&name)))
                .text_color(theme.foreground)
                .into_any_element()
        };
        let dimmed = shell.side.files.ignored.contains(&path);
        let picked = selected.as_deref() == Some(path.as_str());
        let tip = client_core::desktop::pretty_path(&path, home.as_deref());
        let big = (!r.entry.is_dir && thumbs::wanted(&path))
            .then(|| thumb(shell, &path, core::PREVIEW, cx))
            .flatten();
        let (p1, p2, is_dir) = (path.clone(), path.clone(), r.entry.is_dir);
        list = list.child(
            div()
                .id(SharedString::from(format!("file:{i}:{path}")))
                .relative()
                .h(px(ROW_H - 1.))
                .mt(px(1.))
                .rounded(px(6.))
                .when(picked, |el| el.bg(theme.foreground.opacity(0.08)))
                .hover(|el| el.bg(theme.foreground.opacity(0.05)))
                .opacity(if dimmed { 0.55 } else { 1. })
                .children(lines)
                .child(
                    row()
                        .h_full()
                        .pl(px(icon_x))
                        .pr(px(8.))
                        .gap(px(6.))
                        .child(
                            div()
                                .w(px(core::THUMB as f32))
                                .flex()
                                .justify_center()
                                .child(face),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(name)),
                )
                .tooltip(move |window, cx| {
                    let tip = tip.clone();
                    let big = big.clone();
                    Tooltip::element(move |_, _| {
                        column()
                            .gap(px(6.))
                            .when_some(big.clone(), |el, image| {
                                el.child(
                                    img(image)
                                        .max_w(px(core::PREVIEW as f32))
                                        .max_h(px(core::PREVIEW as f32)),
                                )
                            })
                            .child(tip.clone())
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let state = &mut this.side.files;
                    state.menu = None;
                    state.now.selected = Some(p1.clone());
                    if is_dir {
                        if let Some(i) = state.now.open.iter().position(|o| *o == p1) {
                            state.now.open.remove(i);
                        } else {
                            state.now.open.push(p1.clone());
                        }
                        keep(state);
                    } else {
                        keep(state);
                        open_file(this, &p1);
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        this.side.files.menu = Some((p2.clone(), e.position));
                        cx.notify();
                    }),
                ),
        );
    }
    let _ = metrics;
    div()
        .id("files-tree")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(list)
        .into_any_element()
}

fn gallery_view(
    shell: &mut Shell,
    folder: &str,
    metrics: Metrics,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let read = shell
        .side
        .files
        .gallery_entries
        .as_ref()
        .filter(|(f, _, _)| f == folder)
        .map(|(_, d, f)| (d.clone(), f.clone()));
    let Some((folders, files)) = read else {
        read_gallery(shell, folder, cx);
        return div().flex_1().into_any_element();
    };
    let width = shell.side.frame.width.unwrap_or(PANEL_WIDTH) - 16. - 16. - 16.;
    let mut grid = column().gap(px(core::GAP)).px(px(8.)).py(px(6.));
    if folders.is_empty() && files.is_empty() {
        grid = grid.child(
            div()
                .py(px(24.))
                .flex()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(Copy::empty_folder()),
        );
    }
    for (r, line) in core::justify(&folders, &files, width.max(120.))
        .into_iter()
        .enumerate()
    {
        match line {
            GalleryRow::Folders(folders) => {
                let mut flow = div().flex().flex_wrap().gap(px(core::GAP));
                for (i, e) in folders.into_iter().enumerate() {
                    let path = e.path.clone();
                    flow = flow.child(
                        gpui_component::button::Button::new(SharedString::from(format!(
                            "gfolder:{i}"
                        )))
                        .outline()
                        .small()
                        .tooltip(e.name.clone())
                        .child(
                            row()
                                .gap(px(6.))
                                .child(
                                    icon("adwaita/folder-symbolic.svg")
                                        .text_color(theme.foreground),
                                )
                                .child(core::short_name(&e.name, 18)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.side.files.now.gallery = Some(path.clone());
                            keep(&mut this.side.files);
                            cx.notify();
                        })),
                    );
                }
                grid = grid.child(flow);
            }
            GalleryRow::Tiles(tiles) => {
                let mut line = row().gap(px(core::GAP)).items_start();
                for (i, tile) in tiles.into_iter().enumerate() {
                    let path = tile.entry.path.clone();
                    let px_want = (tile.width.max(tile.height) * 2.) as u32;
                    let picture = tile
                        .thumbnailed
                        .then(|| thumb(shell, &path, px_want, cx))
                        .flatten();
                    let file_icon = icon(icon_asset(core::file_icon(&tile.entry.name)))
                        .size(px(32.))
                        .text_color(theme.muted_foreground);
                    let face: AnyElement = match picture {
                        Some(image) => img(image)
                            .w(px(tile.width))
                            .h(px(tile.height))
                            .object_fit(gpui::ObjectFit::Cover)
                            .rounded(px(6.))
                            .into_any_element(),
                        None if tile.thumbnailed => file_icon.into_any_element(),
                        None => column()
                            .items_center()
                            .gap(px(4.))
                            .child(file_icon)
                            .child(
                                div()
                                    .text_size(px(metrics.caption))
                                    .max_w(px(tile.width - 8.))
                                    .truncate()
                                    .child(tile.entry.name.clone()),
                            )
                            .into_any_element(),
                    };
                    let name = tile.entry.name.clone();
                    line = line.child(
                        div()
                            .id(SharedString::from(format!("tile:{r}:{i}")))
                            .w(px(tile.width))
                            .h(px(tile.height))
                            .rounded(px(6.))
                            .bg(theme.foreground.opacity(0.06))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .cursor_pointer()
                            .child(face)
                            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                open_file(this, &path);
                                cx.notify();
                            })),
                    );
                }
                grid = grid.child(line);
            }
        }
    }
    div()
        .id("files-gallery")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(grid)
        .into_any_element()
}

/// A row's menu (FilesPage.menu): Show as a gallery (a folder's), Copy Path, Open in your file manager.
fn menu(
    shell: &mut Shell,
    path: &str,
    at: gpui::Point<gpui::Pixels>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let is_dir = std::path::Path::new(path).is_dir();
    let mut items: Vec<(String, u8)> = Vec::new();
    if is_dir {
        items.push((Copy::show_gallery(), 0));
    }
    items.push((Copy::copy_path(), 1));
    items.push((Copy::file_manager(), 2));
    let _ = shell;
    let mut column_ = column().p(px(4.));
    for (label, what) in items {
        let p = path.to_owned();
        column_ = column_.child(
            flat(SharedString::from(format!("files-menu:{what}")))
                .label(label)
                .w_full()
                .justify_start()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.side.files.menu = None;
                    match what {
                        0 => show_gallery(this, true, Some(p.clone()), true),
                        1 => {
                            cx.write_to_clipboard(ClipboardItem::new_string(p.clone()));
                            this.side.files.copied = Some(std::time::Instant::now());
                            let weak = cx.entity().downgrade();
                            cx.spawn(async move |_, cx| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(2600))
                                    .await;
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            })
                            .detach();
                        }
                        _ => core::launch(&p, true),
                    }
                    cx.notify();
                })),
        );
    }
    gpui::deferred(
        gpui::anchored().position(at).child(
            div()
                .id("files-menu")
                .occlude()
                .min_w(px(180.))
                .rounded(px(8.))
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .shadow_md()
                .child(column_)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.side.files.menu = None;
                    cx.notify();
                })),
        ),
    )
    .into_any_element()
}

/// The large view (Lightbox.open_files), over the whole window: one picture as big as it lets it be, ‹ › to go
/// through the folder's others, a click outside to close.
pub fn lightbox(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let (paths, at) = shell.side.files.lightbox.clone()?;
    let theme = cx.theme().clone();
    let path = paths.get(at)?.clone();
    let size = window.viewport_size();
    let n = paths.len();
    let step = move |d: i64| {
        move |this: &mut Shell, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Shell>| {
            if let Some((paths, at)) = this.side.files.lightbox.as_mut() {
                let n = paths.len() as i64;
                *at = ((*at as i64 + d).rem_euclid(n.max(1))) as usize;
            }
            cx.notify();
        }
    };
    Some(
        div()
            .id("lightbox")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(gpui::black().opacity(0.82))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.side.files.lightbox = None;
                cx.notify();
            }))
            .child(
                img(std::path::PathBuf::from(&path))
                    .max_w(size.width * 0.86)
                    .max_h(size.height * 0.8)
                    .object_fit(gpui::ObjectFit::Contain),
            )
            .child(
                div()
                    .text_color(gpui::white().opacity(0.75))
                    .text_size(px(12.5))
                    .child(format!("{} · {}/{}", core::base(&path), at + 1, n)),
            )
            .when(n > 1, |el| {
                el.child(
                    div().absolute().left(px(16.)).top(size.height / 2.).child(
                        flat("lightbox-prev")
                            .child(
                                icon("adwaita/go-previous-symbolic.svg").text_color(gpui::white()),
                            )
                            .on_click(cx.listener(step(-1))),
                    ),
                )
                .child(
                    div().absolute().right(px(16.)).top(size.height / 2.).child(
                        flat("lightbox-next")
                            .child(icon("adwaita/go-next-symbolic.svg").text_color(gpui::white()))
                            .on_click(cx.listener(step(1))),
                    ),
                )
            })
            .into_any_element(),
    )
    .map(|el: AnyElement| {
        let _ = theme;
        el
    })
}
