//! One microphone stream per dictation session. No reply audio or chat control.
use client_core::copy::say;
use super::*;
use std::sync::mpsc as channel;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum SpaceAction {
    Draft(String),
    /// What's in the box is to be sent: the head takes it out there and then (Dictation::leave). `now`: Shift+Space
    /// held, the queue jumped (an empty box: the last queued message sent now).
    Send { now: bool },
    Call,
    Configure,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tier {
    Tap,
    Dictate,
    Call,
    Configure,
}

/// Dictation's timings, from schema/tokens (dictation.*): the phone reads the same ones.
struct Timings {
    dictate: u128,
    call: u128,
    configure: u128,
    abandon: Duration,
    send: Duration,
    pause: Duration,
    finished: Duration,
    unsure: Duration,
    unfinished: Duration,
}

fn timings() -> &'static Timings {
    static TIMINGS: std::sync::OnceLock<Timings> = std::sync::OnceLock::new();
    TIMINGS.get_or_init(|| {
        let token = |path: &str, default: u64| {
            client_core::prefs::token_duration(&format!("dictation.{path}"))
                .unwrap_or(Duration::from_millis(default))
        };
        Timings {
            dictate: token("hold.dictate", 190).as_millis(),
            call: token("hold.call", 850).as_millis(),
            configure: token("hold.configure", 1650).as_millis(),
            abandon: token("hold.abandon", 4000),
            send: token("hold.send", 450),
            pause: token("pause", 720),
            finished: token("send.finished", 5000),
            unsure: token("send.unsure", 8000),
            unfinished: token("send.unfinished", 12000),
        }
    })
}

/// Silence that ends a phrase (the detector's least silence).
pub(crate) fn pause() -> Duration {
    timings().pause
}

fn tier(elapsed: Duration) -> Tier {
    let t = timings();
    match elapsed.as_millis() {
        ms if ms >= t.configure => Tier::Configure,
        ms if ms >= t.call => Tier::Call,
        ms if ms >= t.dictate => Tier::Dictate,
        _ => Tier::Tap,
    }
}

/// How a phrase's words end, which sets how long hands-free dictation waits before sending.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ending {
    /// . ? or !
    Finished,
    /// No punctuation, on a word a sentence can end with (the streaming model never punctuates).
    Unsure,
    /// A comma, dash or ellipsis, or a word that needs another after it.
    Unfinished,
}

/// Words a spoken sentence almost never ends on.
const DANGLING: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "nor", "so", "because", "cause", "since", "than", "if",
    "when", "while", "whereas", "although", "though", "unless", "until", "whether", "to", "of", "in", "into",
    "onto", "on", "at", "for", "with", "without", "from", "by", "about", "like", "as", "via", "which", "who",
    "whose", "where", "is", "are", "was", "were", "be", "been", "being", "am", "i", "i'm", "my", "your", "our",
    "their", "its", "we", "they", "you", "he", "she", "can", "could", "would", "should", "will", "shall",
    "might", "must", "do", "does", "did", "don't", "not", "very", "just", "also", "really", "um", "uh", "er",
    "erm", "hmm", "maybe", "let's", "there's", "it's", "what's", "that's",
];

fn ending(text: &str) -> Ending {
    let text = text.trim_end().replace('’', "'");
    let text = text.as_str();
    if text.ends_with("...") || text.ends_with(['…', ',', ';', ':', '-', '–', '—']) {
        return Ending::Unfinished;
    }
    if text.ends_with(['.', '?', '!']) {
        return Ending::Finished;
    }
    let last = text
        .rsplit(char::is_whitespace)
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_lowercase();
    if DANGLING.contains(&last.as_str()) {
        Ending::Unfinished
    } else {
        Ending::Unsure
    }
}

/// Sent by itself (Dictate →, Call →): silence after a phrase before it goes, by how its words end, counted
/// from the phrase's end: the detector already waited out its own `pause` before the phrase arrived. The one
/// rule both use (dictation here, a call's turns in turns.rs).
pub(crate) fn send_after(text: &str, pause: Duration) -> Duration {
    let t = timings();
    let wait = match ending(text) {
        Ending::Finished => t.finished,
        Ending::Unsure => t.unsure,
        Ending::Unfinished => t.unfinished,
    };
    wait.saturating_sub(pause)
}

/// What letting Space go does while dictating or in a Call: held past dictation.hold.send, sent (at once if the
/// chat's free, queued behind the turn going if not); Shift+Space held past it, sent now (the queued message's own
/// Send now); let go before it, nothing (the mic button ends it, Escape drops it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SendHold {
    Nothing,
    Queue,
    Now,
}

/// Space (or Shift+Space) down while dictating or in a Call: what letting it go does (SendHold), and the chip that
/// says so as it's held, filling till it's reached. The one timer both use.
#[derive(Default)]
pub(crate) struct SendKey(Option<(Instant, bool)>);

impl SendKey {
    /// `now`: Shift held, sent now. A fresh press (the heads never pass key repeats) always starts over: one
    /// whose key-up was lost leaves no stale time or Shift behind.
    pub(crate) fn press(&mut self, now: bool) {
        self.0 = Some((Instant::now(), now));
    }
    fn hold(at: Instant, now: bool) -> SendHold {
        match (at.elapsed() >= timings().send, now) {
            (false, _) => SendHold::Nothing,
            (true, false) => SendHold::Queue,
            (true, true) => SendHold::Now,
        }
    }
    /// Let go: what it does, if it was down.
    pub(crate) fn release(&mut self) -> Option<SendHold> {
        self.0.take().map(|(at, now)| Self::hold(at, now))
    }
    /// The chip while it's held: its label, its fill till it's reached, how far it's grown out.
    pub(crate) fn hint(&self) -> Option<(String, f32, f32)> {
        let (at, now) = self.0?;
        let held = at.elapsed().as_secs_f32();
        let grown = (held / 0.17).min(1.);
        Some((
            say(if now { "held_send.send_now" } else { "common.send" }, &[]),
            (held / timings().send.as_secs_f32()).min(1.),
            grown * grown * (3. - 2. * grown),
        ))
    }
}

/// Keep capture closed until release so choosing a call or opening settings
/// never starts a competing recognizer. Use the actual key-up time even if
/// the next UI tick is delayed.
pub struct Dictation {
    input: picker::Input,
    input_only: bool,
    /// Shift+Space: sends by itself after a pause (send_after). Otherwise only Space or Enter sends.
    hands_free: bool,
    /// Capture stopped, but a local decoder may still be working on the tail.
    drain_started: Option<Instant>,
    /// A send asked for (Space or Shift+Space held, Enter, the card's ↵): decided at the next look, never waiting for
    /// the recogniser, whose last words follow the message out (Leaving).
    asked: bool,
    /// Shift+Space held requests the same queue jump as the composer.
    now: bool,
    /// Space (or Shift+Space) down while dictating: let go past hold.send, it sends (Shift: now).
    pressed: SendKey,
    /// Hands-free: when what's in the box goes, unless speech starts again first.
    due: Option<Instant>,
    /// Hands-free: a phrase went into the box since the last send (a noise blip then re-arms `due`).
    spoke: bool,
    /// VAD starts can precede both the first caption and a previous final.
    pending_phrases: usize,
    edited_chars: usize,
    /// Text typed after a stopped recognizer's partial stays after its eventual final.
    trailing: String,
    received: Arc<std::sync::atomic::AtomicBool>,
    /// Its recogniser's model is still being loaded: captioned already, and no phrase can be written yet.
    loading: Arc<std::sync::atomic::AtomicBool>,
    /// Nothing more's said for it (Event::Cut): only the phrases already begun are still to come.
    cut: bool,
    release: Option<channel::Sender<Capture>>,
    errors: Option<UnboundedReceiver<Event>>,
    muted: Arc<std::sync::atomic::AtomicBool>,
    caption: Option<(Instant, String)>,
    /// When speech was last heard, or words of it came.
    heard: Option<Instant>,
    released: Option<Tier>,
    events: Option<UnboundedReceiver<Event>>,
    started: Instant,
    prefix: String,
    rendered: String,
    closing: Option<(Instant, f32)>,
    pub expansion: f32,
    pub preview: Preview,
    pub label: String,
    /// Linear sweep to the next tier, sampled with the hint on each UI tick.
    pub fill: f32,
}
impl Dictation {
    pub fn press(input: picker::Input) -> Self {
        Self {
            input,
            input_only: false,
            hands_free: false,
            drain_started: None,
            asked: false,
            now: false,
            pressed: SendKey::default(),
            due: None,
            spoke: false,
            pending_phrases: 0,
            edited_chars: 0,
            trailing: String::new(),
            received: Default::default(),
            loading: Default::default(),
            cut: false,
            release: None,
            errors: None,
            muted: Default::default(),
            caption: None,
            heard: None,
            released: None,
            events: None,
            started: Instant::now(),
            prefix: String::new(),
            rendered: String::new(),
            closing: None,
            expansion: 0.,
            preview: Preview::default(),
            label: String::new(),
            fill: 0.,
        }
    }
    /// Freeze a real held-key hint for desktop screenshot scenes. No audio devices.
    pub fn scene(state: &str) -> Option<Self> {
        let millis = match state {
            "hold-dictate" => 400,
            "hold-call" => 1100,
            "hold-settings" => 1800,
            // (listening with nothing to hear: the floating card's own window, to check over other applications)
            // (receiving: the same, its microphone open)
            "listening" | "receiving" => {
                let mut gesture = Self::hands_free("");
                let (words, events) = mpsc::unbounded_channel();
                std::mem::forget(words);
                gesture.events = Some(events);
                gesture.release = Some(channel::channel().0);
                gesture.released = Some(Tier::Dictate);
                gesture.received.store(state == "receiving", Ordering::Relaxed);
                return Some(gesture);
            }
            _ => return None,
        };
        let mut gesture = Self::press(picker::Input::Streaming);
        gesture.started -= Duration::from_millis(millis);
        let _ = gesture.poll();
        Some(gesture)
    }

    /// A cancelled hold's pending UI timer must never poll a subsequent hold.
    pub fn started(&self) -> Instant {
        self.started
    }

    pub fn visible(&self) -> bool {
        self.events.is_some()
            || self
                .released
                .unwrap_or_else(|| self.level(self.started.elapsed()))
                != Tier::Tap
    }
    pub fn receiving(&self) -> bool {
        self.release.is_some() && self.received.load(Ordering::Relaxed)
    }

    pub fn recording(&self) -> bool {
        self.events.is_some()
    }

    /// Still listening: the microphone on, Space and Enter its. Once stopped (Space, Enter, the mic button) it's
    /// only finishing its last words: the box is the user's again at once (its send button, its Space), never
    /// held hostage till the recognizer's done.
    pub fn listening(&self) -> bool {
        self.events.is_some() && self.release.is_some()
    }

    /// Listening with nobody speaking for `pause`: every word heard is in the box, and no send's asked for or due.
    pub fn idle(&self, pause: Duration) -> bool {
        self.listening()
            && self.pending_phrases == 0
            && self.preview.unsent().is_none()
            && !self.asked
            && self.pressed.0.is_none()
            && self.due.is_none()
            && self.heard.unwrap_or(self.started).elapsed() >= pause
    }

    /// Stopped, its last words still coming: the box's own keys work meanwhile.
    pub fn finishing(&self) -> bool {
        self.events.is_some() && self.release.is_none()
    }

    /// Retire taps before the next keydown, even if it arrives before the
    /// next animation frame. The native editor already inserted the space.
    pub fn key_up(slot: &mut Option<Self>) -> bool {
        let Some(d) = slot else {
            return false;
        };
        if let Some(hold) = d.pressed.release() {
            d.label = String::new();
            d.fill = 0.;
            d.expansion = 0.;
            match hold {
                // (let go before it's reached: nothing)
                SendHold::Nothing => {}
                SendHold::Queue => d.send(),
                SendHold::Now => {
                    d.now = !d.input_only;
                    d.send();
                }
            }
            return true;
        }
        if !d.recording() {
            d.release();
            if !d.visible() {
                *slot = None;
                return false;
            }
        }
        true
    }

    /// Space or Shift+Space held, or Enter, while dictating: what's in the box sent, and dictation goes on listening
    /// for the next message (owner, 2026-12-16: sending shouldn't stop it). Inbox and Feedback boxes have nothing to
    /// send to: there it only stops.
    pub fn send(&mut self) {
        if self.input_only {
            return self.release();
        }
        self.asked = self.recording();
    }

    /// The card's ↵: sent as `send` does, and never now, whatever Space was held for.
    pub fn send_from_card(&mut self) {
        if self.listening() {
            self.pressed = SendKey::default();
            self.now = false;
            self.send();
        }
    }

