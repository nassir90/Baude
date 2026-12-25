//! Send Feedback… as Baude's window and Record's draw it (one dialog for both: owner, "reuse Baude's own code"): the
//! note (Markdown as it's typed), its window captures each with the regions marked on it, Attach transcripts where
//! there's a chat, Cancel and Save; Save writes the note (client_core::feedback) and files it as an issue where a
//! repository's set. A capture: the window's foot a bar (Capture, Cancel), then the window grabbed and Mark Regions
//! over it. What differs between the apps (where the state is kept, what context goes with the note, a toast, the
//! dictation button in the note's corner, how the dialogs are shown) is the host's (FeedbackHost).

use std::{cell::RefCell, path::PathBuf, sync::Arc, time::Duration};

use client_core::{copy::say, feedback};
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
};
use gpui_kit::{
    Disableable,
    input::{Input, InputEvent, InputState},
};

use crate::prefs_kit::{self as kit, Look};

thread_local! {
    /// The note being written, kept while its dialog's shut (a capture taken, Mark Regions over it) and till it's
    /// saved or cancelled.
    pub static DRAFT: RefCell<feedback::Draft> = RefCell::new(feedback::Draft::default());
}

/// Which of feedback's dialogs is shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shown {
    /// The note.
    Note,
    /// Mark Regions over a capture.
    Marks,
}

/// A capture's Mark Regions: which capture, whether the note opens again after, the rectangle being dragged.
#[derive(Clone, Copy, Debug)]
pub struct Marking {
    pub at: usize,
    pub then_feedback: bool,
    pub drag: Option<(f32, f32, f32, f32)>,
}

/// What a host keeps of Send Feedback: the note's box, a capture pending (the bar at the window's foot), Mark Regions.
#[derive(Default)]
pub struct FeedbackState {
    pub note: Option<Entity<InputState>>,
    pub capturing: bool,
    pub marking: Option<Marking>,
}

/// Where a toast's button goes.
pub enum Link {
    Folder(PathBuf),
    Url(String),
}

/// A window Send Feedback is drawn in: Baude's shell, Record.
pub trait FeedbackHost: Sized + 'static {
    fn feedback(&mut self) -> &mut FeedbackState;
    fn feedback_ref(&self) -> &FeedbackState;
    /// Show the note or Mark Regions (the other hidden), or neither.
    fn feedback_show(&mut self, shown: Option<Shown>, cx: &mut Context<Self>);
    /// Whether Attach transcripts is offered (there's a chat to attach).
    fn feedback_offers_transcript(&self) -> bool;
    /// What goes with the note: what's open, its folder, the app; the chat's transcript if it's asked for.
    fn feedback_context(&self, send_transcript: bool, cx: &mut Context<Self>) -> Vec<String>;
    fn feedback_toast(&mut self, said: String, link: Option<(String, Link)>, secs: u64, cx: &mut Context<Self>);
    /// The note's corner's button beside Add a capture (Baude's: dictation, else Save); none: Save alone.
    fn feedback_note_action(&mut self, _note: &Entity<InputState>, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}

fn accent(look: Look) -> [f32; 3] {
    let rgba = gpui::Rgba::from(look.accent);
    [rgba.r, rgba.g, rgba.b]
}

