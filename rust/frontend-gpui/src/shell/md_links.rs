//! What GPUI's Markdown draws with that the app decides (client-core's choices, as GTK's): code blocks coloured as
//! their language (side_panel::code::spans), paths and addresses in replies linked (links::find, against the open
//! chat's folder when it's on this machine; else only web addresses), a file's link opened at its line in the
//! person's editor (links::editor_command), else in its own app. An HTML page (BaudeInternal#695,
//! client_core::html_links): this machine's opened in the person's browser; on a chat on another host, its HTML pages
//! linked too, served here through its host and opened in Emission. A file link right-clicked: Copy Path, Open in Your
//! Browser, Open in Internal Browser (GTK's html_links). A folder opens on the Files page; a picture, a video, a sound or
//! a PDF in the large view; a host's files are linked once it says they're there, and brought here to be opened.

use super::lightbox::LargeView as _;
use super::linked_media::InView as _;
use std::{cell::RefCell, path::PathBuf};

use client_core::copy::say;
use gpui::{App, Window};

/// What paths in replies are linked against: the open chat's folder on this machine; or, a chat on another host, that
/// host and chat (its folder and that host's home, if known).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(super) enum Base {
    Here(PathBuf),
    Remote { host: String, session: String, folder: Option<PathBuf>, home: Option<PathBuf> },
}

thread_local! {
    /// The open chat's: None, a chat with nothing to link against (only web addresses linked).
    static BASE: RefCell<Option<Base>> = const { RefCell::new(None) };
}

/// What paths are linked against (the open chat's).
pub(super) fn set_base(base: Option<Base>) {
    BASE.with_borrow_mut(|b| *b = base);
}

pub(super) fn base() -> Option<Base> {
    BASE.with_borrow(Clone::clone)
}

/// A file a link names: on this machine (at a line), or on a host (with the chat whose transcript links it).
#[derive(Clone, Debug)]
pub(super) enum Linked {
    Here { path: PathBuf, line: Option<u32> },
    Remote { host: String, session: String, path: PathBuf },
}

impl Linked {
    /// The file url names, if it's one: a link find made, or a Markdown link to a file against the open chat's.
    pub(super) fn of(url: &str) -> Option<Self> {
        if let Some((host, session, path)) = client_core::html_links::parse_remote_href(url) {
            return Some(Self::Remote { host, session, path });
        }
        if MADE.with_borrow(|m| m.contains(url)) {
            return client_core::links::parse_href(url).map(|(path, line)| Self::Here { path, line });
        }
        if url.starts_with("baude-file:") || (url.contains("://") && !url.starts_with("file://")) {
            return None;
        }
        match BASE.with_borrow(Clone::clone)? {
            Base::Here(folder) => client_core::links::resolve_link(url, &folder).map(|(path, line)| Self::Here { path, line }),
            Base::Remote { host, session, folder, home } => client_core::links::resolve_remote_link(url, folder.as_deref())
                .or_else(|| client_core::links::resolve_on(url, folder.as_deref(), home.as_deref()))
                .map(|path| Self::Remote { host, session, path }),
        }
    }

    pub(super) fn path(&self) -> &PathBuf {
        match self {
            Self::Here { path, .. } | Self::Remote { path, .. } => path,
        }
    }
}

/// Where a page's opened: the person's browser, or Emission.
#[derive(Clone, Copy)]
pub(super) enum In {
    Yours,
    Internal,
}

