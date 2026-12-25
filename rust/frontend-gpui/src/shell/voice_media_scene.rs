//! `voice:click-media` (#729): dictation kept through every picture, video, PDF and sound drawn in the chat, each opened
//! by a pointer's click as a person opens it and left with Escape. Run it with a scene that draws some (`linked`,
//! `linked-run`, `sent:PATH`) through scenes.sh, its files made by scenes/media.sh. The words are made up, the
//! microphone's never opened, nothing's sent, and what's played is muted (BAUDE_SNAPSHOT_RENDER).

use gpui::{AsyncWindowContext, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point, WeakEntity};

use std::time::Instant;

use super::*;
use crate::shell::{lightbox, linked_media};

const MOST: Duration = Duration::from_secs(15);

/// The window as it is now, drawn where the snapshot was to go (named after it, with suffix).
fn shoot(suffix: &str, window: &mut Window, cx: &mut gpui::App) {
    window.draw(cx).clear(cx);
    let to = std::env::args().skip_while(|a| a != "--snapshot").nth(1);
    if let (Some(to), Ok(image)) = (to, frontend_gpui::snapshot::image(window)) {
        let _ = image.save(to.replace(".png", &format!("{suffix}.png")));
    }
}

/// Said, the window as it is then drawn, and the app ended.
fn fail(why: &str, cx: &mut AsyncWindowContext) -> ! {
    eprintln!("voice scene FAILED: {why}");
    let _ = cx.update(|window, cx| shoot("", window, cx));
    std::process::exit(1)
}

struct Hands<'a> {
    owner: WeakEntity<Shell>,
    composer: Entity<InputState>,
    cx: &'a mut AsyncWindowContext,
    /// Where the viewer's card's ↵ was last seen.
    sends_at: Option<Point<gpui::Pixels>>,
}

impl Hands<'_> {
    /// The window drawn (a hidden one draws nothing by itself) till ok.
    async fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Shell, &mut Window, &mut Context<Shell>) -> bool) {
        let start = Instant::now();
        loop {
            let _ = self.cx.update(|window, cx| window.draw(cx).clear(cx));
            match self.owner.update_in(self.cx, &mut ok) {
                Ok(true) => return,
                Ok(false) if start.elapsed() < MOST => {}
                Ok(false) => fail(what, self.cx),
                Err(e) => fail(&format!("{what}: {e}"), self.cx),
            }
            self.cx.background_executor().timer(Duration::from_millis(40)).await;
        }
    }

    fn event(&mut self, event: PlatformInput) {
        let _ = self.cx.update(|window, cx| {
            window.dispatch_event(event, cx);
            window.draw(cx).clear(cx);
        });
    }

    /// The middle of what has this name (gpui_kit::scene::named), drawn from now on.
    async fn named(&mut self, name: &str) -> Point<gpui::Pixels> {
        gpui_kit::scene::forget_places();
        let mut at = Point::default();
        self.until(&format!("{name} drawn"), |_, window, _| {
            at = gpui_kit::scene::place(name, window).map_or(at, |place| place.center());
            at != Point::default()
        })
        .await;
        at
    }

    async fn click_named(&mut self, name: &str) {
        let at = self.named(name).await;
        self.click(at).await;
    }

    async fn click(&mut self, position: Point<gpui::Pixels>) {
        self.click_count(position, 1).await;
    }

    async fn click_count(&mut self, position: Point<gpui::Pixels>, click_count: usize) {
        let button = MouseButton::Left;
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
        self.event(PlatformInput::MouseDown(MouseDownEvent { position, button, click_count, ..Default::default() }));
        self.event(PlatformInput::MouseUp(MouseUpEvent { position, button, click_count, ..Default::default() }));
        self.until("where the press was from forgotten with its click", |shell, _, _| shell.pressed_from.is_none()).await;
    }

    /// A click as the app has one: the next draw a frame after it, what it left for its end done by then.
    async fn click_then_draw(&mut self, position: Point<gpui::Pixels>) {
        let button = MouseButton::Left;
        for event in [
            PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }),
            PlatformInput::MouseDown(MouseDownEvent { position, button, click_count: 1, ..Default::default() }),
            PlatformInput::MouseUp(MouseUpEvent { position, button, click_count: 1, ..Default::default() }),
        ] {
            let _ = self.cx.update(|window, cx| {
                window.dispatch_event(event, cx);
            });
            self.cx.background_executor().timer(Duration::from_millis(16)).await;
        }
    }

    /// A click on a link, another chat's folder the last that was drawn as it's let go of.
    async fn press(&mut self, position: Point<gpui::Pixels>, button: MouseButton) {
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
        self.event(PlatformInput::MouseDown(MouseDownEvent { position, button, click_count: 1, ..Default::default() }));
        let _ = self.cx.update(|window, cx| {
            crate::shell::md_links::set_base(Some(crate::shell::md_links::Base::Here("/private/tmp".into())));
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, button, click_count: 1, ..Default::default() }), cx);
            window.draw(cx).clear(cx);
        });
    }

    async fn dictate(&mut self) {
        self.until("the dictation starts", |shell, window, cx| {
            shell.voice.dictation = baude_voice::Dictation::scene("listening");
            shell.voice.dictation_owner = shell.box_key();
            // (its card's taken as up already: a hidden window is never the active one, and it'd come up on the screen)
            shell.voice.floating = true;
            shell.watch_dictation(shell.composer.clone(), window, cx);
            true
        })
        .await;
    }

    /// Dictation by a scripted recogniser, its phrases ending and settling as a real one's do.
    async fn listen(&mut self) -> baude_voice::Speaker {
        self.listen_settling(Duration::from_millis(200)).await
    }

    async fn listen_settling(&mut self, settles: Duration) -> baude_voice::Speaker {
        let mut speaker = None;
        self.until("the dictation starts", |shell, window, cx| {
            let draft = shell.composer.read(cx).value();
            let (dictation, words) = baude_voice::Dictation::scripted(&draft, settles);
            shell.voice.epoch += 1;
            shell.voice.dictating_meta = false;
            shell.voice.draft_target = None;
            shell.voice.dictation = Some(dictation);
            shell.voice.dictation_owner = shell.box_key();
            // (as dictate's)
            shell.voice.floating = true;
            shell.watch_dictation(shell.composer.clone(), window, cx);
            speaker = Some(words);
            true
        })
        .await;
        speaker.expect("a speaker")
    }

    /// Words said, and the box then reading as it should; nothing sent by them.
    async fn say(&mut self, speaker: &baude_voice::Speaker, words: &str, reads: &str) {
        speaker.say(words);
        self.until(&format!("“{reads}” in the box"), |shell, _, cx| {
            shell.voice.dictation.as_ref().is_some_and(|d| d.listening()) && shell.composer.read(cx).value().trim() == reads
        })
        .await;
    }

    /// A file attached to the open chat's box, as + or a drop does it, and its thumbnail's place.
    async fn attach(&mut self, file: &'static str) -> Point<gpui::Pixels> {
        let mut before = 0;
        self.until("a file attached", |shell, _, cx| {
            before = shell.attachments.get(&shell.box_key()).map_or(0, Vec::len);
            shell.attach_paths(vec![std::env::current_dir().expect("the chat's folder").join(file)], cx);
            true
        })
        .await;
        self.until("its thumbnail", |shell, _, _| {
            shell.attachments.get(&shell.box_key()).is_some_and(|h| h.len() == before + 1) && tray().is_some()
        })
        .await;
        tray().expect("a thumbnail").center()
    }

    /// Space held in the box, then let go: what's in it sent.
    async fn send(&mut self) {
        self.key("space", false);
        self.cx.background_executor().timer(Duration::from_millis(500)).await;
        self.up("space");
    }

    /// Where a picture of one colour is drawn: the middle of it, once it's there.
    async fn seen(&mut self, colour: [u8; 3]) -> Point<gpui::Pixels> {
        self.spotted("the picture in the document", colour, 5000).await
    }

    /// The middle of what's drawn in a colour, once there's that much of it.
    async fn spotted(&mut self, what: &str, colour: [u8; 3], least: u64) -> Point<gpui::Pixels> {
        self.spotted_below(px(0.), what, colour, least).await
    }

    /// The same under a place in the window: past another of that colour drawn above it.
    async fn spotted_below(&mut self, top: gpui::Pixels, what: &str, colour: [u8; 3], least: u64) -> Point<gpui::Pixels> {
        let start = Instant::now();
        loop {
            let _ = self.cx.update(|window, cx| window.draw(cx).clear(cx));
            frontend_gpui::snapshot::presented(self.cx.background_executor()).await;
            let found = self.cx.update(|window, _| {
                let image = frontend_gpui::snapshot::image(window).ok()?;
                let near = |p: &image::Rgba<u8>| (0..3).all(|i| p[i].abs_diff(colour[i]) <= 3);
                let (mut n, mut x, mut y) = (0u64, 0u64, 0u64);
                // (the topmost of that colour: another lower down, as a link in the line over the message box, isn't it)
                let mut first = None;
                let scale = window.scale_factor();
                let top = (f32::from(top) * scale) as u32;
                for (px, py, p) in image.enumerate_pixels() {
                    if py >= top && near(p) && py <= *first.get_or_insert(py) + 100 {
                        (n, x, y) = (n + 1, x + u64::from(px), y + u64::from(py));
                    }
                }
                (n > least).then(|| gpui::point(px((x / n) as f32 / scale), px((y / n) as f32 / scale)))
            });
            if let Ok(Some(at)) = found {
                return at;
            }
            if start.elapsed() > MOST {
                fail(what, self.cx);
            }
            self.cx.background_executor().timer(Duration::from_millis(200)).await;
        }
    }

    fn up(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).expect("a key");
        self.event(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }));
    }

    fn key(&mut self, key: &'static str, is_held: bool) {
        let keystroke = Keystroke::parse(key).expect("a key");
        self.event(PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held, prefer_character_input: false }));
    }

    /// The view just opened shot; and in a frame, the Baude window (main) not drawing it, and its Escape leaving it be.
    async fn apart(&mut self, main: gpui::AnyWindowHandle) {
        self.cx.background_executor().timer(Duration::from_millis(400)).await;
        let _ = self.cx.update(|window, cx| shoot("", window, cx));
        if !self.framed(main) {
            return;
        }
        let _ = self.cx.update(|_, cx| {
            main.update(cx, |_, window, cx| {
                shoot("-main", window, cx);
                window.dispatch_keystroke(Keystroke::parse("escape").expect("a key"), cx);
            })
        });
        self.until("the Baude window's Escape leaves a frame's picture be", |shell, window, _| shell.lightbox_focus(window).is_some()).await;
    }

    /// One open here, then one in the Baude window (main): only that one, the box here with its keys again. Then the
    /// frame closed under its own: gone, for the next to open.
    async fn moved(&mut self, main: gpui::AnyWindowHandle, key: &str, more: bool) {
        for last in [false, true] {
            self.write().await;
            let Some(at) = spot(key, more) else { fail("the picture went", self.cx) };
            self.click(at).await;
            self.until("open here again", |shell, window, _| shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))).await;
            let owner = self.owner.clone();
            if last {
                let _ = self.cx.update(|window, _| window.remove_window());
                let start = Instant::now();
                while !owner.update(&mut **self.cx, |shell, _| shell.lightbox.is_none()).unwrap_or(false) {
                    if start.elapsed() > MOST {
                        eprintln!("voice scene FAILED: the frame closed, its picture still open");
                        std::process::exit(1);
                    }
                    self.cx.background_executor().timer(Duration::from_millis(40)).await;
                }
                return;
            }
            let _ = self.cx.update(|_, cx| {
                main.update(cx, |_, window, cx| {
                    owner.update(cx, |shell, cx| {
                        let me = shell.pictures().remove(0);
                        shell.open_picture(&me, None, window, cx);
                        assert!(shell.lightbox_over(window), "opened in the Baude window");
                    })
                })
            });
            let composer = self.composer.clone();
            self.until("the box here with its keys again", |shell, window, cx| {
                !shell.lightbox_over(window) && gpui::Focusable::focus_handle(composer.read(cx), cx).is_focused(window)
            })
            .await;
            let _ = self.cx.update(|_, cx| main.update(cx, |_, window, cx| owner.update(cx, |shell, cx| shell.lightbox_close(window, cx))));
        }
    }

    /// Whether this is a frame's window, not the Baude window (main).
    fn framed(&mut self, main: gpui::AnyWindowHandle) -> bool {
        self.cx.update(|window, _| window.window_handle() != main).unwrap_or(false)
    }

    async fn write(&mut self) {
        let composer = self.composer.clone();
        self.until("the box takes the focus", |_, window, cx| {
            composer.update(cx, |i, cx| i.focus(window, cx));
            true
        })
        .await;
    }

    /// Words heard, and in the box they were meant for.
    async fn hear(&mut self, words: String) {
        let composer = self.composer.clone();
        let said = words.clone();
        self.until("the dictation's still listening", move |shell, _, _| {
            let Some(d) = shell.voice.dictation.as_mut().filter(|d| d.listening()) else { return false };
            d.preview.partial(said.clone());
            true
        })
        .await;
        self.until(&format!("“{words}” in the box"), |_, _, cx| composer.read(cx).value().as_ref() == words).await;
    }

    /// Still listening, its box with the focus again: Space, Enter and Escape are its own.
    async fn back(&mut self, what: &str) {
        self.until(&format!("back in the box after {what}"), |shell, window, cx| {
            shell.lightbox.is_none() && shell.voice.dictation.as_ref().is_some_and(|d| d.listening()) && shell.dictation_focused(window, cx)
        })
        .await;
    }
}

