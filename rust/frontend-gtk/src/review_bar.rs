//! The review bar under a page an agent changed (reviewbar.DocsBar): a grey footer counting its changes, ↑ and ↓
//! through them, and Accept and Reject for the one highlighted, each held till its fill completes to decide every one
//! on the page (the fill flush over the whole button, clipped to its radius: P757). Its words and stepping are
//! client_core::review's.

use std::{cell::RefCell, rc::Rc, time::Duration};

use client_core::{
    copy::say,
    review::{Bar, Hold},
};
use gtk::{gdk, glib, graphene, prelude::*};
use gtk4 as gtk;

fn paint_hold(cr: &gtk::cairo::Context, w: i32, h: i32, fill: f32) {
    cr.set_source_rgba(1., 1., 1., 0.32);
    cr.rectangle(0., 0., w as f64 * fill as f64, h as f64);
    let _ = cr.fill();
}

/// A composer hint using the same clipped sweep as Accept.
pub(crate) struct HoldHint {
    pub root: gtk::Overlay,
    label: gtk::Label,
    reveal: gtk::Overlay,
    area: gtk::DrawingArea,
    fill: Rc<std::cell::Cell<f32>>,
}
impl HoldHint {
    pub fn new() -> Self {
        let label = gtk::Label::new(None);
        // The label grows beside the mic. Center the visible pair as one unit.
        let reveal = gtk::Overlay::builder().overflow(gtk::Overflow::Hidden).build();
        label.set_halign(gtk::Align::Start);
        reveal.add_overlay(&label);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.set_halign(gtk::Align::Center);
        content.append(&gtk::Image::from_icon_name("audio-input-microphone-symbolic"));
        content.append(&reveal);
        let root = gtk::Overlay::builder().valign(gtk::Align::Center).width_request(108)
            .overflow(gtk::Overflow::Hidden).css_classes(["hold-hint"])
            .visible(false).build();
        root.add_overlay(&content);
        let fill = Rc::new(std::cell::Cell::new(0.));
        let progress = fill.clone();
        let area = gtk::DrawingArea::builder().can_target(false).build();
        area.set_draw_func(move |_, cr, w, h| paint_hold(cr, w, h, progress.get()));
        root.add_overlay(&area);
        Self {root, label, reveal, fill, area}
    }
    pub fn update(&self, text: &str, fill: f32, expansion: f32) {
        self.root.set_width_request(28 + (80. * expansion).round() as i32);
        self.label.set_opacity(expansion as f64);
        if self.label.text().as_str() != text {
            self.label.set_text(text);
            self.root.set_visible(!text.is_empty());
        }
        let (_, width, _, _) = self.label.measure(gtk::Orientation::Horizontal, -1);
        self.reveal.set_margin_start((5. * expansion).round() as i32);
        self.reveal.set_width_request((width as f32 * expansion).round() as i32);
        if self.fill.replace(fill) != fill {
            self.area.queue_draw();
        }
    }
}

type Act = Rc<dyn Fn(bool, bool)>;

fn css() {
    thread_local!(static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if DONE.get() {
        return;
    }
    DONE.set(true);
    let css = baude_theme::css_template(
        ".docs-review { background: alpha(currentColor, {diff.dock-alpha}); padding: 4px 8px 4px 12px; }
.docs-review button { min-height: 26px; padding: 0 8px; }
.docs-review button.suggested-action { padding: 0 12px; }
.docs-review .docs-review-hold { border-radius: 6px; }
.docs-review .docs-review-hold button { border-radius: 6px; }",
    )
    .unwrap_or_default();
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&css);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// Accept or Reject: tapped, the change highlighted; held till its fill completes, every one on the page.
struct HoldAction {
    accept: bool,
    root: gtk::Overlay,
    hold: RefCell<Hold>,
    timer: RefCell<Option<glib::SourceId>>,
    area: gtk::DrawingArea,
}

impl HoldAction {
    fn new(
        text: &str,
        tip: &str,
        accept: bool,
        act: Act,
        holding: Rc<dyn Fn(bool, f32)>,
    ) -> Rc<Self> {
        let button = gtk::Button::builder()
            .label(text)
            .tooltip_text(tip)
            .css_classes(["suggested-action"])
            .build();
        let area = gtk::DrawingArea::builder().can_target(false).build();
        let root = gtk::Overlay::builder()
            .valign(gtk::Align::Center)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["docs-review-hold"])
            .child(&button)
            .build();
        root.add_overlay(&area);
        let this = Rc::new(Self {
            accept,
            root: root.clone(),
            hold: RefCell::default(),
            timer: RefCell::default(),
            area: area.clone(),
        });
        let weak = Rc::downgrade(&this);
        area.set_draw_func(move |_, cr, w, h| {
            if let Some(this) = weak.upgrade()
                && let Some(fill) = this.hold.borrow().fill()
                && fill > 0.
            {
                paint_hold(cr, w, h, fill);
            }
        });
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let (w, a, hd) = (Rc::downgrade(&this), act.clone(), holding.clone());
        click.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let Some(this) = w.upgrade() else { return };
            this.cancel(&hd);
            this.hold.borrow_mut().press();
            let (w2, a2, hd2) = (Rc::downgrade(&this), a.clone(), hd.clone());
            let id = glib::timeout_add_local(Duration::from_millis(16), move || {
                let Some(this) = w2.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let fill = this.hold.borrow().fill().unwrap_or(0.);
                hd2(accept, if fill < 1. { fill } else { 0. });
                this.area.queue_draw();
                if fill < 1. {
                    return glib::ControlFlow::Continue;
                }
                this.timer.borrow_mut().take();
                this.hold.borrow_mut().cancel();
                this.area.queue_draw();
                a2(accept, true);
                glib::ControlFlow::Break
            });
            *this.timer.borrow_mut() = Some(id);
        });
        let (w, a, hd) = (Rc::downgrade(&this), act.clone(), holding.clone());
        click.connect_released(move |_, _, x, y| {
            let Some(this) = w.upgrade() else { return };
            let tapped = this.hold.borrow().fill().is_some_and(|f| f < 1.);
            this.cancel(&hd);
            let (width, height) = (this.root.width() as f64, this.root.height() as f64);
            if tapped && (0. ..width).contains(&x) && (0. ..height).contains(&y) {
                a(accept, false);
            }
        });
        let (w, hd) = (Rc::downgrade(&this), holding.clone());
        click.connect_cancel(move |_, _| {
            if let Some(this) = w.upgrade() {
                this.cancel(&hd);
            }
        });
        root.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        let (w, hd) = (Rc::downgrade(&this), holding);
        motion.connect_leave(move |_| {
            if let Some(this) = w.upgrade() {
                this.cancel(&hd);
            }
        });
        root.add_controller(motion);
        let _ = graphene::Point::zero();
        this
    }

    fn cancel(&self, holding: &Rc<dyn Fn(bool, f32)>) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
        if self.hold.borrow().fill().is_some() {
            holding(true, 0.);
        }
        self.hold.borrow_mut().cancel();
        self.area.queue_draw();
    }
}