/// A page opened: this machine's by its path, or in Emission as its file:// address; a host's served here through it first (its folder and below,
/// client_core::html_links::serve). Emission's opening blocks, so it's off the window's thread; why not, said.
pub(super) fn open_page(shell: &mut super::Shell, linked: Linked, how: In, cx: &mut gpui::Context<super::Shell>) {
    if let (In::Yours, Linked::Here { path, .. }) = (how, &linked) {
        return frontend_gpui::outside::open(&path.to_string_lossy(), cx);
    }
    // (the address still to be opened: the person's browser is asked by the window)
    let go = move |url: String| match how {
        In::Yours => Ok(Some(url)),
        In::Internal => client_core::html_links::open_in_emission(&url).map(|()| None),
    };
    let task = match linked.clone() {
        Linked::Here { path, .. } => {
            let url = client_core::html_links::file_url(&path);
            shell.runtime.spawn(async move { tokio::task::spawn_blocking(move || go(url)).await.unwrap_or_else(|e| Err(e.to_string())) })
        }
        Linked::Remote { host, session, path } => {
            let Some(client) = shell.network.client(&host) else {
                shell.failure = Some(not_opened(shell, &linked, &say("html_links.not_connected", &[])));
                cx.notify();
                return;
            };
            shell.runtime.spawn(async move {
                match client_core::html_links::serve(&host, client, &session, &path).await {
                    Ok(url) => tokio::task::spawn_blocking(move || go(url)).await.unwrap_or_else(|e| Err(e.to_string())),
                    Err(why) => Err(why),
                }
            })
        }
    };
    cx.spawn(async move |weak, cx| {
        let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
        let _ = weak.update(cx, |this, cx| match done {
            Ok(Some(url)) => frontend_gpui::outside::page(&url, cx),
            Ok(None) => {}
            Err(why) => {
                this.failure = Some(not_opened(this, &linked, &why));
                cx.notify();
            }
        });
    })
    .detach();
}

/// Why a page couldn't be opened: its path, its host's name, why.
fn not_opened(shell: &super::Shell, linked: &Linked, why: &str) -> String {
    let host = match linked {
        Linked::Here { .. } => shell.frame.local.clone().unwrap_or_default(),
        Linked::Remote { host, .. } => host.clone(),
    };
    let name = shell.network.read(|app| app.hosts.name_of(&host).map(str::to_owned)).unwrap_or_else(|| say("hosts.this_chats", &[]));
    say("html_links.not_opened", &[("path", linked.path().to_string_lossy().as_ref().into()), ("host", name.as_str().into()), ("why", why.into())])
}

/// The hooks given to gpui-kit's Markdown; editor: settings.json's "editor" command, read as a link's opened.
pub(super) fn install(shell: gpui::WeakEntity<super::Shell>, window: gpui::WindowId, cx: &mut App) {
    start_checks(cx);
    start_asks(cx);
    gpui_kit::text::set_plain_code_fonts(frontend_gpui::fonts::plain_without_ligatures);
    frontend_gpui::markdown_style::colour_code();
    gpui_kit::text::set_link_finder(find);
    // (pull requests' as pills, where they stand asked of the chat's host)
    frontend_gpui::link_pills::install(
        |host, cx| {
            let shell = SHELLS.with_borrow(|all| all.iter().find_map(|(_, s)| s.upgrade()))?;
            let shell = shell.read(cx);
            Some((shell.network.client(host)?, shell.runtime.handle().clone()))
        },
        cx,
    );
    // (a table's wrap button's tooltips)
    gpui_kit::text::set_table_words(
        client_core::copy::say("code_view.wrap_table", &[]),
        client_core::copy::say("code_view.unwrap_table", &[]),
    );
    // (pictures clicked: the Inbox's large among theirs, the web's fetched and shown large)
    super::inbox::install_picture_opener();
    opens_links(window, shell);
    gpui_kit::text::set_link_opener(|url, window: &mut Window, cx: &mut App| {
        let here = window.window_handle().window_id();
        shell_of(here).is_some_and(|shell| {
            pressed_chat(&shell, cx);
            open_file(&shell, url, Some(window), cx)
        })
    });
    // (a link right-clicked: a file's Copy Path, Open in Your Browser, Open in Internal Browser; a web address's the same
    // with Copy Link)
    gpui_kit::text::set_link_menu(|url, at, window: &mut Window, cx: &mut App| {
        let here = window.window_handle();
        shell_of(here.window_id()).is_some_and(|shell| {
            pressed_chat(&shell, cx);
            show_menu(&shell, Menu::of(url), at, window, cx)
        })
    });
    // (a link anywhere else: its items alone, not a passage's selected in the chat; why one didn't open toasted, as it
    // may be over a page with no chat on it)
    frontend_gpui::link_menu::install(
        |items, at, window: &mut Window, cx: &mut App| {
            if let Some(shell) = shell_of(window.window_handle().window_id()) {
                let _ = shell.update(cx, |this, cx| {
                    this.show_popup(at, None, window, cx, |menu, _, _| items.into_iter().fold(menu, gpui_kit::menu::PopupMenu::item));
                });
            }
        },
        |why, window: &mut Window, cx: &mut App| {
            if let Some(shell) = shell_of(window.window_handle().window_id()) {
                let _ = shell.update(cx, |this, cx| this.toast_with(why, None, 8, cx));
            }
        },
    );
    // (a picture a message shows from the web: where it's from over it, and its menu)
    gpui_kit::text::set_picture_line(frontend_gpui::picture_links::over);
    gpui_kit::text::set_picture_menu(|url, at, window: &mut Window, cx: &mut App| {
        shell_of(window.window_handle().window_id()).is_some_and(|shell| {
            pressed_chat(&shell, cx);
            picture_menu(&shell, url, at, window, cx)
        })
    });
}

