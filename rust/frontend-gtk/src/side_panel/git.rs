//! The Git page (schema/ui/Git.panel.json, gitview.GitPage): the open chat's branches' history as a log with lanes and
//! authors' pictures, the branch picker, what the branch tracks and came from, Auto-fix, the pull requests the chat
//! touches, a commit's card and its diff. What it reads and says is client_core::side_panel::git's (GitView).

use std::{
    cell::{Cell, RefCell},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    side_panel::{
        BackTo,
        git::{
            self as core, Ask, GitRef, GitView, LogRow, Pull, Shown, Target,
            lanes::{self, LaneRow},
            text::{self, ChipKind, Line, Piece},
        },
    },
};
use gtk::{gdk, glib, graphene, pango};
use gtk4 as gtk;
use libadwaita as adw;

use super::{PanelPage, widgets};
use crate::{app::Shell, host_ask, widgets::themed_icon};

struct Inner {
    view: RefCell<GitView>,
    /// What it's shown in: Baude's window, or Record's (GitHost).
    host: RefCell<Option<Rc<dyn GitHost>>>,
    toasts: adw::ToastOverlay,
    stack: gtk::Stack,
    where_: gtk::Label,
    every: gtk::ToggleButton,
    every_set: RefCell<Option<glib::SignalHandlerId>>,
    refresh_icon: gtk::Stack,
    picker: gtk::MenuButton,
    picked_name: gtk::Label,
    picked_more: gtk::Label,
    branches: gtk::ListBox,
    /// The branch list being drawn (its selection changing isn't a pick).
    filling: Cell<bool>,
    info: gtk::Label,
    autofix: gtk::Box,
    autofix_switch: gtk::Switch,
    autofix_set: RefCell<Option<glib::SignalHandlerId>>,
    pulls_scroll: gtk::ScrolledWindow,
    pulls: gtk::ListBox,
    list: gtk::ListBox,
    list_scroll: gtk::ScrolledWindow,
    more: gtk::Button,
    card_title: gtk::Label,
    card_body: gtk::Box,
    diff_title: gtk::Label,
    diff_note: gtk::Label,
    diff_text: gtk::Label,
    missing_title: gtk::Label,
    missing_fix: gtk::Label,
    /// What each part was last drawn from.
    drawn: RefCell<[u64; 4]>,
    scene: RefCell<Vec<String>>,
}

pub struct View {
    inner: Rc<Inner>,
}

fn hash(what: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    what.hash(&mut h);
    h.finish()
}

fn rgba(hex: &str, alpha: f32) -> gdk::RGBA {
    let mut c = gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::BLACK);
    c.set_alpha(alpha);
    c
}

fn esc(s: &str) -> String {
    glib::markup_escape_text(s).to_string()
}

// ------------------------------------------------------------------------------------------- lines as markup --

/// A chip's or pill's place in a label's text: its bytes, and how it's drawn.
#[derive(Clone, Debug)]
enum Patch {
    Chip(ChipKind),
    Pill(Option<String>),
}

/// A line's pieces as Pango markup, with where its chips and pills are in the text (bytes), for their patches.
fn markup(line: &[Piece], scale: f64) -> (String, Vec<(usize, usize, Patch)>) {
    let mut out = String::new();
    let mut at = 0usize;
    let mut patches = Vec::new();
    let pct = (scale * 100.).round() as i32;
    // (a gap kept at a patch's ends: an invisible separator, spaced out)
    let gap = |px: i32| format!("<span letter_spacing=\"{}\">\u{2063}</span>", px * 1024);
    for piece in line {
        match piece {
            Piece::Text(t) => {
                let mut s = esc(&t.text);
                if t.mono {
                    s = format!("<tt>{s}</tt>");
                }
                if t.bold {
                    s = format!("<b>{s}</b>");
                }
                if let Some(color) = t.color {
                    s = format!("<span foreground=\"{color}\">{s}</span>");
                }
                if t.faint {
                    s = format!("<span alpha=\"70%\">{s}</span>");
                }
                if let Some(link) = &t.link {
                    s = format!("<a href=\"{}\">{s}</a>", esc(link));
                }
                out.push_str(&s);
                at += t.text.len();
            }
            Piece::Chip { text, kind } => {
                let weight = if *kind == ChipKind::Head {
                    "bold"
                } else {
                    "normal"
                };
                let start = at;
                out.push_str(&format!(
                    "<span allow_breaks=\"false\">{}<span size=\"{pct}%\" weight=\"{weight}\" {}>{}</span>{}</span>",
                    gap(5),
                    chip_text(*kind),
                    esc(text),
                    gap(5)
                ));
                at += 3 + text.len() + 3;
                patches.push((start, at, Patch::Chip(*kind)));
            }
            Piece::Pill(p) => {
                let start = at;
                let num = p.number.to_string();
                let mut inner = esc(&num);
                if let Some(color) = text::pr_color(p.state.as_deref()) {
                    inner = format!("<span foreground=\"{color}\">{inner}</span>");
                }
                if p.state.as_deref() == Some("closed") {
                    inner = format!("<s>{inner}</s>");
                }
                // (its logo's place: the separator spaced as wide as the logo, its gap and the pill's start)
                out.push_str(&format!(
                    "<a href=\"{}\" title=\"{}\"><span underline=\"none\" allow_breaks=\"false\" size=\"{pct}%\">{}{inner}{}</span></a>",
                    esc(&p.url),
                    esc(&p.tip),
                    "\u{2003}\u{2009}",
                    gap(5)
                ));
                at += 6 + num.len() + 3;
                patches.push((start, at, Patch::Pill(p.state.clone())));
            }
        }
    }
    (out, patches)
}

thread_local! {
    /// Labels coloured @accent_color and @accent_bg_color (the theme's, as its CSS has them): what chips are drawn in.
    static ACCENT: RefCell<Option<(gtk::Label, gtk::Label)>> = const { RefCell::new(None) };
}

const CSS: &str =
    ".git-accent { color: @accent_color; } .git-accent-bg { color: @accent_bg_color; }";

/// The theme's accent: (its text's colour, its fill's).
fn accent() -> (gdk::RGBA, gdk::RGBA) {
    ACCENT.with(|a| {
        a.borrow()
            .as_ref()
            .map(|(text, bg)| (text.color(), bg.color()))
            .unwrap_or_else(|| {
                let c = adw::StyleManager::default().accent_color_rgba();
                (c, c)
            })
    })
}

fn hex_of(c: gdk::RGBA) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        (c.red() * 255.).round() as u8,
        (c.green() * 255.).round() as u8,
        (c.blue() * 255.).round() as u8
    )
}

/// A chip's name's colour (refkinds.chip_colors), as a Pango span's attributes: a remote's the label's own text at
/// 0.7, the rest their colour.
fn chip_text(kind: ChipKind) -> String {
    let colour = match kind {
        ChipKind::Tag => lanes::tag().to_owned(),
        ChipKind::Chat => lanes::chat().to_owned(),
        ChipKind::Remote => return "fgalpha=\"70%\"".into(),
        ChipKind::Local | ChipKind::Head => hex_of(accent().0),
    };
    format!("foreground=\"{colour}\"")
}

mod patched {
    //! A label with its chips' and pills' patches drawn under it: a widget of one child, the label, measured and
    //! placed as it is; its snapshot the patches (draw_patches), then the label.
    use std::cell::RefCell;

