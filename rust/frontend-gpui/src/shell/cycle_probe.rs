//! The cycle-chats:ROUNDS scene, for measuring what the window keeps as it's used: every chat the left bar lists opened
//! in turn, each scrolled from its end to its top a page at a time (its pictures and older pages coming in), ROUNDS
//! times over; then held as it is till the snapshot's taken (wait:MS). Each round's end is said on stderr. What the
//! window opened with (--open inbox) is shown first, 2 s or cycle-after:SECS. The window's never shown (open_shell): its
//! frames are drawn here.

use std::time::{Duration, Instant};

use client_core::state::HostItem;
use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, Context, WeakEntity, px};

use super::Shell;

/// How long a chat's given to be read from its host, and each page of it to be drawn (its pictures decoded).
const OPENED_IN: Duration = Duration::from_secs(20);
const PAGE: Duration = Duration::from_millis(30);
/// The pages scrolled up through at most, a chat.
const PAGES: usize = 400;

/// The rounds the scene asks, if it's one.
pub fn rounds(scene: &[String]) -> Option<usize> {
    scene.iter().find_map(|s| s.strip_prefix("cycle-chats:")?.parse().ok())
}

/// How long what the window opened with is shown first.
pub fn after(scene: &[String]) -> Duration {
    Duration::from_secs(scene.iter().find_map(|s| s.strip_prefix("cycle-after:")?.parse().ok()).unwrap_or(2))
}

impl Shell {
    pub(super) fn cycle_chats(rounds: usize, after: Duration, window: AnyWindowHandle, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            // (the hosts' listings in, the launch's own chat shown)
            cx.background_executor().timer(after).await;
            eprintln!("cycle-chats: starting");
            for round in 1..=rounds {
                let Ok(chats) = weak.update(cx, |this, _| this.listed_chats()) else { return };
                let listed = chats.len();
                for chat in chats {
                    if through(&weak, window, chat, cx).await.is_none() {
                        return;
                    }
                }
                eprintln!("cycle-chats: round {round} of {rounds}, {listed} chats");
            }
        })
        .detach();
    }

    fn listed_chats(&self) -> Vec<HostItem> {
        self.frame.groups.iter().flat_map(|g| g.rows.iter()).map(|r| r.item()).collect()
    }
}

/// One chat opened and scrolled from its end to its top. None: the window's gone.
async fn through(weak: &WeakEntity<Shell>, window: AnyWindowHandle, chat: HostItem, cx: &mut AsyncApp) -> Option<()> {
    let draw = |cx: &mut AsyncApp| cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx)).ok();
    cx.update_window(window, |_, window, cx| {
        let _ = weak.update(cx, |this, cx| this.open_chat(chat.clone(), window, cx));
    })
    .ok()?;
    let since = Instant::now();
    while since.elapsed() < OPENED_IN {
        draw(cx)?;
        if weak.update(cx, |this, _| this.history_key.as_ref() == Some(&chat) && !this.shown.is_empty()).ok()? {
            break;
        }
        cx.background_executor().timer(PAGE).await;
    }
    // (at its top this many pages running: an older page asked for as it got there would have come in in front)
    let mut at_top = 0;
    for _ in 0..PAGES {
        draw(cx)?;
        cx.background_executor().timer(PAGE).await;
        let top = weak
            .update(cx, |this, cx| {
                this.list.pause_following_tail();
                let at = this.list.logical_scroll_top();
                this.list.scroll_by(-this.list.viewport_bounds().size.height);
                cx.notify();
                at.item_ix == 0 && at.offset_in_item <= px(0.5)
            })
            .ok()?;
        at_top = if top { at_top + 1 } else { 0 };
        if at_top == 5 {
            break;
        }
    }
    let blocks = weak.update(cx, |this, _| this.shown.len()).ok()?;
    eprintln!("cycle-chats: {} {blocks} blocks, {} ms", chat.id, since.elapsed().as_millis());
    draw(cx)
}