/// The right-click menu of a picture a message shows (its source): the web's, or an Inbox ask's own.
pub(super) fn picture_menu(shell: &gpui::WeakEntity<super::Shell>, url: &str, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) -> bool {
    let (viewed, failed, to) = (shell.clone(), shell.clone(), url.to_owned());
    let view: Option<frontend_gpui::picture_links::View> = client_core::links::web_image_ok(url).then(|| {
        std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = viewed.update(cx, |this, cx| this.open_web_picture(to.clone(), window, cx));
        }) as _
    });
    let copied = shell.clone();
    let items = frontend_gpui::picture_links::menu(
        url,
        view,
        move |_, cx| drop(copied.update(cx, |this, cx| this.toast(say("images.copied", &[]), cx))),
        move |why, _, cx| {
            let _ = failed.update(cx, |this, cx| {
                this.failure = Some(why);
                cx.notify();
            });
        },
    );
    !items.is_empty()
        && shell
            .update(cx, |this, cx| {
                this.show_popup(at, None, window, cx, |menu, _, _| items.into_iter().fold(menu, gpui_kit::menu::PopupMenu::item));
            })
            .is_ok()
}

/// A link's right-click menu: a file's, or any other's (link_menu's items: a web address's opened in either browser).
#[derive(Clone, Debug)]
pub(super) enum Menu {
    File(Linked),
    Copy(client_core::links::Copied),
}

impl Menu {
    pub(super) fn of(url: &str) -> Self {
        Linked::of(url).map_or_else(|| Self::Copy(client_core::links::Copied::Link(url.to_owned())), Self::File)
    }
}

pub(super) fn show_menu(shell: &gpui::WeakEntity<super::Shell>, menu: Menu, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) -> bool {
    shell.update(cx, |this, cx| this.link_menu(menu, at, window, cx)).is_ok()
}

/// A name of Signal's in a reply right-clicked (signal_ui): what it copies.
pub(super) fn name_menu(shell: &gpui::WeakEntity<super::Shell>, copied: client_core::links::Copied, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
    pressed_chat(shell, cx);
    show_menu(shell, Menu::Copy(copied), at, window, cx);
}

/// A window whose links open through shell, over it: each Baude window's its own (⌘N's too), a frame's the one it's of.
pub(super) fn opens_links(window: gpui::WindowId, shell: gpui::WeakEntity<super::Shell>) {
    SHELLS.with_borrow_mut(|all| {
        all.retain(|(w, s)| *w != window && s.upgrade().is_some());
        all.push((window, shell));
    });
}

/// A frame's window closed.
pub(super) fn window_gone(window: gpui::WindowId) {
    SHELLS.with_borrow_mut(|all| all.retain(|(w, _)| *w != window));
}

/// What a link's path is against: the chat it was pressed in (the active one, by that press), not the last drawn.
fn pressed_chat(shell: &gpui::WeakEntity<super::Shell>, cx: &App) {
    if let Some(shell) = shell.upgrade() {
        set_base(shell.read(cx).link_base());
    }
}

thread_local! {
    /// Every window's shell, by its window.
    static SHELLS: RefCell<Vec<(gpui::WindowId, gpui::WeakEntity<super::Shell>)>> = RefCell::default();
}


/// Paths and addresses in text, as links: (byte range, address).
/// Kept per text and folder: Markdown's drawn every frame, and finding paths looks at the disk for each candidate.
type Found = Vec<(std::ops::Range<usize>, String)>;
type Key = (Option<Base>, String);
type Job = (Key, Vec<client_core::links::Found>);
thread_local! {
    static FOUND: RefCell<Cache> = RefCell::default();
    static CHECKS: RefCell<Option<futures::channel::mpsc::Sender<Job>>> = const { RefCell::new(None) };
    /// A chat on another host's: its paths asked of that host.
    static ASKS: RefCell<Option<futures::channel::mpsc::Sender<Job>>> = const { RefCell::new(None) };
    static RETRY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The file links find made: the only ones opened (a reply writing its own baude-file: link opens nothing).
    static MADE: RefCell<std::collections::HashSet<String>> = RefCell::default();
}

