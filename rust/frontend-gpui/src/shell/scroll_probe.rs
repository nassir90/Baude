//! ButterBench's probe (rust/parity/butterbench): the butterbench:PROFILE scene (scrollprobe:V:S, steady's). As soon as
//! the chat's first rows are drawn (a cold start), it's scrolled by the profile's input (client_core::butterbench, the
//! same in every head), a step each frame by the frame clock. Each frame the input so far, where the list is, and every
//! row in sight are written to BAUDE_SCROLL_PROBE (a CSV, /tmp/scrollprobe.csv if unset) in the lines GTK's probe
//! writes, for rust/parity/butterbench/analyze.py to judge.

use std::{
    hash::{Hash, Hasher},
    io::{BufWriter, Write},
    time::Instant,
};

use client_core::history::ChatBlock;

use gpui::{Context, Window, px};

use super::Shell;

pub struct Probe {
    profile: client_core::butterbench::Profile,
    out: BufWriter<std::fs::File>,
    started: Option<Instant>,
    last_t: f32,
    input: f32,
    done: bool,
}

impl Probe {
    /// The scene's butterbench:PROFILE (or scrollprobe:V:S), if it was asked for.
    pub fn from_scene(scene: &[String]) -> Option<Self> {
        let profile = scene.iter().find_map(|s| client_core::butterbench::Profile::from_scene(s))?;
        let path = std::env::var("BAUDE_SCROLL_PROBE").unwrap_or_else(|_| "/tmp/scrollprobe.csv".into());
        let mut out = BufWriter::new(std::fs::File::create(&path).ok()?);
        let _ = writeln!(out, "# butterbench {} head=gpui\nkind,t_ms,a,b,c,d,e,f", profile.name());
        // (written at once: a probe that never gets a frame, its window covered, leaves its header, not nothing)
        let _ = out.flush();
        Some(Self { profile, out, started: None, last_t: 0., input: 0., done: false })
    }
}

impl Shell {
    /// One frame of the probe, as the chat's drawn: what's in sight written, then the next step taken.
    pub(super) fn probe_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(probe) = self.probe.as_mut() else { return };
        if probe.done {
            return;
        }
        // (a cold start: as soon as the chat's first rows are drawn)
        let viewport = self.list.viewport_bounds();
        if self.shown.is_empty() || self.history_key.is_none() || viewport.size.height <= px(1.) {
            window.request_animation_frame();
            return;
        }
        let now = Instant::now();
        let started = *probe.started.get_or_insert_with(|| {
            self.list.pause_following_tail();
            now
        });
        let t = now.duration_since(started).as_secs_f32() * 1000.;
        let dt = t - probe.last_t;
        let total = self.shown.len();
        let value = -f32::from(self.list.scroll_px_offset_for_scrollbar().y);
        let page = f32::from(viewport.size.height);
        let upper = f32::from(self.list.max_offset_for_scrollbar().y) + page;
        let out = &mut probe.out;
        let _ = writeln!(out, "F,{t:.2},{dt:.2},{:.2},{value:.2},{upper:.2},{page:.2},0/{total}", probe.input);
        // (each row in sight: its block's own key (the same however often the chat's read again, as older pages come:
        // a pointer's new each time, which would hide a jump then), its top in the list)
        let first = self.list.logical_scroll_top().item_ix;
        let mut seen = std::collections::HashMap::<u64, u64>::new();
        for ix in first..total {
            let Some(b) = self.list.bounds_for_item(ix) else { break };
            if b.top() > viewport.bottom() {
                break;
            }
            let base = key_of(&self.shown[ix]);
            // (the same text twice in sight: its second another row)
            let nth = seen.entry(base).and_modify(|n| *n += 1).or_insert(0);
            let key = base.wrapping_add(*nth) & ((1 << 53) - 1);
            let _ = writeln!(out, "R,{t:.2},{key},{:.2},{:.2},,,", f32::from(b.top() - viewport.top()), f32::from(b.size.height));
        }
        let end = probe.profile.seconds() as f32 * 1000.;
        if t >= end + 300. {
            let _ = out.flush();
            probe.done = true;
            eprintln!("scrollprobe done");
            cx.quit();
            return;
        }
        // (to where the profile's input has got to by now)
        let step = probe.profile.position(f64::from(t) / 1000.) as f32 - probe.input;
        self.list.scroll_by(px(step));
        probe.input += step;
        probe.last_t = t;
        window.request_animation_frame();
    }
}

/// A block's own key: a call's or a run's by its (first) call's id, anything else by its kind and its text.
fn key_of(block: &ChatBlock) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(block).hash(&mut h);
    match block {
        ChatBlock::User(t) | ChatBlock::StartPrompt { text: t, .. } | ChatBlock::Reply(t) | ChatBlock::Thinking(t) | ChatBlock::ApiError(t) => t.hash(&mut h),
        ChatBlock::Tool(t) => t.id.hash(&mut h),
        ChatBlock::Tools(run) => run.calls().next().map(|t| t.id.as_str()).hash(&mut h),
        ChatBlock::Fold { title, text } => (title, text).hash(&mut h),
        ChatBlock::Compaction(c) => format!("{:?}", c.summary).hash(&mut h),
        ChatBlock::TaskNote(n) => (&n.what, &n.desc, &n.ending).hash(&mut h),
        ChatBlock::Note(n) => n.text.hash(&mut h),
        ChatBlock::InboxReply(r) => (&r.title, &r.wrote, &r.pressed).hash(&mut h),
        ChatBlock::Interrupted => {}
        ChatBlock::Pictures(images) => images.iter().map(|i| i.data.len()).collect::<Vec<_>>().hash(&mut h),
    }
    // (kept to 53 bits: the analyzer reads keys as numbers)
    h.finish() >> 11
}