/// Send Feedback…: the note opened, what was written last (a capture's way round) in it, typed into at once.
pub fn open<H: FeedbackHost>(this: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let text = DRAFT.with(|d| d.borrow().text.clone());
    let note = cx.new(|cx| {
        // (growing with what's written, wrapped at the card's width, as the chat's box: a fixed two-row box scrolled
        // the earlier lines out of sight, BaudeInternal#671, #672)
        let mut state = crate::page_looks::message(InputState::new(window, cx).auto_grow(5, 18));
        state.set_value(text, window, cx);
        state
    });
    note.update(cx, |s, cx| s.focus(window, cx));
    cx.subscribe(&note, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    this.feedback().note = Some(note);
    this.feedback_show(Some(Shown::Note), cx);
    cx.notify();
}

// A draft can be drawn repeatedly while typing. Snapshot the PNGs only
// when the list or its annotations change, and identify each snapshot once.
thread_local! {
    static SHOTS: RefCell<Vec<(u64, Arc<feedback::Capture>)>> = const { RefCell::new(Vec::new()) };
}
fn shots_changed() {
    SHOTS.with_borrow_mut(Vec::clear);
}

/// The note's dialog: its captures (each its marks and its ×, clicked: Mark Regions), the note in its card (Add a
/// capture and the host's button in its corner; ⌘↩ saves), Attach transcripts, Cancel and Save.
pub fn dialog<H: FeedbackHost>(this: &mut H, look: Look, cx: &mut Context<H>) -> AnyElement {
    let Some(note) = this.feedback_ref().note.clone() else {
        return div().into_any_element();
    };
    let text = note.read(cx).value().to_string();
    DRAFT.with(|d| d.borrow_mut().text = text);
    let (attach_on, can_save, shots) = DRAFT.with_borrow(|d| {
        let shots = SHOTS.with_borrow_mut(|shots| {
            if shots.is_empty() {
                shots.extend(d.captures.iter().map(|cap| {
                    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                    (NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed), Arc::new(cap.clone()))
                }));
            }
            shots.clone()
        });
        (d.send_transcript, d.can_save(), shots)
    });
    let mut strip = kit::row().gap(px(8.));
    for (n, (key, cap)) in shots.iter().enumerate() {
        let scale = 160. / cap.width.max(cap.height).max(1) as f32;
        strip = strip.child(
            div()
                .id(SharedString::from(format!("thumb-{n}")))
                .relative()
                .cursor_pointer()
                .child(
                    crate::picture::capture(*key, cap.clone(), accent(look))
                        .w(px(cap.width as f32 * scale))
                        .h(px(cap.height as f32 * scale)),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(4.))
                        .left(px(4.))
                        .px(px(4.))
                        .rounded(px(4.))
                        .bg(gpui::black().opacity(0.6))
                        .text_color(gpui::white())
                        .text_size(px(11.))
                        .child(cap.tag()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("thumb-x-{n}")))
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .size(px(20.))
                        .rounded_full()
                        .bg(gpui::black().opacity(0.6))
                        .text_color(gpui::white())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(kit::icon("adwaita/window-close-symbolic.svg", 12.).text_color(gpui::white()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            DRAFT.with(|d| {
                                let mut d = d.borrow_mut();
                                if n < d.captures.len() {
                                    shots_changed();
                                    d.captures.remove(n);
                                }
                            });
                            cx.notify();
                        })),
                )
                .on_click(cx.listener(move |this: &mut H, _, _, cx| {
                    this.feedback().marking = Some(Marking { at: n, then_feedback: false, drag: None });
                    this.feedback_show(Some(Shown::Marks), cx);
                    cx.notify();
                })),
        );
    }
    let add = div()
        .id("feedback-add")
        .size(px(28.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(look.fg.opacity(0.08)))
        .child(kit::icon("adwaita/list-add-symbolic.svg", 16.).text_color(look.fg))
        .on_click(cx.listener(|this: &mut H, _, _, cx| start_capture(this, cx)));
    // (the host's button in the corner: Baude's dictation; else Save)
    let action = this.feedback_note_action(&note, cx).unwrap_or_else(|| {
        kit::icon_button("feedback-corner-save", "lucide/arrow-up.svg", say("common.save", &[]))
            .on_click(cx.listener(|this: &mut H, _, _, cx| save(this, cx)))
            .into_any_element()
    });
    // (a click anywhere on the card puts the caret in the note: the box is only as tall as what's written in it)
    let focus_note = note.clone();
    let card = div()
        .id("feedback-card")
        .relative()
        .cursor_text()
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            focus_note.update(cx, |s, cx| s.focus(window, cx));
        })
        // (⌘↩, Ctrl+↩ elsewhere, saves it, as the dialog's other keys do: taken before the note's own Enter puts a
        // new line in)
        .capture_action(cx.listener(|this: &mut H, enter: &gpui_kit::input::Enter, _, cx| {
            if enter.secondary {
                cx.stop_propagation();
                save(this, cx);
            }
        }))
        .w_full()
        .min_w_0()
        .min_h(px(140.))
        .rounded(px(12.))
        .bg(look.card)
        .border_1()
        .border_color(look.border)
        .p(px(8.))
        .pb(px(38.))
        .child(Input::new(&note).appearance(false).w_full())
        .child(kit::row().absolute().bottom(px(6.)).right(px(6.)).child(add).child(action));
    let attach = kit::row()
        .id("feedback-attach")
        .gap(px(8.))
        .cursor_pointer()
        .child(
            div()
                .size(px(16.))
                .rounded(px(4.))
                .border_1()
                .border_color(look.fg.opacity(0.4))
                .when(attach_on, |d| d.bg(look.accent)),
        )
        .child(say("feedback.attach_transcripts", &[]))
        .on_click(cx.listener(move |_, _, _, cx| {
            DRAFT.with(|d| d.borrow_mut().send_transcript = !attach_on);
            cx.notify();
        }));
    let body = kit::column()
        .gap(px(10.))
        .px(px(18.))
        .pt(px(12.))
        .pb(px(18.))
        .when(!shots.is_empty(), |c| c.child(strip))
        .child(card)
        .when(this.feedback_offers_transcript(), |c| c.child(attach));
    let cancel = kit::dialog_button("feedback-cancel", say("common.cancel", &[])).on_click(cx.listener(
        |this: &mut H, _, _, cx| {
            shots_changed();
            DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
            this.feedback_show(None, cx);
            cx.notify();
        },
    ));
    let save_button = kit::dialog_suggested("feedback-save", say("common.save", &[]))
        .disabled(!can_save)
        .on_click(cx.listener(|this: &mut H, _, _, cx| save(this, cx)));
    let header = kit::header(
        vec![cancel.into_any_element()],
        kit::heading(say("feedback.title", &[])).into_any_element(),
        vec![save_button.into_any_element()],
    );
    kit::dialog("feedback", 560., None, header, body.into_any_element(), look).into_any_element()
}