    use gtk::{glib, prelude::*, subclass::prelude::*};
    use gtk4 as gtk;

    #[derive(Default)]
    pub struct Imp {
        pub label: RefCell<Option<gtk::Label>>,
        pub paint: RefCell<Option<Box<dyn Fn(&gtk::Widget, &gtk::Snapshot)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "BaudeGitPatched";
        type Type = Patched;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Imp {
        fn dispose(&self) {
            if let Some(label) = self.label.borrow_mut().take() {
                label.unparent();
            }
        }
    }

    impl WidgetImpl for Imp {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match self.label.borrow().as_ref() {
                Some(label) => label.measure(orientation, for_size),
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(label) = self.label.borrow().as_ref() {
                label.allocate(width, height, baseline, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            if let Some(paint) = self.paint.borrow().as_ref() {
                paint(widget.upcast_ref(), snapshot);
            }
            if let Some(label) = self.label.borrow().as_ref() {
                widget.snapshot_child(label, snapshot);
            }
        }
    }

    glib::wrapper! {
        pub struct Patched(ObjectSubclass<Imp>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
    }

    impl Patched {
        pub fn new(
            label: &gtk::Label,
            paint: impl Fn(&gtk::Widget, &gtk::Snapshot) + 'static,
        ) -> Self {
            let me: Self = glib::Object::new();
            label.set_parent(&me);
            *me.imp().label.borrow_mut() = Some(label.clone());
            *me.imp().paint.borrow_mut() = Some(Box::new(paint));
            me.set_hexpand(true);
            me
        }
    }
}

/// A label with chips and pills in its text: their patches drawn behind it, a pill's merge logo at its start
/// (refkinds.LinkLabel).
struct ChipLabel {
    root: patched::Patched,
    label: gtk::Label,
    patches: Rc<RefCell<Vec<(usize, usize, Patch)>>>,
}

impl ChipLabel {
    fn new(label: gtk::Label) -> Self {
        let patches: Rc<RefCell<Vec<(usize, usize, Patch)>>> = Rc::default();
        let (l, p) = (label.clone(), Rc::clone(&patches));
        let root = patched::Patched::new(&label, move |widget, snapshot| {
            let (w, h) = (widget.width() as f32, widget.height() as f32);
            let cr = snapshot.append_cairo(&graphene::Rect::new(0., 0., w, h));
            draw_patches(widget, &cr, &l, &p.borrow());
        });
        Self {
            root,
            label,
            patches,
        }
    }