/// How much text's links are kept for. A reply being written is found in again at each word, all of it so far: by a
/// count of texts alone, one long reply kept hundreds of copies of itself.
const FOUND_BYTES: usize = 1024 * 1024;

/// What find found, by text and folder, those drawn longest ago let go of first (they're found again as they're drawn).
#[derive(Default)]
struct Cache {
    /// (the links, and when they were last asked for)
    found: std::collections::HashMap<Key, (Found, u64)>,
    asks: u64,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Found> {
        self.asks += 1;
        let (found, asked) = self.found.get_mut(key)?;
        *asked = self.asks;
        Some(found.clone())
    }

    fn forget(&mut self, key: &Key) {
        if self.found.remove(key).is_some() {
            self.bytes -= key.1.len();
        }
    }

    fn keep(&mut self, key: Key, found: Found) {
        self.asks += 1;
        self.bytes += key.1.len();
        if self.found.insert(key.clone(), (found, self.asks)).is_some() {
            self.bytes -= key.1.len();
        }
        if self.bytes > FOUND_BYTES {
            // (down to half: not one let go of at every word)
            let mut oldest: Vec<(u64, Key)> = self.found.iter().map(|(k, (_, asked))| (*asked, k.clone())).collect();
            oldest.sort_unstable_by_key(|(asked, _)| *asked);
            oldest.pop();
            for (_, key) in oldest {
                if self.bytes <= FOUND_BYTES / 2 {
                    break;
                }
                self.bytes -= key.1.len();
                self.found.remove(&key);
            }
        }
    }
}

fn address(link: &client_core::links::Found) -> (std::ops::Range<usize>, String) {
    (link.start..link.end, link.target.href())
}

/// One bounded queue for the UI thread. Cache web links immediately so repeated
/// draws share a pending check. Only publish file links for the original folder
/// and text if they are still cached when the check returns.
fn start_checks(cx: &mut App) {
    use futures::StreamExt;
    if CHECKS.with_borrow(|slot| slot.is_some()) {
        return;
    }
    let (tx, rx) = futures::channel::mpsc::channel::<Job>(256);
    CHECKS.with_borrow_mut(|slot| *slot = Some(tx));
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let mut results = rx.ready_chunks(16).map(move |batch| {
            executor.spawn(async move {
                batch.into_iter().map(|(key, links)| {
                    (key, client_core::links::verified(links).iter().map(address).collect::<Found>())
                }).collect::<Vec<_>>()
            })
        }).buffer_unordered(2);
        while let Some(batch) = results.next().await {
            let mut changed = RETRY.with(|retry| retry.replace(false));
            FOUND.with_borrow_mut(|cache| {
                for (key, links) in batch {
                    if let Some((old, _)) = cache.found.get_mut(&key) && *old != links {
                        register(&links);
                        *old = links;
                        changed = true;
                    }
                }
            });
            if changed {
                cx.update(|cx| cx.refresh_windows());
            }
        }
    }).detach();
}