/// Save: the note written with its captures and context (client_core::feedback::note_files), then filed as an issue
/// where a repository's set; said, with Open Folder (or Open Issue once it's filed).
pub fn save<H: FeedbackHost>(this: &mut H, cx: &mut Context<H>) {
    let mut draft = DRAFT.with(|d| d.borrow().clone());
    if let Some(note) = this.feedback_ref().note.clone() {
        draft.text = note.read(cx).value().to_string();
    }
    if !draft.can_save() {
        return;
    }
    let mut context = this.feedback_context(draft.send_transcript, cx);
    // (what's said of how it looks is of the theme it's under)
    if let Some(theme) = crate::theme::shown_name(cx) {
        context.insert(0, format!("- theme: {theme}"));
    }
    let files = feedback::note_files(&draft, &context, accent(Look::of(cx)));
    let task = cx.background_executor().spawn(async move { (feedback::issues_repo(), feedback::save(files)) });
    cx.spawn(async move |weak, cx| {
        let (repo, saved) = task.await;
        let _ = weak.update(cx, |this, cx| match saved {
            feedback::Saved::Folder(folder) => {
                shots_changed();
                DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
                this.feedback_show(None, cx);
                this.feedback_toast(
                    say(if repo.is_some() { "feedback.saved_filing" } else { "feedback.saved" }, &[]),
                    Some((say("feedback.open_folder", &[]), Link::Folder(folder.clone()))),
                    6,
                    cx,
                );
                if let Some(repo) = repo {
                    file(this, move || feedback::file_issue(&folder, &repo, false), cx);
                }
            }
            feedback::Saved::Unsaved(unsaved) => match repo {
                None => this.feedback_toast(say("feedback.disk_full_kept", &[]), None, 10, cx),
                Some(repo) => {
                    this.feedback_toast(say("feedback.disk_full_filing", &[("repo", repo.clone().into())]), None, 10, cx);
                    file(this, move || feedback::file_unsaved(&unsaved, &repo), cx);
                }
            },
            feedback::Saved::Failed(why) => this.feedback_toast(why, None, 4, cx),
        });
    })
    .detach();
}