    fn set(&self, line: &[Piece], scale: f64) {
        let (m, patches) = markup(line, scale);
        *self.patches.borrow_mut() = patches;
        self.label.set_markup(&m);
    }
}

fn draw_patches(
    area: &gtk::Widget,
    cr: &gtk::cairo::Context,
    label: &gtk::Label,
    patches: &[(usize, usize, Patch)],
) {
    if patches.is_empty() {
        return;
    }
    let layout = label.layout();
    let (ox, oy) = label.layout_offsets();
    let Some(at) = label.compute_point(area, &graphene::Point::new(ox as f32, oy as f32)) else {
        return;
    };
    let fg = label.color();
    let (accent_text, accent) = accent();
    for (start, end, patch) in patches {
        let a = layout.index_to_pos(*start as i32);
        let b = layout.index_to_pos(*end as i32);
        let s = f64::from(pango::SCALE);
        // (the chip's own text's box: its smaller size's line, a pixel more each way)
        let mid = layout.index_to_pos((*start + 3) as i32);
        let x = f64::from(at.x()) + f64::from(a.x()) / s;
        let w = (f64::from(b.x()) - f64::from(a.x())) / s;
        let y = f64::from(at.y()) + f64::from(mid.y()) / s - 1.;
        let h = f64::from(mid.height()) / s + 2.;
        let (color, alpha) = match patch {
            Patch::Chip(ChipKind::Tag) => (rgba(lanes::tag(), 1.), 0.16),
            Patch::Chip(ChipKind::Chat) => (rgba(lanes::chat(), 1.), 0.18),
            Patch::Chip(ChipKind::Remote) => (fg, 0.08),
            Patch::Chip(_) => (accent, 0.14),
            // (one not known yet: the accent's, a link's, as its number is: refkinds.pull_colors)
            Patch::Pill(state) => (
                text::pr_color(state.as_deref()).map_or(accent_text, |c| rgba(c, 1.)),
                if matches!(state.as_deref(), None | Some("closed")) {
                    0.09
                } else {
                    0.16
                },
            ),
        };
        if w <= 0. {
            continue;
        }
        rounded(cr, x, y, w, h, 4.);
        cr.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            f64::from(color.alpha()) * alpha,
        );
        let _ = cr.fill();
        if let Patch::Pill(state) = patch {
            let c = text::pr_color(state.as_deref()).map_or(accent_text, |c| rgba(c, 1.));
            // (in the place kept before its number: an em space and a thin one)
            let room = f64::from(layout.index_to_pos((*start + 6) as i32).x() - a.x()) / s;
            let size = (h * 0.8).min(room - 3.).max(4.);
            merge_logo(cr, x + 4., y + h / 2., size, &c);
        }
    }
}

fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2., 0.);
    cr.arc(x + w - r, y + h - r, r, 0., PI / 2.);
    cr.arc(x + r, y + h - r, r, PI / 2., PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

/// git's merge logo (schema/icons/links/merge.svg), size px tall, its left edge at x, centred on y.
fn merge_logo(cr: &gtk::cairo::Context, x: f64, y: f64, size: f64, c: &gdk::RGBA) {
    let k = size / 16.;
    let top = y - size / 2.;
    let p = |px: f64, py: f64| (x + (px - 2.) * k, top + py * k);
    cr.set_source_rgba(
        f64::from(c.red()),
        f64::from(c.green()),
        f64::from(c.blue()),
        f64::from(c.alpha()),
    );
    cr.set_line_width(1.35 * k);
    for (cx, cy) in [(4.6, 3.3), (4.6, 12.7), (11.6, 9.)] {
        let (cx, cy) = p(cx, cy);
        cr.new_sub_path();
        cr.arc(cx, cy, 1.85 * k, 0., std::f64::consts::TAU);
    }
    let (ax, ay) = p(4.6, 5.2);
    let (bx, by) = p(4.6, 10.8);
    cr.move_to(ax, ay);
    cr.line_to(bx, by);
    let (c1x, c1y) = p(4.6, 7.5);
    let (c2x, c2y) = p(6.2, 9.);
    let (ex, ey) = p(9.7, 9.);
    cr.move_to(ax, ay);
    cr.curve_to(c1x, c1y, c2x, c2y, ex, ey);
    let _ = cr.stroke();
}

/// How far down a label its first line's ink is, px (gitview.first_line_top): its glyphs' and patches' tops.
fn first_line_top(label: &gtk::Label, patched: bool) -> f64 {
    let layout = label.layout();
    let (ink, logical) = layout.iter().line_extents();
    let s = f64::from(pango::SCALE);
    let mut top = if ink.height() > 0 {
        f64::from(ink.y()) / s
    } else {
        f64::from(logical.y()) / s
    };
    if patched {
        let chip = layout.index_to_pos(3);
        top = top.min(f64::from(chip.y()) / s - 1.);
    }
    top.max(0.)
}

// -------------------------------------------------------------------------------------------- the widgets --

fn flat_button(icon: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build()
}

fn open_url(widget: &impl IsA<gtk::Widget>, url: &str) {
    let window = widget.root().and_downcast::<gtk::Window>();
    gtk::UriLauncher::new(url).launch(window.as_ref(), gio_none(), |_| {});
}

fn gio_none() -> Option<&'static gtk::gio::Cancellable> {
    None
}

fn link_label(label: &gtk::Label) {
    label.connect_activate_link(|label, uri| {
        open_url(label, uri);
        glib::Propagation::Stop
    });
}

/// A pull request's pill on its own (the list at the top's): git's merge logo and its number, in its colour.
fn pull_pill(p: &Pull) -> gtk::Widget {
    let pill = gtk::Box::builder()
        .spacing(3)
        .valign(gtk::Align::Start)
        .css_classes(["git-pr"])
        .build();
    // (its colour: .git-pr.<state>, git.pr-* tokens)
    if let Some(state) = p.state.as_deref() {
        pill.add_css_class(state);
    }
    let state = p.state.clone();
    let logo = gtk::DrawingArea::builder()
        .content_width(10)
        .content_height(10)
        .valign(gtk::Align::Center)
        .build();
    logo.set_draw_func(move |area, cr, w, h| {
        let c = text::pr_color(state.as_deref()).map_or(area.color(), |c| rgba(c, 1.));
        merge_logo(
            cr,
            2. * f64::from(w) / 16.,
            f64::from(h) / 2.,
            f64::from(h),
            &c,
        );
    });
    pill.append(&logo);
    pill.append(&gtk::Label::new(Some(&p.number.to_string())));
    if let Some(s) = &p.state
        && text::pr_color(Some(s)).is_some()
    {
        pill.add_css_class(s);
    }
    pill.upcast()
}

/// A row's slice of the commit graph (GitLane): its lanes, a dot level with its picture's middle.
fn lane_area(
    row: &LaneRow,
    cols: usize,
    chat: bool,
    dim: bool,
    line: &gtk::Label,
    avatar: &gtk::Widget,
) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .vexpand(true)
        .width_request(lanes::width(cols) as i32)
        .build();
    let (row, line, avatar) = (row.clone(), line.clone(), avatar.clone());
    area.set_draw_func(move |_, cr, _w, h| {
        let h = f64::from(h);
        let top = core::ROW_PAD as f64 + first_line_top(&line, true);
        // (the picture's top level with the subject's first line's)
        if (f64::from(avatar.margin_top()) - top).abs() >= 1. {
            let (a, t) = (avatar.clone(), top.round() as i32);
            glib::idle_add_local_once(move || a.set_margin_top(t));
        }
        let mid = (top + f64::from(core::AVATAR) / 2.).min(h);
        let alpha = if dim { 0.45 } else { 1. };
        let set = |cr: &gtk::cairo::Context, hex: &str| {
            let c = rgba(hex, 1.);
            cr.set_source_rgba(
                f64::from(c.red()),
                f64::from(c.green()),
                f64::from(c.blue()),
                alpha,
            );
        };
        cr.set_line_width(1.6);
        let x = |c: usize| f64::from(lanes::x(c));
        let xc = x(row.col);
        let line_to =
            |cr: &gtk::cairo::Context, x1: f64, y1: f64, x2: f64, y2: f64, lane: usize| {
                set(cr, lanes::color(lane));
                cr.move_to(x1, y1);
                if (x1 - x2).abs() < 0.1 {
                    cr.line_to(x2, y2);
                } else {
                    let m = (y1 + y2) / 2.;
                    cr.curve_to(x1, m, x2, m, x2, y2);
                }
                let _ = cr.stroke();
            };
        for &(c, lane) in &row.through {
            line_to(cr, x(c), 0., x(c), h, lane);
        }
        for &(c, lane) in &row.into {
            line_to(cr, x(c), 0., xc, mid, lane);
        }
        for &(c, lane) in &row.out {
            line_to(cr, xc, mid, x(c), h, lane);
        }
        set(
            cr,
            if chat {
                lanes::chat()
            } else {
                lanes::color(row.id)
            },
        );
        cr.arc(xc, mid, 4., 0., std::f64::consts::TAU);
        let _ = cr.fill();
    });
    area
}

/// Someone's picture set into the page (imageviews.shaded_picture): their initials on a colour until a picture comes,
/// a shade over it, clipped round.
fn shaded_avatar(name: &str, email: &str) -> gtk::Widget {
    let avatar = adw::Avatar::builder()
        .size(core::AVATAR as i32)
        .text(name)
        .show_initials(true)
        .build();
    if let Some(data) = core::avatars::picture_of(email)
        && let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&data[..]))
    {
        avatar.set_custom_image(Some(&texture));
    }
    let frame = gtk::Overlay::builder()
        .css_classes(["picture-frame"])
        .overflow(gtk::Overflow::Hidden)
        .valign(gtk::Align::Start)
        .halign(gtk::Align::End)
        .child(&avatar)
        .build();
    let shade = gtk::Box::builder()
        .css_classes(["picture-shade"])
        .can_target(false)
        .build();
    frame.add_overlay(&shade);
    frame.upcast()
}

/// A file's lines added (green) and removed (red), as a bar scaled to the commit's biggest file (GitDelta).
fn delta_bar(added: u64, removed: u64, biggest: u64) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(48)
        .content_height(6)
        .valign(gtk::Align::Center)
        .build();
    area.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let fg = area.color();
        cr.set_source_rgba(
            f64::from(fg.red()),
            f64::from(fg.green()),
            f64::from(fg.blue()),
            0.12,
        );
        cr.rectangle(0., 0., w, h);
        let _ = cr.fill();
        let big = biggest.max(1) as f64;
        let a = w * added as f64 / big;
        let r = w * removed as f64 / big;
        let g = rgba(text::ADDED, 1.);
        cr.set_source_rgb(
            f64::from(g.red()),
            f64::from(g.green()),
            f64::from(g.blue()),
        );
        cr.rectangle(0., 0., a, h);
        let _ = cr.fill();
        let red = rgba(text::REMOVED, 1.);
        cr.set_source_rgb(
            f64::from(red.red()),
            f64::from(red.green()),
            f64::from(red.blue()),
        );
        cr.rectangle(a, 0., r, h);
        let _ = cr.fill();
    });
    area
}

fn line_markup(line: &Line) -> String {
    markup(line, 1.).0
}

