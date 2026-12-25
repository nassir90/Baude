//! A video or a sound being played: opened as it's first told to play, one at a time in the app, its bar (play, where
//! it is, a drag or a click along it to go elsewhere, how long it is, a video's sound) drawn wherever it's shown.

use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use client_core::{copy::say, linked_media::{Kind, clock}};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels,
    Point, StatefulInteractiveElement, Styled, Task, WeakEntity, canvas, div, prelude::FluentBuilder, px, relative,
};

use super::{sound, video};

/// What plays one: the system's player, or this app's.
pub(super) trait Plays {
    fn play(&mut self);
    fn pause(&mut self);
    fn at(&self) -> Duration;
    /// (zero till it's known)
    fn length(&self) -> Duration;
    fn seek(&mut self, to: Duration);
    fn mute(&mut self, muted: bool);
    fn muted(&self) -> bool;
    fn ended(&self) -> bool;
    /// Why it can't be played, found once it was opened.
    fn failed(&self) -> Option<String> {
        None
    }
    /// A video's next frame taken, if it's time for it: whether there was one.
    fn step(&mut self) -> bool {
        false
    }
    /// The frame it's on.
    fn drawn(&self) -> Option<AnyElement> {
        None
    }
}

enum State {
    /// Not opened: nothing's asked for it.
    Idle,
    Opening,
    Open(Box<dyn Plays>),
    Failed,
}

/// Gives the file to be played, brought here if it's a host's.
type Bring = dyn Fn(&mut App) -> Task<Result<PathBuf, String>>;

/// A file played.
pub struct Playing {
    bring: Rc<Bring>,
    kind: Kind,
    state: State,
    /// Told to play (it may still be opening).
    on: bool,
    /// How long it is, as its preview said, till it's opened.
    told: Duration,
    /// Where along its bar the pointer's dragged it, not let go yet.
    dragged: Option<f32>,
    /// Where its bar was last drawn.
    track: Bounds<Pixels>,
    /// Counts its starts: an earlier one's loop ends.
    turn: usize,
}

thread_local! {
    /// The one playing: another started stops it.
    static NOW: RefCell<Option<WeakEntity<Playing>>> = const { RefCell::new(None) };
}

/// Whatever's playing paused: whether anything was.
pub fn hush(cx: &mut App) -> bool {
    let Some(now) = NOW.with_borrow_mut(Option::take).and_then(|n| n.upgrade()) else { return false };
    now.update(cx, |p, cx| {
        let was = p.on;
        p.pause(cx);
        was
    })
}

impl Playing {
    /// bring: gives the file, as it's first played. told: how long it is, if that's known.
    pub fn new(kind: Kind, told: Duration, bring: impl Fn(&mut App) -> Task<Result<PathBuf, String>> + 'static) -> Self {
        Self {
            bring: Rc::new(bring),
            kind,
            state: State::Idle,
            on: false,
            told,
            dragged: None,
            track: Bounds::default(),
            turn: 0,
        }
    }

    /// How long it is, as its preview says.
    pub fn told(&mut self, length: Duration) {
        self.told = length;
    }

    pub fn failed(&self) -> bool {
        matches!(self.state, State::Failed)
    }

    pub fn at(&self) -> Duration {
        match &self.state {
            State::Open(p) => p.at().min(self.length()),
            _ => Duration::ZERO,
        }
    }

    pub fn length(&self) -> Duration {
        match &self.state {
            State::Open(p) if !p.length().is_zero() => p.length(),
            _ => self.told,
        }
    }

    pub fn muted(&self) -> bool {
        matches!(&self.state, State::Open(p) if p.muted())
    }

    /// The frame it's on.
    pub fn drawn(&self) -> Option<AnyElement> {
        match &self.state {
            State::Open(p) => p.drawn(),
            _ => None,
        }
    }

    /// How it's doing and where its bar was last drawn (the voice:click-media scene).
    #[cfg(feature = "snapshot")]
    pub fn scene(&self) -> (&'static str, Bounds<Pixels>) {
        let said = match &self.state {
            State::Idle => "idle",
            State::Opening => "opening",
            State::Open(_) if self.on => "playing",
            State::Open(_) => "paused",
            State::Failed => "failed",
        };
        (said, self.track)
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.on { self.pause(cx) } else { self.play(cx) }
    }