/// The note filed as an issue (off the window's thread): said, with Open Issue.
fn file<H: FeedbackHost>(_this: &mut H, run: impl FnOnce() -> Result<String, String> + Send + 'static, cx: &mut Context<H>) {
    let repo = feedback::issues_repo().unwrap_or_default();
    let task = cx.background_executor().spawn(async move { run() });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |this, cx| {
            let said = feedback::filed_said(&repo, &result);
            let button = result.as_ref().ok().map(|url| (say("feedback.open_issue", &[]), Link::Url(url.clone())));
            if result.is_ok() {
                shots_changed();
                DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
                this.feedback_show(None, cx);
            }
            this.feedback_toast(said, button, if result.is_ok() { 8 } else { 10 }, cx);
        });
    })
    .detach();
}

/// Add a capture: the note shut, the Capture bar at the window's foot.
pub fn start_capture<H: FeedbackHost>(this: &mut H, cx: &mut Context<H>) {
    this.feedback_show(None, cx);
    this.feedback().capturing = true;
    cx.notify();
}

/// The Capture bar, at the window's foot under its content (the host puts it there), while a capture's pending.
pub fn capture_bar<H: FeedbackHost>(_this: &mut H, look: Look, cx: &mut Context<H>) -> AnyElement {
    let cancel = kit::dialog_button("capture-cancel", say("common.cancel", &[])).on_click(cx.listener(
        |this: &mut H, _, window, cx| {
            this.feedback().capturing = false;
            open(this, window, cx);
        },
    ));
    let capture = kit::dialog_suggested("capture-go", say("feedback.capture", &[]))
        .on_click(cx.listener(|this: &mut H, _, window, cx| take_capture(this, window, cx)));
    div()
        .w_full()
        .flex_shrink_0()
        .child(
            kit::row()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .bg(look.dialog)
                .border_t_1()
                .border_color(look.border)
                .child(kit::icon("adwaita/camera-photo-symbolic.svg", 16.).text_color(look.fg))
                .child(div().flex_1().truncate().child(say("feedback.capture_bar", &[])))
                .child(cancel)
                .child(capture),
        )
        .into_any_element()
}

/// Capture pressed: the bar hidden, the window grabbed (xcap) after 120 ms, then Mark Regions over it.
pub fn take_capture<H: FeedbackHost>(this: &mut H, window: &mut Window, cx: &mut Context<H>) {
    this.feedback().capturing = false;
    let b = window.bounds();
    let s = window.scale_factor();
    let bounds = (
        (f32::from(b.origin.x) * s) as i32,
        (f32::from(b.origin.y) * s) as i32,
        (f32::from(b.size.width) * s) as i32,
        (f32::from(b.size.height) * s) as i32,
    );
    cx.notify();
    cx.spawn(async move |weak, cx| {
        cx.background_executor().timer(Duration::from_millis(120)).await;
        let shot = cx.background_executor().spawn(async move { crate::capture::window_png(bounds) }).await;
        let _ = weak.update(cx, |this, cx| match shot {
            Some((png, width, height)) => {
                let at = DRAFT.with(|d| {
                    let mut d = d.borrow_mut();
                    shots_changed();
                    d.captures.push(feedback::Capture { png, width, height, items: vec![], regions: vec![] });
                    d.captures.len() - 1
                });
                this.feedback().marking = Some(Marking { at, then_feedback: true, drag: None });
                this.feedback_show(Some(Shown::Marks), cx);
                cx.notify();
            }
            None => this.feedback_toast("Couldn't capture the window".into(), None, 4, cx),
        });
    })
    .detach();
}

