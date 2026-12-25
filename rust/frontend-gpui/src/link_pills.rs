//! Pull requests' links as pills in every app's Markdown and Signal's replies (client_core::pull_links has which, and what
//! they read): their colours and room (tokens git.*), and where they stand asked of the open chat's host while they're
//! drawn.

use std::{cell::RefCell, collections::HashSet, ops::Range, rc::Rc, time::Duration};

use client_core::{
    connection::Client,
    prefs::{token_number, token_px},
    pull_links::{self, Wanted},
};
use gpui::{App, px};
use gpui_kit::{
    ActiveTheme as _,
    text::{Pill, PillRoom},
};

/// The open chat's host and its folder there: whose repository a bare #12 is in, and who's asked where one stands.
type Place = (String, String);

thread_local! {
    static PLACE: RefCell<Option<Place>> = const { RefCell::new(None) };
    static ASKS: RefCell<Option<futures::channel::mpsc::UnboundedSender<(Place, Wanted)>>> = const { RefCell::new(None) };
    static WAITING: RefCell<HashSet<(Place, Wanted)>> = RefCell::default();
}

/// Where the open chat is (None: no chat, or its folder isn't known), as its window's drawn.
pub fn set_place(place: Option<Place>) {
    PLACE.with_borrow_mut(|p| *p = place);
}

/// Links to pull requests drawn as pills from now on. reach: a host's connection, and the runtime it's used on.
pub fn install(reach: impl Fn(&str, &App) -> Option<(Client, tokio::runtime::Handle)> + 'static, cx: &mut App) {
    use futures::StreamExt as _;
    gpui_kit::text::set_link_pills(link);
    if ASKS.with_borrow(Option::is_some) {
        return;
    }
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    ASKS.with_borrow_mut(|a| *a = Some(tx));
    let reach = Rc::new(reach);
    cx.spawn(async move |cx| {
        while let Some(ask) = rx.next().await {
            let reach = Rc::clone(&reach);
            cx.spawn(async move |cx| {
                let ((host, folder), wanted) = ask.clone();
                // (its host not reached yet: tried for a minute, then as it's next drawn)
                let mut reached = None;
                for _ in 0..60 {
                    reached = cx.update(|cx| reach(&host, cx));
                    if reached.is_some() {
                        break;
                    }
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
                if let Some((client, runtime)) = reached {
                    let asked = runtime.spawn(async move { pull_links::ask(wanted, &host, &client, &folder).await });
                    if asked.await.unwrap_or(false) {
                        cx.update(|cx| cx.refresh_windows());
                    }
                }
                WAITING.with_borrow_mut(|w| w.remove(&ask));
            })
            .detach();
        }
    })
    .detach();
}

/// Asked of the open chat's host, if it's not been lately.
fn want(wanted: Wanted) {
    let Some(place) = PLACE.with_borrow(Clone::clone) else { return };
    if !pull_links::stale(&wanted, &place.0, &place.1) {
        return;
    }
    let ask = (place, wanted);
    if WAITING.with_borrow_mut(|w| w.insert(ask.clone())) {
        ASKS.with_borrow(|a| a.as_ref().map(|tx| tx.unbounded_send(ask)));
    }
}

/// A link (its address, what it says, whether it was found in plain text) as its pill, if it's a pull request's.
pub fn link(url: &str, said: &str, found: bool, cx: &App) -> Option<Pill> {
    let pill = pull_links::pill(url, said, found)?;
    want(Wanted::Repo(pull_links::pull_url(url)?.0.to_owned()));
    Some(shown(pill, cx))
}

/// A name Signal found to be a pull request, as its pill.
pub fn named(name: &pull_links::Named, said: &str, cx: &App) -> Option<Pill> {
    want(Wanted::Repo(name.repo.clone()));
    name.pill(said).map(|pill| shown(pill, cx))
}

/// links with text's bare #12s that are known to be pull requests of the open chat's repository.
pub fn with_bare(text: &str, mut links: Vec<(Range<usize>, String)>) -> Vec<(Range<usize>, String)> {
    if !pull_links::may_be_bare(text) {
        return links;
    }
    let Some((host, folder)) = PLACE.with_borrow(Clone::clone) else { return links };
    want(Wanted::Own);
    if let Some(repo) = pull_links::own(&host, &folder) {
        want(Wanted::Repo(repo.clone()));
        let bare = pull_links::bare(text, &repo).into_iter().filter(|(at, _)| !links.iter().any(|(l, _)| l.start < at.end && at.start < l.end));
        let bare: Vec<_> = bare.collect();
        links.extend(bare);
        links.sort_by_key(|(at, _)| at.start);
    }
    links
}

/// Markdown out of sight as it's copied, in a chat that's there (place): its pull requests' links as what their pills
/// stand for. named: those Signal found in it, and theirs.
pub fn copied(text: &str, place: Option<Place>, named: Vec<(Range<usize>, String)>, cx: &App) -> String {
    if named.is_empty() && !pull_links::may_be_bare(text) && !text.contains("/pull/") {
        return text.to_owned();
    }
    let was = PLACE.replace(place);
    // (its files' links aren't looked for: they're copied as written)
    let web = |text: &str| client_core::links::find_web(text).into_iter().map(|f| (f.start..f.end, f.target.href())).collect();
    let copied = gpui_kit::text::copied_markdown(text, |text| with_bare(text, web(text)), named, cx);
    set_place(was);
    copied
}

fn shown(pill: pull_links::Pill, cx: &App) -> Pill {
    let theme = cx.theme();
    let state = pill.state.as_deref();
    let ink = client_core::side_panel::git::text::pr_color(state)
        .map_or(theme.link, |c| crate::theme::meant(crate::faces::hex(c), cx));
    let faint = state.is_none() || state == Some("closed");
    let room = |token: &str| px(token_px(token) as f32);
    Pill {
        edits: pill.edits,
        after: gpui::SharedString::default(),
        logo: Some("links/merge.svg".into()),
        ink,
        patch: Some(ink.opacity(token_number(if faint { "git.pill-patch-faint" } else { "git.pill-patch" }) as f32)),
        struck: state == Some("closed"),
        tip: pill.tip.into(),
        copied: pill.copied.into(),
        room: PillRoom {
            before: room("git.pill-in"),
            gap: room("git.pill-gap"),
            after: room("git.pill-out"),
            radius: room("git.chip-radius"),
        },
    }
}

/// A right-clicked link's menu item: what it goes to, copied.
pub fn copy_item(copied: client_core::links::Copied) -> gpui_kit::menu::PopupMenuItem {
    gpui_kit::menu::PopupMenuItem::new(copied.label())
        .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.text().to_owned())))
}