/// What a dictated message is sent by.
#[derive(Clone, Copy)]
enum By {
    /// The floating card's ↵, up while another app's in front.
    Card,
    Enter,
    /// The ↵ of the card over a picture opened large.
    Viewer,
}

impl By {
    fn name(self) -> &'static str {
        match self {
            By::Card => "card",
            By::Enter => "enter",
            By::Viewer => "viewer",
        }
    }
}

impl Hands<'_> {
    async fn press_only(&mut self, by: By) {
        match by {
            By::Card => {
                let acts = self.owner.update(self.cx, |shell, cx| shell.scene_card(cx)).expect("the shell");
                let _ = self.cx.update(|_, cx| acts.send(cx));
            }
            By::Enter => {
                self.key("enter", false);
                self.up("enter");
            }
            By::Viewer => {
                let (position, button) = (self.sends_at.expect("its ↵, found first"), MouseButton::Left);
                self.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
                self.event(PlatformInput::MouseDown(MouseDownEvent { position, button, click_count: 1, ..Default::default() }));
                self.event(PlatformInput::MouseUp(MouseUpEvent { position, button, click_count: 1, ..Default::default() }));
            }
        }
    }

    /// Where the card's ↵ is drawn now (its captions move it).
    async fn find_send(&mut self) {
        let at = std::cell::Cell::new(None);
        // (off it: it has another colour under the pointer)
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position: point(px(4.), px(4.)), ..Default::default() }));
        self.until("the card's ↵", |_, window, cx| {
            let Ok(image) = frontend_gpui::snapshot::image(window) else { return false };
            let theme = gpui::Rgba::from(gpui_kit::ActiveTheme::theme(&**cx).primary);
            let colour = [theme.r, theme.g, theme.b].map(|c| (c * 255.).round() as u8);
            let (w, h) = image.dimensions();
            let scale = window.scale_factor();
            let (left, top) = (w - (60. * scale) as u32, h - (140. * scale) as u32);
            let (mut n, mut x, mut y) = (0u64, 0u64, 0u64);
            for (px, py, p) in image.enumerate_pixels().filter(|(px, py, _)| *px > left && *py > top) {
                if (0..3).all(|i| p[i].abs_diff(colour[i]) <= 6) {
                    (n, x, y) = (n + 1, x + u64::from(px), y + u64::from(py));
                }
            }
            let there = (n > 400).then(|| point(px((x / n) as f32 / scale), px((y / n) as f32 / scale)));
            at.set(there);
            there.is_some()
        })
        .await;
        self.sends_at = at.get();
    }

    /// Sent, and how long till a message with those words is among the chat's, in ms.
    async fn press_send(&mut self, by: By, words: &str) -> u128 {
        if let By::Viewer = by {
            self.find_send().await;
        }
        let start = Instant::now();
        self.press_only(by).await;
        loop {
            let there = self.owner.update(self.cx, |shell, cx| said(shell, cx).0.iter().any(|m| m.trim().starts_with(words)));
            if there.unwrap_or(false) {
                return start.elapsed().as_millis();
            }
            if start.elapsed() > MOST {
                fail(&format!("“{words}” sent by {}", by.name()), self.cx);
            }
            self.cx.background_executor().timer(Duration::from_millis(2)).await;
        }
    }

    /// The chat's messages since are these, in order, and no others: every word said is in one, once.
    async fn delivered(&mut self, before: usize, messages: &[String]) {
        let mut last = Vec::new();
        let start = Instant::now();
        loop {
            let _ = self.cx.update(|window, cx| window.draw(cx).clear(cx));
            last = self.owner.update(self.cx, |shell, cx| {
                let open = shell.view.selected_chat.clone();
                let mut queued = open.map_or_else(Vec::new, |chat| shell.network.read(|app| client_core::queue::queued(app, &chat)));
                let (sent, waiting) = shell.outgoing_shown(&queued, cx);
                queued.extend(waiting);
                // (as drawn: the chat's, those on their way, then those queued)
                let drawn = shell.shown.iter().chain(sent.iter().flat_map(|m| &m.blocks)).filter_map(|b| match b.as_ref() {
                    ChatBlock::User(text) => Some(text.to_string()),
                    _ => None,
                });
                let all: Vec<String> = drawn.chain(queued.into_iter().map(|q| q.text)).map(|m| m.trim().to_owned()).collect();
                all[before.min(all.len())..].to_vec()
            }).unwrap_or(last);
            // (one with a file attached never waits behind those queued, typed or said)
            let parted = |all: &[String]| -> (Vec<String>, Vec<String>) { all.iter().cloned().partition(|m| m.contains("hotel")) };
            if parted(&last) == parted(messages) {
                return;
            }
            if start.elapsed() > MOST {
                fail(&format!("said {messages:?}, delivered {last:?}"), self.cx);
            }
            self.cx.background_executor().timer(Duration::from_millis(40)).await;
        }
    }
}