/// The same for chats on other hosts: whether their paths are there asked of each, a text at a time.
fn start_asks(cx: &mut App) {
    use futures::StreamExt;
    if ASKS.with_borrow(|slot| slot.is_some()) {
        return;
    }
    let (tx, mut rx) = futures::channel::mpsc::channel::<Job>(256);
    ASKS.with_borrow_mut(|slot| *slot = Some(tx));
    cx.spawn(async move |cx| {
        while let Some((key, links)) = rx.next().await {
            // (scrolled past and let go of since, or its host gone: found again as it's next drawn)
            if !FOUND.with_borrow(|cache| cache.found.contains_key(&key)) {
                continue;
            }
            let Some(Base::Remote { host, session, .. }) = key.0.clone() else { continue };
            let paths: Vec<PathBuf> = links
                .iter()
                .filter_map(|l| if let client_core::links::Target::File { path, .. } = &l.target { Some(path.clone()) } else { None })
                .collect();
            let asked = cx.update(|cx| {
                let shell = SHELLS.with_borrow(|all| all.iter().find_map(|(_, s)| s.upgrade()))?;
                let shell = shell.read(cx);
                let client = shell.network.client(&host)?;
                let on = host.clone();
                Some(shell.runtime.spawn(async move { client_core::host_files::there(&on, &client, &paths).await }))
            });
            let there = match asked {
                Some(asked) => asked.await.unwrap_or_default(),
                None => {
                    FOUND.with_borrow_mut(|cache| cache.forget(&key));
                    continue;
                }
            };
            let found: Found = links
                .iter()
                .filter_map(|l| match &l.target {
                    client_core::links::Target::File { path, .. } => (there.contains_key(path) || client_core::html_links::is_html(path))
                        .then(|| (l.start..l.end, client_core::html_links::remote_href(&host, &session, path))),
                    client_core::links::Target::Web(_) => Some(address(l)),
                })
                .collect();
            let changed = FOUND.with_borrow_mut(|cache| {
                let (old, _) = cache.found.get_mut(&key).filter(|(old, _)| *old != found)?;
                *old = found;
                Some(())
            });
            if changed.is_some() {
                cx.update(|cx| cx.refresh_windows());
            }
        }
    })
    .detach();
}

fn register(found: &Found) {
    MADE.with_borrow_mut(|m| m.extend(found.iter().map(|(_, href)| href.clone()).filter(|h| h.starts_with("baude-file:"))));
}

/// The links in a chat's text: find's, and the bare #12s that are its repository's pull requests.
pub(super) fn find_in_chat(text: &str) -> Found {
    frontend_gpui::link_pills::with_bare(text, find(text))
}

pub(super) fn find(text: &str) -> Found {
    let base = BASE.with_borrow(Clone::clone);
    let key = (base, text.to_owned());
    if let Some(found) = FOUND.with_borrow_mut(|f| f.get(&key)) {
        return found;
    }
    let found: Found = match &key.0 {
        Some(Base::Here(base)) => {
            use client_core::links::{Target, candidates};
            let links = candidates(text, base);
            let web: Found = links.iter().filter(|l| matches!(l.target, Target::Web(_))).map(address).collect();
            if web.len() != links.len() && !CHECKS.with_borrow_mut(|slot| {
                slot.as_mut().is_some_and(|tx| tx.try_send((key.clone(), links)).is_ok())
            }) {
                // Saturated during a fling. Retry visible rows after a batch completes.
                RETRY.with(|retry| retry.set(true));
                return web;
            }
            web
        }
        // (a chat on another host: its HTML pages linked as that host's, to be served through it; its other files once
        // it's said they're there)
        Some(Base::Remote { host, session, folder, home }) => {
            let links = client_core::links::candidates_on(text, folder.as_deref(), home.as_deref());
            if links.iter().any(|l| matches!(&l.target, client_core::links::Target::File { .. })) {
                // (too many at once: these found again as they're drawn after)
                let asked = ASKS.with_borrow_mut(|slot| slot.as_mut().is_some_and(|tx| tx.try_send((key.clone(), links)).is_ok()));
                if !asked {
                    return client_core::links::find_web(text).into_iter().map(|f| (f.start..f.end, f.target.href())).collect();
                }
            }
            client_core::links::find_remote(text, folder.as_deref())
            .into_iter()
            .map(|f| {
                let href = match &f.target {
                    client_core::links::Target::File { path, .. } => client_core::html_links::remote_href(host, session, path),
                    web => web.href(),
                };
                (f.start..f.end, href)
            })
            .collect()
        }
        None => client_core::links::find_web(text).into_iter().map(|f| (f.start..f.end, f.target.href())).collect(),
    };
    FOUND.with_borrow_mut(|f| f.keep(key, found.clone()));
    register(&found);
    found
}

/// The window's own shell.
pub(super) fn shell_of(window: gpui::WindowId) -> Option<gpui::WeakEntity<super::Shell>> {
    SHELLS.with_borrow(|all| all.iter().find(|(w, _)| *w == window).map(|(_, s)| s.clone()))
}

/// A link of find's opened: a file's at its line in the person's editor (else its own app); an address in the browser.
pub(super) fn open(shell: &gpui::WeakEntity<super::Shell>, url: &str, cx: &mut App) {
    if !open_file(shell, url, None, cx) {
        cx.open_url(url);
    }
}

