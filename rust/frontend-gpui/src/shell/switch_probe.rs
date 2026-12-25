//! The switch-chats:ROUNDS scene, for finding what holds the window up as its person goes from chat to chat: the chats
//! the left bar lists whose titles start with "Long" clicked in turn, ROUNDS times over, each looked at for DWELL. The
//! window's never shown; it's drawn here as its screen would, whenever something in it changed.
//!
//! Everything that keeps the window's thread is timed, frames and what's run between them, twice over: how long it took,
//! and how long the thread was at work (the processor's own count: on a busy machine the first says how long it waited
//! for its turn too; much more of it on a quiet one is waiting for a lock, a file or another thread).

use std::time::{Duration, Instant};

use client_core::state::HostItem;
use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, Context};

use super::Shell;

/// How long each chat's looked at, and how often the screen draws.
const DWELL: Duration = Duration::from_millis(1500);
const FRAME: Duration = Duration::from_millis(8);
/// What's a stall: three of a 60 Hz screen's frames missed.
const STALL: Duration = Duration::from_millis(50);

pub fn rounds(scene: &[String]) -> Option<usize> {
    scene.iter().find_map(|s| s.strip_prefix("switch-chats:")?.parse().ok())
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Click,
    Frame,
    Between,
}

/// Something that kept the window's thread: when after the click, for how long, and how long at work.
#[derive(Clone, Copy)]
struct Held {
    what: What,
    at: Duration,
    took: Duration,
    work: Duration,
}

struct Watch {
    since: Instant,
    held: Vec<Held>,
}

impl Watch {
    fn time<T>(&mut self, what: What, run: impl FnOnce() -> T) -> T {
        let (began, work) = (Instant::now(), worked());
        let out = run();
        self.held.push(Held { what, at: began - self.since, took: began.elapsed(), work: worked().saturating_sub(work) });
        out
    }

    /// Till the screen's next frame: whatever else runs on the thread meanwhile.
    async fn wait(&mut self, cx: &AsyncApp) {
        let (began, work) = (Instant::now(), worked());
        cx.background_executor().timer(FRAME).await;
        let took = began.elapsed().saturating_sub(FRAME);
        self.held.push(Held { what: What::Between, at: began - self.since, took, work: worked().saturating_sub(work) });
    }
}

pub(super) fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

/// The most and the middle of something of all.
fn most(all: &[Held], of: impl Fn(&Held) -> Duration) -> (f64, f64, f64) {
    let mut all: Vec<f64> = all.iter().map(|h| ms(of(h))).collect();
    all.sort_by(f64::total_cmp);
    let at = |part: f64| all.get(((all.len().max(1) - 1) as f64 * part) as usize).copied().unwrap_or(0.);
    (at(0.5), at(0.99), at(1.))
}

impl Shell {
    pub(super) fn switch_chats(rounds: usize, scene: &[String], window: AnyWindowHandle, cx: &mut Context<Self>) {
        let after = super::cycle_probe::after(scene);
        frontend_gpui::snapshot::stay_awake();
        cx.spawn(async move |weak, cx| {
            // (the hosts' listings in)
            let mut watch = Watch { since: Instant::now(), held: Vec::new() };
            while watch.since.elapsed() < after {
                if !draw(&mut watch, window, cx) {
                    return;
                }
                watch.wait(cx).await;
            }
            say("starting up", &watch.held);
            let Ok(chats) = weak.update(cx, |this, _| {
                let rows = this.frame.groups.iter().flat_map(|g| g.rows.iter());
                let named = rows.filter_map(|r| Some((r.item(), r.chat.title.clone().flatten()?)));
                named.filter(|(_, title)| title.starts_with("Long")).collect::<Vec<(HostItem, String)>>()
            }) else { return };
            eprintln!("switch-chats: {} chats", chats.len());
            for round in 1..=rounds {
                let mut all = Vec::new();
                for (chat, title) in &chats {
                    let mut watch = Watch { since: Instant::now(), held: Vec::new() };
                    let mut shown = None;
                    let clicked = watch.time(What::Click, || {
                        cx.update_window(window, |_, window, cx| weak.update(cx, |this, cx| this.open_chat(chat.clone(), window, cx)))
                    });
                    if !matches!(clicked, Ok(Ok(()))) {
                        return;
                    }
                    while watch.since.elapsed() < DWELL {
                        if !draw(&mut watch, window, cx) {
                            return;
                        }
                        let Ok(there) = weak.update(cx, |this, _| this.history_key.as_ref() == Some(chat) && !this.shown.is_empty()) else { return };
                        if there && shown.is_none() {
                            shown = Some(watch.since.elapsed());
                        }
                        watch.wait(cx).await;
                    }
                    let shown = shown.map_or("not shown".into(), |s| format!("shown in {:.0} ms", ms(s)));
                    say(&format!("round {round}, {title}: {shown}"), &watch.held);
                    all.append(&mut watch.held);
                }
                say(&format!("round {round} in all"), &all);
            }
            eprintln!("switch-chats: done");
            cx.update(|cx| cx.quit());
        })
        .detach();
    }
}

/// The window drawn if something in it changed. Whether it's still there.
fn draw(watch: &mut Watch, window: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    // (as gpui does each frame: what was put off till it done, then drawn only if something changed)
    #[cfg(feature = "snapshot")]
    {
        if watch.time(What::Between, || cx.update_window(window, |_, window, cx| window.simulate_next_frame(cx))).is_err() {
            return false;
        }
        let dirty = cx.update(|cx| {
            let state = cx.debug_state();
            let id = window.window_id().as_u64();
            let ours = state["windows"].as_array().and_then(|all| all.iter().find(|w| w["id"].as_u64() == Some(id)));
            ours.is_some_and(|w| w["frame"]["dirty"] == true)
        });
        if !dirty {
            return true;
        }
    }
    watch.time(What::Frame, || cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))).is_ok()
}

fn say(when: &str, held: &[Held]) {
    let of = |what: What| held.iter().filter(|h| h.what == what).copied().collect::<Vec<_>>();
    let (click, frames, between) = (of(What::Click), of(What::Frame), of(What::Between));
    let (mid, high, top) = most(&frames, |h| h.work);
    eprintln!(
        "switch-chats: {when}; click {:.1}; {} frames, at work p50 {mid:.1} p99 {high:.1} most {top:.1} (took {:.1}); between, at work most {:.1} (took {:.1}); at work in all {:.0} ms",
        most(&click, |h| h.work).2,
        frames.len(),
        most(&frames, |h| h.took).2,
        most(&between, |h| h.work).2,
        most(&between, |h| h.took).2,
        held.iter().map(|h| ms(h.work)).sum::<f64>(),
    );
    let mut stalls: Vec<&Held> = held.iter().filter(|h| h.took >= STALL).collect();
    stalls.sort_by_key(|h| std::cmp::Reverse(h.took));
    for h in stalls.iter().take(6) {
        let what = match h.what {
            What::Click => "the click",
            What::Frame => "a frame",
            What::Between => "between frames",
        };
        eprintln!("switch-chats:   stall: {what} at {:.0} ms took {:.1}, at work {:.1}", ms(h.at), ms(h.took), ms(h.work));
    }
}