pub struct ReviewBar {
    pub root: gtk::Box,
    top: gtk::Box,
    label: gtk::Label,
    arrows: [gtk::Button; 2],
    actions: gtk::Box,
    holds: RefCell<Vec<Rc<HoldAction>>>,
    bar: RefCell<Bar>,
}

impl ReviewBar {
    /// step(±1) for ↑ ↓; decide(accept, all) for Accept and Reject.
    pub fn new(step: impl Fn(i32) + 'static, decide: impl Fn(bool, bool) + 'static) -> Rc<Self> {
        css();
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .visible(false)
            .css_classes(["docs-review"])
            .build();
        let top = gtk::Box::builder().spacing(2).build();
        let label = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption"])
            .build();
        top.append(&label);
        root.append(&top);
        let step = Rc::new(step);
        let arrow = |icon: &str, tip: &str, delta: i32| {
            let b = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let step = step.clone();
            b.connect_clicked(move |_| step(delta));
            top.append(&b);
            b
        };
        let arrows = [
            arrow(
                "go-up-symbolic",
                &say("bot_memory.previous_change", &[]),
                -1,
            ),
            arrow("go-down-symbolic", &say("bot_memory.next_change", &[]), 1),
        ];
        let actions = gtk::Box::builder().spacing(4).build();
        top.append(&actions);
        let this = Rc::new(Self {
            root,
            top,
            label,
            arrows,
            actions: actions.clone(),
            holds: RefCell::default(),
            bar: RefCell::default(),
        });
        let decide: Act = Rc::new(decide);
        let weak = Rc::downgrade(&this);
        let holding: Rc<dyn Fn(bool, f32)> = Rc::new(move |accept, at| {
            if let Some(this) = weak.upgrade() {
                let text = {
                    let mut bar = this.bar.borrow_mut();
                    bar.holding = (at > 0.).then_some((accept, at));
                    bar.text()
                };
                this.label.set_label(&text);
            }
        });
        for accept in [true, false] {
            let name = if accept { "accept" } else { "reject" };
            let hold = HoldAction::new(
                &say(&format!("bot_memory.{name}"), &[]),
                &say(&format!("bot_memory.{name}_visible"), &[]),
                accept,
                decide.clone(),
                holding.clone(),
            );
            actions.append(&hold.root);
            this.holds.borrow_mut().push(hold);
        }
        this
    }

    /// Accept (or Reject) held still partway (at: 0 to 1): its fill shown, the bar saying what letting it fill
    /// would do, nothing decided (the scenes' hold:accept:0.5).
    pub fn freeze(&self, accept: bool, at: f32) {
        for hold in self.holds.borrow().iter().filter(|h| h.accept == accept) {
            *hold.hold.borrow_mut() = Hold::frozen(at);
            hold.area.queue_draw();
        }
        let text = {
            let mut bar = self.bar.borrow_mut();
            bar.holding = Some((accept, at));
            bar.text()
        };
        self.label.set_label(&text);
    }

    /// The actions on a line of their own, under the count, while the list of pages is open (a narrow page).
    pub fn compact(&self, on: bool) {
        let target: gtk::Widget = if on {
            self.root.clone().upcast()
        } else {
            self.top.clone().upcast()
        };
        if self.actions.parent().as_ref() != Some(&target) {
            if let Some(parent) = self.actions.parent() {
                if let Some(b) = parent.downcast_ref::<gtk::Box>() {
                    b.remove(&self.actions);
                }
            }
            if let Some(b) = target.downcast_ref::<gtk::Box>() {
                b.append(&self.actions);
            }
        }
    }

    pub fn update(&self, bar: Bar) {
        // (a hold under way kept: the bar drawn again as it's held says what letting it fill would do)
        let mut bar = bar;
        if self
            .holds
            .borrow()
            .iter()
            .any(|h| h.hold.borrow().fill().is_some())
        {
            bar.holding = self.bar.borrow().holding;
        }
        self.root.set_visible(bar.shown());
        self.root.set_sensitive(bar.enabled);
        let text = bar.text();
        self.label.set_label(&text);
        self.label.set_tooltip_text(Some(&text));
        for arrow in &self.arrows {
            arrow.set_sensitive(bar.can_step());
        }
        *self.bar.borrow_mut() = bar;
    }
}
