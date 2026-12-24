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
    if let (Some(to), Ok(image)) = (to, crate::shell::snapshot_image(window)) {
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

    async fn click(&mut self, position: Point<gpui::Pixels>) {
        let button = MouseButton::Left;
        self.event(PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() }));
        self.event(PlatformInput::MouseDown(MouseDownEvent { position, button, click_count: 1, ..Default::default() }));
        self.event(PlatformInput::MouseUp(MouseUpEvent { position, button, click_count: 1, ..Default::default() }));
        self.until("where the press was from forgotten with its click", |shell, _, _| shell.pressed_from.is_none()).await;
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

    /// Where a picture of one colour is drawn: the middle of it, once it's there.
    async fn seen(&mut self, colour: [u8; 3]) -> Point<gpui::Pixels> {
        let start = Instant::now();
        loop {
            let found = self.cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let image = crate::shell::snapshot_image(window).ok()?;
                let near = |p: &image::Rgba<u8>| (0..3).all(|i| p[i].abs_diff(colour[i]) <= 3);
                let (mut n, mut x, mut y) = (0u64, 0u64, 0u64);
                for (px, py, p) in image.enumerate_pixels() {
                    if near(p) {
                        (n, x, y) = (n + 1, x + u64::from(px), y + u64::from(py));
                    }
                }
                let scale = window.scale_factor();
                (n > 5000).then(|| gpui::point(px((x / n) as f32 / scale), px((y / n) as f32 / scale)))
            });
            if let Ok(Some(at)) = found {
                return at;
            }
            if start.elapsed() > MOST {
                fail("the picture in the document", self.cx);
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
                self.cx.background_executor().timer(Duration::from_millis(300)).await;
                if !owner.update(&mut **self.cx, |shell, _| shell.lightbox.is_none()).unwrap_or(false) {
                    eprintln!("voice scene FAILED: the frame closed, its picture still open");
                    std::process::exit(1);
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

/// Where a picture's to be clicked: its middle, or the +N drawn after it.
fn spot(key: &str, more: bool) -> Option<Point<gpui::Pixels>> {
    let (_, b) = lightbox::places().into_iter().find(|(k, _)| k == key)?;
    let along = if more { b.size.width + px(client_core::linked_media::token("run-gap")) } else { px(0.) };
    Some(b.center() + gpui::point(along, px(0.)))
}

impl Shell {
    /// `voice:click-media:frame`: the same in a window of its own (a frame's chat pane), the Baude window behind it.
    pub(in crate::shell) fn scene_click_media_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                let _ = cx.update(|_, cx| frame.update(cx, |_, window, cx| owner.update(cx, |shell, cx| shell.scene_click_media(window, cx))));
                return;
            }
        })
        .detach();
    }

    /// `voice:web-picture` (scenes/media.sh's plans/notes.md): a web picture in a Markdown file's dialog opened by a click,
    /// over the document; Escape, held too, leaves only it; then one asked for as the document's closed never comes up.
    pub(in crate::shell) fn scene_web_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (composer, main) = (self.composer.clone(), self.window);
        let up = |window: &mut Window, cx: &mut Context<Shell>| gpui_kit::WindowExt::has_active_dialog(window, cx);
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer, cx };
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

    pub(in crate::shell) fn scene_click_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        assert!(frontend_gpui::media::silent(), "voice:click-media plays what it opens: BAUDE_SNAPSHOT_RENDER=1 mutes it");
        let composer = self.composer.clone();
        // (its own well's pictures: the same chat's in the Baude window are drawn too)
        let mine = format!("{}:", self.active_well());
        let main = self.window;
        cx.spawn_in(window, async move |owner, cx| {
            let mut hands = Hands { owner, composer: composer.clone(), cx };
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
            // (a frame's box has no Escape of its own: only the Baude window's ends it)
            if framed {
                hands.until("the dictation let go", |shell, _, _| { shell.voice.clear_dictation(); true }).await;
                if let Some((key, more)) = targets.first() {
                    hands.moved(main, key, *more).await;
                }
            } else {
                hands.key("escape", false);
                hands.until("Escape with nothing over the box ends it", |shell, _, _| shell.voice.dictation.is_none()).await;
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