#[allow(dead_code)] // (hover and focus: Signal's links call them)
impl View {
    pub fn new() -> Self {
        let toasts = adw::ToastOverlay::new();
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::SlideLeftRight)
            .vexpand(true)
            .build();
        toasts.set_child(Some(&stack));
        let top = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let head = gtk::Box::builder()
            .spacing(6)
            .margin_start(10)
            .margin_end(super::widgets::inset_end())
            .margin_top(8)
            .build();
        let where_ = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(pango::EllipsizeMode::Start)
            .hexpand(true)
            .selectable(true)
            .css_classes(["dim-label"])
            .build();
        head.append(&where_);
        let every = gtk::ToggleButton::builder()
            .icon_name(themed_icon(
                "view-list-bullet-symbolic",
                "view-list-symbolic",
            ))
            .tooltip_text(say("git.show_every_branch", &[]))
            .css_classes(["flat"])
            .build();
        head.append(&every);
        // (the refresh button: its icon turns while what it asked is read: RefreshButton)
        let refresh_icon = gtk::Stack::new();
        refresh_icon.add_named(
            &gtk::Image::from_icon_name("view-refresh-symbolic"),
            Some("icon"),
        );
        refresh_icon.add_named(
            &gtk::Spinner::builder().spinning(true).build(),
            Some("turning"),
        );
        let refresh = gtk::Button::builder()
            .child(&refresh_icon)
            .tooltip_text(say("git.fetch_tip", &[]))
            .css_classes(["flat"])
            .build();
        head.append(&refresh);
        let (accent_text, accent_bg) = (
            gtk::Label::builder()
                .visible(false)
                .css_classes(["git-accent"])
                .build(),
            gtk::Label::builder()
                .visible(false)
                .css_classes(["git-accent-bg"])
                .build(),
        );
        head.append(&accent_text);
        head.append(&accent_bg);
        ACCENT.with(|a| *a.borrow_mut() = Some((accent_text, accent_bg)));
        if let Some(display) = gdk::Display::default() {
            let css = gtk::CssProvider::new();
            css.load_from_string(CSS);
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        top.append(&head);
        // the branches shown: a list chosen from as files are (a click picks one, Shift or Ctrl (⌘) and a click adds
        // one or takes it out), shown once it's closed. The button's name cut in the middle: never widening the panel
        let picker = gtk::MenuButton::builder()
            .margin_start(10)
            .margin_end(super::widgets::inset_end())
            .always_show_arrow(true)
            .css_classes(["git-branches"])
            .tooltip_text(say("git.branches_tip", &[]))
            .build();
        let said = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let picked_name = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(pango::EllipsizeMode::Middle)
            .build();
        let picked_more = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .visible(false)
            .css_classes(["dim-label"])
            .build();
        said.append(&picked_name);
        said.append(&picked_more);
        picker.set_child(Some(&said));
        let branches = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Multiple)
            .activate_on_single_click(false)
            .build();
        branches.set_header_func(|row, before| {
            let touched = |r: &gtk::ListBoxRow| r.widget_name() == "touched";
            let rule = before.is_some_and(touched) && !touched(row);
            if rule != row.header().is_some() {
                row.set_header(
                    rule.then(|| {
                        gtk::Separator::builder()
                            .margin_top(4)
                            .margin_bottom(4)
                            .build()
                    })
                    .as_ref(),
                );
            }
        });
        let branch_list = gtk::Popover::builder()
            .css_classes(["git-branches"])
            .child(
                &gtk::ScrolledWindow::builder()
                    .child(&branches)
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .propagate_natural_width(true)
                    .propagate_natural_height(true)
                    .max_content_height(420)
                    .build(),
            )
            .build();
        picker.set_popover(Some(&branch_list));
        top.append(&picker);
        let info = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .margin_start(12)
            .margin_end(super::widgets::inset_end())
            .wrap_mode(pango::WrapMode::WordChar)
            .visible(false)
            .build();
        link_label(&info);
        top.append(&info);
        let autofix = gtk::Box::builder()
            .spacing(6)
            .margin_start(12)
            .margin_end(super::widgets::inset_end())
            .visible(false)
            .build();
        autofix.append(
            &gtk::Label::builder()
                .label(say("autofix.title", &[]))
                .xalign(0.)
                .hexpand(true)
                .build(),
        );
        let autofix_switch = gtk::Switch::builder()
            .valign(gtk::Align::Center)
            .tooltip_text(say("autofix.tip", &[]))
            .build();
        autofix.append(&autofix_switch);
        top.append(&autofix);
        let pulls = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["git-log", "git-pulls"])
            .build();
        pulls.connect_row_activated(|_, row| {
            let url = row.widget_name();
            if !url.is_empty() {
                open_url(row, &url);
            }
        });
        let pulls_scroll = gtk::ScrolledWindow::builder()
            .child(&pulls)
            .visible(false)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        top.append(&pulls_scroll);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["git-log"])
            .build();
        list.set_placeholder(Some(&widgets::empty(&say("git.no_commits", &[]))));
        let more = gtk::Button::builder()
            .label(say("git.show_more", &[]))
            .halign(gtk::Align::Center)
            .visible(false)
            .margin_top(6)
            .css_classes(["flat"])
            .build();
        // (10 px under its last commit, or under Show more, scrolled to its end: BaudeInternal#458)
        let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_bottom(10).build();
        body.append(&list);
        body.append(&more);
        let list_scroll = gtk::ScrolledWindow::builder()
            .child(&body)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        top.append(&list_scroll);
        stack.add_named(&top, Some("list"));
        // a commit's card
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let card_head = widgets::detail_header(BackTo::Log);
        card.append(&card_head.root);
        let card_body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(12)
            .build();
        card.append(
            &gtk::ScrolledWindow::builder()
                .child(&card_body)
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
        );
        stack.add_named(&card, Some("detail"));
        // a diff (the commit's, or a file's in it)
        let diff = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let diff_head = widgets::detail_header(BackTo::Log);
        diff.append(&diff_head.root);
        let diff_note = gtk::Label::builder()
            .xalign(0.)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["dim-label", "caption"])
            .build();
        diff.append(&diff_note);
        let diff_text = gtk::Label::builder()
            .xalign(0.)
            .yalign(0.)
            .selectable(true)
            .css_classes(["mono"])
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(12)
            .build();
        diff.append(
            &gtk::ScrolledWindow::builder()
                .child(&diff_text)
                .vexpand(true)
                .build(),
        );
        stack.add_named(&diff, Some("diff"));
        // git isn't on the host (depsview.Missing)
        let missing = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .margin_start(24)
            .margin_end(24)
            .css_classes(["dep-missing"])
            .build();
        missing.append(
            &gtk::Image::builder()
                .icon_name("package-x-generic-symbolic")
                .pixel_size(32)
                .css_classes(["dim-label"])
                .build(),
        );
        let missing_title = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["title-3"])
            .build();
        missing.append(&missing_title);
        let missing_fix = gtk::Label::builder()
            .selectable(true)
            .wrap(true)
            .css_classes(["mono"])
            .build();
        missing.append(&missing_fix);
        let again = gtk::Button::builder()
            .label(say("common.try_again", &[]))
            .halign(gtk::Align::Center)
            .css_classes(["pill"])
            .build();
        missing.append(&again);
        stack.add_named(&missing, Some("missing"));
        let inner = Rc::new(Inner {
            view: RefCell::default(),
            host: RefCell::default(),
            toasts,
            stack,
            where_,
            every: every.clone(),
            every_set: RefCell::default(),
            refresh_icon,
            picker,
            picked_name,
            picked_more,
            branches: branches.clone(),
            filling: Cell::new(false),
            info,
            autofix,
            autofix_switch: autofix_switch.clone(),
            autofix_set: RefCell::default(),
            pulls_scroll,
            pulls,
            list: list.clone(),
            list_scroll,
            more: more.clone(),
            card_title: card_head.title.clone(),
            card_body,
            diff_title: diff_head.title.clone(),
            diff_note,
            diff_text,
            missing_title,
            missing_fix,
            drawn: RefCell::default(),
            scene: RefCell::default(),
        });
        let act = |f: fn(&Rc<Inner>) -> Vec<Ask>| {
            let weak = Rc::downgrade(&inner);
            move || {
                if let Some(inner) = weak.upgrade() {
                    let asks = f(&inner);
                    inner.send(asks);
                    inner.draw();
                }
            }
        };
        let id = every.connect_toggled({
            let weak = Rc::downgrade(&inner);
            move |b| {
                if let Some(inner) = weak.upgrade() {
                    let asks = inner.view.borrow_mut().set_every(b.is_active());
                    inner.send(asks);
                    inner.draw();
                }
            }
        });
        *inner.every_set.borrow_mut() = Some(id);
        let go = act(|inner| inner.view.borrow_mut().refresh());
        refresh.connect_clicked(move |_| go());
        let go = act(|inner| inner.view.borrow_mut().load(false, None));
        again.connect_clicked(move |_| go());
        let go = act(|inner| inner.view.borrow_mut().show_more());
        more.connect_clicked(move |_| go());
        for back in [&card_head.back, &diff_head.back] {
            let go = act(|inner| {
                inner.view.borrow_mut().back();
                Vec::new()
            });
            back.connect_clicked(move |_| go());
        }
        let weak = Rc::downgrade(&inner);
        list.connect_row_activated(move |_, row| {
            if let Some(inner) = weak.upgrade() {
                let sha = row.widget_name().to_string();
                let asks = inner.view.borrow_mut().open_card(&sha);
                inner.send(asks);
                inner.draw();
            }
        });
        // (Shift and a click picks one more, or one fewer, as Ctrl (⌘) and a click does, ahead of the list's own)
        let shift = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let list_ = branches.clone();
        shift.connect_pressed(move |gesture, _, _, y| {
            let mods = gesture.current_event_state();
            if !mods.contains(gdk::ModifierType::SHIFT_MASK)
                || mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK)
            {
                return;
            }
            let Some(row) = list_.row_at_y(y as i32) else {
                return;
            };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if row.is_selected() {
                list_.unselect_row(&row);
            } else {
                list_.select_row(Some(&row));
            }
            row.grab_focus();
        });
        branches.add_controller(shift);
        let weak = Rc::downgrade(&inner);
        branches.connect_selected_rows_changed(move |list| {
            if let Some(inner) = weak.upgrade()
                && !inner.filling.get()
            {
                tick(list);
            }
        });
        let pop = branch_list.clone();
        branches.connect_row_activated(move |_, _| pop.popdown());
        let weak = Rc::downgrade(&inner);
        branch_list.connect_show(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.fill_branches(true);
            }
        });
        let weak = Rc::downgrade(&inner);
        branch_list.connect_closed(move |_| {
            if let Some(inner) = weak.upgrade() {
                let chosen: Vec<String> = inner
                    .branches
                    .selected_rows()
                    .iter()
                    .map(|r| r.tooltip_text().map(|t| t.to_string()).unwrap_or_default())
                    .collect();
                let asks = inner.view.borrow_mut().pick(chosen);
                inner.send(asks);
                inner.draw();
            }
        });
        let weak = Rc::downgrade(&inner);
        let id = autofix_switch.connect_active_notify(move |s| {
            if let Some(inner) = weak.upgrade() {
                s.set_sensitive(false);
                let asks = inner.view.borrow_mut().set_autofix(s.is_active());
                inner.send(asks);
            }
        });
        *inner.autofix_set.borrow_mut() = Some(id);
        let weak = Rc::downgrade(&inner);
        inner
            .list_scroll
            .vadjustment()
            .connect_value_changed(move |adj| {
                if let Some(inner) = weak.upgrade()
                    && let Ok(mut view) = inner.view.try_borrow_mut()
                {
                    view.scroll = adj.value();
                }
            });
        Self { inner }
    }

    /// A commit or branch the pointer is on in the chat (a Signal link), or None: its row lit while it's there, if
    /// this history has it. Nothing scrolls.
    pub fn hover(&self, r: Option<GitRef>) {
        if self.inner.view.borrow_mut().hover(r) {
            self.inner.light();
        }
    }

    /// Show a branch (rev), or a commit (sha) in the history of a branch that has it, highlighted, the merge it came
    /// in by opened; folder: another repository's (Signal's links, Show in Git).
    pub fn focus(&self, rev: Option<String>, sha: Option<String>, folder: Option<String>) {
        let asks = self.inner.view.borrow_mut().focus(rev, sha, folder);
        self.inner.send(asks);
        self.inner.draw();
    }
}

