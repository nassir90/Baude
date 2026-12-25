//! The meta-open:CHAT scene, for measuring what opening a long conversation in Meta costs, Baude's page and Record's
//! panel alike: how long till its newest answer is drawn, the longest the window's thread was at work at a time (the
//! processor's own count) reading and drawing it, a frame of it once it's there, and the same as it's scrolled up to its
//! start. The conversation is a transcript on this machine's disk (frontend-gpui/tests/chat-marks.sh writes one).

use std::time::{Duration, Instant};

use client_core::history::ChatBlock;
use gpui::{AnyWindowHandle, AppContext as _, AsyncApp};

use crate::app_window::worked;

/// The conversation the scene opens, if it's one.
pub fn chat(scene: &[String]) -> Option<String> {
    scene.iter().find_map(|s| s.strip_prefix("meta-open:")).map(str::to_owned)
}

/// What its first question and its last answer say, by which they're known.
const FIRST: &str = "the first question";
const LAST: &str = "the last answer";

/// What's shown of it.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Shown {
    pub rows: usize,
    /// Its newest answer's among them, and its first message.
    pub newest: bool,
    pub first: bool,
}

impl Shown {
    pub fn of(blocks: &[std::sync::Arc<ChatBlock>]) -> Self {
        let says = |block: Option<&std::sync::Arc<ChatBlock>>, words: &str| {
            block.is_some_and(|b| matches!(b.as_ref(), ChatBlock::User(t) | ChatBlock::Reply(t) if t.contains(words)))
        };
        Self { rows: blocks.len(), newest: says(blocks.last(), LAST), first: says(blocks.first(), FIRST) }
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

/// The window drawn over and over, what's between its frames and the frames each timed.
struct Frames {
    window: AnyWindowHandle,
    last: Duration,
    between: Vec<Duration>,
    drawn: Vec<Duration>,
}

impl Frames {
    fn new(window: AnyWindowHandle) -> Self {
        Self { window, last: worked(), between: Vec::new(), drawn: Vec::new() }
    }

    /// What's come done, a millisecond at a time, for a screen's frame; then one drawn. None: the window's gone.
    async fn next(&mut self, cx: &mut AsyncApp) -> Option<()> {
        for _ in 0..8 {
            cx.background_executor().timer(Duration::from_millis(1)).await;
            let now = worked();
            self.between.push(now - self.last);
            self.last = now;
        }
        let took = cx.update_window(self.window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let began = worked();
            window.draw(cx).clear(cx);
            worked() - began
        }).ok()?;
        self.drawn.push(took);
        self.last = worked();
        Some(())
    }

    fn said(&mut self, what: &str) {
        let most = |all: &[Duration]| ms(all.iter().max().copied().unwrap_or_default());
        self.drawn.sort();
        let middle = self.drawn.get(self.drawn.len() / 2).copied().unwrap_or_default();
        eprintln!(
            "meta-open: {what}: {} frames, middle {:.1} ms, most {:.1} ms; most at a time between them {:.1} ms",
            self.drawn.len(), ms(middle), most(&self.drawn), most(&self.between),
        );
        (self.drawn, self.between) = Default::default();
    }
}

/// The conversation just asked for measured in window. look: what's shown of it now. up: scrolled to the top of what's
/// shown.
pub async fn measure(window: AnyWindowHandle, look: impl Fn(&mut AsyncApp) -> Shown, up: impl Fn(&mut AsyncApp), cx: &mut AsyncApp) {
    let since = Instant::now();
    let mut frames = Frames::new(window);
    while !look(cx).newest {
        if since.elapsed() > Duration::from_secs(60) || frames.next(cx).await.is_none() {
            eprintln!("meta-open: its newest answer not there after {:.0} ms, {} rows", ms(since.elapsed()), look(cx).rows);
            return frames.said("opening");
        }
    }
    let there = since.elapsed();
    // (and what follows: its first frames)
    for _ in 0..10 {
        frames.next(cx).await;
    }
    eprintln!("meta-open: its newest answer in {:.0} ms, {} rows", ms(there), look(cx).rows);
    frames.said("opening");
    for _ in 0..60 {
        frames.next(cx).await;
    }
    frames.said("open");
    let (since, mut still) = (Instant::now(), 0);
    while since.elapsed() < Duration::from_secs(90) && still < 30 {
        up(cx);
        frames.next(cx).await;
        still = if look(cx).first { still + 1 } else { 0 };
    }
    let end = look(cx);
    eprintln!("meta-open: its start in {:.0} ms, {} rows{}", ms(since.elapsed()), end.rows, if end.first { "" } else { ", its first message not there" });
    frames.said("up to its start");
}