    /// The send asked for has to wait (its chat being started, or moved): asked again as the box is next looked at.
    pub fn ask_again(&mut self, now: bool) {
        self.now = now;
        self.asked = true;
    }

    /// The box (holding `current`) sent, however it was: its dictation's words leave with it, those the recogniser
    /// hasn't given yet too. One still listening goes on into the emptied box, with every word begun from this moment on
    /// (one begun before it goes whole with the message); one stopped, or `end`ed by this send, is over, its slot free
    /// for another.
    pub fn leave(slot: &mut Option<Self>, current: &str, end: bool) -> Option<Leaving> {
        let d = slot.as_mut().filter(|d| d.recording())?;
        d.edited(current);
        let onward = if end { None } else { d.route("", Capture::Onward) };
        // (what was just said stays on the card its usual while: gone at once, the card's ↵ would move from under a click)
        if let Some(sent) = &onward {
            d.caption = sent.caption.clone();
        }
        let mut words = match onward {
            Some(old) => old,
            None => {
                d.release();
                slot.take()?
            }
        };
        words.asked = false;
        // (the microphone's given nothing yet: there's nothing of it to wait for)
        words.cut = !words.received.load(Ordering::Relaxed);
        Some(Leaving { words, since: Instant::now() })
    }

    /// Space down while dictating (`now`: Shift+Space): what letting it go does is Dictation::key_up's.
    pub fn press_send(&mut self, now: bool) {
        if self.listening() {
            self.pressed.press(now);
        }
    }

    /// Stop listening, keeping the words in the box (the mic button, a key-up, focus moving).
    pub fn release(&mut self) {
        if let Some(stop) = self.release.take() {
            self.drain_started = Some(Instant::now());
            let _ = stop.send(Capture::Stop);
        } else if self.released.is_none() {
            self.released = Some(self.level(self.started.elapsed()));
            self.closing = Some((Instant::now(), self.expansion));
        }
    }
    fn begin(&mut self) -> Result<()> {
        let (release, end) = channel::channel();
        let (tx, events) = mpsc::unbounded_channel();
        let input = self.input;
        let (errors, failures) = mpsc::unbounded_channel();
        let (received, muted, loading) = (self.received.clone(), self.muted.clone(), self.loading.clone());
        std::thread::Builder::new()
            .name("baude-dictation".into())
            .spawn(move || {
                let record = || -> Result<()> {
                    let (mic, frames) = mpsc::channel(64);
                    let _capture = match RECORDING.get() {
                        Some(samples) => {
                            received.store(true, Ordering::Relaxed);
                            std::thread::spawn(move || play(samples, mic));
                            None
                        }
                        None => Some(microphone(mic, errors.clone(), received, muted, Default::default())?),
                    };
                    transcribe(input, end, tx, &errors, loading, frames)
                };
                if let Err(e) = record() {
                    let _ = errors.send(Event::Failed(format!("{e:#}")));
                }
            })?;
        self.errors = Some(failures);
        self.events = Some(events);
        self.release = Some(release);
        Ok(())
    }
    /// Its microphone's and recogniser's failures come to it: not to where a retarget took them.
    pub fn tells_failures(&self) -> bool {
        self.errors.is_some()
    }

    pub fn mic_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn toggle_mute(&mut self) {
        if !self.muted.fetch_xor(true, Ordering::Relaxed) {
            // Pausing is not the silence that should send a hands-free draft.
            self.due = None;
            self.asked = false;
            self.now = false;
            self.spoke = false;
            self.pressed = SendKey::default();
        }
    }

