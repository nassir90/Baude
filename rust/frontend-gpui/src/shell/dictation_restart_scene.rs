//! A dictation going as the app restarts itself (BaudeInternal#773), for rust/scenes/dictation-restart.sh:
//! BAUDE_SCENE_RESTART says what's done (Asked, as JSON) and is read by both processes, the restarted one having no
//! --scene of its own. The first writes a draft, dictates into it (a recording's sound in place of the microphone) and
//! restarts as asked; the next says what came back, and draws it. Its windows stay off the screen and nothing's played.
use std::time::{Duration, Instant};

use client_core::state::HostItem;
use gpui::{Context, PlatformInput, Window};

use super::{Launch, Shell};

const ASKED: &str = "BAUDE_SCENE_RESTART";
/// Set by the first process: the next one's told by it that it's the restarted one.
const AGAIN: &str = "BAUDE_SCENE_RESTARTED";
pub(super) const DRAFT: &str = "Notes for the garden:";

#[derive(Clone, Debug, serde::Deserialize)]
struct Asked {
    how: How,
    state: State,
    /// What's said before the restart, and after it: 48 kHz mono, 16-bit samples.
    say: std::path::PathBuf,
    after: std::path::PathBuf,
    /// The restarted window's picture.
    shot: std::path::PathBuf,
    /// Another chat, for a second window or a pane.
    other: String,
    /// The speech models the restarted process has, if not the same.
    #[serde(default)]
    models: Option<std::path::PathBuf>,
}

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum How {
    /// ☰ → Restart Baude.
    Menu,
    /// Onto another program, as an update is.
    Program(std::path::PathBuf),
    /// Settings → Restart on binary change: the program's own file replaced. It goes by itself, a minute after the last key, at a pause in what's said.
    Rebuilt,
    /// Quit; the script opens it again.
    Quit,
    /// Quit, a library making something to take down at exit while the app's quitting, as a model still loading does:
    /// ending the process as soon as it's taken down stands in for its crash (BaudeInternal#796).
    QuitLate,
    /// Ended by macOS (the Dock, a log out) while GPUI's at work on something, when it can't run its quit handlers; the
    /// same stand-in, there from the start.
    QuitHeld,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum State {
    On,
    Off,
    /// On, and still speaking when a restart that waited only a minute would go.
    Speaking,
    /// Stopped just before, its last words still coming.
    Stopped,
    HandsFree,
    Muted,
    Pane,
    Window,
    Frame,
    Meta,
    /// Enter pressed as it's spoken into: what's said so far sent, the rest in the box.
    Sent,
}

fn asked() -> Option<Asked> {
    Some(serde_json::from_str(&std::env::var(ASKED).ok()?).expect("BAUDE_SCENE_RESTART"))
}

/// Whether this process is one of the scene's: its windows stay off the screen.
pub(super) fn going() -> bool {
    std::env::var_os(ASKED).is_some()
}

/// The program's own file replaced by a newer one, as a build does.
pub(super) fn replace_program() {
    let exe = client_core::restart::program_path().expect("the program");
    assert!(exe.starts_with(std::env::var("BAUDE_SCENE_BIN").expect("BAUDE_SCENE_BIN")), "never but the scene's own copy");
    let new = exe.with_extension("new");
    std::fs::copy(&exe, &new).expect("a copy");
    std::fs::File::options().write(true).open(&new).and_then(|f| f.set_modified(std::time::SystemTime::now())).expect("its time");
    std::fs::rename(&new, &exe).expect("replaced");
}

impl Shell {
    pub(super) fn scene_dictation_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = asked() else { return };
        self.voice.scene_foreground = true;
        Self::scene_keep_drawn(window, cx);
        thread_local! { static OPENED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
        let first = !OPENED.replace(true);
        if std::env::var_os(AGAIN).is_some() {
            if first {
                baude_voice::Dictation::hear(&asked.after).expect("a recording to hear");
            }
            return self.scene_came_back(asked, first, window, cx);
        }
        // (none of its windows is seen: napped by macOS once the dictation's over, it'd look for its new file a minute late)
        #[cfg(target_os = "macos")]
        std::mem::forget(frontend_gpui::emission::Awake::new("its scene is going"));
        if first {
            baude_voice::Dictation::hear(&asked.say).expect("a recording to hear");
        }
        match asked.state {
            State::Window if first => {
                let (runtime, network) = (self.runtime.clone(), self.network.clone());
                let bounds = gpui::WindowBounds::Windowed(window.bounds());
                let launch = Launch { chat: Some(asked.other), ..Launch::default() };
                cx.defer(move |cx| {
                    let package = frontend_gpui::theme::load(None).expect("the theme");
                    super::open_shell(launch, package, runtime, network, bounds, cx).detach();
                });
            }
            State::Frame => self.scene_in_frame(|s, window, cx| s.scene_dictate_and_restart(window, cx), window, cx),
            _ => self.scene_dictate_and_restart(window, cx),
        }
    }

    /// A window off the screen draws only when it's told to.
    pub(super) fn scene_keep_drawn(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |_, cx| {
            while cx.update(|window, cx| window.draw(cx).clear(cx)).is_ok() {
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }
        })
        .detach();
    }

    fn scene_dictate_and_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = asked() else { return };
        if asked.state == State::Frame {
            Self::scene_keep_drawn(window, cx);
        }
        if asked.state == State::Pane {
            let pane = serde_json::json!({"row": [{"pane": "chat"}, {"kind": "chat", "chat": asked.other, "focused": true}]});
            let spec = serde_json::from_value(pane).expect("a layout");
            self.restoring = Some(super::frames::Restoring::new(spec));
        }
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            let start = Instant::now();
            let mut calm = 0;
            while calm < 5 {
                assert!(start.elapsed() < Duration::from_secs(60), "the chat never came");
                wait(cx, 100).await;
                let ready = owner.update(cx, |s, _| {
                    s.history_key.is_some() && s.host_draft_open() && !s.chat_busy() && s.restoring.is_none()
                        && (asked.state != State::Pane || s.active_well() != super::wells::MAIN)
                });
                calm = if ready.unwrap_or(false) { calm + 1 } else { 0 };
            }
            let meta = asked.state == State::Meta;
            let _ = owner.update_in(cx, |s, window, cx| {
                s.voice.drawer |= meta;
                let input = if meta { s.meta.input.clone() } else { s.composer.clone() };
                input.update(cx, |input, cx| {
                    input.focus(window, cx);
                    input.set_value(DRAFT, window, cx);
                });
                // (the caret at its end, as typing leaves it: a hold dictates only from there)
                let end = input.read(cx).value().len();
                input.update(cx, |input, cx| input.set_cursor(end, window, cx));
            });
            wait(cx, 1200).await;
            let key = |down: bool, shift: bool| {
                let mut keystroke = gpui::Keystroke::parse("space").unwrap();
                keystroke.modifiers.shift = shift;
                if down {
                    PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke, is_held: false, prefer_character_input: false })
                } else {
                    PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke })
                }
            };
            if asked.state != State::Off {
                let shift = asked.state == State::HandsFree;
                // (a detached window's box can lose the focus as its window settles)
                let _ = owner.update_in(cx, |s, window, cx| {
                    let input = if meta { s.meta.input.clone() } else { s.composer.clone() };
                    input.update(cx, |input, cx| input.focus(window, cx));
                });
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
                let _ = cx.update(|window, cx| { window.dispatch_event(key(true, shift), cx); });
                wait(cx, 400).await;
                let _ = cx.update(|window, cx| { window.dispatch_event(key(false, shift), cx); });
                // (some words in, more being said)
                let began = Instant::now();
                loop {
                    wait(cx, 16).await;
                    let words = owner.update(cx, |s, cx| {
                        let input = if meta { &s.meta.input } else { &s.composer };
                        input.read(cx).value().split_whitespace().count()
                    });
                    if words.unwrap_or(0) >= DRAFT.split_whitespace().count() + 4 {
                        break;
                    }
                    // (the models loading, on a busy computer)
                    if began.elapsed() > Duration::from_secs(90) {
                        let state = owner.update_in(cx, |s, window, cx| {
                            let focus = gpui::Focusable::focus_handle(s.composer.read(cx), cx);
                            format!("dictating {:?}, box {:?} focused {}, cursor {}, detached {:?}, pending {}, read only {}, said {:?}",
                                s.voice.dictation.as_ref().map(|d| (d.recording(), d.pending_hold())), s.composer.read(cx).value(), focus.is_focused(window),
                                s.composer.read(cx).cursor(), s.active_frame, s.pending, s.read_only().0, s.area.recent.front().map(|r| r.text.clone()))
                        });
                        eprintln!("restart-scene: no words came: {state:?}");
                        return cx.update(|_, cx| cx.quit()).unwrap_or(());
                    }
                }
            }
            if asked.state == State::Sent {
                let enter = |down: bool| {
                    let keystroke = gpui::Keystroke::parse("enter").unwrap();
                    if down {
                        PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke, is_held: false, prefer_character_input: false })
                    } else {
                        PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke })
                    }
                };
                let pressed = Instant::now();
                let _ = cx.update(|window, cx| { window.dispatch_event(enter(true), cx); window.dispatch_event(enter(false), cx); });
                // (its last words settled into it, then more said)
                let (mut sent, mut gone) = (String::new(), None);
                while pressed.elapsed() < Duration::from_secs(60) {
                    wait(cx, 16).await;
                    let Ok((said, boxed)) = owner.update(cx, |s, cx| (s.scene_drawn(cx), s.composer.read(cx).value().to_string())) else { return };
                    if let Some(message) = said.into_iter().find(|m| m.starts_with(DRAFT)) {
                        gone.get_or_insert(pressed.elapsed());
                        sent = message;
                    }
                    if !sent.is_empty() && boxed.split_whitespace().count() >= 4 {
                        break;
                    }
                }
                let _ = owner.update(cx, |s, _| {
                    eprintln!("restart-scene sent: microphone {}, in the chat after {:?}, {sent:?}", s.voice.dictation.as_ref().is_some_and(|d| d.listening()), gone);
                });
            }
            let handle = owner.update(cx, |s, _| s.window).expect("the window");
            let _ = owner.update(cx, |s, cx| {
                match asked.state {
                    State::Stopped => s.voice.dictation.as_mut().expect("a dictation").release(),
                    State::Muted => s.voice.dictation.as_mut().expect("a dictation").toggle_mute(),
                    _ => {}
                }
                let input = if meta { &s.meta.input } else { &s.composer };
                eprintln!("restart-scene before: microphone {}, chat {}, box {:?}",
                    s.voice.dictation.as_ref().is_some_and(|d| d.listening()), scene_chat(s.box_key().as_ref()), input.read(cx).value());
            });
            // SAFETY: a scene's own process, about to be replaced.
            unsafe {
                std::env::set_var(AGAIN, "1");
                if let Some(models) = &asked.models {
                    std::env::set_var("BAUDE_VOICE_DIR", models);
                }
            }
            if let How::Rebuilt = asked.how {
                replace_program();
                // (followed till it goes: how long since the file was replaced, whether someone's speaking)
                let replaced = Instant::now();
                while replaced.elapsed() < Duration::from_secs(150) {
                    let _ = owner.update(cx, |s, cx| {
                        let d = s.voice.dictation.as_ref();
                        let input = if meta { &s.meta.input } else { &s.composer };
                        eprintln!("restart-scene waits: {} s, microphone {}, held {}, {} words", replaced.elapsed().as_secs(),
                            d.is_some_and(|d| d.listening()), s.dictation_holds(), input.read(cx).value().split_whitespace().count());
                    });
                    wait(cx, 5000).await;
                }
                eprintln!("restart-scene: the app never restarted onto the new file");
                return cx.update(|_, cx| cx.quit()).unwrap_or(());
            }
            let _ = handle.update(cx, |_, window, cx| owner.update(cx, |s, cx| match asked.how {
                How::Program(program) => s.restart_onto(Some(program), window, cx),
                How::Quit => cx.quit(),
                How::QuitLate => {
                    cx.on_app_quit(|_, cx| {
                        let soon = cx.background_executor().timer(Duration::from_millis(50));
                        async move {
                            soon.await;
                            eprintln!("restart-scene: something to take down made while quitting");
                            super::leaving::at_exit(taken_down);
                        }
                    })
                    .detach();
                    cx.quit();
                }
                #[cfg(target_os = "macos")]
                How::QuitHeld => {
                    super::leaving::at_exit(taken_down);
                    eprintln!("restart-scene: ended by macOS while GPUI is at work");
                    let main = objc2::MainThreadMarker::new().expect("the window's thread");
                    objc2_app_kit::NSApplication::sharedApplication(main).terminate(None);
                }
                _ => s.restart_app(window, cx),
            }));
            // (still here: it didn't go)
            wait(cx, 6000).await;
            let _ = owner.update(cx, |s, cx| {
                eprintln!("restart-scene stayed: microphone {}, box {:?}", s.voice.dictation.as_ref().is_some_and(|d| d.listening()), s.composer.read(cx).value());
                cx.quit();
            });
        })
        .detach();
    }

    /// The restarted process: its box and microphone followed for a while, said, and drawn.
    fn scene_came_back(&mut self, asked: Asked, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        // (over sooner once it's on and what's said after is written; one that stays off is watched for all of it)
        let most = Duration::from_secs(std::env::var("BAUDE_SCENE_AFTER_S").ok().and_then(|s| s.parse().ok()).unwrap_or(16));
        cx.spawn_in(window, async move |owner, cx| {
            let start = Instant::now();
            let (mut last, mut on_at, mut boxed_at) = (String::new(), None, None);
            let mut still = Instant::now();
            let early = asked.state != State::Window;
            // (a caption has no full stop: its model's own text is still to come, waited for till the time's up)
            let settled = |text: &str, still: Instant| text.ends_with('.') && still.elapsed() > Duration::from_secs(3);
            while start.elapsed() < most && !(early && on_at.is_some() && last.contains("carrots") && settled(&last, still)) {
                cx.background_executor().timer(Duration::from_millis(30)).await;
                let Ok((text, on)) = owner.update(cx, |s, cx| {
                    (s.composer.read(cx).value().to_string(), s.voice.dictation.as_ref().is_some_and(|d| d.listening()))
                }) else { return };
                if !text.is_empty() && boxed_at.is_none() {
                    boxed_at = Some(start.elapsed());
                    eprintln!("restart-scene back {}: {text:?}", if first { "first" } else { "second" });
                }
                if on && on_at.is_none() {
                    on_at = Some(start.elapsed());
                }
                if text != last {
                    still = Instant::now();
                }
                last = text;
            }
            let _ = owner.update(cx, |s, _| {
                let d = s.voice.dictation.as_ref().filter(|d| d.listening());
                let ms = |t: Option<Duration>| t.map_or("never".into(), |t| format!("{} ms", t.as_millis()));
                eprintln!("restart-scene after {}: microphone {}, on at {}, box at {}, paused {}, hands-free {}, chat {}, said {:?}, box {last:?}",
                    if first { "first" } else { "second" }, d.is_some(), ms(on_at), ms(boxed_at),
                    d.is_some_and(|d| d.mic_muted()), d.is_some_and(|d| d.is_hands_free()), scene_chat(s.box_key().as_ref()),
                    s.area.recent.front().map(|t| t.text.clone()));
            });
            let name = if first { asked.shot.clone() } else { asked.shot.with_extension("second.png") };
            let package = frontend_gpui::theme::load(None).expect("the theme");
            let _ = cx.update(|window, cx| {
                // (which look a restart doesn't pass on: it follows the system's)
                let mode = if std::env::var_os("BAUDE_SCENE_DARK").is_some() { gpui_kit::ThemeMode::Dark } else { gpui_kit::ThemeMode::Light };
                let _ = frontend_gpui::theme::apply_with_code_font(&package, mode, None, cx);
                window.refresh();
                window.draw(cx).clear(cx);
                match frontend_gpui::snapshot::image(window) {
                    Ok(image) => image.save(&name).expect("the picture"),
                    Err(error) => eprintln!("restart-scene: {error}"),
                }
            });
            if !first {
                return;
            }
            // (a second window's picture too)
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}

/// A library's statics taken down with its threads still at work.
extern "C" fn taken_down() {
    eprintln!("restart-scene: taken down");
    std::process::abort()
}

fn scene_chat(chat: Option<&HostItem>) -> &str {
    chat.map_or("none", |c| c.id.as_str())
}