/// A file's link opened; false if url isn't one. Only a link find made (a path that's there, or a host's HTML page) or
/// a Markdown link to a file of the open chat's folder ([text](src/a.rs:12)) is one; a file here only opened if it's
/// there. An HTML page here opens in the person's browser; a host's, served through it, in Emission.
fn open_file(shell: &gpui::WeakEntity<super::Shell>, url: &str, window: Option<&mut Window>, cx: &mut App) -> bool {
    if client_core::feedback::is_feedback_issue(url) {
        let from = window.as_ref().map(|w| w.window_handle());
        let _ = shell.update(cx, |this, cx| {
            this.open_fixes(cx);
            frontend_gpui::fixes_ui::open_issue(this, url, cx);
            this.main_in_front(from, cx);
        });
        return true;
    }
    // (where it was clicked: opened over that window, or in the Baude window brought in front of it)
    let from = window.as_ref().map(|w| w.window_handle());
    let target = match Linked::of(url) {
        Some(Linked::Here { path, line }) => Some((path, line)),
        Some(remote @ Linked::Remote { .. }) if client_core::html_links::is_html(remote.path()) => {
            let _ = shell.update(cx, |this, cx| open_page(this, remote, In::Internal, cx));
            return true;
        }
        Some(Linked::Remote { host, session, path }) => {
            let _ = shell.update(cx, |this, cx| this.open_there((host, session), path, Vec::new(), from.unwrap_or(this.window), cx));
            return true;
        }
        // (one a reply wrote itself: not opened, nor sent on as an address)
        None => return url.starts_with("baude-file:"),
    };
    let Some((path, line)) = target.filter(|(p, _)| p.is_absolute() && p.exists()) else {
        return url.starts_with("baude-file:");
    };
    if path.is_dir() {
        let _ = shell.update(cx, |this, cx| {
            this.open_in_files(&path, true, cx);
            this.main_in_front(from, cx);
        });
        return true;
    }
    if line.is_none() && client_core::html_links::is_html(&path) {
        let linked = Linked::Here { path, line };
        let _ = shell.update(cx, |this, cx| open_page(this, linked, In::Yours, cx));
        return true;
    }
    let mut window = window;
    if line.is_none()
        && let Some(window) = window.as_deref_mut()
        && let Some(file) = super::linked_media::File::here(&path)
    {
        let _ = shell.update(cx, |this, cx| this.open_picture(&file.shown(), None, window, cx));
        return true;
    }
    let template = shell.upgrade().and_then(|s| s.read(cx).area.settings.editor.clone());
    let path_text = path.to_string_lossy().into_owned();
    // (a Markdown file, no line asked: shown rendered, its editor a click away (BaudeInternal#642))
    if line.is_none()
        && let Some(window) = window
        && frontend_gpui::markdown_file::open(&path_text, template.clone(), window, cx)
    {
        return true;
    }
    // (in a code tab beside the chat, unless code_viewer's false, or it isn't one to read
    // there (it opens in the editor then))
    let line_at = line.and_then(|l| usize::try_from(l).ok());
    let shown = shell.update(cx, |this, cx| {
        let shown = this.want_code(&path_text, line_at, cx);
        if shown { this.main_in_front(from, cx); }
        shown
    });
    if shown.unwrap_or(false) {
        return true;
    }
    frontend_gpui::markdown_file::open_in_editor(template.as_deref(), &path_text, line, cx);
    true
}

impl super::Shell {
    /// The Baude window brought in front, what was asked for in another window (from) being shown in it: Files, a code tab.
    pub(super) fn main_in_front(&self, from: Option<gpui::AnyWindowHandle>, cx: &mut gpui::Context<Self>) {
        let main = self.window;
        if from.is_some_and(|w| w != main) && !frontend_gpui::snapshot::hidden(true) {
            cx.defer(move |cx| { let _ = main.update(cx, |_, window, _| window.activate_window()); });
        }
    }

    /// A link's right-click menu: a file's, or any other's; with a passage selected, its own Copy (and
    /// Bookmark…) after the link's.
    fn link_menu_items(&self, menu: Menu, from: gpui::AnyWindowHandle, cx: &mut gpui::Context<Self>) -> Vec<gpui_kit::menu::PopupMenuItem> {
        let mut items = match menu {
            Menu::File(linked) => self.file_items(linked, from, cx),
            Menu::Copy(copied) => frontend_gpui::link_menu::items(copied),
        };
        if self.chat_sel_any(cx) {
            items.extend(self.selection_items(from, cx));
        }
        items
    }