/// The branch list's ticks as it's chosen.
fn tick(list: &gtk::ListBox) {
    let mut row = list.first_child();
    while let Some(r) = row {
        if let Some(r) = r.downcast_ref::<gtk::ListBoxRow>()
            && let Some(tick) = r.child().and_then(|b| b.last_child())
        {
            tick.set_opacity(if r.is_selected() { 1. } else { 0. });
        }
        row = r.next_sibling();
    }
}

/// What the Git page needs of the window it's in (Baude's, Record's: BaudeInternal#674): the hosts' network, the chat
/// it's of (its autofix), and a chat's call jumped to (None: not in this window).
pub trait GitHost {
    fn network(&self) -> client_core::network::Network;
    fn current_chat(&self) -> Option<client_core::wire::types::Session>;
    fn jump_to_tool(&self, id: &str) -> bool;
    /// Whether it has a chat of Baude's to act for (its Auto-fix, a call jumped to): Record's hasn't.
    fn has_chat(&self) -> bool {
        true
    }
}

/// Baude's window as the Git page's host.
struct ShellHost(std::rc::Weak<Shell>);

impl GitHost for ShellHost {
    fn network(&self) -> client_core::network::Network {
        self.0.upgrade().map(|s| s.network.clone()).unwrap_or_else(|| client_core::network::Network::in_browser(Default::default()))
    }
    fn current_chat(&self) -> Option<client_core::wire::types::Session> {
        self.0.upgrade()?.current_chat()
    }
    fn jump_to_tool(&self, id: &str) -> bool {
        self.0.upgrade().is_some_and(|s| s.jump_to_tool(id))
    }
}

impl Inner {
    fn host(&self) -> Option<Rc<dyn GitHost>> {
        self.host.borrow().clone()
    }

    fn send(self: &Rc<Self>, asks: Vec<Ask>) {
        let Some(host) = self.host() else { return };
        let network = host.network();
        for ask in asks {
            let weak = Rc::downgrade(self);
            let token = ask.token;
            let request = ask.request;
            host_ask::send(
                &network,
                &ask.host,
                move |client| async move { request.send(&client).await },
                move |reply| {
                    let reply = reply.unwrap_or_else(core::GitReply::Error);
                    if let Some(inner) = weak.upgrade() {
                        let asks = inner.view.borrow_mut().took(token, reply);
                        inner.send(asks);
                        inner.draw();
                        inner.scene_step();
                    }
                },
            );
        }
    }