/// Mark Regions over a capture: dragged rectangles numbered on it, Clear and Done (back to the note after a capture
/// just taken).
pub fn regions<H: FeedbackHost>(this: &mut H, look: Look, cx: &mut Context<H>) -> AnyElement {
    let Some(Marking { at, then_feedback, drag }) = this.feedback_ref().marking else {
        return div().into_any_element();
    };
    let Some(cap) = DRAFT.with(|d| d.borrow().captures.get(at).cloned()) else {
        return div().into_any_element();
    };
    // (fitted whole into 1060 × 660)
    let (bw, bh) = (1060f32, 660f32);
    let s = (bw / cap.width.max(1) as f32).min(bh / cap.height.max(1) as f32);
    let (w, h) = (cap.width as f32 * s, cap.height as f32 * s);
    let mut pic = div()
        .id("regions-pic")
        .relative()
        .w(px(w))
        .h(px(h))
        .cursor(gpui::CursorStyle::Crosshair)
        .child(img(crate::picture::source_in(&std::sync::Arc::new(cap.png.clone().into()), px(bh))).size_full());
    for (n, (x, y, rw, rh)) in cap.regions.iter().enumerate() {
        let (x, y, rw, rh) = (*x as f32 * s, *y as f32 * s, *rw as f32 * s, *rh as f32 * s);
        pic = pic
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(rw))
                    .h(px(rh))
                    .border_2()
                    .border_color(look.accent)
                    .rounded(px(3.)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(x + rw - 22.))
                    .top(px(if y >= 22. { y - 20. } else { y }))
                    .px(px(5.))
                    .bg(look.accent)
                    .text_color(gpui::white())
                    .text_size(px(12.))
                    .child((n + 1).to_string()),
            );
    }
    if let Some((x0, y0, x1, y1)) = drag {
        pic = pic.child(
            div()
                .absolute()
                .left(px(x0.min(x1)))
                .top(px(y0.min(y1)))
                .w(px((x1 - x0).abs()))
                .h(px((y1 - y0).abs()))
                .border_2()
                .border_color(look.accent),
        );
    }
    let pic = pic
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this: &mut H, ev: &gpui::MouseDownEvent, _, cx| {
                let p = ev.position;
                if let Some(m) = this.feedback().marking.as_mut() {
                    m.drag = Some((f32::from(p.x), f32::from(p.y), f32::from(p.x), f32::from(p.y)));
                }
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |this: &mut H, ev: &gpui::MouseMoveEvent, _, cx| {
            if let Some(Marking { drag: Some(d), .. }) = this.feedback().marking.as_mut() {
                d.2 = f32::from(ev.position.x);
                d.3 = f32::from(ev.position.y);
                cx.notify();
            }
        }))
        .on_mouse_up(
            gpui::MouseButton::Left,
            cx.listener(move |this: &mut H, ev: &gpui::MouseUpEvent, window, cx| {
                let Some(Some((x0, y0, _, _))) = this.feedback().marking.as_mut().map(|m| m.drag.take()) else {
                    return;
                };
                let (x1, y1) = (f32::from(ev.position.x), f32::from(ev.position.y));
                // (the picture's place on screen: centred in the window under the header)
                let size = window.viewport_size();
                let left = (f32::from(size.width) - w) / 2.;
                let top = (f32::from(size.height) - h) / 2. + 30.;
                let to = |x: f32, y: f32| {
                    (((x - left) / s).clamp(0., cap.width as f32), ((y - top) / s).clamp(0., cap.height as f32))
                };
                let (a, b) = (to(x0.min(x1), y0.min(y1)), to(x0.max(x1), y0.max(y1)));
                let (rw, rh) = ((b.0 - a.0).round() as i32, (b.1 - a.1).round() as i32);
                if rw > 4 && rh > 4 {
                    DRAFT.with(|d| {
                        if let Some(c) = d.borrow_mut().captures.get_mut(at) {
                            shots_changed();
                            c.regions.push((a.0.round() as i32, a.1.round() as i32, rw, rh));
                        }
                    });
                }
                cx.notify();
            }),
        );
    let clear = kit::dialog_button("regions-clear", say("common.clear", &[])).on_click(cx.listener(move |_, _, _, cx| {
        DRAFT.with(|d| {
            if let Some(c) = d.borrow_mut().captures.get_mut(at) {
                shots_changed();
                c.regions.clear();
            }
        });
        cx.notify();
    }));
    let done = kit::dialog_suggested("regions-done", say("common.done", &[])).on_click(cx.listener(
        move |this: &mut H, _, window, cx| {
            this.feedback().marking = None;
            this.feedback_show(None, cx);
            if then_feedback {
                open(this, window, cx);
            }
            cx.notify();
        },
    ));
    let header = kit::header(
        vec![clear.into_any_element()],
        kit::heading(say("feedback_regions.title", &[])).into_any_element(),
        vec![done.into_any_element()],
    );
    let body = kit::column().items_center().gap(px(6.)).child(kit::dim(say("feedback_regions.hint", &[]), look)).child(pic);
    kit::dialog("mark-regions", 1100., Some(760.), header, body.into_any_element(), look).into_any_element()
}
