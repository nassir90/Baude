//! The status bar under the box (chatview's statusbar, windowproc.update_status, chatparts.ContextMeter/ContextUsage,
//! widgets.WorkingDots): the working dots, the host, the folder and what the last turn did, the background tasks,
//! what the chat's cost, its context. What each says is client-core's model_menus; this draws it.

use std::{cell::Cell, rc::Rc};

use client_core::{
    copy::say,
    model_menus::{DOTS_MS, Dots, Meter},
};
use gtk::{glib, graphene, pango, subclass::prelude::*};
use gtk4 as gtk;
use libadwaita::prelude::*;

mod imp {
    use super::*;
    use std::cell::RefCell;

    /// The count drawn over the context bar: over the fill in the window's background, past it in the text's
    /// colour (ContextMeter.do_snapshot). GTK's LevelBar can't be subclassed here, so it's a layer over one.
    #[derive(Default)]
    pub struct MeterText {
        pub text: RefCell<String>,
        pub fill: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeterText {
        const NAME: &'static str = "BaudeContextMeterText";
        type Type = super::MeterText;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for MeterText {}

    impl WidgetImpl for MeterText {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let bar = self.obj();
            let text = self.text.borrow();
            let (width, height) = (bar.width(), bar.height());
            if text.is_empty() || width <= 0 {
                return;
            }
            let layout = bar.create_pango_layout(Some(&text));
            let attrs = pango::AttrList::new();
            attrs.insert(pango::AttrFloat::new_scale(0.8));
            attrs.insert(pango::AttrFontFeatures::new("tnum"));
            layout.set_attributes(Some(&attrs));
            layout.set_ellipsize(pango::EllipsizeMode::End);
            layout.set_width((width - 6) * pango::SCALE);
            let (tw, th) = layout.pixel_size();
            let origin = graphene::Point::new(
                ((width - tw) as f32 / 2.0).max(3.0),
                (height - th) as f32 / 2.0,
            );
            let fill = (width as f64 * self.fill.get().clamp(0.0, 1.0)).floor() as i32;
            let rtl = bar.direction() == gtk::TextDirection::Rtl;
            let spans = if rtl {
                [(width - fill, width, true), (0, width - fill, false)]
            } else {
                [(0, fill, true), (fill, width, false)]
            };
            #[allow(deprecated)]
            let bg = bar.style_context().lookup_color("window_bg_color");
            for (start, end, on_fill) in spans {
                if end <= start {
                    continue;
                }
                snapshot.push_clip(&graphene::Rect::new(
                    start as f32,
                    0.0,
                    (end - start) as f32,
                    height as f32,
                ));
                snapshot.save();
                snapshot.translate(&origin);
                let colour = match (on_fill, bg) {
                    (true, Some(bg)) => bg,
                    _ => bar.color(),
                };
                snapshot.append_layout(&layout, &colour);
                snapshot.restore();
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub struct MeterText(ObjectSubclass<imp::MeterText>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The meter's width given the room (ContextMeter.WIDTH).
const METER_WIDTH: i32 = 110;

/// The context bar and its count (chatparts.ContextMeter).
#[derive(Clone)]
pub struct ContextMeter {
    pub root: gtk::Overlay,
    pub bar: gtk::LevelBar,
    text: MeterText,
}

impl ContextMeter {
    pub fn new() -> Self {
        let bar = gtk::LevelBar::builder()
            .min_value(0.0)
            .max_value(1.0)
            .valign(gtk::Align::Center)
            .width_request(METER_WIDTH)
            .css_classes(["context-meter"])
            .build();
        // (the context bar's levels, every one the accent: chatparts.meter_levels)
        for name in ["low", "high", "full"] {
            bar.remove_offset_value(Some(name));
        }
        for (name, at) in [("ctx-low", 0.6), ("ctx-mid", 0.85), ("ctx-high", 1.0)] {
            bar.add_offset_value(name, at);
        }
        let text: MeterText = glib::Object::new();
        text.set_can_target(false);
        let root = gtk::Overlay::builder()
            .child(&bar)
            .valign(gtk::Align::Center)
            .build();
        root.add_overlay(&text);
        Self { root, bar, text }
    }

    pub fn set(&self, text: &str, fill: f64) {
        *self.text.imp().text.borrow_mut() = text.to_owned();
        self.text.imp().fill.set(fill);
        self.bar.set_value(fill);
        self.root
            .update_property(&[gtk::accessible::Property::Description(text)]);
        self.text.queue_draw();
    }

    pub fn set_visible(&self, on: bool) {
        self.root.set_visible(on);
    }

    pub fn set_tooltip_text(&self, tip: Option<&str>) {
        self.root.set_tooltip_text(tip);
    }
}

/// What the status bar shows, as the window reads it from the chat (update_status, update_tasks_indicator).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusInput {
    pub dots: Dots,
    /// "local", or the chat's host's name.
    pub host: String,
    pub host_tip: String,
    /// The folder as people say it, then what the last turn did (status_extra).
    pub folder: String,
    pub extra: String,
    /// The background tasks button: its label and tooltip; None: hidden.
    pub tasks: Option<(String, String)>,
    pub cost: String,
    pub meter: Meter,
}

/// The status bar's widgets.
pub struct StatusBar {
    pub root: gtk::Box,
    pub dots: gtk::Label,
    pub host: gtk::Label,
    pub status: gtk::Label,
    pub tasks: gtk::Button,
    pub tasks_label: gtk::Label,
    pub cost: gtk::Label,
    pub meter: ContextMeter,
    /// The count alone, for a model with no window (no bar): "context: 24k".
    pub no_limit: gtk::Label,
    shown: std::cell::RefCell<StatusInput>,
    step: Cell<u8>,
    ticking: Cell<bool>,
}

impl StatusBar {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.add_css_class("statusbar");
        let dots = gtk::Label::builder().xalign(0.0).visible(false).build();
        let host = gtk::Label::builder()
            .label(say("senders.local", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["host-tag", "chat-host", "mono"])
            .build();
        let status = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .hexpand(true)
            .build();
        let tasks_label = gtk::Label::builder()
            .ellipsize(pango::EllipsizeMode::End)
            .xalign(0.0)
            .build();
        let tasks = gtk::Button::builder()
            .visible(false)
            .child(&tasks_label)
            .css_classes(["flat", "tasks-indicator"])
            .build();
        let cost = gtk::Label::builder()
            .xalign(1.0)
            .tooltip_text(say("status_bar.cost_tip", &[]))
            .build();
        let meter = ContextMeter::new();
        let no_limit = gtk::Label::builder()
            .visible(false)
            .css_classes(["dim-label"])
            .build();
        let context = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        context.append(&meter.root);
        context.append(&no_limit);
        for widget in [
            dots.upcast_ref::<gtk::Widget>(),
            host.upcast_ref(),
            status.upcast_ref(),
            tasks.upcast_ref(),
            cost.upcast_ref(),
            context.upcast_ref(),
        ] {
            root.append(widget);
        }
        let bar = Rc::new(Self {
            root,
            dots,
            host,
            status,
            tasks,
            tasks_label,
            cost,
            meter,
            no_limit,
            shown: Default::default(),
            step: Cell::new(0),
            ticking: Cell::new(false),
        });
        bar.update(&StatusInput {
            meter: Meter::new(None, None, false),
            host: say("senders.local", &[]),
            cost: client_core::model_menus::cost(0.0, None),
            ..Default::default()
        });
        bar
    }

    /// Whether the dots say a turn's running (anything but none).
    pub fn busy(&self) -> bool {
        self.dots.is_visible()
    }

    pub fn update(self: &Rc<Self>, input: &StatusInput) {
        if *self.shown.borrow() == *input {
            return;
        }
        *self.shown.borrow_mut() = input.clone();
        self.host.set_text(&input.host);
        self.host.set_tooltip_text(
            Some(&input.host_tip)
                .filter(|t| !t.is_empty())
                .map(String::as_str),
        );
        let line = if input.extra.is_empty() {
            input.folder.clone()
        } else {
            format!("{}   {}", input.folder, input.extra)
        };
        self.status.set_text(&line);
        match &input.tasks {
            Some((label, tip)) => {
                self.tasks_label.set_text(label);
                self.tasks.set_tooltip_text(Some(tip));
                self.tasks.set_visible(true);
            }
            None => self.tasks.set_visible(false),
        }
        self.cost.set_text(&input.cost);
        let meter = &input.meter;
        self.meter.set_visible(!meter.no_limit);
        self.no_limit.set_visible(meter.no_limit);
        self.no_limit.set_text(&meter.text);
        self.meter
            .set(if meter.no_limit { "" } else { &meter.text }, meter.fill);
        self.meter.set_tooltip_text(Some(&meter.tooltip));
        self.no_limit.set_tooltip_text(Some(&meter.tooltip));
        self.set_dots(input.dots);
    }

    /// The working dots (WorkingDots.set_state): stepping •, ••, ••• while working; one amber ● asking; three dim
    /// still ones quiet; nothing between turns. The unlit dots keep their room.
    fn set_dots(self: &Rc<Self>, dots: Dots) {
        let label = &self.dots;
        label.remove_css_class("dots-asking");
        label.remove_css_class("dots-quiet");
        label.set_visible(dots != Dots::None);
        label.set_tooltip_text(
            Some(&dots.tip())
                .filter(|t| !t.is_empty())
                .map(String::as_str),
        );
        match dots {
            Dots::None => {}
            Dots::Asking => {
                label.add_css_class("dots-asking");
                label.set_markup("●");
            }
            Dots::Quiet(_) => {
                label.add_css_class("dots-quiet");
                label.set_markup("•••");
            }
            Dots::Working => {
                self.draw_step();
                self.tick();
            }
        }
    }

    fn draw_step(&self) {
        let lit = Dots::Working.lit(self.step.get()) as usize;
        self.dots.set_markup(&format!(
            "{}<span alpha=\"1\">{}</span>",
            "•".repeat(lit),
            "•".repeat(3 - lit)
        ));
    }

    /// One step every DOTS_MS while working and mapped in a window that's looked at: nothing ticks at rest (P559).
    fn tick(self: &Rc<Self>) {
        if self.ticking.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(std::time::Duration::from_millis(DOTS_MS), move || {
            let Some(bar) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if bar.shown.borrow().dots != Dots::Working {
                bar.ticking.set(false);
                return glib::ControlFlow::Break;
            }
            let active = bar
                .root
                .root()
                .and_then(|r| r.downcast::<gtk::Window>().ok())
                .is_none_or(|w| w.is_active());
            if bar.dots.is_mapped() && active {
                bar.step.set((bar.step.get() + 1) % 3);
                bar.draw_step();
            }
            glib::ControlFlow::Continue
        });
    }
}