    /// The scenes' asks (--scene git-open:SHA, git-merge:SHA, git-diff:SHA[:PATH], git-every, git-pick:A,B,
    /// git-branches), one at a time once what the one before read is in.
    fn scene_step(self: &Rc<Self>) {
        loop {
            {
                let view = self.view.borrow();
                if view.reading || view.page.is_none() {
                    return;
                }
            }
            let next = {
                let mut scene = self.scene.borrow_mut();
                if scene.is_empty() {
                    return;
                }
                scene.remove(0)
            };
            let (what, arg) = next.split_once(':').unwrap_or((&next, ""));
            let asks = match what {
                "git-open" => self.view.borrow_mut().open_card(arg),
                "git-merge" => self.view.borrow_mut().toggle_merge(arg),
                "git-diff" => {
                    let (sha, path) = arg
                        .split_once(':')
                        .map_or((arg, None), |(s, p)| (s, Some(p)));
                    self.view.borrow_mut().open_diff(sha, path)
                }
                "git-every" => {
                    self.every.set_active(true);
                    Vec::new()
                }
                "git-pick" => self
                    .view
                    .borrow_mut()
                    .pick(arg.split(',').map(str::to_owned).collect()),
                "git-branches" => {
                    let picker = self.picker.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(300),
                        move || picker.popup(),
                    );
                    Vec::new()
                }
                _ => Vec::new(),
            };
            let waiting = !asks.is_empty();
            self.send(asks);
            self.draw();
            if waiting {
                return;
            }
        }
    }

    /// Everything drawn again from the view, each part only if what it shows changed.
    fn draw(self: &Rc<Self>) {
        let Some(host) = self.host() else { return };
        let home = self.view.borrow().target().and_then(|t| {
            host.network().read(|app| app.hosts.remotes.get(&t.host)?.info.as_ref()?.home.clone())
        });
        for text in std::mem::take(&mut self.view.borrow_mut().toasts) {
            self.toasts.add_toast(adw::Toast::new(&text));
        }
        let view = self.view.borrow();
        self.refresh_icon
            .set_visible_child_name(if view.fetching { "turning" } else { "icon" });
        self.where_.set_label(&view.where_said(home.as_deref()));
        if let Some(id) = self.every_set.borrow().as_ref() {
            self.every.block_signal(id);
            self.every.set_active(view.every);
            self.every.unblock_signal(id);
        }
        let repo = view.is_repo();
        self.picker.set_visible(repo);
        self.list_scroll.set_visible(repo || view.page.is_none());
        let (name, more, tip) = view.picker();
        self.picked_name.set_label(&name);
        self.picked_more.set_label(more.as_deref().unwrap_or(""));
        self.picked_more.set_visible(more.is_some());
        self.picker.set_tooltip_text(Some(&tip));
        let info: Vec<String> = view.info().iter().map(line_markup).collect();
        self.info.set_markup(&info.join("\n"));
        self.info.set_visible(!info.is_empty());
        let chat = host.current_chat();
        let on = chat
            .as_ref()
            .is_some_and(|c| matches!(c.autofix, Some(Some(_))));
        let desktop = chat.as_ref().is_some_and(|c| c.desktop == Some(true));
        // (no chat of Baude's here (Record's panel): no Auto-fix to turn on)
        self.autofix.set_visible(host.has_chat() && view.autofix_shown(on, desktop));
        if !view.autofix_asking {
            if let Some(id) = self.autofix_set.borrow().as_ref() {
                self.autofix_switch.block_signal(id);
                self.autofix_switch.set_active(on);
                self.autofix_switch.unblock_signal(id);
            }
            self.autofix_switch.set_sensitive(true);
        }
        let (rows, cols) = view.rows();
        let pulls = view.shown_pulls();
        let parts = [
            hash((&rows, cols, &view.found)),
            hash((
                &pulls,
                cols,
                view.page.as_ref().and_then(|p| p.repo.clone()),
            )),
            hash((view.shown, &view.card)),
            hash((&view.diff, view.shown)),
        ];
        let drawn = *self.drawn.borrow();
        *self.drawn.borrow_mut() = parts;
        self.more.set_visible(repo && view.more);
        let page = match view.shown {
            Shown::List => "list",
            Shown::Card => "detail",
            Shown::Diff => "diff",
            Shown::Missing => "missing",
        };
        if view.shown == Shown::Missing {
            self.draw_missing(&view);
        }
        let scroll_wanted = view.scroll_wanted;
        let scroll_found = view.scroll_found.then(|| view.found.clone()).flatten();
        let pulls_top = view.pulls_top;
        let repo_name = view.page.as_ref().and_then(|p| p.repo.clone());
        let card = view.card.clone();
        let diff = view.diff.clone();
        let hover = view.hover.clone();
        let found = view.found.clone();
        let made = card.as_ref().and_then(|c| view.made_of(&c.sha));
        drop(view);
        if drawn[1] != parts[1] {
            self.draw_pulls(&pulls, cols, repo_name.as_deref());
        }
        if pulls_top {
            self.view.borrow_mut().pulls_top = false;
            self.pulls_scroll.vadjustment().set_value(0.);
        }
        if drawn[0] != parts[0] {
            self.draw_log(&rows, cols, found.as_deref());
            self.read_pictures();
        }
        self.light_rows(hover.as_deref());
        if drawn[2] != parts[2]
            && let Some(card) = &card
        {
            self.draw_card(card, made);
        }
        if drawn[3] != parts[3]
            && let Some(diff) = &diff
        {
            self.diff_title.set_label(&diff.title);
            self.diff_note.set_label(&diff.note);
            match &diff.text {
                Some(text) => self.diff_text.set_markup(&diff_markup(text)),
                None => self.diff_text.set_label(&say("git.reading_commit", &[])),
            }
        }
        if self.stack.visible_child_name().as_deref() != Some(page) {
            self.stack.set_visible_child_name(page);
        }
        if page == "list"
            && let Some(at) = scroll_wanted
        {
            self.view.borrow_mut().scroll_wanted = None;
            self.scroll_back(at, 0);
        }
        if let Some(sha) = scroll_found {
            self.view.borrow_mut().scroll_found = false;
            self.scroll_to(sha, 0);
        }
    }

    /// The authors' pictures not known yet read, off the window's thread; the log drawn again as they come.
    fn read_pictures(self: &Rc<Self>) {
        let wanted = self.view.borrow().pictures_wanted();
        if wanted.is_empty() {
            return;
        }
        let task = tokio::task::spawn_blocking(move || {
            wanted
                .into_iter()
                .filter_map(|(email, url)| core::avatars::fetch(&email, &url))
                .count()
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if task.await.unwrap_or(0) > 0
                && let Some(inner) = weak.upgrade()
            {
                inner.drawn.borrow_mut()[0] = 0;
                inner.draw();
            }
        });
    }

    /// The log scrolled back to where its chat left it, once it's laid out that far.
    fn scroll_back(self: &Rc<Self>, at: f64, tries: u32) {
        let adj = self.list_scroll.vadjustment();
        if adj.upper() - adj.page_size() < at && tries < 30 {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(16), move || {
                if let Some(inner) = weak.upgrade() {
                    inner.scroll_back(at, tries + 1);
                }
            });
            return;
        }
        adj.set_value(at);
    }

    /// A commit's row scrolled into the middle of the view (a link to it), once it's laid out.
    fn scroll_to(self: &Rc<Self>, sha: String, tries: u32) {
        let mut row = self.list.first_child();
        while let Some(r) = row {
            if r.widget_name() == sha {
                match r.compute_point(&self.list, &graphene::Point::new(0., 0.)) {
                    Some(p) if r.height() > 0 => {
                        let adj = self.list_scroll.vadjustment();
                        adj.set_value(
                            (f64::from(p.y()) - (adj.page_size() - f64::from(r.height())) / 2.)
                                .max(0.),
                        );
                    }
                    _ if tries < 30 => {
                        let weak = Rc::downgrade(self);
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(16),
                            move || {
                                if let Some(inner) = weak.upgrade() {
                                    inner.scroll_to(sha, tries + 1);
                                }
                            },
                        );
                    }
                    _ => {}
                }
                return;
            }
            row = r.next_sibling();
        }
    }

    fn light(&self) {
        let hover = self.view.borrow().hover.clone();
        self.light_rows(hover.as_deref());
    }

    fn light_rows(&self, hover: Option<&str>) {
        let mut row = self.list.first_child();
        while let Some(r) = row {
            if hover.is_some_and(|h| r.widget_name() == h) {
                r.add_css_class("git-hover");
            } else {
                r.remove_css_class("git-hover");
            }
            row = r.next_sibling();
        }
    }

    fn draw_missing(&self, view: &GitView) {
        let dep = view.page.as_ref().and_then(|p| p.missing.as_ref());
        let name = dep
            .map(|d| d.name.as_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("Git");
        self.missing_title
            .set_label(&say("deps.not_installed", &[("dep", name.into())]));
        let fix = dep
            .and_then(|d| d.fix.as_ref())
            .and_then(Option::as_deref)
            .unwrap_or("");
        self.missing_fix.set_label(fix);
        self.missing_fix.set_visible(!fix.is_empty());
    }

    /// The branch list, read again (as the page last read it), the ones shown chosen in it.
    fn fill_branches(&self, focus: bool) {
        self.filling.set(true);
        widgets::clear(&self.branches);
        let rows = self.view.borrow().branch_rows(None);
        for b in &rows {
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(if b.touched { "touched" } else { "" });
            row.set_tooltip_text(Some(&b.rev));
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            line.append(
                &gtk::Label::builder()
                    .label(&b.label)
                    .xalign(0.)
                    .hexpand(true)
                    .build(),
            );
            line.append(
                &gtk::Image::builder()
                    .icon_name("object-select-symbolic")
                    .opacity(if b.picked { 1. } else { 0. })
                    .build(),
            );
            row.set_child(Some(&line));
            self.branches.append(&row);
        }
        for (i, b) in rows.iter().enumerate().rev() {
            if b.picked
                && let Some(row) = self.branches.row_at_index(i as i32)
            {
                self.branches.select_row(Some(&row));
            }
        }
        self.branches.invalidate_headers();
        self.filling.set(false);
        if focus
            && let Some(first) = rows.iter().position(|b| b.picked)
            && let Some(row) = self.branches.row_at_index(first as i32)
        {
            row.grab_focus();
        }
    }

    /// The pull requests this chat touches, each a link: GIT_PULLS_SHOWN at once, the rest scrolled to.
    fn draw_pulls(&self, pulls: &[Pull], cols: usize, repo: Option<&str>) {
        widgets::clear(&self.pulls);
        let gutter = GitView::gutter(cols) as i32;
        for p in pulls {
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(&p.url);
            let line = gtk::Box::new(gtk::Orientation::Horizontal, core::ROW_GAP as i32);
            let pill = pull_pill(p);
            pill.set_halign(gtk::Align::End);
            let gutter_box = gtk::Box::builder().width_request(gutter).build();
            pill.set_hexpand(true);
            gutter_box.append(&pill);
            line.append(&gutter_box);
            let title = gtk::Label::builder()
                .label(&p.title)
                .xalign(0.)
                .hexpand(true)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .lines(2)
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(1)
                .valign(gtk::Align::Start)
                .build();
            line.append(&title);
            // (the pill centred on the title's first line)
            let (pill_, title_) = (pill.clone(), title.clone());
            glib::idle_add_local_once(move || {
                let layout = title_.layout();
                let (_, logical) = layout.iter().line_extents();
                let s = f64::from(pango::SCALE);
                let mid = f64::from(logical.y() + logical.height() / 2) / s;
                let h = f64::from(
                    pill_
                        .height()
                        .max(pill_.measure(gtk::Orientation::Vertical, -1).1),
                );
                pill_.set_margin_top(((mid - h / 2.).max(0.)).round() as i32);
            });
            row.set_child(Some(&line));
            row.set_tooltip_text(Some(&format!("{}\n{}", text::pr_title(p, repo), p.url)));
            row.set_cursor_from_name(Some("pointer"));
            self.pulls.append(&row);
        }
        // (as tall as its rows, up to PULLS_SHOWN; with more, half the last of those shows)
        let scroll = self.pulls_scroll.clone();
        let list = self.pulls.clone();
        glib::idle_add_local_once(move || {
            let mut heights = Vec::new();
            let mut row = list.first_child();
            while let Some(r) = row {
                if heights.len() > core::PULLS_SHOWN {
                    break;
                }
                heights.push(r.measure(gtk::Orientation::Vertical, list.width()).1);
                row = r.next_sibling();
            }
            let tall = if heights.len() <= core::PULLS_SHOWN {
                heights.iter().sum::<i32>()
            } else {
                heights[..core::PULLS_SHOWN - 1].iter().sum::<i32>()
                    + heights[core::PULLS_SHOWN - 1] / 2
            };
            scroll.set_max_content_height(tall.max(1));
            scroll.set_min_content_height(tall.min(1));
        });
        self.pulls_scroll.set_visible(!pulls.is_empty());
    }

    fn draw_log(self: &Rc<Self>, rows: &[LogRow], cols: usize, found: Option<&str>) {
        widgets::clear(&self.list);
        for r in rows {
            self.list
                .append(&self.log_row(r, cols, found == Some(r.commit.sha.as_str())));
        }
    }

    fn log_row(self: &Rc<Self>, r: &LogRow, cols: usize, found: bool) -> gtk::ListBoxRow {
        let row = gtk::ListBoxRow::builder().activatable(true).build();
        row.set_widget_name(&r.commit.sha);
        if found {
            row.add_css_class("git-found");
        }
        let line_box = gtk::Box::new(gtk::Orientation::Horizontal, core::ROW_GAP as i32);
        let label = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(pango::EllipsizeMode::End)
            .max_width_chars(1)
            .build();
        link_label(&label);
        let line = ChipLabel::new(label.clone());
        line.set(&r.line, 0.78);
        if r.own {
            label.add_css_class("git-own");
        }
        let avatar = shaded_avatar(&r.commit.author, &r.commit.email);
        let lane = lane_area(&r.lane, cols, r.made.is_some(), r.dim, &label, &avatar);
        line_box.append(&lane);
        let picture = gtk::Box::builder()
            .width_request(core::AVATAR as i32)
            .valign(gtk::Align::Fill)
            .build();
        picture.append(&avatar);
        line_box.append(&picture);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .margin_top(core::ROW_PAD as i32)
            .margin_bottom(core::ROW_PAD as i32)
            .build();
        text.append(&line.root);
        let meta = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["caption"])
            .opacity(0.75)
            .build();
        meta.set_markup(&line_markup(&r.meta));
        meta.set_tooltip_text(Some(&text::full_time(r.commit.at)));
        text.append(&meta);
        line_box.append(&text);
        line_box.set_tooltip_text(Some(&r.who));
        if r.merge {
            let (icon, tip) = if r.opened {
                ("pan-down-symbolic", say("git.hide_merged", &[]))
            } else {
                ("pan-end-symbolic", say("git.show_merged", &[]))
            };
            let btn = flat_button(icon, &tip);
            let weak = Rc::downgrade(self);
            let sha = r.commit.sha.clone();
            btn.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let asks = inner.view.borrow_mut().toggle_merge(&sha);
                    inner.send(asks);
                    inner.draw();
                }
            });
            line_box.append(&btn);
        }
        if r.dim {
            text.set_opacity(0.55);
            avatar.set_opacity(0.55);
        }
        row.set_child(Some(&line_box));
        row.set_tooltip_text(Some(&r.tip));
        label.set_tooltip_text(Some(&r.tip));
        row
    }

    fn draw_card(self: &Rc<Self>, view: &core::CardView, made: Option<core::Made>) {
        let body = &self.card_body;
        while let Some(c) = body.first_child() {
            body.remove(&c);
        }
        self.card_title
            .set_label(&view.sha[..view.sha.len().min(9)]);
        let empty = |t: &str| widgets::empty(t);
        if let Some(error) = &view.error {
            body.append(&empty(error));
            return;
        }
        let Some(card) = &view.card else {
            body.append(&empty(&say("git.reading_commit", &[])));
            return;
        };
        let sel = |markup: &str, css: Option<&str>| {
            let l = gtk::Label::builder()
                .xalign(0.)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .selectable(true)
                .build();
            l.set_markup(markup);
            if let Some(css) = css {
                l.add_css_class(css);
            }
            link_label(&l);
            l
        };
        let (title, rest) = GitView::card_title(card);
        let t = sel(&esc(&title), Some("heading"));
        body.append(&t);
        let when: Vec<String> = GitView::card_when(card).iter().map(line_markup).collect();
        body.append(&sel(&when.join("\n"), Some("caption")));
        if let Some(made) = made {
            let jump = gtk::Button::builder()
                .label(say("git.made_by_chat_show", &[]))
                .halign(gtk::Align::Start)
                .tooltip_text(&made.subject)
                .css_classes(["git-chat-btn"])
                .visible(self.host().is_some_and(|h| h.has_chat()))
                .build();
            let weak = Rc::downgrade(self);
            jump.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade()
                    && let Some(host) = inner.host()
                    && !made
                        .tool_use_id
                        .as_deref()
                        .is_some_and(|id| host.jump_to_tool(id))
                {
                    inner
                        .toasts
                        .add_toast(adw::Toast::new(&say("git.chat_further_up", &[])));
                }
            });
            body.append(&jump);
        }
        body.append(&sel(&line_markup(&GitView::card_total(card)), None));
        if !card.files.is_empty() {
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .css_classes(["boxed-list"])
                .build();
            let biggest = card
                .files
                .iter()
                .map(|f| f.1.unwrap_or(0) + f.2.unwrap_or(0))
                .max()
                .unwrap_or(1)
                .max(1);
            for (path, a, r) in &card.files {
                let line = gtk::Box::builder()
                    .spacing(8)
                    .margin_top(4)
                    .margin_bottom(4)
                    .margin_start(8)
                    .margin_end(8)
                    .build();
                line.append(
                    &gtk::Label::builder()
                        .label(path)
                        .xalign(0.)
                        .hexpand(true)
                        .ellipsize(pango::EllipsizeMode::Start)
                        .css_classes(["mono"])
                        .build(),
                );
                let n = gtk::Label::builder().css_classes(["caption"]).build();
                match a {
                    None => n.set_label(&say("git.binary", &[])),
                    Some(a) => n.set_markup(&line_markup(&text::delta(*a, r.unwrap_or(0)))),
                }
                line.append(&n);
                line.append(&delta_bar(a.unwrap_or(0), r.unwrap_or(0), biggest));
                let row = gtk::ListBoxRow::builder()
                    .activatable(true)
                    .child(&line)
                    .build();
                row.set_widget_name(path);
                row.set_tooltip_text(Some(&say(
                    "git.file_diff_tip",
                    &[("path", path.as_str().into())],
                )));
                list.append(&row);
            }
            let weak = Rc::downgrade(self);
            let sha = card.sha.clone();
            list.connect_row_activated(move |_, row| {
                if let Some(inner) = weak.upgrade() {
                    let path = row.widget_name().to_string();
                    let asks = inner.view.borrow_mut().open_diff(&sha, Some(&path));
                    inner.send(asks);
                    inner.draw();
                }
            });
            body.append(&list);
        }
        if !rest.is_empty() {
            body.append(&sel(&esc(&rest), Some("caption")));
        }
        let refs = gtk::Box::new(gtk::Orientation::Vertical, 8);
        refs.append(&sel(
            &format!(
                "<span alpha=\"70%\">{}</span>",
                esc(&GitView::card_on(card))
            ),
            Some("caption"),
        ));
        for line in GitView::card_prs(card) {
            refs.append(&sel(&line_markup(&line), None));
        }
        body.append(&refs);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let diff = gtk::Button::builder()
            .label(say("git.open_diff", &[]))
            .tooltip_text(say("git.open_diff_tip", &[]))
            .build();
        let weak = Rc::downgrade(self);
        let sha = card.sha.clone();
        diff.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                let asks = inner.view.borrow_mut().open_diff(&sha, None);
                inner.send(asks);
                inner.draw();
            }
        });
        actions.append(&diff);
        if let Some(url) = card.url.clone() {
            let gh = gtk::Button::builder()
                .label(say("git.github_link", &[]))
                .tooltip_text(&url)
                .build();
            gh.set_cursor_from_name(Some("pointer"));
            gh.connect_clicked(move |b| open_url(b, &url));
            actions.append(&gh);
        }
        body.append(&actions);
    }
}