    pub(super) fn link_menu(&mut self, menu: Menu, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let items = self.link_menu_items(menu, window.window_handle(), cx);
        self.show_popup(at, None, window, cx, |menu, _, _| items.into_iter().fold(menu, gpui_kit::menu::PopupMenu::item));
    }

    /// A file link's right-click menu (GTK's html_links popup): what it is opened (a folder in Files, or the file
    /// manager; a picture, a video, a sound or a PDF large, or in its own app; any other file as a page, in the person's
    /// browser or Emission, a host's served through it), Open in Files, Copy Path.
    fn file_items(&self, linked: Linked, from: gpui::AnyWindowHandle, cx: &mut gpui::Context<Self>) -> Vec<gpui_kit::menu::PopupMenuItem> {
        use client_core::linked_media::Kind;
        use gpui_kit::menu::PopupMenuItem;
        let shell = cx.entity();
        let item = |label: String, act: Box<dyn Fn(&mut Self, &mut gpui::Context<Self>)>| {
            let shell = shell.clone();
            PopupMenuItem::new(label).on_click(move |_, _, cx| shell.update(cx, |this, cx| act(this, cx)))
        };
        let path = linked.path().clone();
        let folder = match &linked {
            Linked::Here { path, .. } => path.is_dir(),
            Linked::Remote { host, path, .. } => client_core::host_files::known(host, path).is_some_and(|i| i.dir),
        };
        let here = matches!(linked, Linked::Here { .. });
        let mut items = Vec::new();
        if let Some(kind) = Kind::of(&path).filter(|_| !folder) {
            let word = if matches!(kind, Kind::Video | Kind::Audio) { say("linked_media.play", &[]) } else { say("common.view", &[]) };
            let (l1, l2) = (linked.clone(), linked.clone());
            items.push(item(word, Box::new(move |this, cx| {
                this.open_media(l1.clone(), false, from, cx);
            })));
            items.push(item(say("images.open_with_default_app", &[]), Box::new(move |this, cx| {
                this.open_media(l2.clone(), true, from, cx);
            })));
        } else if !folder {
            for (word, how) in [
                ("html_links.open_in_your_browser", In::Yours),
                ("html_links.open_in_internal_browser", In::Internal),
            ] {
                // (Windows opens a file by its kind, whatever it's asked with: a script would be run, not shown)
                if cfg!(windows) && here && matches!(how, In::Yours) && !client_core::html_links::is_html(&path) {
                    continue;
                }
                let linked = linked.clone();
                items.push(item(say(word, &[]), Box::new(move |this, cx| {
                    open_page(this, linked.clone(), how, cx);
                })));
            }
        }
        let p = path.clone();
        items.push(item(say("linked_media.open_in_files", &[]), Box::new(move |this, cx| {
            this.open_in_files(&p, folder, cx);
            this.main_in_front(Some(from), cx);
        })));
        if folder && here {
            items.push(item(say("linked_media.open_folder_outside", &[]), Box::new(move |this, cx| {
                frontend_gpui::outside::reveal(&path.to_string_lossy(), cx);
                cx.notify();
            })));
        }
        items.push(item(say("code_view.copy_path", &[]), Box::new(move |this, cx| {
            let line = match &linked {
                Linked::Here { line, .. } => *line,
                Linked::Remote { .. } => None,
            };
            let text = client_core::links::path_at_line(linked.path(), line);
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            cx.notify();
        })));
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_being_written_leaves_no_pile_of_itself() {
        let mut cache = Cache::default();
        let shown: Key = (None, "see https://example.com".into());
        cache.keep(shown.clone(), vec![(4..23, "https://example.com".into())]);
        let mut reply = String::new();
        for _ in 0..3000 {
            reply.push_str("another word ");
            cache.keep((None, reply.clone()), Vec::new());
            // (the row over it's drawn each frame too)
            assert!(cache.get(&shown).is_some());
            assert!(cache.get(&(None, reply.clone())).is_some());
            assert!(cache.bytes <= FOUND_BYTES);
        }
        assert_eq!(cache.bytes, cache.found.keys().map(|(_, text)| text.len()).sum::<usize>());
    }
}