    /// Only recognized speech belongs on the floating widget, never typed draft text.
    pub fn recent_caption(&self) -> Option<&str> {
        self.caption.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(4))
            .map(|(_, text)| text.as_str())
    }

    /// Keep one capture and decoder. Each destination owns its own ordered stream
    /// of words. The previous one drains to the draft left behind. (A message sent: leave.)
    pub fn retarget(&mut self, draft: &str) -> Option<Self> {
        self.route(draft, Capture::Route)
    }

    fn route(&mut self, draft: &str, how: fn(Events) -> Capture) -> Option<Self> {
        let (tx, events) = mpsc::unbounded_channel();
        self.release.as_ref()?.send(how(tx)).ok()?;
        let mut next = Self::gesture(draft);
        next.started = self.started;
        next.input = self.input;
        next.hands_free = self.hands_free;
        next.released = Some(Tier::Dictate);
        next.release = self.release.take();
        next.errors = self.errors.take();
        next.events = Some(events);
        next.received = self.received.clone();
        next.loading = self.loading.clone();
        next.muted = self.muted.clone();
        self.asked = false;
        self.drain_started = Some(Instant::now());
        Some(std::mem::replace(self, next))
    }

    pub fn gesture(text: &str) -> Self {
        // Resolve preferences only for a released Dictate hold, never during typing.
        let mut gesture = Self::press(picker::Input::Streaming);
        gesture.prefix = text.to_owned();
        gesture.rendered = text.to_owned();
        gesture
    }

    /// Shift+Space: dictation that sends by itself after a pause, longer when the words stop mid-sentence.
    pub fn hands_free(text: &str) -> Self {
        let mut gesture = Self::gesture(text);
        gesture.hands_free = true;
        gesture
    }

    /// Begun by itself after `text`, no key held: as it was before the app restarted (paused, if it was).
    pub fn resumed(text: &str, hands_free: bool, paused: bool) -> Self {
        let mut d = Self::gesture(text);
        d.hands_free = hands_free;
        d.muted.store(paused, Ordering::Relaxed);
        d.released = Some(Tier::Dictate);
        d
    }

    /// Ended as the app goes down, its box holding `current`: the microphone off, and what the box is to keep, waiting
    /// a moment for the last words. The recogniser too slow for that, they're kept as captioned; with no caption of
    /// them yet it's given longer, as they'd be lost.
    pub fn finish(mut self, current: &str) -> String {
        const CAPTIONED: Duration = Duration::from_secs(2);
        const UNHEARD: Duration = Duration::from_secs(8);
        self.edited(current);
        self.asked = false;
        self.release();
        // (the microphone's given nothing yet: there's nothing of it to wait for, as Dictation::leave has it)
        self.cut |= !self.received.load(Ordering::Relaxed);
        let since = Instant::now();
        loop {
            match self.poll() {
                Some(Ok(SpaceAction::Draft(text))) => return text,
                Some(Err(_)) => return self.recovery_draft(),
                _ => {}
            }
            // (every phrase begun is in: a recogniser still loading has nothing to add)
            if self.cut && self.pending_phrases == 0 && self.preview.unsent().is_none() {
                return self.recovery_draft();
            }
            let captioned = self.pending_phrases <= 1 && self.preview.unsent().is_some();
            if since.elapsed() >= if captioned { CAPTIONED } else { UNHEARD } {
                return self.recovery_draft();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn is_hands_free(&self) -> bool {
        self.hands_free
    }

    /// Inbox and Feedback have no spoken output. Pauses commit words to
    /// the editor, leaving submission to the user.
    pub fn input_only(text: &str, click: bool) -> Self {
        let mut d = Self::gesture(text);
        d.input_only = true;
        if click {
            d.released = Some(Tier::Dictate);
        }
        d
    }

    fn level(&self, elapsed: Duration) -> Tier {
        match tier(elapsed) {
            Tier::Call if self.input_only => Tier::Configure,
            level => level,
        }
    }

    /// A hold not let go yet (no tier picked, nothing recording). A fresh Space press while one is pending means
    /// its key-up was lost: the head drops it (Dictation::drop_stale) rather than swallowing every Space after.
    pub fn pending_hold(&self) -> bool {
        self.events.is_none() && self.released.is_none()
    }

    /// A fresh Space press (not a key repeat): a pending hold whose key-up never came is dropped, doing nothing.
    /// Whether one was.
    pub fn drop_stale(slot: &mut Option<Self>) -> bool {
        if slot.as_ref().is_some_and(Self::pending_hold) {
            *slot = None;
            return true;
        }
        false
    }

    pub fn needs_input(&self) -> bool {
        self.released == Some(Tier::Dictate) && !self.recording()
    }

    pub fn set_input(&mut self, input: picker::Input) {
        self.input = input;
    }

    pub fn rendered(&self) -> &str {
        &self.rendered
    }

    fn compose(&self, words: &str) -> String {
        // An edit to the live suffix makes the visible characters the user's.
        // Consume their part of subsequent cumulative ASR updates exactly once.
        if self.edited_chars > 0 {
            let tail = words
                .char_indices()
                .nth(self.edited_chars)
                .map_or("", |(at, _)| &words[at..]);
            return format!("{}{tail}", self.prefix);
        }
        let gap = if self.prefix.is_empty()
            || self.prefix.ends_with(char::is_whitespace)
            || words.is_empty()
        {
            ""
        } else {
            " "
        };
        format!("{}{gap}{words}", self.prefix)
    }

    /// Return a queued message to the editable part of the composer, before
    /// any live caption. Its final transcript will replace just that caption.
    pub fn restore(active: Option<&mut Self>, current: &str, queued: &str) -> String {
        let append = |draft: &str| {
            if draft.trim().is_empty() {
                queued.to_owned()
            } else {
                format!("{draft}\n\n{queued}")
            }
        };
        let Some(d) = active.filter(|d| d.recording() && d.rendered == current) else {
            return append(current);
        };
        d.prefix = append(&d.prefix);
        d.rendered = d.editor_text(d.preview.text());
        d.rendered.clone()
    }

    /// The box holds `current`: what the user changed in it is theirs.
    fn edited(&mut self, current: &str) {
        if current != self.rendered {
            if self.finishing() && self.edited_chars == 0
                && (!self.preview.text().is_empty() || !self.trailing.is_empty())
                && let Some(spoken) = self.rendered.strip_suffix(&self.trailing)
                && let Some(suffix) = current.strip_prefix(spoken)
            {
                self.trailing = suffix.to_owned();
            } else {
                self.trailing.clear();
                self.edited_chars = self.edited_chars.max(self.preview.text().chars().count());
                self.prefix = current.to_owned();
            }
            self.rendered = current.to_owned();
        }
    }

    /// The composer owns edits (including returning a queued message).
    /// Only replace the suffix produced by this recognizer.
    pub fn poll_editor(&mut self, current: &str) -> Option<Result<SpaceAction, String>> {
        if !self.recording() {
            // Let the editor type a normal space immediately. Only reclaim
            // that space if the user holds the key past the first threshold.
            if current != self.prefix && current.strip_suffix(' ') != Some(self.prefix.as_str()) {
                return Some(Ok(SpaceAction::Draft(String::new())));
            }
            if self.visible() {
                self.rendered.clone_from(&self.prefix);
            } else {
                self.rendered = current.to_owned();
            }
        } else {
            self.edited(current);
        }
        if let Some((at, initial)) = self.closing {
            let t = (at.elapsed().as_secs_f32() / 0.12).min(1.);
            self.expansion = initial * (1. - t * t * (3. - 2. * t));
            if self.expansion == 0. {
                self.label = String::new();
                self.closing = None;
            } else if self.released != Some(Tier::Dictate) {
                return None;
            }
        }
        let action = self.poll();
        if action.is_none() && self.recording() {
            if self.preview.text().is_empty() && self.trailing.is_empty() {
                if self.rendered != self.prefix {
                    self.rendered.clone_from(&self.prefix);
                }
            } else {
                self.rendered = self.editor_text(self.preview.text());
            }
        }
        action
    }

    fn editor_text(&self, words: &str) -> String {
        let mut text = self.compose(words);
        text.push_str(&self.trailing);
        text
    }

    /// Best available draft after an error, including the unanimated part of a partial.
    pub fn recovery_draft(&self) -> String {
        self.editor_text(self.preview.unsent().unwrap_or_default())
    }

    pub fn poll(&mut self) -> Option<Result<SpaceAction, String>> {
        if self.events.is_none() {
            let elapsed = self.started.elapsed();
            let level = self.released.unwrap_or_else(|| self.level(elapsed));
            let Timings { dictate, call, configure, .. } = *timings();
            self.fill = match (self.released, level) {
                (None, Tier::Dictate) => {
                    (elapsed.as_millis() - dictate) as f32 / (call - dictate) as f32
                }
                (None, Tier::Call) => {
                    (elapsed.as_millis() - call) as f32 / (configure - call) as f32
                }
                _ => 0.,
            };
            // (held past hold.abandon with no key-up: taken for one lost, let go of doing nothing, never left to
            // fire whatever it reached on the next Space)
            if self.released.is_none() && elapsed >= timings().abandon {
                self.released = Some(Tier::Tap);
                self.label = String::new();
                self.expansion = 0.;
                self.fill = 0.;
                return Some(Ok(SpaceAction::Draft(String::new())));
            }
            if self.released.is_none() {
                let t = ((elapsed.as_millis().saturating_sub(dictate)) as f32 / 170.).min(1.);
                self.expansion = t * t * (3. - 2. * t);
                self.label = match level {
                    // (→: sends by itself after a pause; without it, Space or Enter sends)
                    Tier::Dictate if self.hands_free => say("speech.dictate_hands_free", &[]),
                    Tier::Dictate => say("speech.dictate", &[]),
                    Tier::Call if self.hands_free => say("speech.call_hands_free", &[]),
                    Tier::Call => say("speech.call", &[]),
                    Tier::Configure => say("speech.configure", &[]),
                    Tier::Tap => String::new(),
                };
                return None;
            }
            return match level {
                Tier::Tap => Some(Ok(SpaceAction::Draft(String::new()))),
                Tier::Call => Some(Ok(SpaceAction::Call)),
                Tier::Configure => Some(Ok(SpaceAction::Configure)),
                Tier::Dictate => self.begin().err().map(|e| Err(e.to_string())),
            };
        };
        // (decided before the recogniser's looked at: it going, or being slow, keeps no message back)
        if std::mem::take(&mut self.asked) {
            return Some(Ok(SpaceAction::Send { now: std::mem::take(&mut self.now) }));
        }
        // (Space held while dictating: the chip says what letting it go does)
        if !self.input_only && self.closing.is_none() {
            let (label, fill, expansion) = self.pressed.hint().unwrap_or_default();
            (self.label, self.fill, self.expansion) = (label, fill, expansion);
        }
        // Read queued phrases before reporting a failure from the separate capture
        // channel. Otherwise an error can hide a final queued on the same tick.
        loop {
            let event = self.events.as_mut().unwrap().try_recv();
            if matches!(event, Ok(Event::SpeechStarted | Event::Partial(_) | Event::Said(_))) {
                self.heard = Some(Instant::now());
            }
            match event {
                Ok(Event::SpeechStarted) => {
                    self.pending_phrases += 1;
                    self.due = None;
                }
                Ok(Event::Partial(s)) => {
                    // (speaking again: the hands-free send waits for the next pause)
                    self.due = None;
                    self.caption = Some((Instant::now(), s.clone()));
                    self.preview.partial(s)
                }
                Ok(Event::Said(s)) => {
                    self.pending_phrases = self.pending_phrases.saturating_sub(1);
                    self.preview.clear();
                    if !s.trim().is_empty() {
                        self.caption = Some((Instant::now(), s.clone()));
                    }
                    let text = self.compose(s.trim());
                    let edited = std::mem::take(&mut self.edited_chars) > 0;
                    // Stopped (Space or the mic button): phrases still decoding keep arriving
                    // till the recognizer's done (Disconnected); each goes into the box.
                    if s.trim().is_empty() || (edited && text == self.prefix) {
                        if self.release.is_none() {
                            continue;
                        }
                        // (noise, or words typed over: the pause before sending starts again)
                        if self.spoke {
                            self.due = Some(Instant::now() + send_after(&self.prefix, timings().pause));
                        }
                        continue;
                    }
                    if self.release.is_none() {
                        self.prefix = text;
                        continue;
                    }
                    // A phrase goes into the box. Only Space or Enter sends it, or, hands-free, a long
                    // enough pause after it. Slash commands stay editable and are never auto-run.
                    if self.hands_free && !self.mic_muted() && !self.input_only && !text.trim_start().starts_with('/') {
                        self.due = Some(Instant::now() + send_after(&text, timings().pause));
                        self.spoke = true;
                    }
                    self.prefix = text;
                    continue;
                }
                Ok(Event::Failed(e)) => return Some(Err(e)),
                Ok(Event::Cut) => self.cut = true,
                Err(state) => {
                    if let Some(errors) = self.errors.as_mut() {
                        while let Ok(event) = errors.try_recv() {
                            if let Event::Failed(message) = event {
                                return Some(Err(message));
                            }
                        }
                    }
                    if matches!(state, mpsc::error::TryRecvError::Empty) {
                        // Match the MLX endpoint limit for in-process recognizers too.
                        if self.drain_started.is_some_and(|at| at.elapsed() >= Duration::from_secs(90)) {
                            return Some(Err(say("speech.dictation_timed_out", &[])));
                        }
                        break;
                    }
                    if self.release.is_some() {
                        return Some(Err(say("speech.dictation_stopped", &[])));
                    }
                    if self.pending_phrases != 0 || self.preview.unsent().is_some() {
                        return Some(Err(say("speech.dictation_cut", &[])));
                    }
                    let mut text = std::mem::take(&mut self.prefix);
                    text.push_str(&std::mem::take(&mut self.trailing));
                    self.rendered.clear();
                    return Some(Ok(SpaceAction::Draft(text)));
                }
                _ => {}
            }
        }
        self.preview.tick();
        if self.pending_phrases == 0 && self.due.is_some_and(|at| Instant::now() >= at)
            && self.preview.text().is_empty()
            && self.release.is_some()
        {
            self.due = None;
            self.spoke = false;
            return Some(Ok(SpaceAction::Send { now: false }));
        }
        None
    }
}

/// How long a message waits for a recogniser that's captioned its last words and then gone quiet: they're sent as
/// captioned. Counted from when its model's loaded. One that's given nothing for them has as long as any dictation's last words (Dictation::poll).
const CAPTIONED: Duration = Duration::from_secs(10);

/// A dictated message on its way out of its box: its words so far, the recogniser's last still to come. They go in
/// this message, never back in a box.
pub struct Leaving {
    words: Dictation,
    since: Instant,
}

impl Leaving {
    /// Its words as heard so far.
    pub fn heard(&self) -> String {
        self.words.recovery_draft()
    }

    /// Its words, once they're all in: what was heard of them, and why that's not all, if the recogniser failed or
    /// never answered.
    pub fn poll(&mut self) -> Option<(String, Option<String>)> {
        match self.words.poll() {
            Some(Ok(SpaceAction::Draft(text))) => return Some((text, None)),
            Some(Err(why)) => return Some((self.heard(), Some(why))),
            _ => {}
        }
        // (every phrase begun before it was sent is in: the recogniser needn't be done, or even loaded, to know it)
        if self.words.cut && self.words.pending_phrases == 0 && self.words.preview.unsent().is_none() {
            return Some((self.heard(), None));
        }
        if self.words.loading.load(Ordering::Relaxed) {
            self.since = Instant::now();
        }
        let captioned = self.words.pending_phrases <= 1 && self.words.preview.unsent().is_some();
        (captioned && self.since.elapsed() >= CAPTIONED)
            .then(|| (self.heard(), Some(say("speech.dictation_timed_out", &[]))))
    }
}

enum Capture {
    Stop,
    /// Into another chat's box: no sound from before it crosses.
    Route(Events),
    /// Into the same box, emptied by a send: what's being said goes on, each word to the message it was begun in.
    Onward(Events),
    /// Words said to a scripted recogniser (Dictation::scripted), in their place among its sends.
    Said(String),
}

/// How loud a silence is at most, beside the loudest of the speech around it.
const QUIET: f32 = 0.04;

/// How loud each 20 ms of it is.
fn loudness(audio: &[f32]) -> impl Iterator<Item = f32> {
    audio.chunks(320).map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt())
}

fn loudest(audio: &[f32]) -> f32 {
    loudness(audio).fold(0., f32::max)
}

/// The middle of a silence there, of a sixth of a second or more.
fn silence(audio: &[f32], near: std::ops::Range<usize>) -> Option<usize> {
    const STEP: usize = 320;
    let loud: Vec<f32> = loudness(audio).collect();
    let most = loudest(audio);
    let (mut best, mut run) = (0..0, 0);
    for at in near.start / STEP..(near.end / STEP).min(loud.len()) {
        run = if loud[at] < most * QUIET { run + 1 } else { 0 };
        if run > best.len() {
            best = at + 1 - run..at + 1;
        }
    }
    (best.len() >= 8).then(|| (best.start + best.end) / 2 * STEP)
}

#[test]
fn a_recording_is_parted_only_in_a_silence() {
    let sound = |seconds: f32, of: f32| vec![of; (seconds * 16000.) as usize];
    let speech = [sound(1., 0.3), sound(0.4, 0.002), sound(1., 0.3)].concat();
    assert!((16000..22400).contains(&silence(&speech, 14000..24000).unwrap()));
    assert_eq!(silence(&speech, 25000..32000), None);
    let running = [sound(1., 0.3), sound(0.06, 0.002), sound(1., 0.3)].concat();
    assert_eq!(silence(&running, 14000..24000), None);
}

enum Decode {
    Frame(streaming::Input),
    Route(Events),
    /// Mid-phrase: the words begun after it are given there.
    Onward(Events),
}

/// How far after a cut a recording may be parted, with no captions to say where its words are.
const AROUND: usize = 6400;

/// Where to part a recording so no word is: its quietest moment there.
fn quietest(audio: &[f32], near: std::ops::Range<usize>) -> usize {
    const STEP: usize = 160;
    let (from, to) = (near.start.min(audio.len()), near.end.min(audio.len()));
    let loud = |at: usize| audio[at.saturating_sub(STEP)..(at + STEP).min(audio.len())].iter().map(|s| s * s).sum::<f32>();
    (from..to).step_by(STEP).min_by(|a, b| loud(*a).total_cmp(&loud(*b))).unwrap_or(from)
}

// Capture and VAD never wait for a decoder. A single worker serializes
// partials and finals so a late preview cannot overwrite the next draft.
fn decode(
    input: picker::Input,
    mut frames: UnboundedReceiver<Decode>,
    mut tx: Events,
    errors: &Events,
    being_loaded: Arc<std::sync::atomic::AtomicBool>,
) -> Result<()> {
    use streaming::Input;
    let mut captions = if streaming::installed() {
        match streaming::decoder() {
            Ok(decoder) => Some(decoder),
            Err(e) if input == picker::Input::Streaming => return Err(e),
            Err(_) => None,
        }
    } else {
        None
    };
    let stream = input == picker::Input::Streaming && captions.is_some();
    // The offline model loaded as dictation is, beside the captions: Parakeet takes a second or more, many on a busy
    // computer, and its captions are NeMo's meanwhile. A failure is told at once, not as the first phrase ends.
    being_loaded.store(!stream, Ordering::Relaxed);
    let mut loading = if stream || input.mlx() {
        None
    } else {
        let (errors, being_loaded) = (errors.clone(), being_loaded.clone());
        Some(std::thread::Builder::new().name("dictation-model".into()).spawn(move || {
            let model = local::asr(input)
                .map_err(|e| {
                    let _ = errors.send(Event::Failed(format!("{e:#}")));
                })
                .ok();
            being_loaded.store(false, Ordering::Relaxed);
            model
        })?)
    };
    let mut model = None;
    // Started as dictation is, beside the captions: a failure is told at once, not as the first phrase ends.
    let mut starting = if input.mlx() {
        let errors = errors.clone();
        Some(std::thread::Builder::new().name("dictation-mlx".into()).spawn(move || {
            let service = mlx::Service::start(&errors)
                .map_err(|e| {
                    let _ = errors.send(Event::Failed(format!("{e:#}")));
                })
                .ok();
            being_loaded.store(false, Ordering::Relaxed);
            service
        })?)
    } else {
        None
    };
    let mut mlx = None;
    let mut audio: Vec<f32> = Vec::new();
    let mut preview_at = 0;
    // (where in the phrase's recording each cut not parted yet is, and where the words after it go)
    let mut cuts = std::collections::VecDeque::<(usize, Events)>::new();
    // (how much of its recording's gone with the messages before)
    let mut gone = 0;
    let mut as_captioned = false;
    // (and the loudest of that)
    let mut most = 0f32;
    while let Some(frame) = frames.blocking_recv() {
        let frame = match frame {
            Decode::Route(next) => {
                tx = next;
                continue;
            }
            Decode::Onward(next) => {
                cuts.push_back((gone + audio.len(), next));
                streaming::Input::Cut
            }
            Decode::Frame(frame) => frame,
        };
        // (let go of, and no message waits for words: nobody's to hear the rest)
        if errors.is_closed() && tx.is_closed() && cuts.iter().all(|(_, next)| next.is_closed()) {
            break;
        }
        let done = matches!(frame, Input::End);
        if !stream && let Input::Audio(chunk) = &frame {
            audio.extend_from_slice(chunk);
        }
        let mut captioned = Vec::new();
        if let Some(decoder) = &mut captions {
            captioned = decoder(frame);
        }
        if stream {
            for event in captioned.into_iter().map(|c| c.event) {
                let said = matches!(event, Event::Said(_));
                let _ = tx.send(event);
                if said && let Some((_, next)) = cuts.pop_front() {
                    tx = next;
                }
            }
            continue;
        }
        // (None: its model isn't there, and it said why as it failed)
        let mut recognise = |audio: &[f32]| -> Result<Option<String>> {
            if audio.is_empty() {
                return Ok(Some(String::new()));
            }
            let text = if input.mlx() {
                if let Some(starting) = starting.take() {
                    mlx = starting.join().ok().flatten();
                }
                let Some(mlx) = &mut mlx else { return Ok(None) };
                match mlx.transcribe(input, audio) {
                    Ok(text) => text,
                    // (stopped, or its files put in anew under it: started once more for the same phrase)
                    Err(first) => {
                        eprintln!("dictation: {first:#}; starting MLX Audio again");
                        *mlx = mlx::Service::start(errors)?;
                        mlx.transcribe(input, audio)?
                    }
                }
            } else {
                if let Some(loading) = loading.take() {
                    model = loading.join().ok().flatten();
                }
                let Some(model) = &model else { return Ok(None) };
                audio.chunks(16000 * 28).map(|s| local::recognize(model, s)).collect::<Vec<_>>().join(" ")
            };
            Ok(Some(if text.starts_with('[') { String::new() } else { text }))
        };
        if captions.is_none() {
            while let Some((cut, _)) = cuts.front() && (done || gone + audio.len() >= cut + AROUND) {
                let (cut, next) = cuts.pop_front().unwrap();
                // (from the recording's start as it is now: a press soon after another may be in what's gone)
                let cut = cut.saturating_sub(gone);
                most = most.max(loudest(&audio));
                let rest = audio.split_off(quietest(&audio, cut.saturating_sub(1600)..cut + AROUND));
                gone += audio.len();
                let Some(text) = recognise(&audio)? else { return Ok(()) };
                let _ = tx.send(Event::Said(text));
                (audio, preview_at, tx) = (rest, 0, next);
            }
        }
        // (its captions say which words are whose. A recording parted in a silence is recognised as ever; one that would be
        // parted in running speech isn't, these models losing words at such an edge: its phrase is given as captioned)
        let mut captioned = captioned.into_iter().peekable();
        while !cuts.is_empty() && let Some(said) = captioned.next_if(|c| matches!(c.event, Event::Said(_))) {
            let Event::Said(words) = said.event else { unreachable!() };
            let (cut, next) = cuts.pop_front().unwrap();
            // (from the recording's start as it is now: a press soon after another may be in what's gone)
            let [last, word] = [said.last, said.next].map(|word| word.map(|at| at.saturating_sub(gone)));
            let cut = cut.saturating_sub(gone);
            // (nothing said before it: all of the recording's the next's)
            if words.is_empty() {
                let _ = tx.send(Event::Said(words));
                tx = next;
                continue;
            }
            let at = match word {
                None if done => Some(audio.len()),
                None => silence(&audio, cut.max(last.unwrap_or(0))..audio.len()).or(Some(audio.len())),
                Some(word) => silence(&audio, cut.saturating_sub(4800).max(last.unwrap_or(0))..word + 1600),
            };
            as_captioned |= at.is_none();
            most = most.max(loudest(&audio));
            let rest = audio.split_off(at.or(word).unwrap_or(0).min(audio.len()));
            gone += audio.len();
            let text = if as_captioned { Some(words) } else { recognise(&audio)? };
            let Some(text) = text else { return Ok(()) };
            let _ = tx.send(Event::Said(text));
            (audio, preview_at, tx) = (rest, 0, next);
        }
        if done {
            let text = match captioned.next().map(|c| c.event) {
                Some(Event::Said(words)) if as_captioned => Some(words),
                // (nothing said since the last: a recogniser given a silence makes words up)
                _ if loudest(&audio) < most * QUIET => Some(String::new()),
                _ => recognise(&audio)?,
            };
            let Some(text) = text else { return Ok(()) };
            let _ = tx.send(Event::Said(text));
            audio.clear();
            (preview_at, gone, as_captioned, most) = (0, 0, false, 0.);
        } else if !cuts.is_empty() {
            // (its captions are of both messages till they're parted)
        } else if captions.is_some() {
            for event in captioned.map(|c| c.event) {
                if matches!(event, Event::Partial(_)) {
                    let _ = tx.send(event);
                }
            }
        // (an MLX input's own model writes its phrases whole: no other is loaded in its place for a caption)
        } else if !input.mlx() && input.transducer().is_none()
            && audio.len() >= preview_at + 16000 && frames.is_empty()
        {
            preview_at = audio.len();
            let text = recognise(&audio)?.unwrap_or_default();
            if !text.is_empty() {
                let _ = tx.send(Event::Partial(text));
            }
        }
    }
    Ok(())
}

fn transcribe(
    input: picker::Input,
    end: channel::Receiver<Capture>,
    mut tx: Events,
    errors: &Events,
    being_loaded: Arc<std::sync::atomic::AtomicBool>,
    mut frames: mpsc::Receiver<Vec<f32>>,
) -> Result<()> {
    let (live, rx) = mpsc::unbounded_channel();
    let sink = errors.clone();
    let first = tx.clone();
    std::thread::Builder::new()
        .name("dictation-decode".into())
        .spawn(move || {
            if let Err(e) = decode(input, rx, first, &sink, being_loaded) {
                let _ = sink.send(Event::Failed(format!("{e:#}")));
            }
        })?;
    let detector = local::vad(false)?;
    let mut pending = Vec::with_capacity(832);
    let mut preroll = Vec::new();
    let mut speaking = false;
    loop {
        let command = match end.recv_timeout(Duration::from_millis(10)) {
            Ok(command) => Some(command),
            // (let go of, as by Escape: what's still being said may be a message's sent just before, so it's ended like Stop)
            Err(channel::RecvTimeoutError::Disconnected) => Some(Capture::Stop),
            Err(_) => None,
        };
        // Bound this batch to what had already arrived at the route boundary.
        // Samples arriving during a slow VAD pass belong to the next batch.
        for _ in 0..frames.len() {
            let Ok(frame) = frames.try_recv() else { break };
            pending.extend(frame.chunks_exact(3).map(|s| (s[0] + s[1] + s[2]) / 3.));
            while pending.len() >= 512 {
                detector.accept_waveform(&pending[..512]);
                preroll.extend(pending.drain(..512));
                if !speaking && (detector.detected() || !detector.is_empty()) {
                    speaking = true;
                    let _ = tx.send(Event::SpeechStarted);
                }
                if speaking {
                    live.send(Decode::Frame(streaming::Input::Audio(std::mem::take(&mut preroll))))
                        .with_context(|| say("speech.recognition_stopped", &[]))?;
                } else if preroll.len() > 8192 {
                    // Retain about half a second before onset, even after long silences.
                    preroll.drain(..512);
                }
                if !detector.is_empty() {
                    detector.pop();
                    live.send(Decode::Frame(streaming::Input::End))
                        .with_context(|| say("speech.recognition_stopped", &[]))?;
                    speaking = false;
                }
            }
        }
        if let Some(Capture::Onward(next)) = command {
            let _ = tx.send(Event::Cut);
            tx = next;
            // (nothing said: what the detector's heard so far may be a word's beginning, which is the next message's)
            let at = if speaking {
                let _ = tx.send(Event::SpeechStarted);
                Decode::Onward(tx.clone())
            } else {
                Decode::Route(tx.clone())
            };
            live.send(at).with_context(|| say("speech.recognition_stopped", &[]))?;
            continue;
        }
        if command.is_some() || frames.is_closed() {
            if speaking {
                live.send(Decode::Frame(streaming::Input::Audio(std::mem::take(&mut pending))))
                    .with_context(|| say("speech.recognition_stopped", &[]))?;
                live.send(Decode::Frame(streaming::Input::End))
                    .with_context(|| say("speech.recognition_stopped", &[]))?;
            }
            let _ = tx.send(Event::Cut);
            if let Some(Capture::Route(next)) = command {
                // A route change is a phrase boundary even mid-word. Neither the
                // detector's history nor its pre-roll may cross into the new chat.
                detector.reset();
                pending.clear();
                preroll.clear();
                speaking = false;
                tx = next;
                live.send(Decode::Route(tx.clone())).with_context(|| say("speech.recognition_stopped", &[]))?;
                continue;
            }
            return Ok(());
        }
    }
}
/// A recogniser with no microphone, for tests and scenes: it hears what it's told, and closes, decodes and routes
/// phrases much as `transcribe` does (a phrase ends after the detector's pause, or at once at a route or a stop, and
/// its final words come `decode` later; at a send, all said by then is the message's at once, where the real one hears on
/// a moment to know: a_press_anywhere… is for that). Its captions run a word behind, as a streaming recogniser's do.
pub struct Speaker(channel::Sender<Capture>, Arc<std::sync::atomic::AtomicBool>);

impl Speaker {
    pub fn say(&self, words: &str) {
        let _ = self.0.send(Capture::Said(words.to_owned()));
    }

    /// The recogniser fails from here on: a phrase it's hearing is never given.
    pub fn lose(&self) {
        self.1.store(true, Ordering::Relaxed);
    }
}

/// What dictation hears in place of the microphone, for scenes and checks: 48 kHz mono samples.
static RECORDING: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();

/// A recording heard as if it were being said, then silence until the dictation's let go of.
fn play(samples: &[f32], mic: mpsc::Sender<Vec<f32>>) {
    const FRAME: usize = 1440;
    let start = Instant::now();
    for (n, frame) in samples.chunks_exact(FRAME).chain(std::iter::repeat(&[0.; FRAME][..])).enumerate() {
        if mic.blocking_send(frame.to_vec()).is_err() {
            return;
        }
        std::thread::sleep((Duration::from_millis(30) * (n as u32 + 1)).saturating_sub(start.elapsed()));
    }
}

impl Dictation {
    /// Every dictation from here on hears `file` (48 kHz mono, 16-bit samples) and never opens the microphone; all
    /// else about it is as a person's is: its check, detector, captions and recogniser.
    pub fn hear(file: &std::path::Path) -> Result<()> {
        let pcm = std::fs::read(file).with_context(|| file.display().to_string())?;
        let samples = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.).collect();
        let _ = RECORDING.set(samples);
        Ok(())
    }

    pub fn scripted(draft: &str, decode: Duration) -> (Self, Speaker) {
        let mut gesture = Self::gesture(draft);
        let (release, control) = channel::channel();
        let words = release.clone();
        let lost = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let losing = lost.clone();
        let (mut tx, events) = mpsc::unbounded_channel();
        gesture.events = Some(events);
        gesture.release = Some(release);
        gesture.released = Some(Tier::Dictate);
        gesture.received.store(true, Ordering::Relaxed);
        std::thread::spawn(move || {
            let mut speaking: Option<(String, Instant)> = None;
            loop {
                let command = match control.recv_timeout(Duration::from_millis(5)) {
                    Ok(command) => Some(command),
                    // (let go of unstopped)
                    Err(channel::RecvTimeoutError::Timeout) if tx.is_closed() => return,
                    Err(channel::RecvTimeoutError::Timeout) => None,
                    Err(_) => return,
                };
                if let Some(Capture::Said(mut words)) = command {
                    // (speaking again before the detector's pause is up: the same phrase, longer)
                    if let Some((said, _)) = &speaking {
                        words = format!("{said} {words}").trim_start().to_owned();
                    }
                    if speaking.is_none() {
                        let _ = tx.send(Event::SpeechStarted);
                    }
                    if let Some((caption, _)) = words.rsplit_once(' ') {
                        let _ = tx.send(Event::Partial(caption.to_owned()));
                    }
                    speaking = Some((words, Instant::now()));
                    continue;
                }
                let spoken = speaking.is_some();
                if command.is_some() {
                    let _ = tx.send(Event::Cut);
                }
                if speaking.as_ref().is_some_and(|(_, at)| command.is_some() || at.elapsed() >= pause()) {
                    std::thread::sleep(decode);
                    let (said, _) = speaking.take().unwrap();
                    if !losing.load(Ordering::Relaxed) {
                        let _ = tx.send(Event::Said(said));
                    }
                }
                match command {
                    Some(Capture::Route(next)) => tx = next,
                    Some(Capture::Onward(next)) => {
                        tx = next;
                        // (as the real one's: the same phrase, its next word the next message's)
                        if spoken {
                            let _ = tx.send(Event::SpeechStarted);
                            speaking = Some((String::new(), Instant::now()));
                        }
                    }
                    Some(Capture::Stop) => return,
                    Some(Capture::Said(_)) | None => {}
                }
            }
        });
        (gesture, Speaker(words, lost))
    }
}