/// A diff's lines, coloured as the code's are (added green, removed red, hunks faint).
fn diff_markup(text: &str) -> String {
    text.lines()
        .map(|l| {
            let e = esc(l);
            if l.starts_with('+') && !l.starts_with("+++") {
                format!("<span foreground=\"{}\">{e}</span>", text::ADDED)
            } else if l.starts_with('-') && !l.starts_with("---") {
                format!("<span foreground=\"{}\">{e}</span>", text::REMOVED)
            } else if l.starts_with("@@") {
                format!("<span alpha=\"60%\">{e}</span>")
            } else {
                e
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.inner.toasts.clone().upcast()
    }

    fn connect(&self, shell: &Rc<Shell>) {
        *self.inner.host.borrow_mut() = Some(Rc::new(ShellHost(Rc::downgrade(shell))));
        *self.inner.scene.borrow_mut() = shell
            .scene
            .iter()
            .filter(|a| a.starts_with("git-"))
            .cloned()
            .collect();
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let item = shell.view.borrow().selected_chat.clone();
        let chat = shell.current_chat();
        let target = item.map(|item| Target {
            host: item.host,
            session: Some(item.id),
            folder: chat.as_ref().and_then(|c| c.cwd.clone().flatten()),
        });
        self.show_target(target, chat.as_ref());
    }
}

impl View {
    /// Shown in a window that isn't Baude's (Record: BaudeInternal#674), what it asks of it.
    pub fn connect_host(&self, host: Rc<dyn GitHost>) {
        *self.inner.host.borrow_mut() = Some(host);
    }

    /// The repository of target (a chat's folder on its host) shown, asked for as it changes; chat (its state) moves
    /// it on as the chat does.
    pub fn show_target(&self, target: Option<Target>, chat: Option<&client_core::wire::types::Session>) {
        let inner = &self.inner;
        let mut asks = if inner.view.borrow().target() != target.as_ref() {
            inner.view.borrow_mut().show(target)
        } else {
            Vec::new()
        };
        if let Some(chat) = chat {
            let stamp = hash((
                chat.state.map(|s| s as u8),
                chat.prompts.as_ref().and_then(|n| n.as_i64()),
            ));
            asks.extend(inner.view.borrow_mut().went_on(stamp));
        }
        inner.send(asks);
        inner.draw();
    }
}
