//! A video or a sound being played: opened as it's first told to play, one at a time in the app, its bar (play, where
//! it is, a drag or a click along it to go elsewhere, how long it is, a video's sound) drawn wherever it's shown.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use client_core::{copy::say, host_stream::Stream, linked_media::{Kind, clock}};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels,
    Point, StatefulInteractiveElement, Styled, Task, WeakEntity, canvas, div, prelude::FluentBuilder, px, relative,
};

use super::{Media, sound, video};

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
    /// What of it is here, from when to when, if it comes as it's played: none, all of it is.
    fn loaded(&self) -> Vec<(Duration, Duration)> {
        Vec::new()
    }
    /// Playing, but for what isn't here yet.
    fn waits(&self) -> bool {
        false
    }
    /// Moved, and the frame it was moved to not come yet, playing or not.
    fn owes(&self) -> bool {
        false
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
    /// Why, where it's not that the file can't be played.
    Failed(Option<String>),
}

/// Gives what's to be played: a file here, or a host's.
type Bring = dyn Fn(&mut App) -> Task<Result<Media, String>>;

/// A file played.
pub struct Playing {
    bring: Rc<Bring>,
    kind: Kind,
    state: State,
    /// Told to play (it may still be opening).
    on: bool,
    /// How long it is, as its preview said, till it's opened.
    told: Duration,
    /// The host's file it's read from as it comes, if it is.
    stream: Option<Stream>,
    /// Where it had got to as it failed: gone on from there, tried again.
    left: Duration,
    /// What played it till then, stopped: its last frame's still drawn.
    was: Option<Box<dyn Plays>>,
    /// Since when it's been opening, or waiting for what isn't here yet.
    since: Option<Instant>,
    /// When what plays it was last opened.
    opened: Instant,
    /// Where along its bar the pointer's dragged it, not let go yet.
    dragged: Option<f32>,
    /// Where its bar was last drawn.
    track: Bounds<Pixels>,
    /// Counts its starts: an earlier one's loop ends.
    turn: usize,
}

/// What's waited for is said once it's taken this long.
const SOON: Duration = Duration::from_millis(300);
/// Waited for this long, and not coming (Stream::lost), it's given up on.
const LONG: Duration = Duration::from_secs(5);
/// Still waiting this long after its host came back, what plays it is opened anew, over what's here.
const STUCK: Duration = Duration::from_secs(1);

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

impl Drop for Playing {
    fn drop(&mut self) {
        // (one still opening it, on a thread of its own, waits no more)
        if let Some(stream) = &self.stream {
            stream.close();
        }
    }
}

