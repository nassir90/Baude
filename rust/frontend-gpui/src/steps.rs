//! An app drawn for a picture, used as it goes (--snapshot with BAUDE_STEPS=1): what to do comes on its standard input,
//! a line each, done with the same events the mouse and keys give, so what a press does is what's checked, and two apps
//! can be used against each other. Each line's answered on standard output once it's drawn, "step: ok" or why not:
//!
//! ```text
//!     click ID | right ID    pressed in the middle of what's marked ID, waited for up to 10 seconds
//!     pick PREFIX=LABEL      as click, on the mark whose id begins with PREFIX and that says LABEL
//!     type WORDS | key KEY   typed; a key as BAUDE_POINTER's ("cmd-a", "shift-enter", "escape")
//!     empty                  what's in the box typed in taken out
//!     open SCENE             a scene's page or dialog (--open's)
//!     file PATH              what the next thing that asks for a file is given: no panel opens
//!     marks PREFIX           "step: mark", its id and what it says, tab apart, for each one drawn
//!     shot PATH              a picture of it as it is
//!     wait MS
//!     quit                   (or the input's end) the picture's taken and the app quits
//! ```
//!
//! What can be pressed so is marked where it's drawn (mark): prefs_kit's controls by their own ids. Nothing's kept, or
//! drawn, for any other run.

use std::{collections::BTreeMap, path::PathBuf, sync::OnceLock};

#[cfg(feature = "snapshot")]
use gpui::AppContext as _;
use gpui::{AnyElement, Bounds, Pixels};

/// Whether this run is used so.
pub fn live() -> bool {
    static LIVE: OnceLock<bool> = OnceLock::new();
    cfg!(feature = "snapshot") && *LIVE.get_or_init(|| std::env::var_os("BAUDE_STEPS").is_some())
}

thread_local! {
    static MARKS: std::cell::RefCell<BTreeMap<String, (Bounds<Pixels>, String)>> = const { std::cell::RefCell::new(BTreeMap::new()) };
    static FILE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// A child that says where its parent's drawn and what it says; none in a run that isn't used so.
pub fn mark(id: impl std::fmt::Display, said: impl Into<String>) -> Option<AnyElement> {
    if !live() {
        return None;
    }
    use gpui::{IntoElement as _, Styled as _};
    let (id, said) = (id.to_string(), said.into());
    let kept = move |bounds: Bounds<Pixels>, _: &mut gpui::Window, _: &mut gpui::App| {
        MARKS.with_borrow_mut(|m| m.insert(id, (bounds, said)));
    };
    Some(gpui::canvas(kept, |_, _, _, _| {}).absolute().inset_0().into_any_element())
}

/// The file the next thing asking for one is given, in a run used so: Some(None) where none was named.
pub fn file() -> Option<Option<PathBuf>> {
    live().then(|| FILE.take())
}

#[cfg(feature = "snapshot")]
pub async fn run(window: gpui::AnyWindowHandle, open: impl Fn(&str, &mut gpui::Window, &mut gpui::App), cx: &mut gpui::AsyncApp) {
    use std::{sync::mpsc::TryRecvError, time::Duration};
    if !live() {
        return;
    }
    let (said, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || std::io::stdin().lines().map_while(Result::ok).try_for_each(|line| said.send(line)));
    println!("step: ready");
    loop {
        drawn(window, cx).await;
        let line = match lines.try_recv() {
            Ok(line) => line,
            Err(TryRecvError::Empty) => continue,
            Err(TryRecvError::Disconnected) => return,
        };
        let (step, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let done = match step {
            "click" => press(window, false, |id, _| id == rest, cx).await,
            "right" => press(window, true, |id, _| id == rest, cx).await,
            "pick" => {
                let (prefix, label) = rest.split_once('=').unwrap_or((rest, ""));
                press(window, false, |id, said| id.starts_with(prefix) && said == label, cx).await
            }
            "type" => {
                for c in rest.chars() {
                    let key = if c == ' ' { "space".into() } else { c.to_string() };
                    let stroke = gpui::Keystroke { key, key_char: Some(c.to_string()), modifiers: Default::default() };
                    let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(stroke, cx));
                }
                Ok(())
            }
            "key" => {
                crate::snapshot::key(window, rest, cx);
                Ok(())
            }
            "empty" => {
                crate::snapshot::key(window, "cmd-a", cx);
                crate::snapshot::key(window, "backspace", cx);
                Ok(())
            }
            "open" => {
                let _ = cx.update_window(window, |_, window, cx| open(rest, window, cx));
                Ok(())
            }
            "file" => {
                FILE.set(Some(rest.into()));
                Ok(())
            }
            "marks" => {
                MARKS.with_borrow(|marks| {
                    for (id, (_, said)) in marks.iter().filter(|(id, _)| id.starts_with(rest)) {
                        println!("step: mark\t{id}\t{}", said.replace('\n', " "));
                    }
                });
                Ok(())
            }
            "shot" => {
                crate::snapshot::presented(cx.background_executor()).await;
                let drawn = cx.update_window(window, |_, window, _| crate::snapshot::image(window));
                drawn.and_then(|image| image).map_err(|e| e.to_string()).and_then(|image| image.save(rest).map_err(|e| e.to_string()))
            }
            "wait" => {
                let until = std::time::Instant::now() + Duration::from_millis(rest.parse().unwrap_or(0));
                while std::time::Instant::now() < until {
                    drawn(window, cx).await;
                }
                Ok(())
            }
            "quit" => return,
            _ => Err(format!("no step {step}")),
        };
        drawn(window, cx).await;
        println!("step: {}", done.err().unwrap_or_else(|| "ok".into()));
    }
}

/// All of it drawn (what's animating asks for its next frame, which none comes for in a window drawn by hand), what's
/// marked kept afresh.
#[cfg(feature = "snapshot")]
async fn drawn(window: gpui::AnyWindowHandle, cx: &mut gpui::AsyncApp) {
    cx.background_executor().timer(std::time::Duration::from_millis(80)).await;
    MARKS.with_borrow_mut(BTreeMap::clear);
    let _ = cx.update_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[cfg(feature = "snapshot")]
async fn press(window: gpui::AnyWindowHandle, right: bool, is: impl Fn(&str, &str) -> bool, cx: &mut gpui::AsyncApp) -> Result<(), String> {
    use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    let mut at = None;
    for _ in 0..100 {
        at = MARKS.with_borrow(|marks| marks.iter().find(|(id, (_, said))| is(id, said)).map(|(_, (bounds, _))| bounds.center()));
        if at.is_some() {
            break;
        }
        drawn(window, cx).await;
    }
    let Some(position) = at else { return Err("nothing's marked so".into()) };
    let size = cx.update_window(window, |_, window, _| window.viewport_size()).map_err(|e| e.to_string())?;
    if !Bounds::new(Default::default(), size).contains(&position) {
        return Err(format!("it's drawn out of sight, at {position:?}"));
    }
    let (button, modifiers) = (if right { MouseButton::Right } else { MouseButton::Left }, Modifiers::default());
    for event in [
        PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers, ..Default::default() }),
        PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }),
        PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }),
    ] {
        let _ = cx.update_window(window, |_, window, cx| window.dispatch_event(event, cx));
        // (drawn between: what a press opens is there for the letting go)
        drawn(window, cx).await;
    }
    Ok(())
}