#[test]
fn space_tiers_are_exclusive_and_key_up_latches() {
    for (ms, expected) in [
        (0, Tier::Tap),
        (189, Tier::Tap),
        (190, Tier::Dictate),
        (849, Tier::Dictate),
        (850, Tier::Call),
        (1649, Tier::Call),
        (1650, Tier::Configure),
    ] {
        assert_eq!(tier(Duration::from_millis(ms)), expected);
    }
    for (held, action) in [
        (0, SpaceAction::Draft(String::new())),
        (1000, SpaceAction::Call),
        (2000, SpaceAction::Configure),
    ] {
        let mut d = Dictation::press(picker::Input::Streaming);
        d.started -= Duration::from_millis(held);
        if held == 2000 {
            assert!(d.poll().is_none());
            assert_eq!(d.label, "Configure");
        }
        d.release();
        d.started -= Duration::from_secs(3);
        assert_eq!(d.poll(), Some(Ok(action)));
        assert!(d.events.is_none());
    }
}

#[test]
fn hold_hint_restarts_at_call_and_clears_on_release() {
    let mut d = Dictation::press(picker::Input::Streaming);
    for (ms, hint) in [(520, "Dictate"), (1250, "Call")] {
        d.started = Instant::now() - Duration::from_millis(ms);
        assert!(d.poll().is_none());
        assert_eq!(d.label, hint);
        assert!((d.fill - 0.5).abs() < 0.05);
    }
    d.release();
    assert_eq!(d.poll(), Some(Ok(SpaceAction::Call)));
    assert_eq!(d.fill, 0.);
}