/// The beds a copied stretch of select-edge's chat names: the first, the last, and how many, each once and in order.
fn copied(text: &str) -> (usize, usize, usize) {
    let mut beds: Vec<usize> = text.split(['\n', ' ']).filter_map(|w| w.trim_end_matches('?').parse().ok()).collect();
    beds.dedup();
    assert!(beds.is_sorted(), "copied out of order: {beds:?}");
    (beds.first().copied().unwrap_or(0), beds.last().copied().unwrap_or(0), beds.len())
}

/// Your messages as the open chat draws them, those on their way too: their words, and the pictures sent with any.
fn said(shell: &mut Shell, cx: &mut Context<Shell>) -> (Vec<String>, usize) {
    let open = shell.view.selected_chat.clone();
    let mut queued = open.map_or_else(Vec::new, |chat| shell.network.read(|app| client_core::queue::queued(app, &chat)));
    let (sent, waiting) = shell.outgoing_shown(&queued, cx);
    queued.extend(waiting);
    let mut words: Vec<_> = queued.into_iter().map(|q| q.text).collect();
    let mut pictures = 0;
    for block in shell.shown.iter().chain(sent.iter().flat_map(|m| &m.blocks)) {
        match block.as_ref() {
            ChatBlock::User(text) => words.push(text.to_string()),
            ChatBlock::Pictures(sent) => pictures += sent.len(),
            _ => {}
        }
    }
    (words, pictures)
}

/// Where the first picture attached to a chat's box is drawn.
fn tray() -> Option<gpui::Bounds<gpui::Pixels>> {
    lightbox::places().into_iter().find(|(k, _)| k.ends_with(":attach:chat:0")).map(|(_, b)| b)
}

/// Where a picture's to be clicked: its middle, or the +N drawn after it.
fn spot(key: &str, more: bool) -> Option<Point<gpui::Pixels>> {
    let (_, b) = lightbox::places().into_iter().find(|(k, _)| k == key)?;
    let along = if more { b.size.width + px(client_core::linked_media::token("run-gap")) } else { px(0.) };
    Some(b.center() + gpui::point(along, px(0.)))
}

