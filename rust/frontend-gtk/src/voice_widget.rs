//! The voice widget (BaudeInternal#667, phase 3; GPUI's shell/voice_widget.rs): a call shown on its own, over
//! everything, while Baude's window isn't showing it (another app in front, another chat, the window hidden):
//! Baude's rounded square with the call's five bars moving in it (the microphone's level while it listens, a steady
//! swell while it speaks, a slow breath while it works, flat and grey while muted), the chat's name and what it's
//! doing, and Mute, Open Baude and End. Dragged anywhere by any part that isn't a button.

use std::{cell::RefCell, rc::Rc};

use client_core::copy::say;
use gtk::{glib, prelude::*};
use gtk4 as gtk;

/// What the call's doing, as the widget says it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Listening,
    Speaking,
    Thinking,
}

/// What the widget shows now: what the call's doing, how loud the microphone is, whether it's muted.
#[derive(Clone, Copy, Debug, Default)]
struct Look {
    state: State,
    level: f32,
    muted: bool,
}

/// The rounded square's side, and the widget's width.
const SQUARE: i32 = 56;
const WIDTH: i32 = 248;

/// What the widget's buttons do.
pub struct Acts {
    pub mute: Box<dyn Fn()>,
    pub open: Box<dyn Fn()>,
    pub end: Box<dyn Fn()>,
}

pub struct Widget {
    pub window: gtk::Window,
    said: gtk::Label,
    mute: gtk::Button,
    waves: gtk::DrawingArea,
    look: Rc<RefCell<Look>>,
}

/// The five bars' heights (px) at t seconds: the microphone's level while it listens, a swell while it speaks, a
/// breath while it works, flat while muted (GPUI's bars).
fn bars(look: &Look, t: f32) -> [f32; 5] {
    let mut out = [0f32; 5];
    for (i, h) in out.iter_mut().enumerate() {
        let i = i as f32;
        // (the middle bar tallest, as the logo's waves)
        let shape = 1. - (i - 2.).abs() * 0.18;
        *h = if look.muted {
            6.
        } else {
            match look.state {
                State::Listening => {
                    let amp = (look.level * 9.).clamp(0.12, 1.);
                    8. + 28. * amp * shape * (0.65 + 0.35 * (t * 9. + i * 1.3).sin())
                }
                State::Speaking => 8. + 28. * shape * (0.55 + 0.45 * (t * 6.5 + i * 1.1).sin().abs()),
                State::Thinking => 8. + 6. * (0.5 + 0.5 * (t * 2.4 + i * 0.8).sin()),
            }
        };
    }
    out
}

