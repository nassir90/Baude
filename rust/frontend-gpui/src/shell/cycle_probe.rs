//! The cycle-chats:ROUNDS scene, for measuring what the window keeps as it's used: every chat the left bar lists opened
//! in turn, each scrolled from its end to its top a page at a time (its pictures and older pages coming in), ROUNDS
//! times over; then held as it is till the snapshot's taken (wait:MS). Each round's end is said on stderr. What the
//! window opened with (--open inbox) is shown first, 2 s or cycle-after:SECS. The window's never shown (open_shell): its
//! frames are drawn here.
//!
//! The rest:SECS scene, after it if both are asked: nothing done for SECS, and how many frames were drawn
//! meanwhile, of those there could have been (rest_frames).

use std::time::{Duration, Instant};

use client_core::state::HostItem;
use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, Context, WeakEntity, px};

use super::Shell;

/// How long a chat's given to be read from its host, and each page of it to be drawn (its pictures decoded).
const OPENED_IN: Duration = Duration::from_secs(20);
const PAGE: Duration = Duration::from_millis(30);
/// The pages scrolled up through at most, a chat.
const PAGES: usize = 1500;

/// The rounds the scene asks, if it's one.
pub fn rounds(scene: &[String]) -> Option<usize> {
    scene.iter().find_map(|s| s.strip_prefix("cycle-chats:")?.parse().ok())
}

/// Whether the scene only measures: its window's never shown.
pub fn hidden(scene: &[String]) -> bool {
    rounds(scene).is_some() || rest(scene).is_some() || scroll_cost(scene).is_some() || super::bar_probe::step(scene).is_some() || scene.iter().any(|s| s == OTHER)
}

/// The scroll-cost:PX scene's step a frame: the chat it opened read to its start, then scrolled down and up again by PX
/// a frame, each frame drawn at once (no screen waited on, so covered or hidden it's measured the same). How long a frame
/// took is said.
pub fn scroll_cost(scene: &[String]) -> Option<f32> {
    scene.iter().find_map(|s| s.strip_prefix("scroll-cost:")?.parse().ok())
}

/// How long the rest:SECS scene watches the window, if it's one. (It draws the window itself: its snapshot isn't taken.)
pub fn rest(scene: &[String]) -> Option<Duration> {
    scene.iter().find_map(|s| s.strip_prefix("rest:")?.parse().ok()).map(Duration::from_secs)
}

/// How many times a second the rest scene looks.
const OFFERED: u32 = 20;

/// How many frames each way of the scroll-cost scene.
const FRAMES: usize = 400;

/// What another window of the cycle-windows scene is opened with.
const OTHER: &str = "cycle-window";

/// The windows the cycle-windows:N scene opens after the rounds, if it's asked.
fn windows(scene: &[String]) -> usize {
    scene.iter().find_map(|s| s.strip_prefix("cycle-windows:")?.parse().ok()).unwrap_or(0)
}

/// How long what the window opened with is shown first.
pub fn after(scene: &[String]) -> Duration {
    Duration::from_secs(scene.iter().find_map(|s| s.strip_prefix("cycle-after:")?.parse().ok()).unwrap_or(2))
}

/// The app's memory now, in MB (0 where it isn't asked).
fn footprint() -> u64 {
    #[cfg(target_os = "macos")]
    return frontend_gpui::large_blocks::footprint() >> 20;
    #[cfg(not(target_os = "macos"))]
    0
}