impl Shell {
    /// `voice:click-media:frame`: the same in a window of its own (a frame's chat pane), the Baude window behind it.
    pub(in crate::shell) fn scene_click_media_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scene_in_frame(Self::scene_click_media, window, cx);
    }

    /// A scene run in a frame's window, a chat in it.
    pub(in crate::shell) fn scene_in_frame(&mut self, scene: fn(&mut Self, &mut Window, &mut Context<Self>), window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let mut asked = false;
            let start = Instant::now();
            loop {
                if start.elapsed() > MOST {
                    fail("a frame with a chat in it", cx);
                }
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let ready = owner.update_in(cx, |shell, window, cx| {
                    if shell.shown.is_empty() || shell.box_key().is_none() {
                        return false;
                    }
                    if !std::mem::replace(&mut asked, true) {
                        shell.open_frame("docker", None, window, cx).expect("a frame");
                    }
                    true
                });
                if !ready.unwrap_or(false) {
                    continue;
                }
                let Ok(Some(frame)) = cx.update(|_, cx| crate::shell::frames::scene_chat(cx)) else { continue };
                let _ = cx.update(|_, cx| frame.update(cx, |_, window, cx| owner.update(cx, |shell, cx| scene(shell, window, cx))));
                return;
            }
        })
        .detach();
    }

    /// `voice:frame-keys` (#744): the box of a chat in a window of its own takes dictation's keys as the Baude window's does,
    /// whatever that one shows: Space held starts it, held again sends, and Escape ends it. Then the window closed under it: the Baude window's to go on with, never left listening unseen.
    pub(in crate::shell) fn scene_frame_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        let main = self.window;
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the chat's read", |shell, _, cx| !shell.shown.is_empty() && !shell.chat_busy() && !said(shell, cx).0.is_empty()).await;
            for page in [false, true] {
                // (the Baude window at its chat, then at another page: no matter to the box here)
                hands
                    .until("the Baude window's page", |shell, _, _| {
                        shell.aside = page.then_some(crate::shell::Aside::Meta);
                        true
                    })
                    .await;
                hands.write().await;
                hands.key("space", false);
                hands.until("Space held begins a dictation", |shell, _, _| shell.voice.dictation.is_some()).await;
                // (let go of before any microphone's asked for)
                hands.until("let go of", |shell, _, _| { shell.voice.clear_dictation(); true }).await;
                hands.up("space");
                hands.until("the box emptied", |shell, window, cx| { shell.composer.update(cx, |i, cx| i.set_value("", window, cx)); true }).await;
                let speaker = hands.listen().await;
                hands.say(&speaker, "Sent by Space", "Sent by Space").await;
                hands.send().await;
                hands.until("Space let go sends it", |shell, _, cx| shell.composer.read(cx).value().is_empty()).await;
                hands
                    .until("sent once", |shell, _, cx| {
                        said(shell, cx).0.iter().filter(|w| *w == "Sent by Space").count() == 1 + usize::from(page)
                    })
                    .await;
                hands.say(&speaker, "Kept", "Kept").await;
                hands.write().await;
                hands.key("escape", true);
                hands.until("a held Escape's repeat ends nothing", |shell, _, _| shell.voice.dictation.as_ref().is_some_and(|d| d.listening())).await;
                hands.key("escape", false);
                hands.up("escape");
                hands.until("Escape ends it, its words kept", |shell, _, cx| shell.voice.dictation.is_none() && shell.composer.read(cx).value().trim() == "Kept").await;
                hands.until("the box emptied", |shell, window, cx| { shell.composer.update(cx, |i, cx| i.set_value("", window, cx)); true }).await;
                eprintln!("voice:frame-keys: {}", if page { "with the Baude window at another page" } else { "with the Baude window at its chat" });
            }
            let speaker = hands.listen().await;
            hands.say(&speaker, "Left here", "Left here").await;
            let owner = hands.owner.clone();
            let _ = hands.cx.update(|window, _| window.remove_window());
            // (the Baude window's from here: this one's gone)
            let start = Instant::now();
            let mut watched = false;
            while !watched && start.elapsed() < MOST {
                hands.cx.background_executor().timer(Duration::from_millis(100)).await;
                speaker.say("on");
                watched = main
                    .update(&mut **hands.cx, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        owner.update(cx, |shell, cx| {
                            shell.voice.dictation.is_none() || shell.composer.read(cx).value().contains("on")
                        })
                    })
                    .is_ok_and(|w| w.unwrap_or(false));
            }
            if !watched {
                eprintln!("voice scene FAILED: the window closed, its dictation left listening with nobody to stop it");
                std::process::exit(1);
            }
            eprintln!("voice:frame-keys passed");
            let app: &mut gpui::AsyncApp = hands.cx;
            app.update(|cx| cx.quit());
        })
        .detach();
    }

    /// `select-edge` and `select-edge:frame` (#753), in a long chat, in the Baude window or one of its own: a selection
    /// dragged to the chat's top, then its bottom, and held still there: the chat scrolls on that way, the selection with
    /// it, till it's let go of. What'd be copied then is every message it runs over, those out of sight too (#755), and
    /// with Select All the whole chat. The Baude window's pointer is in the middle of its own all the while.
    pub(in crate::shell) fn scene_select_edge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        let main = self.window;
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the long chat", |shell, _, _| shell.shown.len() > 100 && shell.list.viewport_bounds().size.height > px(300.)).await;
            hands.cx.background_executor().timer(Duration::from_secs(1)).await;
            let mut view = gpui::Bounds::default();
            hands.until("halfway down it", |shell, _, _| {
                shell.list.set_follow_mode(gpui::FollowMode::Normal);
                shell.list.scroll_to(gpui::ListOffset { item_ix: 60, offset_in_item: px(0.) });
                view = shell.list.viewport_bounds();
                true
            }).await;
            if hands.framed(main) {
                let _ = hands.cx.update(|_, cx| {
                    main.update(cx, |_, window, cx| {
                        let position = gpui::point(window.viewport_size().width / 2., window.viewport_size().height / 2.);
                        window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }), cx);
                    })
                });
            }
            let button = MouseButton::Left;
            let held = |position| PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: Some(button), ..Default::default() });
            for (edge, y, up) in [("top", view.top() + px(10.), true), ("bottom", view.bottom() - px(10.), false)] {
                let middle = view.center();
                hands.event(PlatformInput::MouseMove(MouseMoveEvent { position: middle, ..Default::default() }));
                hands.event(PlatformInput::MouseDown(MouseDownEvent { position: middle, button, click_count: 1, ..Default::default() }));
                hands.event(held(gpui::point(middle.x, middle.y + if up { px(-40.) } else { px(40.) })));
                let mut from = 0;
                hands.until("the drag selecting", |shell, _, _| {
                    from = shell.list.logical_scroll_top().item_ix;
                    shell.chat_sel.as_ref().is_some_and(|s| s.selects())
                }).await;
                // (held still)
                hands.event(held(gpui::point(middle.x, y)));
                hands
                    .until(&format!("held at the {edge}, the chat scrolls on"), |shell, _, _| {
                        let now = shell.list.logical_scroll_top().item_ix;
                        if up { now + 8 <= from } else { now >= from + 8 }
                    })
                    .await;
                hands.until("what's scrolled past selected too", |shell, _, _| shell.sel_span().is_some_and(|(a, b)| a.0.abs_diff(b.0) > 12)).await;
                if up {
                    let _ = hands.cx.update(|window, cx| shoot("", window, cx));
                }
                hands.event(PlatformInput::MouseUp(MouseUpEvent { position: gpui::point(middle.x, y), button, click_count: 1, ..Default::default() }));
                let mut stopped = 0.;
                hands.until("let go of", |shell, _, _| { stopped = f32::from(shell.list.scroll_px_offset_for_scrollbar().y); true }).await;
                hands.cx.background_executor().timer(Duration::from_millis(400)).await;
                hands.until("the scrolling stopped", |shell, _, _| (f32::from(shell.list.scroll_px_offset_for_scrollbar().y) - stopped).abs() < 1.).await;
                let mut read = (0, 0, 0);
                hands
                    .until(&format!("dragged to the {edge}, every message in it copied"), |shell, _, cx| {
                        let Some((a, b)) = shell.sel_span() else { return false };
                        read = copied(&shell.chat_sel_text(cx).unwrap_or_default());
                        // (a question and its answer each a block; at an end, maybe only the words after its number)
                        let (first, last) = (a.0.min(b.0) / 2 + 1, a.0.max(b.0) / 2 + 1);
                        read.0.abs_diff(first) <= 1 && read.1.abs_diff(last) <= 1 && read.2 == read.1 + 1 - read.0
                    })
                    .await;
                eprintln!("select-edge: the {edge}, beds {} to {} copied", read.0, read.1);
            }
            for at in [0, 60, 119] {
                hands.until("the whole chat selected", |shell, _, cx| {
                    shell.list.scroll_to(gpui::ListOffset { item_ix: at, offset_in_item: px(0.) });
                    shell.chat_select_all(cx);
                    true
                }).await;
                hands.until(&format!("all of it copied from block {at}"), |shell, _, cx| copied(&shell.chat_sel_text(cx).unwrap_or_default()) == (1, 60, 60)).await;
            }
            eprintln!("select-edge passed");
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `copy-tools`, `copy-tools:frame` (#756) and `copy-tools:meta`, with one of each kind of card, some open and some
    /// folded, in the Baude window, one of its own, or on Meta's page: what's copied of it is the same wherever it's
    /// scrolled to, all of it selected or from the middle of one text to the middle of another.
    pub(in crate::shell) fn scene_copy_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = vec!["cat plan.txt\nls beds\nnorth\nsouth", "ls opened", "mcp__garden__beds", "    return 3", "− b = 2", "+ c = 4", "one = 1", "second line", "how deep", "Two are empty.", "then leeks", "+ same\n+ same", "carrot 1\n", "carrot 90", "exit status 1", "opened.txt", "only its output", "Weed it all.", "It's weeded.", "Row 12", "Thanks, noted.", "gets the sun", "The path is next.", "All 14 checks", "Leave the south one.", "Which bed first?", "Look after", "The hose"];
        self.scene_copy("copy-tools", 80, words, &["kept shut", "never copied", "baude-sender"], &[("down", (0, 0.5), (1, 0.6)), ("up", (13, 0.7), (10, 0.4)), ("in one card", (13, 0.4), (13, 0.8)), ("within two messages", (2, 0.3), (5, 0.3)), ("past a long output", (45, 0.5), (47, 0.5)), ("out of a long output", (46, 0.4), (48, 0.5))], window, cx);
    }

    /// The same with pull requests' tags in what's said, on screen and out of sight (`copy-tags`, `:frame`, `:meta`).
    pub(in crate::shell) fn scene_copy_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = super::copied_text::TAGS_COPIED;
        self.scene_copy("copy-tags", 40, words.to_vec(), &["PR #14", "[the hose]"], &[("down", (0, 0.5), (4, 0.6)), ("up", (13, 0.7), (7, 0.4))], window, cx);
    }

    /// On Meta's page: the scene's blocks as its conversation.
    pub(in crate::shell) fn scene_copy_meta(&mut self, scene: fn(&mut Self, &mut Window, &mut Context<Self>), window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the scene's blocks", |shell, _, _| shell.shown.len() > 40 && shell.pull_place().is_some()).await;
            hands.until("Meta's page", |shell, window, cx| {
                shell.meta.scene_blocks(shell.shown.clone());
                shell.aside = Some(super::Aside::Meta);
                scene(shell, window, cx);
                true
            }).await;
        })
        .detach();
    }

    /// The conversation shown, `blocks` long or more, copied from all down it: with `words` in it and none of `without`;
    /// and each of `parts`, from one place (a block, how far down it) to another.
    fn scene_copy(
        &mut self,
        name: &'static str,
        blocks: usize,
        words: Vec<&'static str>,
        without: &'static [&'static str],
        parts: &'static [(&'static str, (usize, f32), (usize, f32))],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composer = self.composer.clone();
        let main = self.window;
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the chat's cards", |shell, _, _| shell.pane_blocks().len() > blocks && shell.pane_list().viewport_bounds().size.height > px(300.)).await;
            hands.cx.background_executor().timer(Duration::from_secs(1)).await;
            if hands.framed(main) {
                eprintln!("{name}: in a window of its own");
            }
            let count = hands.owner.read_with(hands.cx, |shell, _| shell.pane_blocks().len()).unwrap_or(0);
            let mut first = String::new();
            for at in (0..count).step_by(3) {
                hands.until("the whole chat selected", |shell, _, cx| {
                    // (made-up pull requests of its folder's, for copy-tags; each time: the host may only now say it has none)
                    let Some((host, folder)) = shell.pull_place() else { return false };
                    client_core::pull_links::scene(&host, &folder, "acme/garden", &[(9, "merged"), (12, "open"), (14, "draft"), (15, "changes")]);
                    shell.pane_list().set_follow_mode(gpui::FollowMode::Normal);
                    shell.pane_list().scroll_to(gpui::ListOffset { item_ix: at, offset_in_item: px(0.) });
                    shell.chat_select_all(cx);
                    true
                }).await;
                // (drawn there twice over: a card measured as it's first drawn)
                for _ in 0..2 {
                    hands.until("drawn there", |_, _, cx| { cx.notify(); true }).await;
                }
                let mut read = String::new();
                hands.until("copied", |shell, _, cx| { read = shell.chat_sel_text(cx).unwrap_or_default(); true }).await;
                if at == 0 {
                    first = read;
                } else if read != first {
                    let (a, b): (Vec<&str>, Vec<&str>) = (first.lines().collect(), read.lines().collect());
                    let n = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
                    let near = |l: &[&str]| l[n.saturating_sub(2)..(n + 4).min(l.len())].join(" | ");
                    fail(&format!("the same copied from the top and from block {at}: {} lines and {}, at the top {:?}, there {:?}", a.len(), b.len(), near(&a), near(&b)), hands.cx);
                }
            }
            for word in words {
                if !first.contains(word) {
                    fail(&format!("{word:?} copied"), hands.cx);
                }
            }
            for word in without {
                if first.contains(word) {
                    fail(&format!("{word:?} left out"), hands.cx);
                }
            }
            eprintln!("{name}: all {} lines, the same from {} places", first.lines().count(), count.div_ceil(3));
            // (from partway through a text to partway through another; back up; and both ends in one card)
            for (what, a, b) in parts.iter().copied() {
                hands.until("scrolled to it", |shell, _, _| {
                    shell.pane_list().scroll_to(gpui::ListOffset { item_ix: a.0.min(b.0), offset_in_item: px(0.) });
                    true
                }).await;
                hands.until(&format!("selected {what}"), |shell, _, cx| {
                    let place = |(ix, down): (usize, f32)| shell.pane_list().bounds_for_item(ix).map(|b| gpui::point(b.center().x - px(200.).min(b.size.width / 2. - px(100.)), b.top() + b.size.height * down));
                    let (Some(from), Some(to)) = (place(a), place(b)) else { return false };
                    shell.chat_select_between(from, to, cx)
                }).await;
                hands.until("drawn", |_, _, _| true).await;
                let (mut here, mut whole) = (String::new(), false);
                hands.until("copied where it is", |shell, _, cx| {
                    here = shell.chat_sel_text(cx).unwrap_or_default();
                    whole = here.is_empty();
                    true
                }).await;
                if whole {
                    fail(&format!("something selected {what}"), hands.cx);
                }
                if what == "within two messages" && !(here.starts_with(|c: char| c != 'B') && here.contains("the front.") && !here.trim_end().ends_with("the front.")) {
                    fail(&format!("part of each message, not {here:?}"), hands.cx);
                }
                eprintln!("{name}: {what}, {} lines from {:?}", here.lines().count(), here.chars().take(60).collect::<String>());
                if what == "in one card" {
                    let _ = hands.cx.update(|window, cx| shoot("", window, cx));
                }
                for at in [count - 1, 30, 0] {
                    hands.until("scrolled away", |shell, _, _| {
                        shell.pane_list().scroll_to(gpui::ListOffset { item_ix: at, offset_in_item: px(0.) });
                        true
                    }).await;
                    hands.until("drawn there", |_, _, _| true).await;
                    let mut read = String::new();
                    hands.until("copied", |shell, _, cx| { read = shell.chat_sel_text(cx).unwrap_or_default(); true }).await;
                    if read != here {
                        fail(&format!("{what}, the same copied from block {at}: there {read:?}"), hands.cx);
                    }
                }
            }
            eprintln!("{name} passed");
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `voice:files-picture` (#747): a picture clicked in the Files page beside the chat, opened large at the next draw, and
    /// left with Escape: the box dictated into has its keys again, and what's said there goes on into it.
    pub(in crate::shell) fn scene_files_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the chat's box", |shell, _, _| shell.box_key().is_some() && !shell.shown.is_empty()).await;
            hands
                .until("Files at the photos", |shell, _, cx| {
                    let photos = std::env::current_dir().expect("the chat's folder").join("photos");
                    shell.open_in_files(&photos, true, cx);
                    true
                })
                .await;
            hands.dictate().await;
            hands.write().await;
            hands.hear("before".into()).await;
            let at = hands.spotted("dawn.jpg in Files", [0xd9, 0x8a, 0x5b], 60).await;
            for n in 0..2 {
                hands.click_then_draw(at).await;
                hands.until("the picture opened large", |shell, window, _| shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))).await;
                if n == 0 {
                    hands.cx.background_executor().timer(Duration::from_millis(400)).await;
                    let _ = hands.cx.update(|window, cx| shoot("", window, cx));
                }
                hands.key("escape", false);
                hands.key("escape", true);
                hands.up("escape");
                hands.back("a picture in Files").await;
                hands.hear(format!("before after {n}")).await;
            }
            // (one of a host's, asked for by the click and there a while later; this machine's asked as another's is)
            let button = MouseButton::Left;
            hands.event(PlatformInput::MouseDown(MouseDownEvent { position: at, button, click_count: 1, ..Default::default() }));
            hands
                .until("asked of its host", |shell, window, cx| {
                    let Some(chat) = shell.view.selected_chat.clone() else { return false };
                    let dusk = std::env::current_dir().expect("the chat's folder").join("photos/dusk.jpg");
                    shell.open_there((chat.host, chat.id), dusk, Vec::new(), window.window_handle(), cx);
                    Shell::press_ended(cx.weak_entity(), cx);
                    true
                })
                .await;
            hands.until("its picture opened large", |shell, window, _| shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))).await;
            hands.key("escape", false);
            hands.up("escape");
            hands.back("a host's picture").await;
            eprintln!("voice:files-picture: a host's");
            hands.key("escape", false);
            hands.up("escape");
            hands.until("Escape with nothing over the box ends it", |shell, _, _| shell.voice.dictation.is_none()).await;
            eprintln!("voice:files-picture passed");
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `voice:enter-sends` and `:frame` (#749), in the Baude window and one of its own: Enter while dictating sends what's
    /// in the box, once however long it's held, and the dictation goes on. Shift+Enter's a new line, an open / list's Enter
    /// its pick, and with no dictation Enter's a new line.
    pub(in crate::shell) fn scene_enter_sends(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the chat's read", |shell, _, cx| !shell.shown.is_empty() && !shell.chat_busy() && !said(shell, cx).0.is_empty()).await;
            let sent = |shell: &mut Shell, cx: &mut Context<Shell>, words: &str| said(shell, cx).0.iter().filter(|w| w.trim() == words).count();
            let speaker = hands.listen().await;
            hands.write().await;
            hands.say(&speaker, "Sent by Enter", "Sent by Enter").await;
            hands.key("enter", false);
            hands.until("Enter sends it", |shell, _, cx| shell.composer.read(cx).value().is_empty() && sent(shell, cx, "Sent by Enter") == 1).await;
            hands.say(&speaker, "Said on", "Said on").await;
            for _ in 0..6 {
                hands.key("enter", true);
                hands.cx.background_executor().timer(Duration::from_millis(80)).await;
            }
            hands
                .until("Enter still held sends nothing more", |shell, _, cx| {
                    shell.composer.read(cx).value().as_ref() == "Said on" && sent(shell, cx, "Said on") == 0 && sent(shell, cx, "Sent by Enter") == 1
                })
                .await;
            hands.up("enter");
            eprintln!("voice:enter-sends: sent, once");
            hands.key("shift-enter", false);
            hands.up("enter");
            hands
                .until("Shift+Enter's a new line, nothing sent", |shell, _, cx| {
                    shell.composer.read(cx).value().as_ref() == "Said on\n" && sent(shell, cx, "Said on") == 0
                })
                .await;
            hands.key("enter", false);
            hands.up("enter");
            hands.until("a fresh Enter sends that", |shell, _, cx| shell.composer.read(cx).value().is_empty() && sent(shell, cx, "Said on") == 1).await;
            // (the / list open: its pick, held too)
            let _ = hands.cx.update(|window, cx| {
                window.dispatch_keystroke(Keystroke { key_char: Some("/".into()), ..Keystroke::parse("/").expect("a key") }, cx);
            });
            hands.until("the / list", |shell, _, cx| shell.slash_list_up(cx)).await;
            hands.key("enter", false);
            hands.key("enter", true);
            hands.until("Enter picks from the / list", |shell, _, cx| !shell.slash_list_up(cx) && shell.composer.read(cx).value().len() > 1).await;
            hands.key("enter", true);
            hands.up("enter");
            hands.cx.background_executor().timer(Duration::from_millis(400)).await;
            hands
                .until("its command still in the box, dictated into yet", |shell, _, cx| {
                    let value = shell.composer.read(cx).value();
                    value.starts_with('/') && !value.contains('\n') && shell.voice.dictation.as_ref().is_some_and(|d| d.listening())
                })
                .await;
            eprintln!("voice:enter-sends: the / list's");
            hands.key("escape", false);
            hands.up("escape");
            hands.until("Escape ends it", |shell, _, _| shell.voice.dictation.is_none()).await;
            hands.until("written by hand", |shell, window, cx| { shell.composer.update(cx, |i, cx| i.set_value("Typed", window, cx)); true }).await;
            hands.until("the caret at its end", |shell, window, cx| { shell.composer.update(cx, |i, cx| i.set_cursor(5, window, cx)); true }).await;
            hands.write().await;
            hands.key("enter", false);
            hands.up("enter");
            hands
                .until("not dictating, Enter's a new line", |shell, _, cx| shell.composer.read(cx).value().as_ref() == "Typed\n" && sent(shell, cx, "Typed") == 0)
                .await;
            eprintln!("voice:enter-sends passed");
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `voice:send-on` and `voice:send-on:viewer`, each with `:frame` after (#765), in the Baude window and one of its own:
    /// what's dictated sent by the floating card's ↵ and by Enter in the box, or by the picture viewer's card, at every
    /// kind of moment, the dictation going on through them all; and every word said in one message, once.
    pub(in crate::shell) fn scene_send_on(&mut self, viewer: bool, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the chat's read", |shell, _, cx| !shell.shown.is_empty() && !shell.chat_busy() && !said(shell, cx).0.is_empty()).await;
            let before = hands.owner.update(hands.cx, |shell, cx| said(shell, cx).0.len()).unwrap();
            let speaker = hands.listen_settling(Duration::from_millis(1000)).await;
            hands.write().await;
            let mut messages: Vec<String> = Vec::new();
            let mut shown = Vec::new();
            for &by in if viewer { &[By::Viewer][..] } else { &[By::Card, By::Enter] } {
                if let By::Viewer = by {
                    let media = std::env::current_dir().expect("the chat's folder").join("photos/dawn.jpg");
                    let media = linked_media::File::here(&media).expect("the scene's picture").shown();
                    hands.until("a picture opening", |shell, window, cx| {
                        shell.voice.scene_foreground = true;
                        shell.open_picture(&media, None, window, cx);
                        true
                    }).await;
                    hands.until("the picture open", |shell, window, _| shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))).await;
                    hands.cx.background_executor().timer(Duration::from_millis(850)).await;
                    hands.click_named("voice-mic").await;
                    hands.until("its voice card", |s, _, _| s.viewer_card().is_some()).await;
                }
                let of = |words: &str| format!("{} {words}", by.name());
                let partial = async |hands: &mut Hands<'_>, words: &str| {
                    speaker.say(words);
                    let heard = words.rsplit_once(' ').expect("two words").0.to_owned();
                    hands.until(&format!("“{heard}” captioned"), |shell, _, cx| shell.composer.read(cx).value().trim().ends_with(&heard)).await;
                };
                // (mid-phrase: the whole of it is the message's, its last word not even captioned yet)
                partial(&mut hands, &of("alpha bravo charlie")).await;
                if let By::Viewer = by {
                    let _ = hands.cx.update(|window, cx| shoot("-speaking", window, cx));
                }
                shown.push(hands.press_send(by, &of("alpha bravo")).await);
                messages.push(of("alpha bravo charlie"));
                if let By::Viewer = by {
                    hands.cx.background_executor().timer(Duration::from_millis(400)).await;
                    let _ = hands.cx.update(|window, cx| shoot("-sent", window, cx));
                }
                hands.until(&format!("{}: still dictating after ↵", by.name()), |shell, _, _| shell.voice.dictation.as_ref().is_some_and(|d| d.listening())).await;
                hands.delivered(before, &messages).await;
                // (in a pause: its words settled in the box)
                hands.say(&speaker, &of("delta echo"), &of("delta echo")).await;
                hands.cx.background_executor().timer(Duration::from_millis(900)).await;
                shown.push(hands.press_send(by, &of("delta echo")).await);
                messages.push(of("delta echo"));
                hands.delivered(before, &messages).await;
                // (twice in a row: one message, and nothing for the second)
                partial(&mut hands, &of("foxtrot golf")).await;
                shown.push(hands.press_send(by, &of("foxtrot")).await);
                hands.cx.background_executor().timer(Duration::from_millis(60)).await;
                hands.press_only(by).await;
                messages.push(of("foxtrot golf"));
                hands.delivered(before, &messages).await;
                // (with a file attached: once, with its words)
                if !matches!(by, By::Viewer) {
                    let pictures = hands.owner.update(hands.cx, |shell, cx| said(shell, cx).1).unwrap();
                    hands.attach("photos/dusk.jpg").await;
                    partial(&mut hands, &of("hotel india")).await;
                    shown.push(hands.press_send(by, &of("hotel")).await);
                    messages.push(of("hotel india"));
                    hands.delivered(before, &messages).await;
                    hands.until("the picture sent, once", |shell, _, cx| said(shell, cx).1 == pictures + 1 && tray().is_none()).await;
                }
                // (again while the last has yet to be heard out, its chat not told of it: each its own, in order)
                partial(&mut hands, &of("juliet kilo")).await;
                shown.push(hands.press_send(by, &of("juliet")).await);
                speaker.say(&of("lima mike"));
                hands.cx.background_executor().timer(Duration::from_millis(20)).await;
                if hands.owner.update(hands.cx, |shell, _| shell.outbox.iter().count()).unwrap_or(0) == 0 {
                    fail("the one before was gone already", hands.cx);
                }
                hands.press_only(by).await;
                messages.extend([of("juliet kilo"), of("lima mike")]);
                hands.delivered(before, &messages).await;
                hands.until("the dictation's still on, its box empty", |shell, _, cx| {
                    shell.voice.dictation.as_ref().is_some_and(|d| d.listening()) && shell.composer.read(cx).value().is_empty()
                }).await;
                eprintln!("voice:send-on: {}", by.name());
            }
            let spoken: usize = messages.iter().map(|m| m.split(' ').count()).sum();
            shown.sort();
            eprintln!(
                "voice:send-on passed: {} presses timed, {} messages, {spoken} words said and {spoken} delivered, each once; press to message drawn {}–{} ms",
                shown.len(), messages.len(), shown[0], shown[shown.len() - 1]
            );
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `voice:frame-links` (#745), with linked-web: in a chat in a window of its own, a web picture and a file's link clicked
    /// and the link right-clicked, all in that window, the Baude window's chat being another folder's.
    pub(in crate::shell) fn scene_frame_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        let main = self.window;
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            let _ = hands.cx.update(|window, _| window.resize(gpui::size(px(940.), px(900.))));
            // (nothing here's opened outside: a link nobody takes would be the desktop's to open)
            hands
                .until("links here are Baude's to open", |_, window, _| crate::shell::md_links::shell_of(window.window_handle().window_id()).is_some())
                .await;
            let at = hands.spotted("the web picture in the reply", [0xe8, 0xe2, 0xd0], 5000).await;
            hands.click(at).await;
            hands.until("the web picture opened large", |shell, window, _| shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))).await;
            hands.apart(main).await;
            hands.key("escape", false);
            hands.up("escape");
            hands.until("the picture gone", |shell, _, _| shell.lightbox.is_none()).await;
            eprintln!("voice:frame-links: the web picture");
            let link = hands.cx.update(|_, cx| gpui::Rgba::from(gpui_kit::ActiveTheme::theme(&*cx).link)).expect("a theme");
            // (under the picture: the line over it, its address, is a link that opens in the browser)
            let at = hands.spotted_below(at.y, "the link", [link.r, link.g, link.b].map(|c| (c * 255.).round() as u8), 300).await;
            hands.press(at, MouseButton::Left).await;
            hands.until("the file opened in a dialog here", |shell, window, cx| shell.dialog_up(window, cx)).await;
            hands.cx.background_executor().timer(Duration::from_millis(700)).await;
            let _ = hands.cx.update(|window, cx| shoot("-file", window, cx));
            hands.key("escape", false);
            hands.up("escape");
            hands.until("the dialog closed", |shell, window, cx| !shell.dialog_up(window, cx)).await;
            eprintln!("voice:frame-links: the file");
            hands.press(at, MouseButton::Right).await;
            hands.until("the link's menu", |shell, _, _| shell.row_menu_open.is_some()).await;
            hands.cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = hands.cx.update(|window, cx| shoot("-menu", window, cx));
            let _ = hands.cx.update(|_, cx| main.update(cx, |_, window, cx| shoot("-menu-main", window, cx)));
            hands.key("escape", false);
            hands.up("escape");
            hands.until("Escape closes the menu", |shell, _, _| shell.row_menu_open.is_none()).await;
            // (Open in Files: the Baude window's page)
            hands.press(at, MouseButton::Right).await;
            hands.until("the link's menu again", |shell, _, _| shell.row_menu_open.is_some()).await;
            hands.click_named(&format!("menu:{}", client_core::copy::say("linked_media.open_in_files", &[]))).await;
            hands
                .until("Open in Files shows them beside the chat", |shell, _, _| {
                    shell.row_menu_open.is_none() && shell.side.page == client_core::side_panel::Page::Files
                })
                .await;
            eprintln!("voice:frame-links: its menu");
            // (a passage's menu here too, and Escape one thing at a time: the menu, the passage, then the dictation)
            hands.dictate().await;
            hands.until("the chat's text selected", |shell, _, cx| { shell.chat_select_all(cx); true }).await;
            hands.write().await;
            // (on a message of the person's: no link there)
            let mut at = at;
            hands.until("a message in view", |shell, _, _| {
                let view = shell.list.viewport_bounds();
                let mine = shell.shown.iter().enumerate().filter(|(_, b)| matches!(b.as_ref(), ChatBlock::User(_)));
                let middle = mine.filter_map(|(ix, _)| Some(shell.list.bounds_for_item(ix)?.center())).find(|c| view.contains(c));
                at = middle.unwrap_or(at);
                middle.is_some()
            }).await;
            hands.press(at, MouseButton::Right).await;
            hands.until("the passage's menu", |shell, window, _| shell.row_menu_open.as_ref().is_some_and(|m| m.over(window.window_handle()))).await;
            let _ = hands.cx.update(|window, cx| shoot("-passage", window, cx));
            hands.write().await;
            for (what, menu, passage, dictating) in [("the menu", false, true, true), ("the passage", false, false, true), ("the dictation", false, false, false)] {
                hands.key("escape", false);
                hands.up("escape");
                hands
                    .until(&format!("Escape lets go of {what} alone"), |shell, _, _| {
                        (shell.row_menu_open.is_some(), shell.chat_sel.as_ref().is_some_and(|s| s.selects()), shell.voice.dictation.is_some()) == (menu, passage, dictating)
                    })
                    .await;
            }
            eprintln!("voice:frame-links passed");
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `voice:web-picture` (scenes/media.sh's plans/notes.md): a web picture in a Markdown file's dialog opened by a click,
    /// over the document; Escape, held too, leaves only it; then one asked for as the document's closed never comes up.
    pub(in crate::shell) fn scene_web_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (composer, main) = (self.composer.clone(), self.window);
        let up = |window: &mut Window, cx: &mut Context<Shell>| gpui_kit::WindowExt::has_active_dialog(window, cx);
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            hands.until("the chat's box", |shell, _, _| shell.box_key().is_some()).await;
            hands.cx.background_executor().timer(Duration::from_secs(2)).await;
            hands.dictate().await;
            hands.write().await;
            hands.hear("before".into()).await;
            hands
                .until("the document opens", |_, window, cx| frontend_gpui::markdown_file::open("plans/notes.md", None, window, cx))
                .await;
            // (its picture in it, found by the colour of the fixture's: the text view keeps no places)
            let at = hands.seen([0xe8, 0xe2, 0xd0]).await;
            hands.click(at).await;
            hands.until("the picture opened large", |shell, window, _| shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))).await;
            hands.apart(main).await;
            hands
                .until("the picture over the document", |shell, _, _| shell.lightbox.as_ref().is_some_and(lightbox::Lightbox::over_dialog))
                .await;
            hands.hear("before during".into()).await;
            hands.key("escape", false);
            for _ in 0..6 {
                hands.key("escape", true);
                hands.cx.background_executor().timer(Duration::from_millis(80)).await;
            }
            hands.until("only the picture gone", |shell, window, cx| shell.lightbox.is_none() && up(window, cx)).await;
            hands.up("escape");
            hands.hear("before during document".into()).await;
            // (asked for again, the document closed before it's come)
            hands.click(at).await;
            hands.key("escape", false);
            hands.up("escape");
            hands.until("the document closed", |shell, window, cx| shell.lightbox.is_none() && !up(window, cx)).await;
            hands.cx.background_executor().timer(Duration::from_millis(1200)).await;
            hands.back("the document").await;
            hands.hear("before during document after".into()).await;
            hands.key("escape", false);
            hands.until("Escape with nothing over the box ends it", |shell, _, _| shell.voice.dictation.is_none()).await;
            eprintln!("voice:web-picture passed");
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// `voice:attached` (#737), in scenes.sh's chat with scenes/media.sh's files: dictation with a file attached. Attached
    /// while words are coming, its picture opened and left, another chat opened and this one again, ✕, then sent by
    /// Space held: the words and the file once, in one message, and none with the next. Then started with one attached
    /// already; and in a read-only chat, not at all.
    pub(in crate::shell) fn scene_attached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const PICTURE: &str = "photos/dawn.jpg";
        let composer = self.composer.clone();
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            let mut other = None;
            hands
                .until("two chats, this one read", |shell, _, cx| {
                    let Some(mine) = shell.box_key() else { return false };
                    other = shell.network.read(|app| {
                        let chats = &app.hosts.remotes.get(&mine.host)?.chats;
                        let chat = chats.iter().find(|c| c.id != mine.id && shell.voice_destination(&HostItem { host: mine.host.clone(), id: c.id.clone() }, c))?;
                        Some(HostItem { host: mine.host.clone(), id: chat.id.clone() })
                    });
                    other.is_some() && !shell.shown.is_empty() && !shell.chat_busy() && !said(shell, cx).0.is_empty()
                })
                .await;
            let other = other.expect("another chat");
            let (mut mine, mut start) = (None, (Vec::new(), 0));
            hands.until("the chat as it was", |shell, _, cx| { mine = shell.box_key(); start = said(shell, cx); true }).await;
            let mine = mine.expect("the chat");
            hands.write().await;
            let speaker = hands.listen().await;
            hands.say(&speaker, "These are the beds", "These are the beds").await;
            // (attached as the words come; its picture opened large and left; nothing's sent by any of it)
            let at = hands.attach(PICTURE).await;
            hands.say(&speaker, "by the path", "These are the beds by the path").await;
            hands.click(at).await;
            hands.until("the picture opened large", |shell, window, _| shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))).await;
            hands.say(&speaker, "at dawn", "These are the beds by the path at dawn").await;
            hands.key("escape", false);
            hands.key("escape", true);
            hands.up("escape");
            hands.back("the attached picture").await;
            let before = start.clone();
            hands.until("nothing sent yet", |shell, _, cx| shell.outbox.iter().next().is_none() && said(shell, cx) == before).await;
            let _ = hands.cx.update(|window, cx| shoot("", window, cx));
            eprintln!("voice:attached: words kept through attaching and looking");
            // (another chat opened and spoken into, the file staying here; then this one, a file in its box)
            hands.until("the other chat opens", |shell, window, cx| { shell.open_chat(other.clone(), window, cx); true }).await;
            hands
                .until("dictating into the other chat", |shell, _, cx| {
                    shell.voice.dictation_owner.as_ref() == Some(&other) && shell.box_key().as_ref() == Some(&other)
                        && shell.composer.read(cx).value().is_empty() && shell.attachments.get(&shell.box_key()).is_none_or(Vec::is_empty)
                })
                .await;
            hands.say(&speaker, "Over here", "Over here").await;
            hands
                .until("the chat with the file to be switched to", |shell, _, _| {
                    shell.network.read(|app| app.session(&mine).is_some_and(|c| shell.voice_destination(&mine, c)))
                })
                .await;
            hands.until("back to the first", |shell, window, cx| { shell.open_chat(mine.clone(), window, cx); true }).await;
            hands
                .until("dictating beside the file again", |shell, _, _| {
                    shell.voice.dictation_owner.as_ref() == Some(&mine) && shell.box_key().as_ref() == Some(&mine)
                        && shell.attachments.get(&shell.box_key()).is_some_and(|h| h.len() == 1)
                })
                .await;
            hands.write().await;
            hands.say(&speaker, "today", "These are the beds by the path at dawn today").await;
            eprintln!("voice:attached: words kept through another chat and back");
            // (✕: the file gone, the words not)
            let Some(thumb) = tray() else { fail("the thumbnail went", hands.cx) };
            hands.click(gpui::point(thumb.right() + px(16.), thumb.center().y)).await;
            hands.until("✕ takes the file off", |shell, _, _| shell.attachments.get(&shell.box_key()).is_none_or(Vec::is_empty)).await;
            hands.back("✕").await;
            // (sent: the words and the file, once; what's said next goes without it)
            hands.attach(PICTURE).await;
            hands.say(&speaker, "again", "These are the beds by the path at dawn today again").await;
            hands.send().await;
            hands
                .until("the box and its tray emptied by the send", |shell, _, cx| {
                    shell.composer.read(cx).value().is_empty() && shell.attachments.get(&shell.box_key()).is_none_or(Vec::is_empty)
                })
                .await;
            hands.say(&speaker, "And no picture with this", "And no picture with this").await;
            hands.send().await;
            let mut want = start.clone();
            want.0.push("These are the beds by the path at dawn today again".into());
            want.0.push("And no picture with this".into());
            want.1 += 1;
            want.0.sort();
            hands
                .until("each message once, the picture with the first", |shell, _, cx| {
                    let mut now = said(shell, cx);
                    now.0.sort();
                    now == want
                })
                .await;
            // (and still so once the chat's said it has them)
            hands.until("both taken by the chat", |shell, _, _| shell.outbox.iter().next().is_none()).await;
            hands.cx.background_executor().timer(Duration::from_secs(1)).await;
            let mut now = (Vec::new(), 0);
            hands.until("the chat as it is", |shell, _, cx| { now = said(shell, cx); true }).await;
            now.0.sort();
            if now != want {
                fail(&format!("each message once, the picture with the first: {now:?}"), hands.cx);
            }
            eprintln!("voice:attached: sent once, with its file");
            // (the recogniser fails before any words: the file's kept for them, not sent alone)
            hands.attach(PICTURE).await;
            speaker.lose();
            hands.key("space", false);
            hands.cx.background_executor().timer(Duration::from_millis(450)).await;
            speaker.say("Lost");
            hands.cx.background_executor().timer(Duration::from_millis(50)).await;
            hands.up("space");
            hands.until("the file on its way", |shell, _, _| shell.attachments.get(&shell.box_key()).is_none_or(Vec::is_empty)).await;
            hands
                .until("the file given back, its words never heard", |shell, _, cx| {
                    let mut now = said(shell, cx);
                    now.0.sort();
                    now == want && shell.attachments.get(&shell.box_key()).is_some_and(|h| h.len() == 1)
                })
                .await;
            eprintln!("voice:attached: kept when no words came");
            hands.write().await;
            hands.key("escape", false);
            hands.up("escape");
            hands.until("Escape ends it", |shell, _, _| shell.voice.dictation.is_none()).await;
            // (a file attached first, then Space down: a hold begun. Let go of at once: no microphone's asked for)
            hands.write().await;
            for read_only in [false, true] {
                if read_only {
                    let speaker = hands.listen().await;
                    hands.say(&speaker, "Kept", "Kept").await;
                    hands
                        .until("made read-only", |shell, _, cx| {
                            shell.area.settings.read_only_sessions = client_core::main_menu::read_only_kept(&shell.area.settings, &mine.id, true);
                            cx.notify();
                            shell.read_only().0
                        })
                        .await;
                    hands.until("a read-only chat ends it", |shell, _, _| shell.voice.dictation.is_none()).await;
                }
                let mut begun = false;
                let _ = hands.owner.clone().update_in(hands.cx, |shell, window, cx| {
                    shell.composer.update(cx, |i, cx| i.focus(window, cx));
                    shell.hold_space(None, false, window, cx);
                    begun = shell.voice.dictation.is_some();
                    shell.voice.clear_dictation();
                    shell.voice.space_down = false;
                });
                if begun == read_only {
                    fail(if read_only { "a hold began in a read-only chat" } else { "no hold began with a file attached" }, hands.cx);
                }
            }
            eprintln!("voice:attached passed");
            let _ = hands.cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    pub(in crate::shell) fn scene_click_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        assert!(frontend_gpui::media::silent(), "voice:click-media plays what it opens: BAUDE_SNAPSHOT_RENDER=1 mutes it");
        let composer = self.composer.clone();
        // (its own well's pictures: the same chat's in the Baude window are drawn too)
        let mine = format!("{}:", self.active_well());
        let main = self.window;
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer: composer.clone(), cx, sends_at: None };
            let framed = hands.framed(main);
            // (the chat read, its files found and their previews made: as many drawn for a while)
            let (mut last, mut since) = (0, Instant::now());
            hands
                .until("media drawn in the chat", |shell, _, _| {
                    let pictures = lightbox::places().iter().filter(|(k, _)| k.starts_with(&mine)).count();
                    // (a frame's sounds are the Baude window's too: its own pictures waited for)
                    let drawn = if framed && pictures == 0 { 0 } else { pictures + linked_media::sounds().len() };
                    if drawn != last {
                        (last, since) = (drawn, Instant::now());
                    }
                    shell.box_key().is_some() && drawn > 0 && since.elapsed() > Duration::from_secs(2)
                })
                .await;
            hands.dictate().await;
            let mut targets = Vec::new();
            hands
                .until("the pictures in sight", |shell, _, _| {
                    let sight = shell.list.viewport_bounds();
                    let most = client_core::linked_media::token("run-most") as usize;
                    for (key, _) in lightbox::places().into_iter().filter(|(k, _)| k.starts_with(&mine)) {
                        let last = key.contains(":run:") && key.ends_with(&format!(":{}", most - 1));
                        for more in [false, true].into_iter().take(1 + usize::from(last)) {
                            if spot(&key, more).is_some_and(|at| sight.contains(&at)) {
                                targets.push((key.clone(), more));
                            }
                        }
                    }
                    true
                })
                .await;
            let sounds = linked_media::sounds();
            if targets.is_empty() && sounds.is_empty() {
                fail("nothing in sight to open", hands.cx);
            }
            for (n, (key, more)) in targets.iter().enumerate() {
                let label = if *more { format!("{key} +N") } else { key.clone() };
                hands.write().await;
                hands.hear(format!("{n} before")).await;
                let Some(at) = spot(key, *more) else { fail(&format!("{label} went"), hands.cx) };
                hands.click(at).await;
                let mut shown = (String::new(), "");
                hands
                    .until(&format!("{label} opened large"), |shell, window, cx| {
                        let Some(now) = shell.lightbox_scene(cx) else { return false };
                        shown = now;
                        shown.1 != "opening" && shell.lightbox_focus(window).is_some_and(|f| f.is_focused(window))
                    })
                    .await;
                if shown.1 == "failed" {
                    fail(&format!("{} didn't open", shown.0), hands.cx);
                }
                if n == 0 {
                    hands.apart(main).await;
                }
                hands.hear(format!("{n} before during")).await;
                if shown.1 == "playing" {
                    hands.key("space", false);
                    hands.until("Space pauses it", |shell, _, cx| shell.lightbox_scene(cx).is_some_and(|(_, s)| s == "paused")).await;
                }
                // (held a moment too long: the repeats reach the box as the view flies away)
                hands.key("escape", false);
                hands.key("escape", true);
                hands.back(&label).await;
                hands.hear(format!("{n} before during after")).await;
                eprintln!("voice:click-media: {label}: {} ({})", shown.0, shown.1);
            }
            for (n, sound) in sounds.iter().enumerate() {
                for (how, by_button) in [("scrubbed", false), ("played", true)] {
                    hands.write().await;
                    hands.hear(format!("sound {n} {how}")).await;
                    let mut at = Point::default();
                    hands
                        .until("the sound's bar", |_, _, cx| {
                            let track = sound.read(cx).scene().1;
                            at = if by_button { gpui::point(track.left() - px(20.), track.center().y) } else { track.center() };
                            track.size.width > px(0.)
                        })
                        .await;
                    hands.click(at).await;
                    hands.until(&format!("the sound {how}"), |_, _, cx| sound.read(cx).scene().0 == "playing").await;
                    hands.hear(format!("sound {n} {how} during")).await;
                    hands.key("escape", false);
                    hands.key("escape", true);
                    hands.until("Escape pauses the sound", |_, _, cx| sound.read(cx).scene().0 == "paused").await;
                    hands.back(&format!("a sound {how}")).await;
                    hands.hear(format!("sound {n} {how} during after")).await;
                    eprintln!("voice:click-media: sound {how}");
                }
            }
            // (one still playing as the box is written in: Escape there pauses it, a press of its own before the dictation's)
            if let Some(sound) = sounds.first() {
                let mut at = Point::default();
                hands
                    .until("its bar again", |_, _, cx| {
                        let track = sound.read(cx).scene().1;
                        at = gpui::point(track.left() - px(20.), track.center().y);
                        track.size.width > px(0.)
                    })
                    .await;
                hands.click(at).await;
                hands.until("the sound playing on", |_, _, cx| sound.read(cx).scene().0 == "playing").await;
                hands.write().await;
                hands.hear("over a sound".into()).await;
                hands.key("escape", false);
                hands.key("escape", true);
                hands.up("escape");
                hands
                    .until("Escape in the box pauses the sound alone", |shell, _, cx| {
                        sound.read(cx).scene().0 == "paused" && shell.voice.dictation.as_ref().is_some_and(|d| d.listening())
                    })
                    .await;
                hands.hear("over a sound after".into()).await;
                eprintln!("voice:click-media: a sound paused from the box");
            }
            hands.key("escape", false);
            hands.until("Escape with nothing over the box ends it", |shell, _, _| shell.voice.dictation.is_none()).await;
            if framed && let Some((key, more)) = targets.first() {
                hands.moved(main, key, *more).await;
            }
            eprintln!("voice:click-media passed: {} opened, {} sounds", targets.len(), sounds.len());
            // (done: no wait for the snapshot's)
            hands.cx.background_executor().timer(Duration::from_millis(1)).await;
            let app: &mut gpui::AsyncApp = hands.cx;
            app.update(|cx| cx.quit());
        })
        .detach();
    }
}