    pub fn mute(&mut self, cx: &mut Context<Self>) {
        if let State::Open(p) = &mut self.state {
            p.mute(!p.muted());
        }
        cx.notify();
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.on = false;
        if let State::Open(p) = &mut self.state {
            p.pause();
        }
        cx.notify();
    }

    pub fn play(&mut self, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let other = NOW.with_borrow_mut(|now| now.replace(me.clone())).filter(|o| *o != me).and_then(|o| o.upgrade());
        if let Some(other) = other {
            other.update(cx, |p, cx| p.pause(cx));
        }
        self.on = true;
        match &mut self.state {
            State::Open(p) => {
                p.play();
                self.follow(cx);
            }
            State::Idle => self.open(cx),
            // (one that couldn't be opened: tried again, its file may be whole now)
            State::Failed => self.open(cx),
            State::Opening => {}
        }
        cx.notify();
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        enum Opened {
            Sound(sound::Opened),
            Video(video::Opened),
        }
        self.state = State::Opening;
        let kind = self.kind;
        let brought = (Rc::clone(&self.bring))(cx);
        cx.spawn(async move |weak, cx| {
            let opened = match brought.await {
                Ok(path) => {
                    let read = path.clone();
                    let opened = cx.background_spawn(async move {
                        if kind == Kind::Video {
                            video::open(&read).map(Opened::Video)
                        } else {
                            sound::open(&read).map(Opened::Sound)
                        }
                    });
                    opened.await.map(|o| (path, o))
                }
                Err(why) => Err(why),
            };
            let _ = weak.update(cx, |this, cx| {
                let ready = opened.and_then(|(path, o)| match o {
                    Opened::Sound(s) => Ok(Box::new(sound::Sound::new(&path, s)) as Box<dyn Plays>),
                    Opened::Video(v) => Ok(Box::new(video::Video::new(&path, v)?) as Box<dyn Plays>),
                });
                match ready {
                    Ok(mut ready) => {
                        if this.on {
                            ready.play();
                        }
                        this.state = State::Open(ready);
                        this.follow(cx);
                    }
                    Err(why) => this.fail(&why),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fail(&mut self, why: &str) {
        eprintln!("a linked file not played: {why}");
        self.on = false;
        self.state = State::Failed;
    }

    /// Drawn again as it moves on, while it plays (a video's frames as they come; a sound's place a few times a second);
    /// a paused video a little after it's opened or moved, for the frame it's on.
    fn follow(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        let turn = self.turn;
        let each = Duration::from_millis(if self.kind == Kind::Video { 8 } else { 150 });
        cx.spawn(async move |weak, cx| {
            let mut still = 0;
            loop {
                cx.background_executor().timer(each).await;
                let go = weak.update(cx, |this, cx| {
                    let State::Open(p) = &mut this.state else { return false };
                    if this.turn != turn {
                        return false;
                    }
                    if let Some(why) = p.failed() {
                        this.fail(&why);
                        cx.notify();
                        return false;
                    }
                    let moved = p.step();
                    if this.on && p.ended() {
                        // (left on its last frame, to be played again from its start)
                        this.on = false;
                        p.pause();
                        cx.notify();
                        return false;
                    }
                    if moved || this.kind == Kind::Audio && this.on {
                        cx.notify();
                    }
                    still = if this.on { 0 } else { still + 1 };
                    still < 250
                });
                if !go.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Moved to share (0 to 1) of its length; opened first, if it wasn't, paused.
    fn seek(&mut self, share: f32, cx: &mut Context<Self>) {
        let to = self.length().mul_f32(share.clamp(0., 1.));
        self.go(to, cx);
    }

    fn go(&mut self, to: Duration, cx: &mut Context<Self>) {
        if let State::Open(p) = &mut self.state {
            p.seek(to);
            self.follow(cx);
        } else if matches!(self.state, State::Idle) {
            self.play(cx);
        }
        cx.notify();
    }

    /// Moved on (or back) by seconds: an arrow key's.
    pub fn skip(&mut self, seconds: i64, cx: &mut Context<Self>) {
        let step = Duration::from_secs(seconds.unsigned_abs());
        let to = if seconds < 0 { self.at().saturating_sub(step) } else { (self.at() + step).min(self.length()) };
        self.go(to, cx);
    }

    fn share(&self, at: Point<Pixels>) -> f32 {
        let wide = f32::from(self.track.size.width).max(1.);
        (f32::from(at.x - self.track.origin.x) / wide).clamp(0., 1.)
    }
}

/// playing's bar: ▶ or a pause, its shape (peaks; a line where there's none) filled as far as it's got, clicked or
/// dragged along to move it, where it is and how long it is; a video's sound's button. ink: what it's drawn in; accent:
/// what's been played.
pub fn bar(playing: &Entity<Playing>, name: &str, peaks: &[f32], ink: Hsla, accent: Hsla, cx: &App) -> AnyElement {
    let p = playing.read(cx);
    let id = ("play-bar", playing.entity_id());
    let (at, length) = (p.at(), p.length());
    let share = p.dragged.unwrap_or_else(|| if length.is_zero() { 0. } else { at.as_secs_f32() / length.as_secs_f32() });
    let shown = p.dragged.map_or(at, |d| length.mul_f32(d));
    let button = |id: &'static str, icon: &'static str, tip: String| {
        div()
            .id(id)
            .flex_none()
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(move |s| s.bg(ink.opacity(0.12)))
            .child(crate::ui::icon(icon).text_color(ink))
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
    };
    let (play, tip) = if p.on {
        ("adwaita/media-playback-pause-symbolic.svg", say("linked_media.pause", &[]))
    } else {
        ("adwaita/media-playback-start-symbolic.svg", say("linked_media.play_file", &[("name", name.into())]))
    };
    let (e1, e2, e3, e4, e5, e6) = (playing.clone(), playing.clone(), playing.clone(), playing.clone(), playing.clone(), playing.clone());
    let tall = if peaks.is_empty() { 4. } else { 22. };
    let line = if peaks.is_empty() {
        div()
            .w_full()
            .h(px(tall))
            .rounded_full()
            .bg(ink.opacity(0.22))
            .child(div().h_full().rounded_full().bg(accent).w(relative(share)))
            .into_any_element()
    } else {
        let n = peaks.len() as f32;
        div()
            .w_full()
            .h(px(tall))
            .flex()
            .items_center()
            .gap(px(2.))
            .children(peaks.iter().enumerate().map(|(i, h)| {
                let played = (i as f32 + 0.5) / n <= share;
                let bar = div().w_full().max_w(px(4.)).rounded_full().h(relative(h.max(0.1))).bg(if played { accent } else { ink.opacity(0.28) });
                div().flex_1().min_w_0().h_full().flex().items_center().justify_center().child(bar)
            }))
            .into_any_element()
    };
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(button("play", play, tip).on_click(move |_, _, cx| {
            cx.stop_propagation();
            e1.update(cx, |p, cx| p.toggle(cx));
        }))
        .child(
            div()
                .id("track")
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(line)
                .child(canvas(move |bounds, _, cx| e2.update(cx, |p, _| p.track = bounds), |_, _, _, _| {}).absolute().size_full())
                .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                    cx.stop_propagation();
                    e3.update(cx, |p, cx| {
                        p.dragged = Some(p.share(ev.position));
                        cx.notify();
                    });
                })
                .on_mouse_move(move |ev, _, cx| {
                    e4.update(cx, |p, cx| {
                        if p.dragged.is_some() && ev.pressed_button == Some(MouseButton::Left) {
                            p.dragged = Some(p.share(ev.position));
                            cx.notify();
                        }
                    });
                })
                .on_mouse_up(MouseButton::Left, {
                    let e = e5.clone();
                    move |_, _, cx| let_go(&e, cx)
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, cx| let_go(&e5, cx)),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(ink.opacity(0.75))
                .child(format!("{} / {}", clock(shown.as_millis() as u64), clock(length.as_millis() as u64))),
        )
        .when(p.kind == Kind::Video, |el| {
            let (icon, tip) = if p.muted() {
                ("adwaita/audio-volume-muted-symbolic.svg", say("linked_media.unmute", &[]))
            } else {
                ("adwaita/audio-volume-high-symbolic.svg", say("linked_media.mute", &[]))
            };
            el.child(button("mute", icon, tip).on_click(move |_, _, cx| {
                cx.stop_propagation();
                e6.update(cx, |p, cx| p.mute(cx));
            }))
        })
        .into_any_element()
}

fn let_go(playing: &Entity<Playing>, cx: &mut App) {
    playing.update(cx, |p, cx| {
        if let Some(share) = p.dragged.take() {
            p.seek(share, cx);
        }
    });
}