impl Shell {
    pub(super) fn cycle_chats(rounds: usize, scene: &[String], window: AnyWindowHandle, cx: &mut Context<Self>) {
        let (after, windows, watched) = (after(scene), windows(scene), rest(scene));
        stay_awake();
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
                let (held, bytes) = weak.read_with(cx, |this, _| this.network.read(|app| {
                    let all = app.hosts.remotes.values().flat_map(|r| r.transcripts.values()).filter(|t| t.held().is_some());
                    all.fold((0, 0), |(n, bytes), t| (n + 1, bytes + t.weight()))
                })).unwrap_or_default();
                eprintln!("cycle-chats: round {round} of {rounds}, {listed} chats, {held} held ({} MB), app {} MB", bytes >> 20, footprint());
            }
            // (cycle-windows:N: ⌘N's window opened on a chat, drawn and closed, N times; what's left of each said)
            for n in 1..=windows {
                let Ok(Some((opening, chat))) = weak.update(cx, |this, cx| {
                    let chat = this.listed_chats().into_iter().next()?;
                    let launch = super::Launch { chat: Some(chat.id.clone()), scene: vec![OTHER.into()], ..Default::default() };
                    let bounds = gpui::WindowBounds::Windowed(gpui::Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(1250.), px(760.))));
                    let package = frontend_gpui::theme::load(None).ok()?;
                    Some((super::open_shell(launch, package, this.runtime.clone(), this.network.clone(), bounds, cx), chat))
                }) else { return };
                let Ok(other) = opening.await else { return };
                let Ok(shell) = other.update(cx, |root, _, _| root.view().clone().downcast::<Shell>().ok().map(|s| s.downgrade())) else { return };
                let Some(shell) = shell else { return };
                through(&shell, other.into(), chat, cx).await;
                let _ = other.update(cx, |_, window, _| window.remove_window());
                cx.background_executor().timer(Duration::from_millis(600)).await;
                eprintln!("cycle-windows: {n} of {windows} closed, its shell {}, app {} MB", if shell.upgrade().is_some() { "still held" } else { "gone" }, footprint());
            }
            if let Some(watched) = watched {
                rest_frames(window, watched, cx).await;
            }
        })
        .detach();
    }

    pub(super) fn scroll_cost(step: f32, after: Duration, window: AnyWindowHandle, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(after).await;
            let Ok(Some(chat)) = weak.read_with(cx, |this, _| this.view.selected_chat.clone()) else { return };
            if through(&weak, window, chat, cx).await.is_none() {
                return;
            }
            for (way, step) in [("down, first", step), ("up", -step), ("down again", step), ("still", 0.)] {
                let mut took = Vec::with_capacity(FRAMES);
                for _ in 0..FRAMES {
                    let moved = weak.update(cx, |this, cx| {
                        this.list.scroll_by(px(step));
                        cx.notify();
                    });
                    if moved.is_err() {
                        return;
                    }
                    let since = Instant::now();
                    if cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx)).is_err() {
                        return;
                    }
                    took.push(since.elapsed().as_secs_f64() * 1000.);
                    // (what a frame leaves to be done after it, done, as between two of the screen's)
                    cx.background_executor().timer(Duration::from_millis(1)).await;
                }
                took.sort_by(f64::total_cmp);
                let at = |part: f64| took[((took.len() - 1) as f64 * part) as usize];
                eprintln!(
                    "scroll-cost: {way}: p50 {:.2} p95 {:.2} p99 {:.2} most {:.2} ms a frame",
                    at(0.5), at(0.95), at(0.99), at(1.),
                );
            }
            eprintln!("scroll-cost: done");
        })
        .detach();
    }

    pub(super) fn listed_chats(&self) -> Vec<HostItem> {
        self.frame.groups.iter().flat_map(|g| g.rows.iter()).map(|r| r.item()).collect()
    }
}

/// The app kept from being slowed as one nobody's looking at, for as long as it runs: its window's never shown.
pub(super) fn stay_awake() {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};
        let options = NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical;
        std::mem::forget(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, ns_string!("Measuring")));
    }
}

/// How long this thread's been at work since it started.
#[cfg(unix)]
pub(super) fn worked() -> Duration {
    let mut at = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a clock every Unix here has, written into a value of ours.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) };
    Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
}
#[cfg(not(unix))]
pub(super) fn worked() -> Duration {
    Duration::ZERO
}

