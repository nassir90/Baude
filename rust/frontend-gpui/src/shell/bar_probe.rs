//! The bar-cost:PX scene, for finding what the left bar costs each frame: the window at rest, the bar scrolled down and
//! up again by PX a frame with a wheel's own events, chats down its length opened in turn, a filter typed and taken off,
//! and a group folded and unfolded. The window's never shown; it's drawn here as its screen would, whenever something
//! in it changed. What drawing a frame kept the window's thread at work for is said (the processor's own count: a busy
//! machine doesn't change it much), and how many were drawn.

use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, AppContext as _, AsyncApp, Context, WeakEntity, point, px};

use super::{Shell, cycle_probe};

const FRAME: Duration = Duration::from_millis(8);
/// How long the window's left at rest, and each chat, filter and fold looked at.
const REST: Duration = Duration::from_secs(5);
const DWELL: Duration = Duration::from_millis(500);
/// The frames scrolled each way, and the chats opened.
const FRAMES: usize = 400;
const CHATS: usize = 12;

/// How far a frame the scene scrolls, if it's asked.
pub fn step(scene: &[String]) -> Option<f32> {
    scene.iter().find_map(|s| s.strip_prefix("bar-cost:")?.parse().ok())
}

/// The bar-scrolled:PX scene: the bar scrolled down by so much once it's listed (cycle-after), as a wheel would, for its
/// snapshot.
pub fn scrolled(scene: &[String]) -> Option<f32> {
    scene.iter().find_map(|s| s.strip_prefix("bar-scrolled:")?.parse().ok())
}

struct Watch {
    weak: WeakEntity<Shell>,
    window: AnyWindowHandle,
    frames: Vec<f64>,
}

impl Watch {
    /// The window drawn if something in it changed. None: it's gone.
    fn draw(&mut self, cx: &mut AsyncApp) -> Option<()> {
        if cycle_probe::changed(self.window, cx)? {
            let work = cycle_probe::worked();
            cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx)).ok()?;
            self.frames.push((cycle_probe::worked().saturating_sub(work)).as_secs_f64() * 1000.);
        }
        Some(())
    }

    async fn look(&mut self, time: Duration, cx: &mut AsyncApp) -> Option<()> {
        let since = Instant::now();
        while since.elapsed() < time {
            self.draw(cx)?;
            cx.background_executor().timer(FRAME).await;
        }
        Some(())
    }

    /// A wheel turned over the bar, and the window drawn.
    async fn turn(&mut self, by: f32, cx: &mut AsyncApp) -> Option<()> {
        let event = gpui::ScrollEvent {
            position: point(px(100.), px(500.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(by))),
            ..Default::default()
        };
        cx.update_window(self.window, |_, window, cx| window.dispatch_event(gpui::PlatformInput::Scroll(event), cx)).ok()?;
        self.draw(cx)?;
        cx.background_executor().timer(Duration::from_millis(1)).await;
        Some(())
    }

    fn say(&mut self, what: &str) {
        let mut all = std::mem::take(&mut self.frames);
        all.sort_by(f64::total_cmp);
        let at = |part: f64| all.get(((all.len().max(1) - 1) as f64 * part) as usize).copied().unwrap_or(0.);
        eprintln!("bar-cost: {what}: {} frames, at work p50 {:.2} p99 {:.2} most {:.2} ms", all.len(), at(0.5), at(0.99), at(1.));
    }

    async fn run(&mut self, step: f32, after: Duration, cx: &mut AsyncApp) -> Option<()> {
        let weak = self.weak.clone();
        self.look(after, cx).await?;
        self.say("starting up");
        let listed = weak.update(cx, |this, _| this.listed_chats()).ok()?;
        eprintln!("bar-cost: {} chats", listed.len());
        self.look(REST, cx).await?;
        self.say("at rest");
        for (way, step) in [("scrolled down", -step), ("scrolled up", step)] {
            for _ in 0..FRAMES {
                self.turn(step, cx).await?;
            }
            self.say(way);
        }
        for chat in listed.iter().step_by((listed.len() / CHATS).max(1)).take(CHATS) {
            cx.update_window(self.window, |_, window, cx| weak.update(cx, |this, cx| this.open_chat(chat.clone(), window, cx))).ok()?.ok()?;
            self.look(DWELL, cx).await?;
        }
        self.say("chats opened");
        for text in ["e", "ea", "each", ""] {
            cx.update_window(self.window, |_, window, cx| weak.update(cx, |this, cx| {
                this.search.clone().update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
                this.view.sidebar_query = text.to_owned();
                this.refresh(cx);
            })).ok()?.ok()?;
            self.look(DWELL, cx).await?;
        }
        self.say("a filter typed");
        for _ in 0..4 {
            weak.update(cx, |this, cx| {
                let Some(key) = this.frame.groups.iter().find(|g| !g.bots).map(|g| g.key.clone()) else { return };
                if !this.view.folded_groups.remove(&key) {
                    this.view.folded_groups.insert(key);
                }
                cx.notify();
            }).ok()?;
            self.look(DWELL, cx).await?;
        }
        self.say("a group folded");
        eprintln!("bar-cost: done");
        Some(())
    }
}

impl Shell {
    pub(super) fn bar_scrolled(by: f32, after: Duration, window: AnyWindowHandle, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            let mut watch = Watch { weak, window, frames: Vec::new() };
            watch.look(after, cx).await?;
            for _ in 0..(by / 100.) as usize {
                watch.turn(-100., cx).await?;
            }
            watch.turn(-(by % 100.), cx).await
        })
        .detach();
    }

    pub(super) fn bar_cost(step: f32, after: Duration, window: AnyWindowHandle, cx: &mut Context<Self>) {
        frontend_gpui::snapshot::stay_awake();
        cx.spawn(async move |weak, cx| {
            Watch { weak, window, frames: Vec::new() }.run(step, after, cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }
}