/// A recording session with no microphone: its events fed by the test.
#[cfg(test)]
fn recording(mut d: Dictation) -> (Dictation, mpsc::UnboundedSender<Event>) {
    let (stop, control) = channel::channel();
    let (tx, events) = mpsc::unbounded_channel();
    // (kept: a send routes what's said next elsewhere)
    std::mem::forget(control);
    d.received.store(true, Ordering::Relaxed);
    d.release = Some(stop);
    d.events = Some(events);
    d.released = Some(Tier::Dictate);
    (d, tx)
}

#[cfg(test)]
const SENT: Option<Result<SpaceAction, String>> = Some(Ok(SpaceAction::Send { now: false }));

/// What's left a box, once its last words are in.
#[cfg(test)]
fn settled(mut leaving: Leaving) -> (String, Option<String>) {
    let start = Instant::now();
    loop {
        if let Some(done) = leaving.poll() { return done; }
        assert!(start.elapsed() < Duration::from_secs(10), "never settled");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Hands-free: as if the pause before sending had gone by.
#[cfg(test)]
fn waited(d: &mut Dictation) {
    assert!(d.due.is_some(), "a send waiting");
    d.due = Some(Instant::now() - Duration::from_millis(1));
}

#[test]
fn a_pause_never_sends_space_does_and_dictation_goes_on() {
    let (mut d, tx) = recording(Dictation::gesture("Typed"));
    d.received.store(false, Ordering::Relaxed);
    assert!(!d.receiving());
    d.received.store(true, Ordering::Relaxed);
    assert!(d.receiving());
    tx.send(Event::Said("spoken words.".into())).unwrap();
    assert_eq!(d.poll_editor("Typed"), None);
    assert_eq!(d.rendered(), "Typed spoken words.");
    assert!(d.due.is_none());
    tx.send(Event::Said("more".into())).unwrap();
    assert_eq!(d.poll_editor("Typed spoken words."), None);
    // Space held or Enter, mid-phrase: sent at the next look, and dictation goes on listening for the next message.
    tx.send(Event::Partial("la".into())).unwrap();
    assert_eq!(d.poll_editor("Typed spoken words. more"), None);
    d.send();
    assert_eq!(d.poll_editor(&d.rendered.clone()), SENT);
    assert!(d.listening() && d.receiving());
    // (asked for once, sent once)
    assert_eq!(d.poll_editor(&d.rendered.clone()), None);
    drop(tx);

    // The mic button: stops, keeping the words.
    let (mut d, tx) = recording(Dictation::gesture(""));
    d.release();
    tx.send(Event::Said("spoken words".into())).unwrap();
    drop(tx);
    assert_eq!(d.poll(), Some(Ok(SpaceAction::Draft("spoken words".into()))));

    // Inbox and Feedback boxes have nothing to send to: Space only stops there.
    let (mut d, tx) = recording(Dictation::input_only("", true));
    d.send();
    tx.send(Event::Said("note".into())).unwrap();
    drop(tx);
    assert_eq!(d.poll(), Some(Ok(SpaceAction::Draft("note".into()))));
}

#[test]
fn endings_set_the_hands_free_wait() {
    for (text, expected) in [
        ("I went home.", Ending::Finished),
        ("is it done?", Ending::Finished),
        ("ship it", Ending::Unsure),
        ("fix the build", Ending::Unsure),
        ("and then", Ending::Unsure),
        ("fix the", Ending::Unfinished),
        ("I want to", Ending::Unfinished),
        ("first,", Ending::Unfinished),
        ("so...", Ending::Unfinished),
        ("we'll see and", Ending::Unfinished),
        ("I'm", Ending::Unfinished),
        ("I’m", Ending::Unfinished),
        ("um", Ending::Unfinished),
    ] {
        assert_eq!(ending(text), expected, "{text}");
    }
    let t = timings();
    assert!(t.finished < t.unsure && t.unsure < t.unfinished);
    assert_eq!(t.unfinished, Duration::from_secs(12));
    assert_eq!(send_after("fix the", t.pause), t.unfinished - t.pause);
}

#[test]
fn a_send_waits_for_nothing_and_a_pause_for_every_started_phrase() {
    let (mut d, tx) = recording(Dictation::gesture(""));
    tx.send(Event::SpeechStarted).unwrap();
    d.send();
    assert_eq!(d.poll_editor(""), SENT);
    let mut slot = Some(d);
    let mut leaving = Dictation::leave(&mut slot, "", true).unwrap();
    assert!(slot.is_none());
    assert_eq!(leaving.poll(), None);
    tx.send(Event::Said("ready".into())).unwrap();
    drop(tx);
    assert_eq!(settled(leaving), ("ready".into(), None));

    let (mut d, tx) = recording(Dictation::hands_free(""));
    tx.send(Event::SpeechStarted).unwrap();
    tx.send(Event::SpeechStarted).unwrap();
    tx.send(Event::Said("first".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    d.due = Some(Instant::now());
    assert_eq!(d.poll_editor("first"), None);
    tx.send(Event::Said("second".into())).unwrap();
    assert_eq!(d.poll_editor("first"), None);
    d.due = Some(Instant::now());
    assert_eq!(d.poll_editor("first second"), SENT);
}

#[test]
fn speaking_again_after_a_send_is_another_message() {
    // Let go mid-phrase, and speaking again before the detector's pause is up.
    let (d, speaker) = Dictation::scripted("Typed", Duration::from_millis(60));
    let mut slot = Some(d);
    let look = |slot: &mut Option<Dictation>, text: &mut String, wait: u64| {
        let until = Instant::now() + Duration::from_millis(wait);
        while Instant::now() < until {
            assert_eq!(slot.as_mut().unwrap().poll_editor(text), None);
            *text = slot.as_ref().unwrap().rendered().to_owned();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let mut text = "Typed".to_owned();
    speaker.say("one two three");
    look(&mut slot, &mut text, 200);
    assert_eq!(text, "Typed one two");
    slot.as_mut().unwrap().send();
    assert_eq!(slot.as_mut().unwrap().poll_editor(&text), SENT);
    let asked = Instant::now();
    let leaving = Dictation::leave(&mut slot, &text, false).unwrap();
    // (at once, with what's been heard; the box's dictation starts from nothing)
    assert!(asked.elapsed() < Duration::from_millis(30));
    assert_eq!(leaving.heard(), "Typed one two");
    assert!(slot.as_ref().unwrap().listening() && slot.as_ref().unwrap().rendered().is_empty());
    speaker.say("four five");
    text.clear();
    look(&mut slot, &mut text, 1200);
    assert_eq!(text, "four five");
    assert_eq!(settled(leaving), ("Typed one two three".into(), None));
}

#[test]
fn each_message_has_what_was_said_before_it() {
    // (said and sent with no time between, however busy the recogniser is)
    let (d, speaker) = Dictation::scripted("", Duration::from_millis(20));
    let mut slot = Some(d);
    let sent: Vec<_> = (0..8)
        .map(|n| {
            speaker.say(&format!("message {n}"));
            Dictation::leave(&mut slot, "", false).unwrap()
        })
        .collect();
    for (n, leaving) in sent.into_iter().enumerate() {
        assert_eq!(settled(leaving), (format!("message {n}"), None));
    }
}

#[test]
fn a_message_with_nothing_said_for_it_waits_for_no_recogniser() {
    // (typed while dictation listens, no word said: the decoder still loading, or busy, is nothing to it)
    let (mut d, tx) = recording(Dictation::gesture("typed"));
    assert_eq!(d.poll_editor("typed"), None);
    let mut leaving = Dictation::leave(&mut Some(d), "typed", true).unwrap();
    assert_eq!(leaving.poll(), None, "a word just begun may still be told of");
    tx.send(Event::Cut).unwrap();
    assert_eq!(leaving.poll(), Some(("typed".into(), None)));
    // (one begun before the send is waited for)
    let (mut d, tx) = recording(Dictation::gesture("typed"));
    assert_eq!(d.poll_editor("typed"), None);
    let mut leaving = Dictation::leave(&mut Some(d), "typed", true).unwrap();
    tx.send(Event::SpeechStarted).unwrap();
    tx.send(Event::Cut).unwrap();
    assert_eq!(leaving.poll(), None);
    tx.send(Event::Said("too".into())).unwrap();
    assert_eq!(leaving.poll(), Some(("typed too".into(), None)));
    // (the microphone not on yet: at once)
    let (mut d, _tx) = recording(Dictation::gesture("typed"));
    d.received.store(false, Ordering::Relaxed);
    assert_eq!(d.poll_editor("typed"), None);
    assert_eq!(Dictation::leave(&mut Some(d), "typed", true).unwrap().poll(), Some(("typed".into(), None)));
}

#[test]
fn a_message_whose_last_words_never_come_goes_with_what_was_heard() {
    for (state, waited) in [("captioned", CAPTIONED), ("unheard", Duration::from_secs(90)), ("failed", Duration::ZERO)] {
        let (mut d, tx) = recording(Dictation::gesture("typed"));
        tx.send(Event::SpeechStarted).unwrap();
        if state != "unheard" { tx.send(Event::Partial("last".into())).unwrap(); }
        assert_eq!(d.poll_editor("typed"), None);
        let current = d.rendered().to_owned();
        let mut leaving = Dictation::leave(&mut Some(d), &current, true).unwrap();
        if state == "failed" {
            drop(tx);
        } else {
            // (still to come, till it's been too long: not counted while its model's still loading)
            assert_eq!(leaving.poll(), None, "{state}");
            if state == "captioned" {
                leaving.words.loading.store(true, Ordering::Relaxed);
                leaving.since = Instant::now() - waited;
                assert_eq!(leaving.poll(), None);
                leaving.words.loading.store(false, Ordering::Relaxed);
                assert_eq!(leaving.poll(), None);
            }
            leaving.since = Instant::now() - waited;
            leaving.words.drain_started = Some(leaving.since);
        }
        let (text, why) = leaving.poll().expect(state);
        assert_eq!(text, if state == "unheard" { "typed" } else { "typed last" });
        assert!(why.is_some(), "{state}");
    }
}

#[test]
fn a_send_refused_leaves_the_words_in_the_box() {
    for card in [false, true] {
        let (mut d, _tx) = recording(Dictation::gesture("words"));
        if card { d.send_from_card() } else { d.send() }
        assert_eq!(d.poll_editor("words"), SENT);
        assert!(d.listening());
        assert_eq!(d.poll_editor("words"), None);
        assert_eq!(d.rendered(), "words");
    }
}

#[test]
fn hands_free_sends_after_a_pause_and_speaking_again_waits() {
    let (mut d, tx) = recording(Dictation::hands_free(""));
    tx.send(Event::Said("fix the".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    let due = d.due.unwrap() - Instant::now();
    assert!(due > Duration::from_secs(10), "{due:?}");
    // Speaking again: no send till the next pause.
    tx.send(Event::Partial("build".into())).unwrap();
    assert_eq!(d.poll_editor("fix the"), None);
    assert!(d.due.is_none());
    // Noise (nothing said): the wait starts again.
    tx.send(Event::Said("".into())).unwrap();
    assert_eq!(d.poll_editor(d.rendered.clone().as_str()), None);
    assert!(d.due.is_some());
    tx.send(Event::Said("build.".into())).unwrap();
    assert_eq!(d.poll_editor("fix the"), None);
    assert_eq!(d.rendered(), "fix the build.");
    assert!(d.due.unwrap() - Instant::now() < Duration::from_secs(5));
    waited(&mut d);
    assert_eq!(d.poll_editor("fix the build."), SENT);
    let mut slot = Some(d);
    assert_eq!(Dictation::leave(&mut slot, "fix the build.", false).unwrap().heard(), "fix the build.");
    // (sent: nothing waits, and noise doesn't send an empty box)
    let (mut d, tx) = recording(slot.unwrap());
    tx.send(Event::Said("".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    assert!(d.due.is_none());
    // Slash commands are never sent by themselves.
    tx.send(Event::Said("/compact".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    assert!(d.due.is_none());
    // Space held still sends it, and listening goes on.
    d.send();
    assert_eq!(d.poll_editor("/compact"), SENT);
    assert!(d.listening());
    drop(tx);
}

/// Space (Shift+Space: `now`) let go, `held` after it went down, while dictating.
#[cfg(test)]
fn let_go(d: Dictation, held: Duration, now: bool) -> Dictation {
    let mut d = d;
    d.press_send(now);
    d.pressed.0 = d.pressed.0.map(|(at, now)| (at - held, now));
    let mut slot = Some(d);
    assert!(Dictation::key_up(&mut slot));
    slot.unwrap()
}

#[test]
fn space_held_sends_shift_space_held_sends_now_and_a_short_press_does_nothing() {
    let t = timings();
    // Let go before it's reached: nothing; still dictating.
    let (mut d, tx) = recording(Dictation::gesture(""));
    tx.send(Event::Said("short".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    let mut d = let_go(d, t.send / 2, false);
    assert!(d.listening());
    assert_eq!(d.poll_editor("short"), None);

    // Space held: sent (queued if the chat's at a turn).
    let mut d = let_go(d, t.send, false);
    drop(tx);
    assert_eq!(d.poll_editor("short"), SENT);

    // Shift+Space held: sent now.
    let (mut d, tx) = recording(Dictation::gesture(""));
    tx.send(Event::Said("urgent".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    let mut d = let_go(d, t.send, true);
    drop(tx);
    assert_eq!(d.poll_editor("urgent"), Some(Ok(SpaceAction::Send { now: true })));
}

#[test]
fn a_lost_key_up_leaves_no_stale_send() {
    // Space+Shift held long, its key-up lost; then a short press: nothing, not a stale Send now.
    let (mut d, _tx) = recording(Dictation::gesture("words"));
    d.press_send(true);
    d.pressed.0 = d.pressed.0.map(|(at, now)| (at - timings().send * 2, now));
    let mut d = let_go(d, Duration::ZERO, false);
    assert!(!d.asked && !d.now);
    assert_eq!(d.poll_editor("words"), None);
}

#[test]
fn the_chip_names_what_letting_space_go_does() {
    let t = timings();
    for (now, label) in [(false, "Send"), (true, "Send now")] {
        let (mut d, _tx) = recording(Dictation::gesture(""));
        d.press_send(now);
        d.pressed.0 = d.pressed.0.map(|(at, now)| (at - t.send / 2, now));
        d.poll_editor("");
        assert_eq!(d.label, label);
        assert!((d.fill - 0.5).abs() < 0.05);
        d.pressed.0 = d.pressed.0.map(|(at, now)| (at - t.send, now));
        d.poll_editor("");
        assert_eq!((d.label.as_str(), d.fill, d.expansion), (label, 1., 1.));
        let mut slot = Some(d);
        Dictation::key_up(&mut slot);
        assert_eq!(slot.unwrap().label, "");
    }
}

#[test]
fn a_lost_key_up_never_leaves_space_swallowed() {
    // A fresh press while a hold's pending: its key-up was lost; dropped, doing nothing.
    let mut slot = Some(Dictation::gesture(""));
    slot.as_mut().unwrap().started -= Duration::from_millis(2000);
    assert!(slot.as_ref().unwrap().pending_hold());
    assert!(Dictation::drop_stale(&mut slot));
    assert!(slot.is_none());
    // (one let go, or recording, isn't stale)
    let mut released = Dictation::gesture("");
    released.release();
    let mut slot = Some(released);
    assert!(!Dictation::drop_stale(&mut slot));
    // Held past hold.abandon with no key-up: let go of, doing nothing (never Configure on the next Space).
    let mut d = Dictation::gesture("");
    d.started -= timings().abandon;
    assert_eq!(d.poll(), Some(Ok(SpaceAction::Draft(String::new()))));
    assert_eq!(d.label, "");
    assert!(!d.pending_hold());
}

#[test]
fn the_cards_send_goes_on_listening_and_never_jumps_the_queue() {
    let (mut d, tx) = recording(Dictation::gesture("Typed"));
    let (control, rx) = channel::channel();
    d.release = Some(control);
    tx.send(Event::SpeechStarted).unwrap();
    tx.send(Event::Said("first".into())).unwrap();
    tx.send(Event::SpeechStarted).unwrap();
    assert_eq!(d.poll_editor("Typed"), None);
    d.now = true;
    d.send_from_card();
    assert_eq!(d.poll_editor("Typed first"), SENT);
    let mut slot = Some(d);
    let leaving = Dictation::leave(&mut slot, "Typed first", false).unwrap();
    let mut d = slot.unwrap();
    assert!(d.listening());
    let Capture::Onward(next) = rx.try_recv().unwrap() else { panic!() };
    // (the phrase in flight is the message's, what's said after it the box's)
    tx.send(Event::Said("last".into())).unwrap();
    drop(tx);
    next.send(Event::Said("next".into())).unwrap();
    assert_eq!(settled(leaving), ("Typed first last".into(), None));
    assert_eq!(d.poll_editor(""), None);
    assert_eq!(d.rendered(), "next");
}

#[test]
fn edits_to_a_caption_leave_with_its_message() {
    for (current, expected) in [
        ("", "ing."),
        ("Please deploy to stag", "Please deploy to staging."),
    ] {
        let (mut d, tx) = recording(Dictation::gesture(""));
        tx.send(Event::Partial("deploy to stag".into())).unwrap();
        for _ in 0..20 {
            assert_eq!(d.poll_editor(&d.rendered.clone()), None);
        }
        assert_eq!(d.rendered(), "deploy to stag");
        let leaving = Dictation::leave(&mut Some(d), current, true).unwrap();
        tx.send(Event::Said("deploy to staging.".into())).unwrap();
        drop(tx);
        assert_eq!(settled(leaving), (expected.into(), None));
    }
}

#[test]
fn stalled_or_failed_decoders_keep_the_best_draft() {
    for failure in ["timeout", "error", "disconnect"] {
        let (mut d, tx) = recording(Dictation::gesture("typed"));
        d.release();
        tx.send(Event::Said("first".into())).unwrap();
        tx.send(Event::Partial("last".into())).unwrap();
        match failure {
            "timeout" => d.drain_started = Some(Instant::now() - Duration::from_secs(91)),
            "error" => {
                let (errors, rx) = mpsc::unbounded_channel();
                d.errors = Some(rx);
                errors.send(Event::Failed("offline".into())).unwrap();
            }
            _ => drop(tx),
        }
        assert!(matches!(d.poll_editor("typed"), Some(Err(_))));
        assert_eq!(d.recovery_draft(), "typed first last");
    }
}

#[test]
fn the_cards_send_respects_pause_and_draft_only_inputs() {
    let (mut d, tx) = recording(Dictation::hands_free(""));
    tx.send(Event::Said("ready".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    d.toggle_mute();
    d.send_from_card();
    assert_eq!(d.poll_editor("ready"), SENT);

    let (mut d, tx) = recording(Dictation::input_only("feedback", true));
    d.send_from_card();
    drop(tx);
    assert_eq!(d.poll_editor("feedback"), Some(Ok(SpaceAction::Draft("feedback".into()))));
}

#[test]
fn a_stopped_dictation_gives_the_box_back_at_once() {
    // Stopped (Space, Enter, the mic button) while its recognizer's still finishing: no longer listening, so the
    // send button and Space are the box's again, even before its last words come.
    let (mut d, tx) = recording(Dictation::gesture("typed"));
    assert!(d.listening() && !d.finishing());
    d.release();
    assert!(!d.listening() && d.finishing());
    // (Space pressed meanwhile starts nothing)
    d.press_send(false);
    assert!(d.pressed.0.is_none());
    tx.send(Event::Said("late".into())).unwrap();
    drop(tx);
    assert_eq!(d.poll_editor("typed"), Some(Ok(SpaceAction::Draft("typed late".into()))));
}

#[test]
fn hold_hint_names_hands_free() {
    let mut d = Dictation::hands_free("");
    d.started -= Duration::from_millis(400);
    assert!(d.poll_editor("").is_none());
    assert_eq!(d.label, "Dictate →");
    d.started -= Duration::from_millis(700);
    assert!(d.poll_editor("").is_none());
    assert_eq!(d.label, "Call →");
}

#[test]
fn preview_only_reveals_spoken_words() {
    let mut d = Dictation::press(picker::Input::Streaming);
    let (tx, events) = mpsc::unbounded_channel();
    d.events = Some(events);
    tx.send(Event::Status("Listening".into())).unwrap();
    assert!(d.poll().is_none());
    assert_eq!(d.preview.text(), "");
    tx.send(Event::Partial("hello world".into())).unwrap();
    d.poll();
    assert_eq!(d.preview.text(), "he");
    tx.send(Event::Status("Transcribing".into())).unwrap();
    for _ in 0..15 {
        d.poll();
    }
    assert_eq!(d.preview.text(), "hello world");
}

#[test]
#[ignore = "uses the installed local voice models"]
fn recorded_speech_sends_or_stays_editable() {
    let wave =
        sherpa_onnx::Wave::read(&local::path(local::ASR, "test_wavs/0.wav").unwrap()).unwrap();
    for input in [
        picker::Input::Streaming,
        picker::Input::Whisper,
        picker::Input::WhisperMlx,
    ] {
        for manual in [false, true] {
            let (mic, frames) = mpsc::channel(2048);
            let count = 1;
            for _ in 0..count {
                for chunk in wave.samples().chunks(320) {
                    mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect())
                        .unwrap();
                }
                for _ in 0..65 {
                    mic.try_send(vec![0.; 960]).unwrap();
                }
            }
            let (release, end) = channel::channel();
            let (tx, events) = mpsc::unbounded_channel();
            let mut d = Dictation::press(input);
            d.release = Some(release);
            d.events = Some(events);
            d.released = Some(Tier::Dictate);
            drop(mic);
            let text = if manual {
                d.release();
                transcribe(input, end, tx.clone(), &tx, Default::default(), frames).unwrap();
                drop(tx);
                loop {
                    match d.poll() {
                        Some(Ok(SpaceAction::Draft(text))) => break text,
                        None => std::thread::sleep(Duration::from_millis(10)),
                        other => panic!("unexpected {other:?} for {input:?}"),
                    }
                }
            } else {
                d.send();
                assert_eq!(d.poll(), SENT);
                let leaving = Dictation::leave(&mut Some(d), "", true).unwrap();
                transcribe(input, end, tx.clone(), &tx, Default::default(), frames).unwrap();
                drop(tx);
                let start = Instant::now();
                let mut leaving = leaving;
                loop {
                    if let Some((text, why)) = leaving.poll() {
                        assert_eq!(why, None);
                        break text;
                    }
                    assert!(start.elapsed() < Duration::from_secs(60));
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            assert!(text.to_lowercase().contains("early"), "{input:?} {text}");
        }
    }
}

#[test]
fn restored_message_can_be_extended_across_sends() {
    let (mut d, tx) = recording(Dictation::hands_free("first"));
    d.started -= Duration::from_secs(300);
    tx.send(Event::Said("part".into())).unwrap();
    assert_eq!(d.poll_editor("first"), None);
    waited(&mut d);
    assert_eq!(
        d.poll_editor("first part"),
        SENT
    );
    let mut slot = Some(d);
    Dictation::leave(&mut slot, "first part", false).unwrap();
    let (mut d, tx) = recording(slot.unwrap());
    assert_eq!(d.rendered(), "");
    let restored = Dictation::restore(Some(&mut d), "", "first part");
    assert_eq!(restored, "first part");
    assert!(d.poll_editor(&restored).is_none());
    tx.send(Event::Partial("second".into())).unwrap();
    assert!(d.poll_editor(&restored).is_none());
    assert_eq!(d.rendered(), "first part s");
    tx.send(Event::Said("second part".into())).unwrap();
    assert_eq!(d.poll_editor("first part s"), None);
    waited(&mut d);
    assert_eq!(
        d.poll_editor("first part second part"),
        SENT
    );
    let mut slot = Some(d);
    Dictation::leave(&mut slot, "first part second part", false).unwrap();
    let (mut d, tx) = recording(slot.unwrap());
    tx.send(Event::Said("".into())).unwrap();
    assert!(d.poll_editor("").is_none());
    tx.send(Event::Partial("live".into())).unwrap();
    d.poll_editor("");
    assert_eq!(d.rendered(), "l");
    let restored = Dictation::restore(Some(&mut d), "l", "restored");
    assert_eq!(restored, "restored l");
    d.release();
    tx.send(Event::Said("live".into())).unwrap();
    drop(tx);
    assert_eq!(
        d.poll_editor(&restored),
        Some(Ok(SpaceAction::Draft("restored live".into())))
    );
}

#[test]
fn tap_keeps_native_space_and_hold_reclaims_only_the_last_space() {
    for draft in ["", " ", "draft", "draft "] {
        let typed = format!("{draft} ");
        let mut tap = Some(Dictation::gesture(draft));
        let d = tap.as_mut().unwrap();
        assert!(d.poll_editor(&typed).is_none());
        assert_eq!(d.rendered(), typed);
        assert!(d.label.is_empty());
        assert!(!Dictation::key_up(&mut tap));
        assert!(tap.is_none());

        let mut held = Some(Dictation::gesture(draft));
        let d = held.as_mut().unwrap();
        d.started -= Duration::from_millis(300);
        assert!(d.poll_editor(&typed).is_none());
        assert_eq!(d.rendered(), draft);
        assert_eq!(d.label, "Dictate");
        assert!(Dictation::key_up(&mut held));
        assert!(held.unwrap().needs_input());
    }
}

#[test]
fn hold_expands_then_contracts() {
    let mut d = Dictation::gesture("draft");
    d.started -= Duration::from_millis(270);
    assert!(d.poll_editor("draft ").is_none());
    assert_eq!(d.rendered(), "draft");
    assert!((0.2..0.8).contains(&d.expansion));
    d.started -= Duration::from_millis(800);
    d.poll_editor("draft");
    assert_eq!(d.expansion, 1.);
    d.release();
    d.closing.as_mut().unwrap().0 -= Duration::from_millis(60);
    assert!(d.poll_editor("draft").is_none());
    assert!((0.2..0.8).contains(&d.expansion));
    d.closing.as_mut().unwrap().0 -= Duration::from_millis(70);
    assert_eq!(d.poll_editor("draft"), Some(Ok(SpaceAction::Call)));
    assert_eq!(d.expansion, 0.);
}

#[test]
fn input_only_stays_editable_and_skips_call() {
    let mut held = Some(Dictation::input_only("", false));
    let d = held.as_mut().unwrap();
    d.started -= Duration::from_millis(400);
    assert!(d.poll_editor(" ").is_none());
    assert_eq!((d.label.as_str(), d.rendered()), ("Dictate", ""));
    assert!(Dictation::key_up(&mut held));
    assert!(held.unwrap().needs_input());

    let mut config = Dictation::input_only("", false);
    config.started -= Duration::from_millis(1000);
    config.poll_editor(" ");
    assert_eq!(config.label, "Configure");
    config.release();
    assert_eq!(config.poll(), Some(Ok(SpaceAction::Configure)));

    let mut d = Dictation::input_only("Typed", true);
    assert!(d.needs_input());
    let (tx, events) = mpsc::unbounded_channel();
    d.events = Some(events);
    d.release = Some(channel::channel().0);
    tx.send(Event::Said("first".into())).unwrap();
    assert!(d.poll_editor("Typed").is_none());
    assert_eq!(d.rendered(), "Typed first");
    tx.send(Event::Said("second".into())).unwrap();
    assert!(d.poll_editor("Typed first").is_none());
    assert_eq!(d.rendered(), "Typed first second");
    d.release();
    tx.send(Event::Said("last".into())).unwrap();
    drop(tx);
    assert_eq!(
        d.poll_editor("Typed first second"),
        Some(Ok(SpaceAction::Draft("Typed first second last".into())))
    );
}

#[test]
fn backspace_does_not_duplicate_cumulative_captions() {
    for input_only in [true, false] {
        let mut d = Dictation::gesture("Draft");
        d.input_only = input_only;
        let (tx, events) = mpsc::unbounded_channel();
        d.events = Some(events);
        d.release = Some(channel::channel().0);
        tx.send(Event::Partial("café".into())).unwrap();
        for _ in 0..5 {
            d.poll_editor(&d.rendered.clone());
        }
        assert_eq!(d.rendered(), "Draft café");
        d.poll_editor("Draft caf");
        d.poll_editor("Draft ca");
        tx.send(Event::Partial("café menu".into())).unwrap();
        for _ in 0..10 {
            d.poll_editor(&d.rendered.clone());
        }
        assert_eq!(d.rendered(), "Draft ca menu");
        d.release();
        tx.send(Event::Said("café menu".into())).unwrap();
        drop(tx);
        assert_eq!(
            d.poll_editor("Draft ca menu"),
            Some(Ok(SpaceAction::Draft("Draft ca menu".into())))
        );
    }
}

#[test]
fn cleared_caption_stays_deleted_across_silence_and_the_next_utterance() {
    for mut d in [Dictation::gesture(""), Dictation::input_only("", true)] {
        let (tx, events) = mpsc::unbounded_channel();
        d.events = Some(events);
        d.release = Some(channel::channel().0);
        tx.send(Event::Partial("old".into())).unwrap();
        for _ in 0..4 {
            d.poll_editor(&d.rendered.clone());
        }
        assert_eq!(d.rendered(), "old");
        tx.send(Event::Said("old".into())).unwrap();
        assert_eq!(d.poll_editor(""), None);
        assert_eq!(d.rendered(), "");
        tx.send(Event::Said("new".into())).unwrap();
        assert_eq!(d.poll_editor(""), None);
        assert_eq!(d.rendered(), "new");
    }
}

#[test]
#[ignore = "requires Parakeet v3 and Silero"]
fn parakeet_dictation_flushes_one_phrase() {
    let wave = local::parakeet_sample();
    let (mic, frames) = mpsc::channel(2048);
    for chunk in wave.chunks(320) {
        mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect()).unwrap();
    }
    drop(mic);
    let (stop, end) = channel::channel();
    stop.send(Capture::Stop).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    transcribe(picker::Input::ParakeetV3, end, tx.clone(), &tx, Default::default(), frames).unwrap();
    drop(tx);
    let mut finals = Vec::new();
    while let Some(event) = rx.blocking_recv() {
        match event {
            Event::Said(text) => finals.push(text),
            Event::Failed(error) => panic!("{error}"),
            _ => {}
        }
    }
    eprintln!("dictation {finals:?}");
    assert_eq!(finals.len(), 1);
    local::check_parakeet_text(&finals[0]);
}

#[test]
fn shift_hold_with_empty_draft_requests_one_queue_jump() {
    let (d, _tx) = recording(Dictation::gesture(""));
    let mut d = let_go(d, timings().send, true);
    assert_eq!(d.poll_editor(""), Some(Ok(SpaceAction::Send { now: true })));
    assert_eq!(d.poll_editor(""), None);
    assert!(d.listening());
}

#[test]
fn switching_drafts_isolates_delayed_finals_and_cancels_old_sends() {
    let (mut d, first) = recording(Dictation::hands_free("old"));
    let (control, rx) = channel::channel();
    d.release = Some(control);
    first.send(Event::Partial("live".into())).unwrap();
    assert_eq!(d.poll_editor("old"), None);
    assert_eq!(d.recent_caption(), Some("live"));
    d.send();
    let mut old = d.retarget("new").unwrap();
    assert!(d.listening() && d.is_hands_free());
    assert_eq!(d.recent_caption(), None);
    let Capture::Route(second) = rx.recv().unwrap() else { panic!() };
    first.send(Event::Said("final".into())).unwrap();
    drop(first);
    second.send(Event::Said("here".into())).unwrap();
    assert_eq!(old.poll(), Some(Ok(SpaceAction::Draft("old final".into()))));
    assert_eq!(d.poll_editor("new"), None);
    assert_eq!(d.rendered(), "new here");
    assert_eq!(d.recent_caption(), Some("here"));
}

#[test]
fn configure_keeps_existing_drafts_including_trailing_spaces() {
    for mut d in [Dictation::gesture("draft  "), Dictation::input_only("draft  ", false)] {
        d.started -= Duration::from_millis(1800);
        assert_eq!(d.poll_editor("draft   "), None);
        assert_eq!(d.rendered(), "draft  ");
        assert_eq!(d.label, "Configure");
        d.release();
        d.closing.as_mut().unwrap().0 -= Duration::from_millis(150);
        assert_eq!(d.poll_editor("draft  "), Some(Ok(SpaceAction::Configure)));
        assert!(!d.recording());
    }
}

#[test]
fn floating_caption_expires_without_changing_the_editor_or_exposing_typed_text() {
    let (mut d, tx) = recording(Dictation::input_only("private", false));
    tx.send(Event::Said("spoken".into())).unwrap();
    assert_eq!(d.poll_editor("private"), None);
    assert_eq!(d.recent_caption(), Some("spoken"));
    d.caption.as_mut().unwrap().0 -= Duration::from_secs(5);
    assert_eq!(d.recent_caption(), None);
    assert_eq!(d.rendered(), "private spoken");
}

#[test]
#[ignore = "requires Silero, NeMo streaming and the Whisper sample WAV"]
fn recorded_speech_routes_through_one_decoder() {
    let wave = sherpa_onnx::Wave::read(&local::path(local::ASR, "test_wavs/0.wav").unwrap()).unwrap();
    let (mic, frames) = mpsc::channel(2048);
    let (control, commands) = channel::channel();
    let (tx, mut first) = mpsc::unbounded_channel();
    let (errors, mut failures) = mpsc::unbounded_channel();
    let worker = std::thread::spawn(move || {
        transcribe(picker::Input::Streaming, commands, tx, &errors, Default::default(), frames).unwrap();
    });
    let speak = || {
        for chunk in wave.samples().chunks(320) {
            mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect()).unwrap();
        }
    };
    let drain = |events: &mut UnboundedReceiver<Event>| {
        let start = Instant::now();
        let mut phrases = Vec::new();
        loop {
            assert!(start.elapsed() < Duration::from_secs(30));
            match events.try_recv() {
                Ok(Event::Said(words)) => phrases.push(words),
                Ok(_) => {}
                Err(mpsc::error::TryRecvError::Disconnected) => break,
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert_eq!(phrases.len(), 1);
        assert!(phrases[0].to_lowercase().contains("early"), "{phrases:?}");
    };
    speak();
    let (next, mut second) = mpsc::unbounded_channel();
    control.send(Capture::Route(next)).unwrap();
    drain(&mut first);
    assert!(second.is_empty());
    speak();
    control.send(Capture::Stop).unwrap();
    drain(&mut second);
    worker.join().unwrap();
    assert!(failures.try_recv().is_err());
}

#[test]
fn pause_suppresses_hands_free_sends_and_survives_switches() {
    let (mut d, tx) = recording(Dictation::hands_free(""));
    let (control, rx) = channel::channel();
    d.release = Some(control);
    tx.send(Event::Said("draft".into())).unwrap();
    assert_eq!(d.poll_editor(""), None);
    waited(&mut d);
    d.toggle_mute();
    tx.send(Event::Said("final".into())).unwrap();
    assert_eq!(d.poll_editor("draft"), None);
    assert_eq!(d.rendered(), "draft final");
    assert!(d.due.is_none());
    let _old = d.retarget("other").unwrap();
    let Capture::Route(next) = rx.recv().unwrap() else { panic!() };
    assert!(d.mic_muted());
    d.toggle_mute();
    next.send(Event::Said("words".into())).unwrap();
    assert_eq!(d.poll_editor("other"), None);
    waited(&mut d);
    assert_eq!(d.poll_editor("other words"), SENT);
}

/// Escape right after a send, the last word only just said: the message has it all the same.
#[test]
#[ignore = "requires Silero, NeMo streaming and a wave in BAUDE_TEST_SPEECH"]
fn let_go_of_right_after_a_send_the_message_has_its_words() {
    let wave = sherpa_onnx::Wave::read(&std::env::var("BAUDE_TEST_SPEECH").unwrap()).unwrap();
    // (to where its speech ends)
    let end = loudness(wave.samples()).collect::<Vec<_>>().iter().rposition(|l| *l > 0.01).unwrap() * 320;
    let run = |sent: bool| {
        let (mic, frames) = mpsc::channel(4096);
        let (control, commands) = channel::channel();
        let (tx, mut events) = mpsc::unbounded_channel();
        let (errors, failures) = mpsc::unbounded_channel();
        let worker = std::thread::spawn(move || transcribe(picker::Input::Streaming, commands, tx, &errors, Default::default(), frames).unwrap());
        for chunk in wave.samples()[..end].chunks(320) {
            mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect()).unwrap();
        }
        if sent {
            let (next, going_on) = mpsc::unbounded_channel();
            control.send(Capture::Onward(next)).unwrap();
            drop((going_on, failures));
        } else {
            control.send(Capture::Stop).unwrap();
        }
        drop(control);
        let mut said = Vec::new();
        while let Some(event) = events.blocking_recv() {
            if let Event::Said(words) = event { said.push(words) }
        }
        worker.join().unwrap();
        said.join(" ")
    };
    let whole = run(false);
    eprintln!("{whole}");
    assert!(whole.split(' ').count() > 5);
    assert_eq!(run(true), whole);
}

/// Speech cut in two by a press at every tenth of a second or so of it, through the real recogniser: every word in one
/// message or the other, none in both. BAUDE_TEST_SPEECH: a 16 kHz mono wave (macOS: say -o speech.wav
/// --data-format=LEI16@16000 "…", which plays nothing).
#[test]
#[ignore = "requires Silero, NeMo streaming and a wave in BAUDE_TEST_SPEECH"]
fn a_press_anywhere_in_speech_loses_and_doubles_no_word() {
    let input = match std::env::var("BAUDE_TEST_INPUT").as_deref() {
        Ok("whisper") => picker::Input::Whisper,
        Ok("whisper-mlx") => picker::Input::WhisperMlx,
        Ok("parakeet-v3") => picker::Input::ParakeetV3,
        Ok("parakeet-v2") => picker::Input::ParakeetV2,
        Ok("parakeet-mlx") => picker::Input::ParakeetMlx,
        _ => picker::Input::Streaming,
    };
    let wave = sherpa_onnx::Wave::read(&std::env::var("BAUDE_TEST_SPEECH").unwrap()).unwrap();
    assert_eq!(wave.sample_rate(), 16000);
    let mut samples = wave.samples().to_vec();
    samples.extend([0.; 16000]);
    let words = |said: &[String]| -> Vec<String> {
        said.join(" ").to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(str::to_owned).collect()
    };
    // What each message is given, pressed that many samples in (none: one message, the whole of it).
    let run = |presses: &[usize]| -> Vec<Vec<String>> {
        let (mic, frames) = mpsc::channel(4096);
        let (control, commands) = channel::channel();
        let (tx, first) = mpsc::unbounded_channel();
        let (errors, _failures) = mpsc::unbounded_channel();
        let worker = std::thread::spawn(move || transcribe(input, commands, tx, &errors, Default::default(), frames).unwrap());
        // (as a microphone goes on: a frame at a time)
        let speak = |samples: &[f32]| {
            for chunk in samples.chunks(320) {
                mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect()).unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let mut messages = vec![(first, Vec::new())];
        let mut from = 0;
        for &at in presses {
            let at = at.min(samples.len());
            speak(&samples[from..at]);
            from = at;
            let (next, events) = mpsc::unbounded_channel();
            control.send(Capture::Onward(next)).unwrap();
            // (the press taken before any sound after it)
            let (before, said) = messages.last_mut().unwrap();
            while let Some(event) = before.blocking_recv() {
                match event {
                    Event::Said(words) => said.push(words),
                    Event::Cut => break,
                    _ => {}
                }
            }
            messages.push((events, Vec::new()));
        }
        speak(&samples[from..]);
        control.send(Capture::Stop).unwrap();
        let given = messages.into_iter().map(|(mut events, mut said)| {
            while let Some(event) = events.blocking_recv() {
                if let Event::Said(words) = event { said.push(words) }
            }
            words(&said)
        }).collect();
        worker.join().unwrap();
        given
    };
    // (BAUDE_TEST_TWICE: pressed again so many samples later)
    let twice = std::env::var("BAUDE_TEST_TWICE").ok().and_then(|n| n.parse::<usize>().ok());
    let whole = run(&[]).remove(0);
    eprintln!("whole: {}", whole.join(" "));
    let every = std::env::var("BAUDE_TEST_EVERY").ok().and_then(|n| n.parse().ok()).unwrap_or(1760);
    let presses: Vec<usize> = (1600..samples.len() - 16000).step_by(every).collect();
    let results = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for part in 0..2 {
            let (presses, results, run) = (&presses, &results, &run);
            scope.spawn(move || {
                for at in presses.iter().skip(part).step_by(2) {
                    let got = run(&[Some(*at), twice.map(|t| at + t)].into_iter().flatten().collect::<Vec<_>>());
                    results.lock().unwrap().push((*at, got));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort();
    let (mut lost, mut doubled, mut other, mut whole_presses) = (0, 0, 0, 0);
    for (at, given) in &results {
        let both = given.concat();
        let count = |list: &[String], word: &str| list.iter().filter(|w| *w == word).count();
        let mut seen: Vec<&String> = whole.iter().chain(&both).collect();
        seen.sort();
        seen.dedup();
        let (mut l, mut d, mut o) = (Vec::new(), Vec::new(), Vec::new());
        for word in seen {
            let (had, has) = (count(&whole, word), count(&both, word));
            if has < had { l.push(word.as_str()) } else if had == 0 { o.push(word.as_str()) } else if has > had { d.push(word.as_str()) }
        }
        (lost, doubled, other) = (lost + l.len(), doubled + d.len(), other + o.len());
        whole_presses += usize::from(both == whole);
        if both != whole || std::env::var_os("BAUDE_TEST_ALL").is_some() {
            let given: Vec<_> = given.iter().map(|w| w.join(" ")).collect();
            eprintln!("{:.2}s: {}  lost {l:?} doubled {d:?} other {o:?}", *at as f32 / 16000., given.join(" | "));
        }
    }
    eprintln!("{} presses: {whole_presses} whole; {lost} words lost, {doubled} doubled, {other} misheard, of {} each", results.len(), whole.len());
    assert_eq!((lost, doubled), (0, 0));
}

/// Dictates a recording (BAUDE_VOICE_TEST_PCM, as Dictation::hear takes) with the real models, no microphone.
/// BAUDE_VOICE_TEST_MID is run in a shell halfway through, to take a file away or put another in its place under a
/// dictation that's going.
#[test]
#[ignore = "uses the local speech models and a recording"]
fn dictates_a_recording() {
    let input = match std::env::var("BAUDE_VOICE_TEST_INPUT").as_deref() {
        Ok("parakeet-v3") => picker::Input::ParakeetV3,
        Ok("parakeet-v2") => picker::Input::ParakeetV2,
        Ok("parakeet-mlx") => picker::Input::ParakeetMlx,
        Ok("whisper") => picker::Input::Whisper,
        Ok("streaming") => picker::Input::Streaming,
        _ => picker::Input::WhisperMlx,
    };
    if let Err(why) = local::check_input(picker::Settings { input, ..Default::default() }) {
        return eprintln!("REFUSED before recording: {why}");
    }
    let file = std::path::PathBuf::from(std::env::var_os("BAUDE_VOICE_TEST_PCM").unwrap());
    let length = Duration::from_secs_f32(file.metadata().unwrap().len() as f32 / 96000. + 1.);
    Dictation::hear(&file).unwrap();
    let mut mid = std::env::var("BAUDE_VOICE_TEST_MID").ok();
    let mut d = Dictation::gesture("");
    d.released = Some(Tier::Dictate);
    d.set_input(input);
    let start = Instant::now();
    let mut text = String::new();
    loop {
        if start.elapsed() > length / 2 && let Some(run) = mid.take() {
            std::process::Command::new("sh").args(["-c", &run]).status().unwrap();
        }
        if start.elapsed() > length && d.listening() {
            d.release();
        }
        let done = d.poll_editor(&text);
        if done.is_none() && d.rendered() != text {
            text = d.rendered().to_owned();
            eprintln!("{:6.2}s {text}", start.elapsed().as_secs_f32());
        }
        match done {
            Some(Ok(SpaceAction::Draft(text))) => return eprintln!("DONE {:6.2}s {text}", start.elapsed().as_secs_f32()),
            Some(Err(why)) => return eprintln!("FAILED {:6.2}s {why}\nKEPT {}", start.elapsed().as_secs_f32(), d.recovery_draft()),
            _ => std::thread::sleep(Duration::from_millis(16)),
        }
    }
}

#[test]
fn a_failure_keeps_every_word_heard() {
    let (mut d, tx) = recording(Dictation::gesture("Typed"));
    let (errors, failures) = mpsc::unbounded_channel();
    d.errors = Some(failures);
    tx.send(Event::Said("The first phrase.".into())).unwrap();
    tx.send(Event::Partial("and a caption still being drawn".into())).unwrap();
    errors.send(Event::Failed("MLX Audio stopped: killed".into())).unwrap();
    assert_eq!(d.poll_editor("Typed"), Some(Err("MLX Audio stopped: killed".into())));
    assert_eq!(d.recovery_draft(), "Typed The first phrase. and a caption still being drawn");
    assert!(d.recording() && d.listening() && d.tells_failures());
    // (gone on to another chat: failures are told there, once)
    let old = d.retarget("").unwrap();
    assert!(!old.tells_failures() && d.tells_failures());
}

#[test]
fn a_restart_keeps_the_last_words_and_waits_no_longer_than_it_must() {
    let said = |decode, fail: bool| {
        let (mut d, speaker) = Dictation::scripted("Milk.", Duration::from_millis(decode));
        speaker.say("and a dozen eggs");
        while d.preview.unsent().is_none() {
            std::thread::sleep(Duration::from_millis(5));
            assert_eq!(d.poll_editor(&d.rendered.clone()), None);
        }
        if fail {
            speaker.lose();
        }
        let (at, shown) = (Instant::now(), d.rendered.clone());
        (d.finish(&shown), at.elapsed())
    };
    assert_eq!(said(300, false).0, "Milk. and a dozen eggs");
    // (never given, or not in time: as captioned)
    assert_eq!(said(0, true).0, "Milk. and a dozen");
    let (text, took) = said(20_000, false);
    assert_eq!(text, "Milk. and a dozen");
    assert!(took < Duration::from_secs(4), "{took:?}");
    // (nothing said, its recogniser still loading: not waited for)
    let (mut d, words) = recording(Dictation::gesture("Milk."));
    words.send(Event::Cut).unwrap();
    d.cut = false;
    let at = Instant::now();
    assert_eq!(d.finish("Milk."), "Milk.");
    assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
    drop(words);
    // (a send asked for just then doesn't go: what it had stays in the box)
    let (mut d, _speaker) = Dictation::scripted("Milk.", Duration::ZERO);
    d.send();
    assert_eq!(d.finish("Milk. Bread."), "Milk. Bread.");
}

/// What an automatic restart of the app goes by, the microphone left on.
#[test]
fn a_dictation_is_idle_once_nobody_speaks_and_its_words_are_in() {
    const PAUSE: Duration = Duration::from_secs(60);
    // (as if that long ago: no clock waited on)
    let pause = |d: &mut Dictation| {
        d.started -= PAUSE;
        d.heard = d.heard.map(|at| at - PAUSE);
    };
    assert!(!Dictation::gesture("Milk.").idle(Duration::ZERO), "not listening yet");
    let (mut d, words) = recording(Dictation::gesture("Milk."));
    assert!(!d.idle(PAUSE), "only just on");
    pause(&mut d);
    assert!(d.idle(PAUSE), "nothing said");
    // (speaking, then its words still to come, however long that takes)
    for event in [Event::SpeechStarted, Event::Partial("eggs".into())] {
        words.send(event).unwrap();
        d.poll();
        pause(&mut d);
        assert!(!d.idle(PAUSE));
    }
    words.send(Event::Said("Eggs.".into())).unwrap();
    d.poll();
    assert!(!d.idle(PAUSE), "it may go on");
    pause(&mut d);
    assert!(d.idle(PAUSE));
    d.send();
    assert!(!d.idle(PAUSE), "a send asked for");
    // (hands-free: what was said goes first)
    let (mut d, words) = recording(Dictation::hands_free(""));
    words.send(Event::SpeechStarted).unwrap();
    words.send(Event::Said("Buy eggs.".into())).unwrap();
    d.poll();
    pause(&mut d);
    assert!(!d.idle(PAUSE));
    // (stopped: over once its last words are in)
    let (mut d, _words) = recording(Dictation::gesture("Milk."));
    d.release();
    pause(&mut d);
    assert!(!d.idle(PAUSE));
}

#[test]
fn a_resumed_dictation_begins_by_itself_as_it_was() {
    for (hands_free, paused) in [(false, false), (true, true)] {
        let d = Dictation::resumed("Milk.", hands_free, paused);
        assert!(d.needs_input() && !d.recording());
        assert_eq!((d.is_hands_free(), d.mic_muted(), d.rendered()), (hands_free, paused, "Milk."));
    }
}