impl Playing {
    /// bring: gives the file, as it's first played. told: how long it is, if that's known.
    pub fn new(kind: Kind, told: Duration, bring: impl Fn(&mut App) -> Task<Result<Media, String>> + 'static) -> Self {
        Self {
            bring: Rc::new(bring),
            kind,
            state: State::Idle,
            on: false,
            told,
            stream: None,
            left: Duration::ZERO,
            was: None,
            since: None,
            opened: Instant::now(),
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
        matches!(self.state, State::Failed(_))
    }

    /// Why it stopped, where that's not that it can't be played: ▶ tries it again.
    pub fn why(&self) -> Option<&str> {
        match &self.state {
            State::Failed(why) => why.as_deref(),
            _ => None,
        }
    }

    /// Waiting a moment now for what isn't here yet.
    pub fn waits(&self) -> bool {
        self.since.is_some_and(|s| s.elapsed() >= SOON)
    }

    /// What of it is here, each stretch as shares (0 to 1) of its length: none, all of it.
    fn here(&self) -> Vec<(f32, f32)> {
        let (State::Open(p), length) = (&self.state, self.length().as_secs_f32()) else { return Vec::new() };
        if length <= 0. {
            return Vec::new();
        }
        let share = |t: Duration| (t.as_secs_f32() / length).clamp(0., 1.);
        p.loaded().into_iter().map(|(from, to)| (share(from), share(to))).filter(|(from, to)| to > from).collect()
    }

    pub fn at(&self) -> Duration {
        match &self.state {
            State::Open(p) => p.at().min(self.length()),
            State::Opening | State::Failed(_) => self.left,
            State::Idle => Duration::ZERO,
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
            _ => self.was.as_ref()?.drawn(),
        }
    }

    /// How it's doing and where its bar was last drawn (the voice:click-media scene).
    #[cfg(feature = "snapshot")]
    pub fn scene(&self) -> (&'static str, Bounds<Pixels>) {
        let said = match &self.state {
            State::Idle => "idle",
            State::Opening => "opening",
            State::Open(_) if self.on && self.since.is_some() => "waiting",
            State::Open(_) if self.on => "playing",
            State::Open(_) => "paused",
            State::Failed(_) => "failed",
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
            State::Failed(_) => self.open(cx),
            State::Opening => {}
        }
        cx.notify();
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        enum Opened {
            Sound(sound::Opened),
            Video(video::Opened),
        }
        // (one whose host was lost: what's here of it kept, played anew. Its player isn't: macOS's stays stopped)
        let kept = self.stream.as_ref().filter(|s| s.failure().is_none()).cloned();
        if let Some(stream) = &kept {
            stream.again();
        }
        self.state = State::Opening;
        (self.since, self.opened) = (Some(Instant::now()), Instant::now());
        self.turn += 1;
        let turn = self.turn;
        // (drawn again as it takes a moment, what's waited for said; given up on if its host's lost)
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(SOON).await;
                let opening = weak.update(cx, |this, cx| {
                    let opening = this.turn == turn && matches!(this.state, State::Opening);
                    if opening {
                        this.give_up();
                        cx.notify();
                    }
                    opening
                });
                if !opening.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
        let kind = self.kind;
        let brought = match kept {
            Some(stream) => Task::ready(Ok(Media::There(stream))),
            None => (Rc::clone(&self.bring))(cx),
        };
        cx.spawn(async move |weak, cx| {
            let opened = match brought.await {
                Ok(media) => {
                    let read = media.clone();
                    let kept = weak.update(cx, |this, _| {
                        let now = this.turn == turn;
                        if let Media::There(stream) = &media && now {
                            this.stream = Some(stream.clone());
                        }
                        now
                    });
                    // (let go of, or given up on, meanwhile: nothing's opened for it)
                    if !kept.unwrap_or(false) {
                        return;
                    }
                    let opened = cx.background_spawn(async move {
                        if kind == Kind::Video {
                            video::open(&read).map(Opened::Video)
                        } else {
                            sound::open(&read).map(Opened::Sound)
                        }
                    });
                    opened.await.map(|o| (media, o))
                }
                Err(why) => {
                    let _ = weak.update(cx, |this, cx| {
                        if this.turn == turn {
                            this.fail(&why, Some(why.clone()));
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let _ = weak.update(cx, |this, cx| {
                // (given up on meanwhile)
                if this.turn != turn {
                    return;
                }
                // (one that plays may go on waiting: its clock's kept, till it's seen not to)
                this.since = this.since.filter(|_| this.on);
                let ready = opened.and_then(|(media, o)| match o {
                    Opened::Sound(s) => Ok(Box::new(sound::Sound::new(&media, s)) as Box<dyn Plays>),
                    Opened::Video(v) => Ok(Box::new(video::Video::new(&media, v)?) as Box<dyn Plays>),
                });
                match ready {
                    Ok(mut ready) => {
                        let left = std::mem::take(&mut this.left);
                        if !left.is_zero() {
                            ready.seek(left);
                        }
                        if this.was.take().is_some_and(|was| was.muted()) {
                            ready.mute(true);
                        }
                        if this.on {
                            ready.play();
                        }
                        this.state = State::Open(ready);
                        this.follow(cx);
                    }
                    Err(why) => this.fail(&why, None),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Failed if it's waited long for what isn't coming: whether it was.
    fn give_up(&mut self) -> bool {
        let long = self.since.is_some_and(|s| s.elapsed() > LONG);
        let Some(why) = self.stream.as_ref().filter(|_| long).and_then(|s| s.failure().or_else(|| s.lost())) else { return false };
        if let State::Open(_) = self.state && self.stream.as_ref().is_some_and(|s| s.failure().is_none()) {
            self.lose(&why);
        } else {
            self.fail(&why, Some(why.clone()));
        }
        true
    }

    /// Whether what plays it still waits a moment after its host came back: macOS's asks for no more after a stretch
    /// with nothing.
    fn is_stuck(&self, waits: bool) -> bool {
        waits && self.stream.as_ref().and_then(Stream::came_back).is_some_and(|at| at > self.opened && at.elapsed() >= STUCK)
    }

    /// Opened anew where it is, over what's here of it, its last frame drawn till then.
    fn reopen(&mut self, cx: &mut Context<Self>) {
        (self.left, self.told) = (self.at(), self.length());
        eprintln!("a linked file opened anew: its host is back");
        if let State::Open(mut p) = std::mem::replace(&mut self.state, State::Idle) {
            p.pause();
            self.was = Some(p);
        }
        self.open(cx);
    }

    /// Stopped where it is as its host's lost: its last frame and what's here of it kept, to go on with (open).
    fn lose(&mut self, why: &str) {
        eprintln!("a linked file stopped: {why}");
        (self.left, self.told) = (self.at(), self.length());
        self.on = false;
        self.since = None;
        self.turn += 1;
        if let State::Open(mut p) = std::mem::replace(&mut self.state, State::Failed(Some(why.to_owned()))) {
            p.pause();
            self.was = Some(p);
        }
    }

    /// said: why, if it's not that it can't be played (or its host's file stopped coming).
    fn fail(&mut self, why: &str, said: Option<String>) {
        eprintln!("a linked file not played: {why}");
        (self.left, self.told) = (self.at(), self.length());
        self.on = false;
        self.since = None;
        self.turn += 1;
        let stopped = self.stream.take().and_then(|s| {
            let why = s.failure().or_else(|| s.lost());
            s.close();
            why
        });
        if let State::Open(mut p) = std::mem::replace(&mut self.state, State::Failed(said.or(stopped))) {
            p.pause();
            self.was = Some(p);
        }
    }

    /// Drawn again as it moves on, while it plays (a video's frames as they come; a sound's place a few times a second);
    /// a paused video a little after it's opened or moved, for the frame it's on.
    fn follow(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        let turn = self.turn;
        let each = Duration::from_millis(if self.kind == Kind::Video { 8 } else { 150 });
        cx.spawn(async move |weak, cx| {
            let (mut still, mut here, mut looked) = (0, Vec::new(), Instant::now());
            loop {
                cx.background_executor().timer(each).await;
                let go = weak.update(cx, |this, cx| {
                    let State::Open(p) = &mut this.state else { return false };
                    if this.turn != turn {
                        return false;
                    }
                    if let Some(why) = p.failed() {
                        this.fail(&why, None);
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
                    let waits = p.waits() || p.owes();
                    if waits != this.since.is_some() {
                        this.since = waits.then(Instant::now);
                        // (its host given as long from now, however long it's been away)
                        if let Some(stream) = this.stream.as_ref().filter(|_| waits) {
                            stream.again();
                        }
                    }
                    if this.is_stuck(waits) {
                        this.reopen(cx);
                        cx.notify();
                        return false;
                    }
                    // (what stopped it coming known, or its host lost: no more's to come)
                    if this.give_up() {
                        cx.notify();
                        return false;
                    }
                    let State::Open(p) = &mut this.state else { return false };
                    // (how much of it is here, drawn a few times a second as more comes, playing or not)
                    let mut more = false;
                    if this.stream.is_some() && looked.elapsed() >= Duration::from_millis(250) {
                        looked = Instant::now();
                        let now = p.loaded();
                        more = now != here;
                        here = now;
                    }
                    if moved || more || waits || this.kind == Kind::Audio && this.on {
                        cx.notify();
                    }
                    still = if this.on || more || waits { 0 } else { still + 1 };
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
        } else {
            // (opening, or stopped: from there, once it's open)
            self.left = to;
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
            .relative()
            .overflow_hidden()
            .rounded_full()
            .bg(ink.opacity(0.22))
            .children(p.here().into_iter().map(|(from, to)| {
                div().absolute().top_0().h_full().rounded_full().bg(ink.opacity(0.5)).left(relative(from)).w(relative(to - from))
            }))
            .child(div().absolute().top_0().left_0().h_full().rounded_full().bg(accent).w(relative(share)))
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