/// Whether something in the window changed since it was drawn, asked as its screen's next frame would: what was put off
/// till then is done first. (App::debug_state is the one place that says it.) None: the window's gone.
#[cfg(feature = "snapshot")]
pub(super) fn changed(window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<bool> {
    cx.update_window(window, |_, window, cx| window.simulate_next_frame(cx)).ok()?;
    Some(cx.update(|cx| {
        let state = cx.debug_state();
        let id = window.window_id().as_u64();
        let ours = state["windows"].as_array().and_then(|all| all.iter().find(|w| w["id"].as_u64() == Some(id)));
        ours.is_some_and(|w| w["frame"]["dirty"] == true)
    }))
}
/// (only a snapshot build can ask: taken as changed)
#[cfg(not(feature = "snapshot"))]
pub(super) fn changed(_: AnyWindowHandle, _: &mut AsyncApp) -> Option<bool> {
    Some(true)
}

/// The window drawn whenever something in it changed, as on its screen, nothing done to it for a while: how often that
/// was, and what drawing it took.
async fn rest_frames(window: AnyWindowHandle, watched: Duration, cx: &mut AsyncApp) {
    #[cfg(feature = "snapshot")]
    {
        // (what it opened with, in and drawn; then watched)
        for (said, frames) in [("settling", OFFERED * 5), ("at rest", watched.as_secs() as u32 * OFFERED)] {
            let (mut drawn, mut took) = (0, Duration::ZERO);
            for _ in 0..frames {
                cx.background_executor().timer(Duration::from_secs(1) / OFFERED).await;
                let Some(changed) = changed(window, cx) else { return };
                if !changed {
                    continue;
                }
                let since = Instant::now();
                if cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx)).is_err() {
                    return;
                }
                drawn += 1;
                took += since.elapsed();
            }
            eprintln!("rest: {said}: {drawn} of {frames} frames drawn, {:.1} ms drawing", took.as_secs_f64() * 1000.);
        }
    }
    #[cfg(not(feature = "snapshot"))]
    let _ = (window, watched, OFFERED, cx);
}

/// One chat opened and scrolled from its end to its top. None: the window's gone.
async fn through(weak: &WeakEntity<Shell>, window: AnyWindowHandle, chat: HostItem, cx: &mut AsyncApp) -> Option<()> {
    // (the longest the window was held up: a frame, what came of a page being read with it)
    let longest = std::cell::Cell::new(Duration::ZERO);
    let draw = |cx: &mut AsyncApp| {
        let since = Instant::now();
        let drew = cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx)).ok();
        longest.set(longest.get().max(since.elapsed()));
        drew
    };
    let since = Instant::now();
    cx.update_window(window, |_, window, cx| {
        let _ = weak.update(cx, |this, cx| this.open_chat(chat.clone(), window, cx));
    })
    .ok()?;
    let opened = since.elapsed();
    while since.elapsed() < OPENED_IN {
        draw(cx)?;
        if weak.update(cx, |this, _| this.history_key.as_ref() == Some(&chat) && !this.shown.is_empty()).ok()? {
            // (what came between that frame and the look: drawn, so the time's till it's in sight)
            draw(cx)?;
            eprintln!("cycle-chats: {} in sight after {} ms", chat.id, since.elapsed().as_millis());
            break;
        }
        // (looked at as often as a screen draws)
        cx.background_executor().timer(Duration::from_millis(8)).await;
    }
    draw(cx)?;
    let held = |this: &Shell| {
        this.network.read(|app| app.hosts.remotes.get(&chat.host).and_then(|h| Some(h.transcripts.get(&chat.id)?.weight()))).unwrap_or(0) >> 10
    };
    eprintln!(
        "cycle-chats: {} shown in {} ms ({:.1} the click, {:.1} the longest frame), {} KB read, app {} MB",
        chat.id,
        since.elapsed().as_millis(),
        opened.as_secs_f64() * 1000.,
        longest.replace(Duration::ZERO).as_secs_f64() * 1000.,
        weak.update(cx, |this, _| held(this)).ok()?,
        footprint(),
    );
    // (at its top this many pages running, its first page in: an older one asked for as it got there would have come in in
    // front)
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
                let read = this.network.read(|app| {
                    app.hosts.remotes.get(&chat.host).and_then(|h| h.transcripts.get(&chat.id)?.held()).is_none_or(|(first, _)| first == 0)
                });
                read && this.reading_pages.is_none() && at.item_ix == 0 && at.offset_in_item <= px(0.5)
            })
            .ok()?;
        at_top = if top { at_top + 1 } else { 0 };
        if at_top == 5 {
            break;
        }
    }
    let (blocks, read) = weak.update(cx, |this, _| (this.shown.len(), held(this))).ok()?;
    let of = weak
        .update(cx, |this, _| {
            this.network.read(|app| {
                let t = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
                Some(format!("{:?} of {}, {} pages, unbroken to {}", t.held(), t.size, t.chunks.len(), t.contiguous_end()))
            })
        })
        .ok()?
        .unwrap_or_else(|| "let go of".into());
    eprintln!(
        "cycle-chats: {} read to its start: {blocks} blocks, {read} KB ({of}), {} ms ({:.1} the longest frame), app {} MB",
        chat.id,
        since.elapsed().as_millis(),
        longest.get().as_secs_f64() * 1000.,
        footprint(),
    );
    draw(cx)
}