impl Shell {
    /// One viewer, two recordings. Let × keep the first draft. Catch the next
    /// recording's ↵ at the send decision so no message can reach an agent.
    pub(in crate::shell) fn scene_viewer_mic(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let media = linked_media::File::here(path.as_ref()).expect("local media fixture").shown();
        let composer = self.composer.clone();
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx, sends_at: None };
            let _ = hands.owner.update(hands.cx, |shell, _| shell.voice.scene_foreground = true);
            let speaker = hands.listen().await;
            hands.until("opening media", |shell, window, cx| {
                shell.composer.update(cx, |input, cx| input.focus(window, cx));
                shell.open_picture(&media, None, window, cx);
                true
            }).await;
            hands.cx.background_executor().timer(Duration::from_millis(850)).await;
            let _ = hands.cx.update(|window, cx| shoot("-viewer", window, cx));
            hands.click_named("voice-mic").await;
            hands.until("voice card", |s, _, _| s.viewer_card().is_some()).await;
            let _ = hands.cx.update(|window, cx| shoot("-open", window, cx));
            hands.click_named("voice-pause").await;
            hands.until("paused", |s, _, _| s.voice.dictation.as_ref().is_some_and(|d| d.mic_muted())).await;
            hands.click_named("voice-pause").await;
            hands.until("resumed", |s, _, _| s.voice.dictation.as_ref().is_some_and(|d| !d.mic_muted())).await;
            hands.click_named("voice-title").await;
            hands.until("session search has the keyboard", |s, w, cx| {
                s.viewer_card().and_then(|c| c.search.as_ref()).is_some_and(|search| {
                    gpui::Focusable::focus_handle(search.read(cx), cx).is_focused(w)
                })
            }).await;
            let _ = hands.cx.update(|window, cx| shoot("-search", window, cx));
            hands.key("escape", false);
            hands.key("escape", true);
            hands.up("escape");
            hands.until("card after search", |s, window, _| {
                s.viewer_card().is_some_and(|c| c.search.is_none()) && s.lightbox_focus(window).is_some_and(|f| f.is_focused(window))
            }).await;
            hands.key("escape", false);
            hands.key("escape", true);
            hands.up("escape");
            hands.until("viewer after card", |s, window, _| s.viewer_card().is_none() && s.lightbox_focus(window).is_some()).await;
            hands.say(&speaker, "Still listening.", "Still listening.").await;
            hands.click_named("voice-mic").await;
            let _ = hands.cx.update(|window, cx| shoot("-words", window, cx));
            hands.until("caption expires", |s, _, _| s.widget_look().is_some_and(|look| look.caption.is_empty())).await;
            hands.click_named("voice-cancel").await;
            hands.until("× keeps the draft", |s, w, cx| {
                s.voice.dictation.is_none() && s.lightbox_focus(w).is_some() && s.composer.read(cx).value().trim() == "Still listening."
            }).await;
            let _ = hands.owner.update(hands.cx, |s, cx| {
                s.voice.epoch += 1;
                s.voice.dictation = Some(baude_voice::Dictation::scripted(&s.composer.read(cx).value(), Duration::ZERO).0);
                cx.notify();
            });
            hands.until("next recording collapsed", |s, _, _| s.viewer_card().is_none()).await;
            // (both on one place: the card's ↵ comes up under the mic)
            let mic = hands.named("voice-mic").await;
            hands.click(mic).await;
            hands.until("↵ where the mic was", |_, window, _| gpui_kit::scene::place("voice-send", window).is_some_and(|send| send.contains(&mic))).await;
            hands.click_count(mic, 2).await;
            hands.until("double-clicking the mic sends nothing", |s, _, cx| {
                let draft = s.composer.read(cx).value();
                let d = s.voice.dictation.as_mut().unwrap();
                assert!(d.listening() && d.poll_editor(&draft).is_none());
                s.viewer_card().is_some()
            }).await;
            hands.click_named("voice-send").await;
            hands.until("↵ sends once, and dictation and its card go on", |s, w, cx| {
                let draft = s.composer.read(cx).value();
                let d = s.voice.dictation.as_mut().unwrap();
                assert!(matches!(d.poll_editor(&draft), Some(Ok(SpaceAction::Send { now: false }))));
                assert!(d.poll_editor(&draft).is_none());
                assert!(s.dictation_leaves(&draft, false, cx).is_some());
                s.voice.dictation.as_ref().is_some_and(|d| d.listening()) && s.viewer_card().is_some() && s.lightbox_focus(w).is_some()
            }).await;
            eprintln!("voice:viewer-mic passed for {}", media.name);
            let _ = hands.cx.update(|_, cx| cx.quit());
        }).detach();
    }
}