impl Widget {
    /// The widget for a call with the chat called name; still: its bars stand still (a scene's).
    pub fn new(name: &str, acts: Acts, still: bool) -> Self {
        let look = Rc::new(RefCell::new(Look::default()));
        let waves = gtk::DrawingArea::builder()
            .content_width(SQUARE)
            .content_height(SQUARE)
            .valign(gtk::Align::Center)
            .css_classes(["voice-widget-waves"])
            .build();
        {
            let look = look.clone();
            waves.set_draw_func(move |area, cr, w, h| {
                let look = *look.borrow();
                // (the accent colour, grey while muted: .voice-widget-waves' CSS)
                let colour = area.color();
                let (w, h) = (f64::from(w), f64::from(h));
                // (Baude's rounded square: its logos' corners)
                let r = w * 0.3;
                cr.new_sub_path();
                cr.arc(w - r, r, r, -std::f64::consts::FRAC_PI_2, 0.);
                cr.arc(w - r, h - r, r, 0., std::f64::consts::FRAC_PI_2);
                cr.arc(r, h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
                cr.arc(r, r, r, std::f64::consts::PI, 3. * std::f64::consts::FRAC_PI_2);
                cr.close_path();
                cr.set_source_rgba(colour.red().into(), colour.green().into(), colour.blue().into(), f64::from(colour.alpha()) * 0.16);
                let _ = cr.fill();
                let t = if still {
                    0.6
                } else {
                    area.frame_clock().map_or(0., |c| c.frame_time() as f32 / 1_000_000.)
                };
                let heights = bars(&look, t);
                let (bar, gap) = (4., 4.);
                let total = 5. * bar + 4. * gap;
                cr.set_source_rgba(colour.red().into(), colour.green().into(), colour.blue().into(), colour.alpha().into());
                for (i, height) in heights.iter().enumerate() {
                    let x = (w - total) / 2. + i as f64 * (bar + gap);
                    let height = f64::from(*height);
                    let y = (h - height) / 2.;
                    let rr = bar / 2.;
                    cr.new_sub_path();
                    cr.arc(x + rr, y + rr, rr, std::f64::consts::PI, 0.);
                    cr.arc(x + rr, y + height - rr, rr, 0., std::f64::consts::PI);
                    cr.close_path();
                    let _ = cr.fill();
                }
            });
        }
        if !still {
            waves.add_tick_callback(|area, _| {
                area.queue_draw();
                glib::ControlFlow::Continue
            });
        }
        let name_label = gtk::Label::builder()
            .label(name)
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading", "voice-widget-name"])
            .build();
        let said = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build();
        let button = |icon: &str, tip: String| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .css_classes(["flat", "circular", "voice-widget-button"])
                .build()
        };
        let mute = button("audio-input-microphone-symbolic", say("voice.widget_mute", &[]));
        let open = button("baude-app-baude-symbolic", say("voice.widget_open", &[]));
        let end = button("window-close-symbolic", say("voice.stop_tip", &[]));
        end.add_css_class("voice-widget-end");
        let Acts { mute: on_mute, open: on_open, end: on_end } = acts;
        mute.connect_clicked(move |_| on_mute());
        open.connect_clicked(move |_| on_open());
        end.connect_clicked(move |_| on_end());
        let buttons = gtk::Box::builder().spacing(2).build();
        buttons.append(&mute);
        buttons.append(&open);
        buttons.append(&end);
        let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        words.append(&name_label);
        words.append(&said);
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        column.append(&words);
        column.append(&buttons);
        let card = gtk::Box::builder()
            .spacing(10)
            .width_request(WIDTH)
            .css_classes(["voice-widget-card"])
            .build();
        card.append(&waves);
        card.append(&column);
        // (dragged by anything that isn't a button)
        let handle = gtk::WindowHandle::new();
        handle.set_child(Some(&card));
        let window = gtk::Window::builder()
            .title(name)
            .focusable(false)
            .decorated(false)
            .resizable(false)
            .css_classes(["voice-widget"])
            .child(&handle)
            .build();
        #[cfg(target_os = "macos")]
        window.connect_realize(|w| emission_gtk::float_above(w.upcast_ref()));
        let widget = Self { window, said, mute, waves, look };
        widget.show(State::Listening, 0., false);
        widget
    }

    /// What the call's doing now, the microphone's level, whether it's muted.
    pub fn show(&self, state: State, level: f32, muted: bool) {
        *self.look.borrow_mut() = Look { state, level, muted };
        let said = say(
            match (muted, state) {
                (true, _) => "voice.widget_muted",
                (false, State::Listening) => "voice.widget_listening",
                (false, State::Speaking) => "voice.widget_speaking",
                (false, State::Thinking) => "voice.widget_thinking",
            },
            &[],
        );
        if self.said.text() != said {
            self.said.set_text(&said);
        }
        self.mute.set_tooltip_text(Some(&say(if muted { "voice.widget_unmute" } else { "voice.widget_mute" }, &[])));
        if muted {
            self.mute.add_css_class("muted");
        } else {
            self.mute.remove_css_class("muted");
        }
        if muted {
            self.waves.add_css_class("muted");
        } else {
            self.waves.remove_css_class("muted");
        }
        self.waves.queue_draw();
    }
}
