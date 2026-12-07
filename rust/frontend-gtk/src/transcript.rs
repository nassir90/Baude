//! The chat's turn elements drawn with GTK, as Baude's Python window draws them (markdownview.MarkdownView,
//! toolcards.ToolCard/ToolGroup, chatparts.UserTurn/CompactMark, windowview.render_history): every client_core
//! transcript Item and Row, its markdown from the shared parse, its code coloured from the shared spans.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fmt::Write as _,
    rc::Rc,
    sync::atomic::{AtomicI32, Ordering},
};

use adw::prelude::AnimationExt;
use client_core::{
    copy::say,
    state::HostItem,
    transcript::{
        self as model, Attachment, Compaction, History, InputPart, Item, Link, Paths, Picture, Row,
        Summary, ToolCall, ToolState, Turn,
        highlight::{self, Tok},
        links::{PrState, pr_state},
        markdown::{self, Block, Span},
        tool,
    },
};
use gtk::{gdk, glib, pango, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use crate::widgets::*;

/// What the transcript asks of its window: a link opened, a message reverted, a call allowed or sent to the
/// background, a question answered, Continue, Sign in, an image viewed.
pub trait Actions {
    fn open_link(&self, link: &Link);
    fn revert(&self, _uuid: &str) {}
    fn can_revert(&self) -> bool {
        false
    }
    fn background(&self, _tool_id: &str) {}
    fn allow(&self, _tool_id: &str, _answer: &str) {}
    fn answer(&self, _tool_id: &str, _answers: &serde_json::Value) {}
    fn continue_turn(&self) {}
    /// A chat opened, as the sidebar opens one (a mesh card's line).
    fn open_chat(&self, _item: &HostItem) {}
    /// A passing word (a mesh card whose chat isn't listed here).
    fn toast(&self, _text: &str) {}
    /// The sign-in card's button: Sign in, Try Again (claude auth login started on the chat's host), Send again.
    fn sign_in(&self) {}
    /// A code the sign-in page showed, pasted in its box.
    fn login_code(&self, _code: &str) {}
    /// The sign-in going on stopped (Cancel).
    fn login_cancel(&self) {}
    /// Something done to an Inbox ask from its card (a button pressed, Dismiss, Forward…), on its host.
    fn ask(&self, _host: &str, _ask: &str, _act: client_core::ask_card::Act) {}
    /// An ask answered in words from the chat's box (its card's Reply).
    fn reply(&self, _to: client_core::ask_card::Replying) {}
    /// An ask opened as the Inbox opens it (its card's title).
    fn open_ask(&self, _host: &str, _ask: &str) {}
    /// The Bots an ask can be forwarded to.
    fn bots(&self) -> Vec<client_core::ask_card::Bot> {
        Vec::new()
    }
    /// One of an Inbox ask's pictures' bytes, from its host (once).
    fn ask_picture(
        &self,
        _host: &str,
        _ask: &str,
        _media: &client_core::ask_card::Media,
        then: Box<dyn FnOnce(Option<std::sync::Arc<[u8]>>)>,
    ) {
        then(None)
    }
    fn view_images(&self, pictures: Vec<Picture>, at: usize, from: &gtk::Widget);
    fn open_subagent(&self, _tool_id: &str) {}
}

/// How the transcript draws: where its paths are, the chat's repository, the window's actions, what's open.
#[derive(Clone)]
pub struct Ctx {
    pub paths: Paths,
    pub repo: Option<String>,
    pub actions: Rc<dyn Actions>,
    /// What's been opened (a card's toggles, a group, a summary), kept as the transcript's drawn again.
    pub open: Rc<RefCell<HashSet<String>>>,
    /// A Claude Code chat: a running command offers Background.
    pub claude: bool,
    /// Artifact titles by URL.
    pub artifacts: Rc<RefCell<std::collections::BTreeMap<String, String>>>,
    /// Everything that opens drawn open (a scene's --open: every toggle, group and summary).
    pub open_all: bool,
    /// The view it's drawn in (a toggle clicked holds its place there).
    pub view: std::rc::Weak<TranscriptView>,
}

impl Ctx {
    fn is_open(&self, key: &str) -> bool {
        self.open_all || self.open.borrow().contains(key)
    }

    fn hold_toggle(&self, revealer: &gtk::Revealer, opening: bool) {
        if let Some(view) = self.view.upgrade() {
            view.hold_toggle(revealer, opening);
        }
    }

    fn set_open(&self, key: &str, on: bool) {
        if on {
            self.open.borrow_mut().insert(key.to_owned());
        } else {
            self.open.borrow_mut().remove(key);
        }
    }

    fn dark() -> bool {
        adw::StyleManager::default().is_dark()
    }
}

// ------------------------------------------------------------------------------------------------ labels, links

/// A pull request's pill's colour by where it stands (widgets.PR_COLORS).
fn pr_color(state: Option<PrState>) -> Option<&'static str> {
    match state? {
        PrState::Open => Some("#2da44e"),
        PrState::Draft | PrState::Closed => Some("#8a8f98"),
        PrState::Merged => Some("#8957e5"),
    }
}

const PILL_MARK: char = '\u{2063}';

/// Spans as Pango markup, their links' targets numbered into links ("L<n>").
fn markup_of(spans: &[Span], links: &mut Vec<Link>, ctx: &Ctx) -> String {
    let escape = |t: &str| glib::markup_escape_text(t).to_string();
    let mut out = String::new();
    for span in spans {
        let mut inner = escape(&span.text);
        if span.style.code {
            inner = format!(
                "<span font_family=\"monospace\" size=\"90%\" bgcolor=\"#7f7f7f\" bgalpha=\"22%\">{inner}</span>"
            );
        }
        if span.style.strike {
            inner = format!("<s>{inner}</s>");
        }
        if span.style.italic {
            inner = format!("<i>{inner}</i>");
        }
        if span.style.bold {
            inner = format!("<b>{inner}</b>");
        }
        if let Some(link) = &span.link {
            let n = links.len();
            links.push(link.clone());
            let title = link
                .tooltip()
                .map(|t| format!(" title=\"{}\"", escape(&t)))
                .unwrap_or_default();
            match link {
                Link::Pr { repo, number, .. } => {
                    let state = pr_state(repo, *number);
                    let mut number = format!("<span size=\"90%\">{}</span>", escape(&span.text));
                    if let Some(color) = pr_color(state) {
                        number = format!("<span foreground=\"{color}\">{number}</span>");
                    }
                    if state == Some(PrState::Closed) {
                        number = format!("<s>{number}</s>");
                    }
                    let _ = write!(
                        out,
                        "<a href=\"L{n}\"{title}><span underline=\"none\">{PILL_MARK}{number}{PILL_MARK}</span></a>"
                    );
                }
                Link::Signal(uri) => match crate::side_panel::signal::link_tags(uri) {
                    // (a Signal reference: drawn as Signal says it stands, its own address clicked: signal::activate)
                    Some((open, close)) => {
                        let _ = write!(out, "{open}{inner}{close}");
                    }
                    None => out.push_str(&inner),
                },
                Link::Artifact(url) => {
                    let shown = if span.text == *url {
                        ctx.artifacts
                            .borrow()
                            .get(url)
                            .cloned()
                            .unwrap_or_else(|| say("references.claude_artifact", &[]))
                    } else {
                        span.text.clone()
                    };
                    let _ = write!(out, "<a href=\"L{n}\"{title}>{} ↗</a>", escape(&shown));
                }
                _ => {
                    let _ = write!(out, "<a href=\"L{n}\"{title}>{inner}</a>");
                }
            }
        } else {
            out.push_str(&inner);
        }
    }
    out
}

/// A paragraph's label (markdownview.sel_label): wrapped, selectable, its links opened as they're for, a right-click
/// on one offering its target (Copy Link, Copy Path), a pull request's pill drawn with its logo on its patch.
pub fn sel_label(markup: &str, links: Vec<Link>, ctx: &Ctx) -> gtk::Widget {
    let label = paragraph("");
    label.set_markup(markup);
    let links = Rc::new(links);
    crate::chat_select::keep_links(&label, Rc::clone(&links));
    {
        let (links, actions) = (Rc::clone(&links), Rc::clone(&ctx.actions));
        label.connect_activate_link(move |label, uri| {
            if crate::side_panel::signal::activate(label, uri) {
                return glib::Propagation::Stop;
            }
            if let Some(link) = uri
                .strip_prefix('L')
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| links.get(n))
            {
                actions.open_link(link);
            }
            glib::Propagation::Stop
        });
    }
    link_menu(&label, &links);
    if markup.contains("baude-ref:") {
        crate::side_panel::signal::follow(&label);
    }
    if !markup.contains(PILL_MARK) {
        return crate::side_panel::signal::with_logos(&label);
    }
    pills(&label, &links)
}

/// The right-click menu on a link: one item for its target, whole (P763).
fn link_menu(label: &gtk::Label, links: &Rc<Vec<Link>>) {
    if links.is_empty() {
        return;
    }
    let click = gtk::GestureClick::builder().button(3).build();
    let links = Rc::clone(links);
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(label) = gesture.widget().and_downcast::<gtk::Label>() else {
            return;
        };
        let Some(uri) = uri_at(&label, x, y) else {
            return;
        };
        let Some(link) = uri
            .strip_prefix('L')
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| links.get(n))
        else {
            return;
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let menu = gtk::Popover::builder().has_arrow(false).build();
        let col = column(0);
        for (word, copied) in link.menu() {
            let button = gtk::Button::builder()
                .label(&word)
                .css_classes(["flat"])
                .build();
            let menu_ = menu.clone();
            button.connect_clicked(move |b| {
                b.clipboard().set_text(&copied);
                menu_.popdown();
            });
            col.append(&button);
        }
        menu.set_child(Some(&col));
        menu.set_parent(&label);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        menu.connect_closed(|m| m.unparent());
        menu.popup();
    });
    label.add_controller(click);
}

/// The link under a point of a label (markdownview.hover_uri).
fn uri_at(label: &gtk::Label, x: f64, y: f64) -> Option<String> {
    let layout = label.layout();
    let (ox, oy) = label.layout_offsets();
    let (inside, index, _) = layout.xy_to_index(
        ((x - ox as f64) * pango::SCALE as f64) as i32,
        ((y - oy as f64) * pango::SCALE as f64) as i32,
    );
    if !inside {
        return None;
    }
    let (text, _) = pango::parse_markup(&label.label(), '\0')
        .ok()
        .map(|(_, t, _)| (t, ()))
        .unwrap_or_default();
    let _ = text;
    // (the label's markup read for its links' byte ranges, as markup_links does)
    let markup = label.label();
    let mut plain = String::new();
    let mut found = None;
    let mut rest = markup.as_str();
    let mut current: Option<String> = None;
    while !rest.is_empty() {
        if let Some(tag_end) = rest.strip_prefix('<').and_then(|r| r.find('>')) {
            let tag = &rest[1..tag_end + 1];
            if let Some(href) = tag.strip_prefix("a href=\"") {
                current = href.split('"').next().map(str::to_owned);
            } else if tag == "/a" {
                current = None;
            }
            rest = &rest[tag_end + 2..];
            continue;
        }
        let (piece, len) = if let Some(entity) = rest.strip_prefix('&') {
            let end = entity.find(';').map_or(0, |e| e + 2);
            let ch = match &rest[..end] {
                "&amp;" => "&",
                "&lt;" => "<",
                "&gt;" => ">",
                "&quot;" => "\"",
                "&apos;" | "&#39;" => "'",
                other => other,
            };
            (ch.to_owned(), end.max(1))
        } else {
            let ch = rest.chars().next().unwrap();
            (ch.to_string(), ch.len_utf8())
        };
        let start = plain.len();
        plain.push_str(&piece);
        if (start..plain.len()).contains(&(index as usize)) {
            found = current.clone();
        }
        rest = &rest[len..];
    }
    found
}

/// A label with pull-request pills: the places kept for each logo made its width (a Pango shape) and the logo and its
/// patch drawn there over the label (refkinds.LinkLabel).
fn pills(label: &gtk::Label, links: &Rc<Vec<Link>>) -> gtk::Widget {
    let text = label.text();
    let size = (label
        .pango_context()
        .font_description()
        .map_or(15.0 * pango::SCALE as f64, |f| f.size() as f64)
        / pango::SCALE as f64)
        .max(8.0)
        * 0.9;
    let logo = size.round() as i32 + 4;
    let attrs = label.attributes().unwrap_or_default();
    let marks: Vec<usize> = text.match_indices(PILL_MARK).map(|(i, _)| i).collect();
    for (k, at) in marks.iter().enumerate() {
        let width = if k % 2 == 0 { logo + 3 } else { 5 };
        let rect = pango::Rectangle::new(
            0,
            -size as i32 * pango::SCALE,
            width * pango::SCALE,
            size as i32 * pango::SCALE,
        );
        let mut shape = pango::AttrShape::new(&rect, &rect);
        shape.set_start_index(*at as u32);
        shape.set_end_index((*at + PILL_MARK.len_utf8()) as u32);
        attrs.insert(shape);
    }
    label.set_attributes(Some(&attrs));
    let states: Vec<Option<PrState>> = links
        .iter()
        .filter_map(|l| match l {
            Link::Pr { repo, number, .. } => Some(pr_state(repo, *number)),
            _ => None,
        })
        .collect();
    let overlay = gtk::Overlay::builder().child(label).build();
    let area = gtk::DrawingArea::builder().can_target(false).build();
    let label_ = label.clone();
    area.set_draw_func(move |_, cr, _, _| {
        let layout = label_.layout();
        let (ox, oy) = label_.layout_offsets();
        let fg = label_.color();
        let text = label_.text();
        let marks: Vec<usize> = text.match_indices(PILL_MARK).map(|(i, _)| i).collect();
        for (k, pair) in marks.chunks(2).enumerate() {
            let [open, close] = pair else { continue };
            let a = layout.index_to_pos(*open as i32);
            let b = layout.index_to_pos(*close as i32);
            let s = pango::SCALE as f64;
            let (x0, y0, h) = (
                ox as f64 + a.x() as f64 / s,
                oy as f64 + a.y() as f64 / s,
                a.height() as f64 / s,
            );
            let x1 = ox as f64 + (b.x() + b.width()) as f64 / s;
            if (b.y() - a.y()).abs() > a.height() / 2 {
                continue;
            }
            let color = pr_color(states.get(k).copied().flatten())
                .and_then(|c| gdk::RGBA::parse(c).ok())
                .unwrap_or(fg);
            // (its patch: a rounded box in its colour, faint)
            let (top, bottom) = (y0 + h * 0.12, y0 + h * 0.92);
            let r = 5.0_f64.min((bottom - top) / 2.0);
            cr.new_sub_path();
            cr.arc(x1 - r, top + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
            cr.arc(x1 - r, bottom - r, r, 0.0, std::f64::consts::FRAC_PI_2);
            cr.arc(
                x0 + r,
                bottom - r,
                r,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
            );
            cr.arc(
                x0 + r,
                top + r,
                r,
                std::f64::consts::PI,
                1.5 * std::f64::consts::PI,
            );
            cr.close_path();
            cr.set_source_rgba(
                color.red() as f64,
                color.green() as f64,
                color.blue() as f64,
                0.16,
            );
            let _ = cr.fill();
            // (git's merge logo: two branch ends, one bending into the other: schema/icons/links/merge.svg)
            let scale = (bottom - top) * 0.8 / 16.0;
            cr.save().ok();
            cr.translate(x0 + 4.0, top + (bottom - top) * 0.1);
            cr.scale(scale, scale);
            cr.set_source_rgba(
                color.red() as f64,
                color.green() as f64,
                color.blue() as f64,
                color.alpha() as f64,
            );
            cr.set_line_width(1.35);
            for (cx, cy) in [(4.6, 3.3), (4.6, 12.7), (11.6, 9.0)] {
                cr.new_sub_path();
                cr.arc(cx, cy, 1.85, 0.0, 2.0 * std::f64::consts::PI);
            }
            cr.move_to(4.6, 5.2);
            cr.line_to(4.6, 10.8);
            cr.move_to(4.6, 5.2);
            cr.curve_to(4.6, 7.5, 6.2, 9.0, 9.7, 9.0);
            let _ = cr.stroke();
            cr.restore().ok();
        }
    });
    overlay.add_overlay(&area);
    overlay.set_measure_overlay(&area, false);
    overlay.upcast()
}

fn spans_label(spans: &[Span], ctx: &Ctx, wrap_markup: impl Fn(String) -> String) -> gtk::Widget {
    let mut links = Vec::new();
    let markup = wrap_markup(markup_of(spans, &mut links, ctx));
    sel_label(&markup, links, ctx)
}

// ------------------------------------------------------------------------------------------------ markdown

/// Markdown drawn as markdownview.MarkdownView draws it: a widget a block, 6px apart.
pub fn markdown(source: &str, ctx: &Ctx) -> gtk::Box {
    let blocks = markdown::parse(source, &ctx.paths, ctx.repo.as_deref());
    markdown_blocks(&blocks, ctx)
}

pub fn markdown_blocks(blocks: &[Block], ctx: &Ctx) -> gtk::Box {
    let container = column(6);
    for block in blocks {
        let widget: gtk::Widget = match block {
            Block::Para(spans) => spans_label(spans, ctx, |m| m),
            Block::Heading(level, spans) => {
                let w = spans_label(spans, ctx, |m| format!("<b>{m}</b>"));
                w.add_css_class(&format!("md-h{}", (*level).min(3)));
                w
            }
            Block::Item {
                depth,
                marker,
                spans,
            } => {
                let row = gtk::Box::builder()
                    .spacing(6)
                    .margin_start(6 + 18 * *depth as i32)
                    .build();
                let mark = gtk::Label::builder()
                    .label(marker.as_str())
                    .yalign(0.0)
                    .xalign(1.0)
                    .width_chars(2)
                    .css_classes(["md-marker"])
                    .build();
                let body = spans_label(spans, ctx, |m| m);
                body.set_hexpand(true);
                crate::chat_select::mark_item(&body, *depth, marker);
                row.append(&mark);
                row.append(&body);
                row.upcast()
            }
            Block::Quote(spans) => {
                let w = spans_label(spans, ctx, |m| m);
                w.add_css_class("md-quote");
                w
            }
            Block::Rule => gtk::Separator::builder()
                .margin_top(4)
                .margin_bottom(4)
                .build()
                .upcast(),
            Block::Code { lang, text } => code_block(text, lang, lang, "", false).upcast(),
            Block::Table(rows) => markdown_table(rows, ctx).upcast(),
            Block::Image { alt, src } => markdown_image(alt, src, ctx),
        };
        container.append(&widget);
    }
    container
}

/// A table (markdownview.markdown_table): its header bold on the raised fill, faint rules between rows, columns over
/// 40 characters sharing the width and wrapping, sideways scrolling when it still can't fit.
fn markdown_table(rows: &[Vec<Vec<Span>>], ctx: &Ctx) -> gtk::ScrolledWindow {
    let grid = gtk::Grid::builder()
        .halign(gtk::Align::Start)
        .css_classes(["md-table"])
        .build();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let long: Vec<bool> = (0..width)
        .map(|c| {
            rows.iter().any(|r| {
                r.get(c)
                    .is_some_and(|cell| markdown::plain(cell).chars().count() > 40)
            })
        })
        .collect();
    let mut cells_meta: Vec<(gtk::Label, usize, usize, bool)> = Vec::new();
    for (r, cells) in rows.iter().enumerate() {
        for c in 0..width {
            let cell = cells.get(c).cloned().unwrap_or_default();
            let plain_len = markdown::plain(&cell).chars().count();
            let w = spans_label(
                &cell,
                ctx,
                |m| if r == 0 { format!("<b>{m}</b>") } else { m },
            );
            if let Some(label) = w.downcast_ref::<gtk::Label>() {
                label.set_wrap(long[c]);
                if long[c] {
                    let init = plain_len.min(40) as i32;
                    label.set_width_chars(init);
                    label.set_max_width_chars(init);
                } else {
                    label.set_wrap(false);
                }
                label.set_yalign(0.0);
                cells_meta.push((label.clone(), plain_len, c, long[c]));
            }
            w.set_valign(gtk::Align::Fill);
            w.add_css_class(if r == 0 { "md-head" } else { "md-cell" });
            grid.attach(&w, c as i32, r as i32, 1, 1);
        }
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&grid)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .css_classes(["md-table-scroll"])
        .build();
    // (TableScroll.fit: long columns share the chat's remaining width, refitted when resized)
    let long_cols: usize = long.iter().filter(|&&b| b).count();
    if long_cols > 0 && !cells_meta.is_empty() {
        let fitted = Rc::new(Cell::new(-1i32));
        let last_chars = Rc::new(Cell::new(40i32));
        let cells_meta = Rc::new(cells_meta);
        let fit = {
            let scroll = scroll.clone();
            let fitted = Rc::clone(&fitted);
            let last_chars = Rc::clone(&last_chars);
            let cells_meta = Rc::clone(&cells_meta);
            move || {
                let avail = scroll
                    .parent()
                    .map_or_else(|| scroll.width(), |p| p.width())
                    - scroll.margin_start()
                    - scroll.margin_end();
                if avail <= 0 || avail == fitted.get() {
                    return;
                }
                fitted.set(avail);
                let mut short: std::collections::BTreeMap<usize, i32> = std::collections::BTreeMap::new();
                for (lbl, _, col, is_long) in cells_meta.iter() {
                    if !*is_long {
                        let nat = lbl.measure(gtk::Orientation::Horizontal, -1).1;
                        let e = short.entry(*col).or_insert(0);
                        *e = (*e).max(nat);
                    }
                }
                let metrics = cells_meta[0].0.pango_context().metrics(None, None);
                let char_px = (metrics
                    .approximate_char_width()
                    .max(metrics.approximate_digit_width()) as f64
                    / pango::SCALE as f64)
                    .max(1.0);
                let short_sum: i32 = short.values().sum();
                let share = (avail - 4 - short_sum) as f64 / long_cols as f64 - 26.0;
                let chars = ((share / char_px) as i32).max(40);
                if chars != last_chars.get() {
                    last_chars.set(chars);
                    for (lbl, plain_len, _, is_long) in cells_meta.iter() {
                        if *is_long {
                            let n = chars.min(*plain_len as i32).max(1);
                            lbl.set_width_chars(n);
                            lbl.set_max_width_chars(n);
                        }
                    }
                }
            }
        };
        let fit = Rc::new(fit);
        scroll.connect_map({
            let fit = Rc::clone(&fit);
            move |_| {
                let fit = Rc::clone(&fit);
                glib::idle_add_local_once(move || fit());
            }
        });
        scroll.connect_notify_local(Some("width-request"), {
            let fit = Rc::clone(&fit);
            move |_, _| fit()
        });
        scroll.add_tick_callback({
            let fit = Rc::clone(&fit);
            let last_w = Cell::new(-1i32);
            move |s, _| {
                let w = s.parent().map_or_else(|| s.width(), |p| p.width());
                if w > 0 && w != last_w.get() {
                    last_w.set(w);
                    let fit = Rc::clone(&fit);
                    glib::idle_add_local_once(move || fit());
                }
                glib::ControlFlow::Continue
            }
        });
    }
    scroll
}

/// An image a reply embeds alone on its line (MarkdownView.render_image): its path as the link that opens it, the
/// picture under it (≤480px), clicked to view; a web image, or one that can't be read, as "Image: <alt>".
fn markdown_image(alt: &str, src: &str, ctx: &Ctx) -> gtk::Widget {
    let local = ctx.paths.resolve_link(src);
    let col = column(4);
    if let Some((path, _)) = local
        && let Ok(data) = std::fs::read(&path)
        && let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(data.clone()))
    {
        let link = Link::File {
            path: path.clone(),
            line: None,
        };
        let markup = format!(
            "<a href=\"L0\" title=\"{}\">{}</a>",
            glib::markup_escape_text(&say("images.open_with_default_app", &[])),
            glib::markup_escape_text(src)
        );
        let line = sel_label(&markup, vec![link], ctx);
        if let Some(l) = line.downcast_ref::<gtk::Label>() {
            l.set_ellipsize(pango::EllipsizeMode::Middle);
            l.set_wrap(false);
        }
        col.append(&line);
        let picture = Picture {
            data: data.into(),
            path: Some(path),
            media_type: None,
        };
        col.append(&picture_widget(
            &texture,
            &picture,
            vec![picture.clone()],
            0,
            ctx,
            alt,
        ));
        return col.upcast();
    }
    let markup = format!(
        "<a href=\"L0\">{}</a>",
        glib::markup_escape_text(&say(
            "images.link",
            &[("link", if alt.is_empty() { src } else { alt }.into())]
        ))
    );
    let link = model::links::classify(src, &ctx.paths).unwrap_or(Link::Web(src.to_owned()));
    sel_label(&markup, vec![link], ctx)
}

/// A picture at most 480px on its longest side, 6px corners, clicked to the image viewer (imageviews.image_widget).
fn picture_widget(
    texture: &gdk::Texture,
    _picture: &Picture,
    all: Vec<Picture>,
    at: usize,
    ctx: &Ctx,
    name: &str,
) -> gtk::Widget {
    let (w, h) = (texture.width().max(1), texture.height().max(1));
    let scale = (480.0 / w.max(h) as f64).min(1.0);
    let (w, h) = ((w as f64 * scale) as i32, (h as f64 * scale) as i32);
    let view = gtk::Picture::builder()
        .paintable(texture)
        .can_shrink(true)
        .content_fit(gtk::ContentFit::Contain)
        .css_classes(["md-image"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    // (its size fixed, as imageviews.FixedPicture's: a bare Picture grows with the width it's given, height for
    // width; over a stand-in that measures w×h, which an overlay doesn't change)
    let frame = gtk::Overlay::builder()
        .child(
            &gtk::DrawingArea::builder()
                .content_width(w)
                .content_height(h)
                .build(),
        )
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Start)
        .build();
    frame.add_overlay(&view);
    view.set_cursor_from_name(Some("zoom-in"));
    let name = if name.is_empty() {
        say("images.unnamed", &[])
    } else {
        name.to_owned()
    };
    view.set_tooltip_text(Some(&say("images.click_tip", &[("name", name.into())])));
    let click = gtk::GestureClick::new();
    let actions = Rc::clone(&ctx.actions);
    click.connect_released(move |g, _, _, _| {
        if let Some(w) = g.widget() {
            actions.view_images(all.clone(), at, &w)
        }
    });
    view.add_controller(click);
    frame.upcast()
}

/// A still decoded once, shared and scaled to at most STILL_MAX (#742, #947).
pub fn still_texture(key: &str, data: &[u8]) -> Option<gdk::Texture> {
    use std::sync::OnceLock;
    static STILLS: OnceLock<client_core::chat_chrome::Stills> = OnceLock::new();
    let still = STILLS.get_or_init(Default::default).get(key, || Some(data.to_vec()))?;
    let bytes = glib::Bytes::from(&still.rgba[..]);
    Some(
        gdk::MemoryTexture::new(
            still.width as i32,
            still.height as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            (still.width * 4) as usize,
        )
        .upcast(),
    )
}

fn texture_of(picture: &Picture) -> Option<gdk::Texture> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    picture.data.hash(&mut h);
    let key = format!("pic:{:x}", h.finish());
    still_texture(&key, &picture.data)
        .or_else(|| gdk::Texture::from_bytes(&glib::Bytes::from(&picture.data[..])).ok())
}

// ------------------------------------------------------------------------------------------------ code

/// What a code block's at most: 2/3 of the chat's visible height (at least 160).
static CODE_MAX: AtomicI32 = AtomicI32::new(600);

/// Code blocks at most h tall, those drawn already in root too (CodeBlock.set_max_height).
pub fn set_code_max_height(root: &gtk::Widget, h: f64) {
    let h = (h as i32).max(160);
    if CODE_MAX.swap(h, Ordering::Relaxed) == h {
        return;
    }
    fn walk(widget: &gtk::Widget, h: i32) {
        if let Some(scroll) = widget.downcast_ref::<gtk::ScrolledWindow>()
            && scroll.has_css_class("code-scroll")
        {
            scroll.set_max_content_height(h);
            return;
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            walk(&widget, h);
            child = widget.next_sibling();
        }
    }
    walk(root, h);
}

/// Code as Pango markup coloured by its spans (code_attrs), light or dark.
fn code_markup(text: &str, spans: &[(std::ops::Range<usize>, Tok)], dark: bool) -> String {
    let mut out = String::new();
    let mut at = 0;
    for (range, tok) in spans {
        if range.start < at || range.end > text.len() {
            continue;
        }
        out.push_str(&glib::markup_escape_text(&text[at..range.start]));
        let look = tok.look(dark);
        let mut attrs = String::new();
        if let Some(rgb) = look.rgb {
            let _ = write!(attrs, " foreground=\"#{rgb:06x}\"");
        }
        if look.bold {
            attrs.push_str(" weight=\"bold\"");
        }
        if look.italic {
            attrs.push_str(" style=\"italic\"");
        }
        if look.alpha < 1.0 {
            let _ = write!(attrs, " alpha=\"{}%\"", (look.alpha * 100.0) as u32);
        }
        let _ = write!(
            out,
            "<span{attrs}>{}</span>",
            glib::markup_escape_text(&text[range.clone()])
        );
        at = range.end;
    }
    out.push_str(&glib::markup_escape_text(&text[at.min(text.len())..]));
    out
}

/// A block of code (markdownview.CodeBlock): coloured as its language (syntax) or file (path), in a scroller at most
/// 2/3 of the chat tall, its tag (shown) and Copy over its top right corner; numbered: a Read's output.
pub fn code_block(
    code: &str,
    shown: &str,
    syntax: &str,
    path: &str,
    numbered: bool,
) -> gtk::Overlay {
    let code = code.trim_end_matches('\n').to_owned();
    let text = gtk::Label::builder()
        .xalign(0.0)
        .yalign(0.0)
        .selectable(true)
        .focusable(false)
        .css_classes(["mono"])
        .build();
    let paint = {
        let (text, code, syntax, path) = (
            text.clone(),
            code.clone(),
            syntax.to_owned(),
            path.to_owned(),
        );
        move || {
            let spans = if numbered {
                highlight::numbered_spans(&code, &path)
            } else {
                highlight::spans(&code, &syntax, &path)
            };
            if spans.is_empty() {
                text.set_text(&code);
            } else {
                text.set_markup(&code_markup(&code, &spans, Ctx::dark()));
            }
        }
    };
    paint();
    // (its colours follow the theme, light or dark, as it changes)
    let handler = adw::StyleManager::default().connect_dark_notify(move |_| paint());
    let manager = adw::StyleManager::default();
    let handler = Cell::new(Some(handler));
    text.connect_destroy(move |_| {
        if let Some(h) = handler.take() {
            manager.disconnect(h);
        }
    });
    let scroll = gtk::ScrolledWindow::builder()
        .child(&text)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(CODE_MAX.load(Ordering::Relaxed))
        .css_classes(["code-scroll"])
        .build();
    // (in a message's bubble: as wide as its lines, the bubble with it)
    scroll.connect_map(|scroll| {
        let mut w = scroll.parent();
        while let Some(widget) = w {
            if widget.has_css_class("user-bubble") {
                scroll.set_propagate_natural_width(true);
                break;
            }
            w = widget.parent();
        }
    });
    let block = gtk::Overlay::builder()
        .child(&scroll)
        .css_classes(["codeblock"])
        .build();
    let corner = gtk::Box::builder()
        .spacing(4)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .css_classes(["code-corner"])
        .build();
    if !shown.is_empty() {
        corner.append(
            &gtk::Label::builder()
                .label(shown)
                .css_classes(["code-lang"])
                .build(),
        );
    }
    let copy = icon_button("edit-copy-symbolic", &say("common.copy", &[]));
    copy.add_css_class("code-copy");
    copy.connect_clicked(move |button| button.clipboard().set_text(&code));
    corner.append(&copy);
    block.add_overlay(&corner);
    block
}

/// An edit's change (markdownview.diff_block): the old lines on red, the new on green, coloured as the file's code.
pub fn diff_block(old: &str, new: &str, path: &str) -> gtk::Overlay {
    let col = column(0);
    let dark = Ctx::dark();
    let mut lines: Vec<(&str, &str)> = old.lines().map(|l| ("diff-del", l)).collect();
    lines.extend(new.lines().map(|l| ("diff-add", l)));
    if lines.is_empty() {
        lines.push(("diff-ctx", ""));
    }
    for (class, line) in lines {
        let spans = highlight::spans(line, "", path);
        let label = gtk::Label::builder()
            .xalign(0.0)
            .selectable(true)
            .focusable(false)
            .css_classes(["mono", class])
            .build();
        if spans.is_empty() {
            label.set_text(line);
        } else {
            label.set_markup(&code_markup(line, &spans, dark));
        }
        col.append(&label);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&col)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(CODE_MAX.load(Ordering::Relaxed))
        .css_classes(["code-scroll"])
        .build();
    let block = gtk::Overlay::builder()
        .child(&scroll)
        .css_classes(["codeblock"])
        .build();
    let text = format!("{old}\n{new}");
    let corner = gtk::Box::builder()
        .spacing(4)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .css_classes(["code-corner"])
        .build();
    let copy = icon_button("edit-copy-symbolic", &say("common.copy", &[]));
    copy.add_css_class("code-copy");
    copy.connect_clicked(move |b| b.clipboard().set_text(&text));
    corner.append(&copy);
    block.add_overlay(&corner);
    block
}

// ------------------------------------------------------------------------------------------------ tool cards

/// A toggle in a card's line (widgets.Disclosure, button=True) opening what build makes, built when first opened, in
/// the grid's row under it; its open state kept under key.
fn disclosure(
    toggles: &gtk::Box,
    grid: &gtk::Grid,
    row: i32,
    word: &str,
    key: String,
    ctx: &Ctx,
    build: impl Fn() -> gtk::Widget + 'static,
) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::builder()
        .child(&gtk::Label::builder().label(word).xalign(0.5).build())
        .valign(gtk::Align::Center)
        .focus_on_click(false)
        .css_classes(["tool-toggle"])
        .build();
    toggles.append(&button);
    let reveal = gtk::Revealer::builder()
        .reveal_child(false)
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .transition_duration(120)
        .build();
    grid.attach(&reveal, 0, row, 1, 1);
    let built = Cell::new(false);
    let open = {
        let reveal = reveal.clone();
        let grid = grid.clone();
        move |on: bool| {
            if on && !built.replace(true) {
                let child = build();
                // (a mesh card's: right under its line, room under it: MeshCard.build_input, output_boxes)
                let mesh = grid.has_css_class("mesh-grid");
                child.set_margin_top(if mesh { 0 } else { 6 });
                child.set_margin_bottom(if mesh { 8 } else { 2 });
                reveal.set_child(Some(&child));
            }
            reveal.set_reveal_child(on);
        }
    };
    let ctx_ = ctx.clone();
    let open = Rc::new(open);
    if ctx.is_open(&key) {
        button.set_active(true);
        reveal.set_transition_duration(0);
        open(true);
        reveal.set_transition_duration(120);
    }
    {
        let open = Rc::clone(&open);
        let reveal = reveal.clone();
        button.connect_toggled(move |button| {
            ctx_.set_open(&key, button.is_active());
            ctx_.hold_toggle(&reveal, button.is_active());
            open(button.is_active());
        });
    }
    button
}

fn input_part(part: &InputPart, ctx: &Ctx) -> gtk::Widget {
    let escape = |t: &str| glib::markup_escape_text(t).to_string();
    match part {
        InputPart::Code { text, lang, path } => {
            let syntax = if lang == "glob" { "" } else { lang.as_str() };
            code_block(text, lang, syntax, path, false).upcast()
        }
        InputPart::Diff { old, new, path } => diff_block(old, new, path).upcast(),
        InputPart::Path { path, extra } => {
            let extra = if extra.is_empty() {
                String::new()
            } else {
                format!("  <span alpha='60%'>{}</span>", escape(extra))
            };
            let w = sel_label(&format!("<tt>{}</tt>{extra}", escape(path)), vec![], ctx);
            w.add_css_class("tool-path");
            w
        }
        InputPart::Text(text) => sel_label(&escape(text), vec![], ctx),
        InputPart::Strong { text, dim } => {
            let dim = if dim.is_empty() {
                String::new()
            } else {
                format!("  <span alpha='60%'>{}</span>", escape(dim))
            };
            let text = if text.starts_with("  ") {
                escape(text)
            } else {
                format!("<b>{}</b>", escape(text))
            };
            sel_label(&format!("{text}{dim}"), vec![], ctx)
        }
        InputPart::Markdown(text) => markdown(text, ctx).upcast(),
        InputPart::Link(url) => sel_label(
            &format!("<a href=\"L0\">{}</a>", escape(url)),
            vec![Link::Web(url.clone())],
            ctx,
        ),
        InputPart::Todo { mark, text, done } => {
            let text = if *done {
                format!("<s>{}</s>", escape(text))
            } else {
                escape(text)
            };
            sel_label(&format!("{mark}  {text}"), vec![], ctx)
        }
        InputPart::Rows(rows) => kv_rows(rows, ctx, 0),
    }
}

fn kv_rows(rows: &[(String, serde_json::Value)], ctx: &Ctx, depth: usize) -> gtk::Widget {
    let grid = gtk::Grid::builder()
        .column_spacing(12)
        .row_spacing(4)
        .build();
    for (r, (key, value)) in rows.iter().enumerate() {
        let k = gtk::Label::builder()
            .label(key)
            .xalign(1.0)
            .yalign(0.0)
            .css_classes(["dim-label"])
            .build();
        let v: gtk::Widget = match tool::value_text(value) {
            Some(text) => sel_label(&glib::markup_escape_text(&text), vec![], ctx),
            None => match value {
                serde_json::Value::String(text) => code_block(text, "", "", "", false).upcast(),
                serde_json::Value::Object(map) if depth < 3 => kv_rows(
                    &map.iter()
                        .filter(|(_, v)| !v.is_null())
                        .map(|(k, v)| (tool::humanize(k), v.clone()))
                        .collect::<Vec<_>>(),
                    ctx,
                    depth + 1,
                ),
                serde_json::Value::Array(items) if depth < 3 => {
                    let col = column(6);
                    for item in items {
                        col.append(&kv_rows(&[(String::new(), item.clone())], ctx, depth + 1));
                    }
                    col.upcast()
                }
                other => {
                    let w = sel_label(&glib::markup_escape_text(&other.to_string()), vec![], ctx);
                    w.add_css_class("mono");
                    w
                }
            },
        };
        v.set_hexpand(true);
        grid.attach(&k, 0, r as i32, 1, 1);
        grid.attach(&v, 1, r as i32, 1, 1);
    }
    grid.upcast()
}

fn spinner() -> gtk::Spinner {
    gtk::Spinner::builder()
        .spinning(true)
        .width_request(16)
        .height_request(16)
        .valign(gtk::Align::Center)
        .build()
}

/// A tool call as toolcards.ToolCard draws it: one line (its name in bold, the toggles, a line on what it's for, a
/// spinner while it runs), and under it what the toggles open, its pictures and its artifact's line. A failed or
/// interrupted one is red, one asking you amber with its input opened and the buttons under it.
pub fn tool_card(call: &ToolCall, ctx: &Ctx) -> gtk::Widget {
    let card = column(0);
    card.add_css_class("tool-card");
    if call.state.red() {
        card.add_css_class("error");
    }
    if call.asking.is_some() {
        card.add_css_class("asking");
    }
    let grid = gtk::Grid::new();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::builder().xalign(0.0).build();
    if call.title_cut() {
        title.set_ellipsize(pango::EllipsizeMode::End);
        title.set_max_width_chars(40);
    }
    title.set_markup(&format!(
        "<b>{}</b>",
        glib::markup_escape_text(&call.title())
    ));
    let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let summary = call.summary();
    let mut shown = glib::markup_escape_text(&summary).to_string();
    let mut header_links = Vec::new();
    if let Some(path) = call.summary_image_link() {
        header_links.push(Link::File { path, line: None });
        shown = format!(
            "<a href=\"L0\" title=\"{}\">{shown}</a>",
            glib::markup_escape_text(&say("images.open_with_default_app", &[]))
        );
    } else if call.summary_mono() {
        shown = format!("<tt>{shown}</tt>");
    }
    let tail: String = call
        .tail()
        .iter()
        .map(|t| {
            format!(
                "  <span alpha='55%'>· {}</span>",
                glib::markup_escape_text(t)
            )
        })
        .collect();
    let markup = if shown.is_empty() {
        tail.trim_start().to_owned()
    } else {
        format!("{shown}{tail}")
    };
    let header = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .hexpand(true)
        .selectable(true)
        .focusable(false)
        .build();
    header.set_markup(&markup);
    {
        let (links, actions) = (header_links, Rc::clone(&ctx.actions));
        header.connect_activate_link(move |_, _| {
            if let Some(link) = links.first() {
                actions.open_link(link);
            }
            glib::Propagation::Stop
        });
    }
    line.append(&title);
    line.append(&toggles);
    line.append(&header);
    grid.attach(&line, 0, 0, 1, 1);
    card.append(&grid);
    let id = call.id.clone();
    // (what was given: built when first opened; opened by itself while it asks to be allowed)
    if call.has_input() {
        let (name, input) = (call.name.clone(), call.input.clone());
        let ctx_ = ctx.clone();
        let key = format!("{id}:input");
        if call.opened_to_ask() {
            ctx.set_open(&key, true);
        }
        disclosure(
            &toggles,
            &grid,
            1,
            &call.input_word(),
            key,
            ctx,
            move || {
                let col = column(6);
                for part in tool::input_view(&name, &input) {
                    col.append(&input_part(&part, &ctx_));
                }
                col.upcast()
            },
        );
    }
    if let Some(word) = call.output_word() {
        let outputs = call.outputs.clone();
        let read = (call.base() == "Read")
            .then(|| call.input["file_path"].as_str().unwrap_or("").to_owned());
        let ctx_ = ctx.clone();
        disclosure(
            &toggles,
            &grid,
            2,
            &word,
            format!("{id}:output"),
            ctx,
            move || {
                // (as toolcards.output_boxes: a subagent's messages' box, empty here, over the result's)
                let col = column(6);
                col.append(&column(4));
                let result = column(6);
                col.append(&result);
                let col = result;
                for out in &outputs {
                    if out.markdown {
                        col.append(&markdown(&out.text, &ctx_));
                    } else if let Some(path) = &read {
                        col.append(&code_block(&out.text, "", "", path, true));
                    } else {
                        col.append(&code_block(&out.text, &out.lang, "", "", false));
                    }
                }
                col.parent().unwrap()
            },
        );
    }
    // (a subagent's: View opens it in the side panel's Subagents page)
    if call.is_subagent() && call.state != ToolState::Error {
        let view = gtk::Button::builder()
            .label(say("common.view", &[]))
            .valign(gtk::Align::Center)
            .focus_on_click(false)
            .tooltip_text(say("tool_calls.view_tip", &[]))
            .css_classes(["tool-toggle"])
            .build();
        let (actions, id) = (Rc::clone(&ctx.actions), id.clone());
        view.connect_clicked(move |_| actions.open_subagent(&id));
        toggles.append(&view);
    }
    if call.offers_background(ctx.claude) {
        let button = gtk::Button::builder()
            .label(say("tool_calls.to_background", &[]))
            .tooltip_text(say("tool_calls.to_background_tip", &[]))
            .valign(gtk::Align::Center)
            .focus_on_click(false)
            .css_classes(["tool-toggle"])
            .build();
        let (actions, id) = (Rc::clone(&ctx.actions), id.clone());
        button.connect_clicked(move |b| {
            b.set_visible(false);
            actions.background(&id);
        });
        toggles.append(&button);
    }
    toggles.set_visible(toggles.first_child().is_some());
    if call.state.spins() && call.asking.is_none() {
        line.append(&spinner());
    }
    // (pictures it gave back, and an artifact's line: right under the line, not behind a toggle)
    if call.has_media() {
        let media = column(6);
        media.set_margin_top(6);
        media.set_margin_bottom(2);
        let all = call.pictures.clone();
        for (i, picture) in call.pictures.iter().enumerate() {
            match texture_of(picture) {
                Some(texture) => media.append(&picture_widget(
                    &texture,
                    picture,
                    all.clone(),
                    i,
                    ctx,
                    picture.path.as_deref().unwrap_or(""),
                )),
                None => media.append(&label(&say("tool_calls.image_not_decoded", &[]))),
            }
        }
        for _ in 0..call.undecoded {
            media.append(&label(&say("tool_calls.image_not_decoded", &[])));
        }
        if let Some(artifact) = &call.artifact {
            media.append(&artifact_line(
                &artifact.url,
                &artifact.title,
                artifact.version,
                ctx,
                false,
            ));
        }
        grid.attach(&media, 0, 3, 1, 1);
    }
    if let (Some(shown), Some(_)) = (&call.inbox, &call.ask) {
        // (its ask in the call's place while it's in the Inbox, drawn as a call is: inboxview.AskInChat)
        line.set_visible(false);
        card.add_css_class("ask-call");
        grid.attach(&crate::ask_card::in_chat(shown, ctx), 0, 5, 1, 1);
    } else if call.ask.is_some() && call.inbox_seen {
        grid.attach(&crate::ask_card::answered(), 0, 5, 1, 1);
    }
    if call.asking.is_some() {
        let buttons = ask_buttons(call, ctx);
        if call.is_mesh() {
            buttons.set_margin_bottom(8);
        }
        grid.attach(&buttons, 0, 4, 1, 1);
    }
    if call.is_mesh() {
        return mesh_card(call, ctx, card, grid, line, toggles);
    }
    card.upcast()
}

/// The 16px status mark tool cards and groups share (widgets._status_icon): a spinner while it runs, ✓, ✗, or a
/// dim stop for one its turn ended before.
fn status_icon(state: ToolState) -> gtk::Widget {
    let slot = gtk::Box::builder()
        .valign(gtk::Align::Center)
        .width_request(16)
        .height_request(16)
        .build();
    match state {
        ToolState::Running | ToolState::Background => slot.append(&spinner()),
        ToolState::Interrupted => {
            let icon = gtk::Image::from_icon_name("process-stop-symbolic");
            icon.add_css_class("dim-label");
            slot.append(&icon);
        }
        ToolState::Error | ToolState::Done => {
            let error = state == ToolState::Error;
            let icon = gtk::Image::from_icon_name(if error {
                "window-close-symbolic"
            } else {
                "object-select-symbolic"
            });
            icon.add_css_class(if error { "error" } else { "success" });
            slot.append(&icon);
        }
    }
    slot.upcast()
}

/// A mesh chat call's card (windowremote.MeshCard), from a tool card's parts: [mark] its title over its host, model and
/// how it went, its toggle (Prompt / Message), ›; the whole line opening that chat. A message is the bubble it went
/// in instead ("to" its chat at its top, at the left), its line and frame back only while it's asked about; under
/// it all, what the chat said back.
fn mesh_card(
    call: &ToolCall,
    ctx: &Ctx,
    card: gtk::Box,
    grid: gtk::Grid,
    line: gtk::Box,
    toggles: gtk::Box,
) -> gtk::Widget {
    let found = call.listed.clone();
    let head = call.mesh_head(found.as_ref().map(|(_, listed)| listed));
    // (the card's own box carries its state; its frame, what's under its line; what was said back, outside that)
    card.remove_css_class("tool-card");
    card.add_css_class("mesh-card");
    grid.remove(&line);
    line.remove(&toggles);
    card.remove(&grid);
    grid.set_margin_start(10);
    grid.set_margin_end(10);
    grid.set_column_homogeneous(true);
    grid.add_css_class("mesh-grid");
    let row = gtk::Box::builder()
        .spacing(10)
        .css_classes(["mesh-head"])
        .build();
    row.append(&status_icon(head.mark));
    if call.asking.is_some() {
        // (waiting on you: the border says so; its place kept)
        row.first_child().unwrap().set_opacity(0.0);
    }
    let texts = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let title = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    title.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(&head.title)));
    texts.append(&title);
    let sub = gtk::Label::builder()
        .label(&head.sub)
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(["dim-label", "caption"])
        .build();
    if call.mesh_starts() {
        sub.set_tooltip_text(call.input["model"].as_str());
    }
    texts.append(&sub);
    row.append(&texts);
    row.append(&toggles);
    let chevron = gtk::Image::from_icon_name("go-next-symbolic");
    chevron.add_css_class("soft-icon");
    chevron.set_visible(head.opens);
    row.append(&chevron);
    if head.opens {
        row.add_css_class("openable");
        row.set_cursor_from_name(Some("pointer"));
    }
    row.set_tooltip_text(head.tip.as_deref());
    let open: Rc<dyn Fn()> = {
        let (actions, found, title, host) = (
            Rc::clone(&ctx.actions),
            found.clone(),
            head.title.clone(),
            head.host.clone(),
        );
        let opens = head.opens;
        let running = call.state == ToolState::Running;
        Rc::new(move || {
            if !opens {
                return;
            }
            match &found {
                Some((item, _)) => actions.open_chat(item),
                None => actions.toast(&match &host {
                    Some(h) if !running => say(
                        "mesh_cards.not_listed_toast_on",
                        &[
                            ("title", title.as_str().into()),
                            ("host", h.as_str().into()),
                        ],
                    ),
                    _ => say(
                        "mesh_cards.not_listed_toast",
                        &[("title", title.as_str().into())],
                    ),
                }),
            }
        })
    };
    let click = gtk::GestureClick::new();
    {
        let open = Rc::clone(&open);
        click.connect_released(move |g, _, x, y| {
            if g.widget().is_some_and(|w| w.contains(x, y)) {
                open();
            }
        });
    }
    row.add_controller(click);
    let frame = column(0);
    frame.add_css_class("tool-card");
    frame.append(&row);
    frame.append(&grid);
    card.append(&frame);
    if call.base() == "message_chat" {
        // (a message to another chat: drawn as that chat draws it, the same bubble, "to" it at its top, at the left)
        let plain = call.asking.is_none();
        if plain {
            frame.remove_css_class("tool-card");
        }
        row.set_visible(!plain);
        if let Some(input) = toggles.first_child() {
            input.set_visible(false);
        }
        let mut how = head.how.clone();
        if call.failure.is_some() {
            how.push(say("senders.not_sent", &[]));
        }
        if call.state == ToolState::Running {
            how.push(say(
                if call.input["wait"] != serde_json::Value::Bool(false) {
                    "senders.waiting_answer"
                } else {
                    "senders.sending"
                },
                &[],
            ));
        }
        let to = say(
            "senders.to_who",
            &[(
                "who",
                format!(
                    "<a href=\"chat\">{}</a>",
                    glib::markup_escape_text(&head.title)
                )
                .into(),
            )],
        );
        let mut who = match &head.host {
            Some(host) => say(
                "senders.on",
                &[
                    ("who", to.into()),
                    ("where", glib::markup_escape_text(host).to_string().into()),
                ],
            ),
            None => to,
        };
        for bit in how {
            who.push_str(&format!(" · {}", glib::markup_escape_text(&bit)));
        }
        let turn = Turn {
            text: call.mesh_said(),
            outgoing: true,
            ..Default::default()
        };
        let face = found
            .as_ref()
            .and_then(|(_, l)| l.bot.as_ref())
            .map(|_| head.title.clone());
        let bubble = sender_bubble_with(&turn, ctx, Some((who, face, Rc::clone(&open))));
        frame.prepend(&bubble);
        if let Some(failure) = &call.failure {
            let why = gtk::Label::builder()
                .label(failure)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .selectable(true)
                .css_classes(["error", "caption"])
                .margin_start(4)
                .build();
            frame.append(&why);
            card.remove_css_class("error");
        }
    }
    if let Some((said, whole)) = call.mesh_answer() {
        let answer = column(4);
        answer.set_margin_top(6);
        answer.add_css_class("mesh-answer");
        if !whole {
            answer.append(&sel_label(
                &format!(
                    "<span alpha='60%'>{}</span>",
                    glib::markup_escape_text(&say("mesh_cards.said_so_far", &[]))
                ),
                vec![],
                ctx,
            ));
        }
        answer.append(&markdown(&said, ctx));
        card.append(&answer);
    }
    card.upcast()
}

/// "Published <title> ↗ v2" (an Artifact card's line, or Claude Desktop's record of one: dim).
fn artifact_line(
    url: &str,
    title: &str,
    version: Option<u64>,
    ctx: &Ctx,
    quiet: bool,
) -> gtk::Widget {
    let escape = |t: &str| glib::markup_escape_text(t).to_string();
    let version = version
        .map(|v| format!("  <span alpha='55%'>v{v}</span>"))
        .unwrap_or_default();
    let markup = format!(
        "Published <a href=\"L0\" title=\"{}\">{} ↗</a>{version}",
        escape(url),
        escape(title)
    );
    let w = sel_label(&markup, vec![Link::Artifact(url.to_owned())], ctx);
    w.add_css_class(if quiet { "sysnote" } else { "artifact-line" });
    w
}

/// Allow / Always allow <tool> / Deny under a card asking (PermissionPrompt), or AskUserQuestion's form.
fn ask_buttons(call: &ToolCall, ctx: &Ctx) -> gtk::Widget {
    if call.base() == "AskUserQuestion" {
        // (its host's ask of it, as the Inbox shows it, in the form's place once it's there: one form, #477)
        if let Some(shown) = &call.inbox {
            let card = crate::ask_card::in_chat(shown, ctx);
            card.set_margin_top(8);
            return card;
        }
        return question_form(call, ctx);
    }
    let row = gtk::Box::builder().spacing(6).margin_top(8).build();
    let title = model::tool::describe(&call.name)
        .map(|(_, t)| t)
        .unwrap_or_else(|| call.base().to_owned());
    for (word, answer, class) in [
        (say("common.allow", &[]), "allow", Some("suggested-action")),
        (
            say("asks.always_allow", &[("tool", title.into())]),
            "always",
            None,
        ),
        (say("common.deny", &[]), "deny", Some("destructive-action")),
    ] {
        let button = gtk::Button::builder().build();
        let text = gtk::Label::builder()
            .label(&word)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        button.set_child(Some(&text));
        if let Some(class) = class {
            button.add_css_class(class);
        }
        let (actions, id) = (Rc::clone(&ctx.actions), call.id.clone());
        button.connect_clicked(move |_| actions.allow(&id, answer));
        row.append(&button);
    }
    row.upcast()
}

/// claude's AskUserQuestion as a form (toolcards.QuestionForm): each question's options (one, or several), Other with
/// its field; Answer once every question has one, Skip.
fn question_form(call: &ToolCall, ctx: &Ctx) -> gtk::Widget {
    let form = column(10);
    form.set_margin_top(8);
    type Pick = (
        String,
        Vec<(String, gtk::CheckButton)>,
        gtk::CheckButton,
        gtk::Entry,
    );
    let picks: Rc<RefCell<Vec<Pick>>> = Rc::default();
    let send = gtk::Button::builder()
        .label(say("asks.answer", &[]))
        .css_classes(["suggested-action"])
        .build();
    let answers = {
        let picks = Rc::clone(&picks);
        move || {
            let mut out = serde_json::Map::new();
            for (question, opts, other, entry) in picks.borrow().iter() {
                let mut chosen: Vec<String> = opts
                    .iter()
                    .filter(|(_, b)| b.is_active())
                    .map(|(l, _)| l.clone())
                    .collect();
                if other.is_active() && !entry.text().trim().is_empty() {
                    chosen.push(entry.text().trim().to_owned());
                }
                out.insert(question.clone(), chosen.join(", ").into());
            }
            out
        }
    };
    let answers = Rc::new(answers);
    let sync = {
        let (answers, send) = (Rc::clone(&answers), send.clone());
        Rc::new(move || {
            send.set_sensitive(
                answers()
                    .values()
                    .all(|v| v.as_str().is_some_and(|s| !s.is_empty())),
            )
        })
    };
    for q in call.input["questions"].as_array().into_iter().flatten() {
        let Some(asked) = q["question"].as_str() else {
            continue;
        };
        let qbox = column(4);
        let head = q["header"].as_str().unwrap_or("");
        let head = if head.is_empty() {
            String::new()
        } else {
            format!(
                "<span alpha='60%'>{}</span>  ",
                glib::markup_escape_text(head)
            )
        };
        qbox.append(&sel_label(
            &format!("{head}<b>{}</b>", glib::markup_escape_text(asked)),
            vec![],
            ctx,
        ));
        let multi = q["multiSelect"] == true;
        let mut group: Option<gtk::CheckButton> = None;
        let mut opts = Vec::new();
        for option in q["options"].as_array().into_iter().flatten() {
            let label_text = option["label"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| option.to_string());
            let b = gtk::CheckButton::new();
            let text = column(0);
            text.append(
                &gtk::Label::builder()
                    .label(&label_text)
                    .xalign(0.0)
                    .wrap(true)
                    .build(),
            );
            if let Some(desc) = option["description"].as_str().filter(|d| !d.is_empty()) {
                text.append(
                    &gtk::Label::builder()
                        .label(desc)
                        .xalign(0.0)
                        .wrap(true)
                        .css_classes(["dim-label"])
                        .build(),
                );
            }
            b.set_child(Some(&text));
            if !multi {
                b.set_group(group.as_ref());
                group.get_or_insert_with(|| b.clone());
            }
            let sync = Rc::clone(&sync);
            b.connect_toggled(move |_| sync());
            qbox.append(&b);
            opts.push((label_text, b));
        }
        let other = gtk::CheckButton::with_label(&say("common.other", &[]));
        if !multi {
            other.set_group(group.as_ref());
        }
        let entry = gtk::Entry::builder()
            .placeholder_text(say("asks.own_answer", &[]))
            .hexpand(true)
            .visible(false)
            .build();
        {
            let (entry, sync) = (entry.clone(), Rc::clone(&sync));
            other.connect_toggled(move |b| {
                entry.set_visible(b.is_active());
                if b.is_active() {
                    entry.grab_focus();
                }
                sync();
            });
        }
        {
            let sync = Rc::clone(&sync);
            entry.connect_changed(move |_| sync());
        }
        qbox.append(&other);
        qbox.append(&entry);
        picks
            .borrow_mut()
            .push((asked.to_owned(), opts, other, entry));
        form.append(&qbox);
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    {
        let (actions, id, answers) = (
            Rc::clone(&ctx.actions),
            call.id.clone(),
            Rc::clone(&answers),
        );
        send.connect_clicked(move |_| actions.answer(&id, &serde_json::Value::Object(answers())));
    }
    let skip = gtk::Button::with_label(&say("asks.skip", &[]));
    {
        let (actions, id) = (Rc::clone(&ctx.actions), call.id.clone());
        skip.connect_clicked(move |_| actions.allow(&id, "deny"));
    }
    row.append(&send);
    row.append(&skip);
    form.append(&row);
    sync();
    form.upcast()
}

/// A fold's line (widgets.Disclosure): a 16px arrow, its label, what it opens under it; open state kept under key.
fn fold(
    label_text: &str,
    key: String,
    ctx: &Ctx,
    opens: bool,
    spin: bool,
    build: impl Fn() -> gtk::Widget + 'static,
) -> gtk::Widget {
    // (ToolGroup: its line a box of its toggle, an arrow and its label, and a spinner while a call runs; what it opens
    // under it, built when first opened. A group that opens by itself (pictures, a call asking) is opened; a click
    // after that closes it, its key then saying so.)
    let grid = gtk::Grid::new();
    grid.add_css_class("tool-group");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let arrow = gtk::Image::builder()
        .icon_name("pan-end-symbolic")
        .width_request(16)
        .height_request(16)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["soft-icon"])
        .build();
    head.append(&arrow);
    head.append(&gtk::Label::builder().label(label_text).xalign(0.0).build());
    head.set_cursor_from_name(Some("pointer"));
    row.append(&head);
    if spin {
        row.append(&spinner());
    }
    grid.attach(&row, 0, 0, 1, 1);
    let reveal = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .transition_duration(120)
        .build();
    grid.attach(&reveal, 0, 1, 1, 1);
    let built = Cell::new(false);
    let expanded = Rc::new(Cell::new(false));
    let open = {
        let (expanded, reveal) = (Rc::clone(&expanded), reveal.clone());
        Rc::new(move |on: bool| {
            expanded.set(on);
            if on && !built.replace(true) {
                let child = build();
                child.set_margin_top(4);
                reveal.set_child(Some(&child));
            }
            reveal.set_reveal_child(on);
            arrow.set_icon_name(Some(if on {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            }));
        })
    };
    if ctx.is_open(&key) != opens || ctx.open_all {
        let transition = reveal.transition_duration();
        reveal.set_transition_duration(0);
        open(true);
        reveal.set_transition_duration(transition);
    }
    let click = gtk::GestureClick::new();
    let ctx_ = ctx.clone();
    let reveal_ = reveal.clone();
    click.connect_released(move |_, _, _, _| {
        let on = !expanded.get();
        // (the key flips: it marks what differs from how the fold comes)
        ctx_.set_open(&key, on != opens);
        ctx_.hold_toggle(&reveal_, on);
        open(on);
    });
    head.add_controller(click);
    grid.upcast()
}

// ------------------------------------------------------------------------------------------------ turns

/// A message's bubble: its attachments, then its words as markdown (markdownview.message_bubble).
fn bubble(turn: &Turn, ctx: &Ctx, class: &str) -> gtk::Box {
    let b = column(6);
    b.add_css_class("user-bubble");
    if !class.is_empty() {
        b.add_css_class(class);
    }
    let pictures: Vec<Picture> = turn
        .attachments
        .iter()
        .filter_map(|a| match a {
            Attachment::Image(p) => Some(p.clone()),
            _ => None,
        })
        .collect();
    if !turn.attachments.is_empty() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let mut i = 0;
        for a in &turn.attachments {
            match a {
                Attachment::Image(p) => {
                    if let Some(texture) = texture_of(p) {
                        let thumb = gtk::Picture::builder()
                            .paintable(&texture)
                            .width_request(96)
                            .height_request(96)
                            .content_fit(gtk::ContentFit::Cover)
                            .css_classes(["attach-thumb"])
                            .overflow(gtk::Overflow::Hidden)
                            .build();
                        let click = gtk::GestureClick::new();
                        let (actions, all, at) = (Rc::clone(&ctx.actions), pictures.clone(), i);
                        click.connect_released(move |g, _, _, _| {
                            if let Some(w) = g.widget() {
                                actions.view_images(all.clone(), at, &w)
                            }
                        });
                        thumb.add_controller(click);
                        row.append(&thumb);
                    }
                    i += 1;
                }
                Attachment::Document(name) => {
                    let chip = gtk::Box::builder()
                        .spacing(4)
                        .css_classes(["attach-chip"])
                        .build();
                    chip.append(&gtk::Image::from_icon_name("x-office-document-symbolic"));
                    chip.append(&label(name));
                    row.append(&chip);
                }
            }
        }
        b.append(&row);
    }
    if !turn.text.trim().is_empty() {
        b.append(&markdown(&turn.text, ctx));
    }
    b
}

/// A message of yours (chatparts.UserTurn): its row the chat's width, its bubble at the right, the revert button
/// fading in (150ms) just left of it with the pointer on the row.
fn user_turn(turn: &Turn, ctx: &Ctx, sender: bool) -> gtk::Widget {
    let row = gtk::Box::builder().spacing(6).hexpand(true).build();
    let b = if sender {
        sender_bubble(turn, ctx)
    } else {
        bubble(turn, ctx, "")
    };
    b.set_hexpand(false);
    b.set_halign(gtk::Align::End);
    let revert = gtk::Button::builder()
        .child(
            &gtk::Image::builder()
                .icon_name("view-refresh-symbolic")
                .pixel_size(12)
                .build(),
        )
        .tooltip_text(say("chat_turns.revert", &[]))
        .hexpand(true)
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .opacity(0.0)
        .can_target(false)
        .css_classes(["flat", "circular", "revert-turn"])
        .build();
    // (level with the bubble's last line: its padding and half a line up, less half the button)
    let line = b.pango_context().metrics(None, None).height() as f64 / pango::SCALE as f64;
    revert.set_margin_bottom((8.0 + line.max(18.0) / 2.0 - 12.0).max(0.0).round() as i32);
    if let Some(uuid) = turn.uuid.clone() {
        let actions = Rc::clone(&ctx.actions);
        revert.connect_clicked(move |_| actions.revert(&uuid));
    }
    row.append(&revert);
    row.append(&b);
    let fade = adw::TimedAnimation::new(
        &revert,
        0.0,
        1.0,
        150,
        adw::PropertyAnimationTarget::new(&revert, "opacity"),
    );
    fade.set_easing(adw::Easing::EaseOutQuad);
    let hover = gtk::EventControllerMotion::new();
    let can = turn.uuid.is_some();
    let show = {
        let (revert, fade, actions) = (revert.clone(), fade.clone(), Rc::clone(&ctx.actions));
        move |on: bool| {
            let on = on && can && actions.can_revert();
            revert.set_can_target(on);
            fade.set_value_from(revert.opacity());
            fade.set_value_to(if on { 1.0 } else { 0.0 });
            fade.play();
        }
    };
    let show = Rc::new(show);
    {
        let show = Rc::clone(&show);
        hover.connect_enter(move |_, _, _| show(true));
    }
    hover.connect_leave(move |_| show(false));
    row.add_controller(hover);
    row.upcast()
}

/// A message from another than you (SenderTurn, AgentBubble): grey, who it's from at its top (a Bot's picture), its
/// words cut at 160px with Show more.
fn sender_bubble(turn: &Turn, ctx: &Ctx) -> gtk::Box {
    sender_bubble_with(turn, ctx, None)
}

/// A sender's bubble; who: its top line as markup (a mesh message's: "to <a href=chat>its chat</a> on its host · how
/// it went"), the picture's name (a Bot's), and what its link opens; None: the turn's sender says it.
fn sender_bubble_with(
    turn: &Turn,
    ctx: &Ctx,
    who: Option<(String, Option<String>, Rc<dyn Fn()>)>,
) -> gtk::Box {
    let b = column(6);
    for class in ["user-bubble", "sender-bubble", "agent-bubble"] {
        b.add_css_class(class);
    }
    let side = if turn.outgoing {
        gtk::Align::Start
    } else {
        gtk::Align::End
    };
    b.set_halign(side);
    b.set_hexpand(false);
    let head = gtk::Box::builder().spacing(6).halign(side).build();
    if let Some((markup, face, open)) = who {
        if let Some(name) = face {
            head.append(
                &adw::Avatar::builder()
                    .size(18)
                    .show_initials(true)
                    .text(&name)
                    .valign(gtk::Align::Center)
                    .build(),
            );
        }
        let who_label = gtk::Label::builder()
            .xalign(if turn.outgoing { 0.0 } else { 1.0 })
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["sender-from"])
            .build();
        who_label.set_markup(&markup);
        who_label.connect_activate_link(move |_, _| {
            open();
            glib::Propagation::Stop
        });
        head.append(&who_label);
        b.append(&head);
    } else if let Some(sender) = &turn.sender {
        if sender.has_picture() {
            let face = adw::Avatar::builder()
                .size(18)
                .show_initials(true)
                .text(sender.name.as_deref().unwrap_or(""))
                .valign(gtk::Align::Center)
                .build();
            head.append(&face);
        }
        let who = sender.who();
        let line = if turn.outgoing {
            say("senders.to_who", &[("who", who.into())])
        } else {
            format!("from {who}")
        };
        let mut markup = glib::markup_escape_text(&line).to_string();
        if let Some(fail) = &turn.not_sent {
            let _ = fail;
            markup.push_str(&format!(
                " · {}",
                glib::markup_escape_text(&say("senders.not_sent", &[]))
            ));
        }
        let who_label = gtk::Label::builder()
            .xalign(if turn.outgoing { 0.0 } else { 1.0 })
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["sender-from"])
            .build();
        who_label.set_markup(&markup);
        head.append(&who_label);
        b.append(&head);
    }
    let body = bubble(
        &Turn {
            sender: None,
            ..turn.clone()
        },
        ctx,
        "",
    );
    body.remove_css_class("user-bubble");
    // (cut 160px down, Show more under it, as these run long)
    let clip = gtk::ScrolledWindow::builder()
        .child(&body)
        .vscrollbar_policy(gtk::PolicyType::External)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(160)
        .build();
    b.append(&clip);
    let more = gtk::Button::builder()
        .label(say("git.show_more", &[]))
        .css_classes(["flat"])
        .halign(gtk::Align::Start)
        .visible(false)
        .build();
    {
        let more_ = more.clone();
        let body_ = body.clone();
        clip.vadjustment().connect_upper_notify(move |adj| {
            let _ = &body_;
            more_.set_visible(
                adj.upper() > 162.0 || more_.label().as_deref() != Some(&say("git.show_more", &[])),
            );
        });
    }
    {
        let clip = clip.clone();
        more.connect_clicked(move |m| {
            let open = clip.max_content_height() == 160;
            clip.set_max_content_height(if open { -1 } else { 160 });
            m.set_label(&say(
                if open {
                    "inbox.show_less"
                } else {
                    "git.show_more"
                },
                &[],
            ));
        });
    }
    b.append(&more);
    if let Some(why) = &turn.not_sent {
        let reason = gtk::Label::builder()
            .label(why)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["error"])
            .build();
        b.append(&reason);
    }
    b
}

/// The prompt a session was started with from outside (composerview.start_prompt_view): a dim heading, its pictures,
/// the prompt as markdown in its own box (past 260px it scrolls), a rule under it.
fn start_prompt(turn: &Turn, ctx: &Ctx) -> gtk::Widget {
    let col = column(6);
    col.append(
        &gtk::Label::builder()
            .label(say("chat_turns.started_with_prompt", &[]))
            .xalign(0.0)
            .css_classes(["caption-heading", "dim-label"])
            .build(),
    );
    let body = bubble(turn, ctx, "");
    body.remove_css_class("user-bubble");
    col.append(
        &gtk::ScrolledWindow::builder()
            .child(&body)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(260)
            .build(),
    );
    col.append(
        &gtk::Separator::builder()
            .margin_top(6)
            .margin_bottom(6)
            .build(),
    );
    col.upcast()
}

fn note(text: &str, link: Option<&(Link, String)>, ctx: &Ctx) -> gtk::Widget {
    let mut markup = glib::markup_escape_text(text).to_string();
    let mut links = Vec::new();
    if let Some((target, words)) = link {
        let _ = write!(
            markup,
            "  <a href=\"L0\">{}</a>",
            glib::markup_escape_text(words)
        );
        links.push(target.clone());
    }
    let w = sel_label(&markup, links, ctx);
    w.add_css_class("sysnote");
    w
}

/// "API Error: …" in the error red, "API Error" bold (toolcards.api_error_label).
fn api_error(text: &str, ctx: &Ctx) -> gtk::Widget {
    let markup = match text.strip_prefix("API Error") {
        Some(rest) => format!("<b>API Error</b>{}", glib::markup_escape_text(rest)),
        None => glib::markup_escape_text(text).to_string(),
    };
    let w = sel_label(&markup, vec![], ctx);
    w.add_css_class("error");
    w.add_css_class("api-error");
    w
}

/// A compaction's summary folded (summary_fold): its heading (the tools it had used on its tooltip), the summary.
fn summary_fold(summary: &Summary, key: String, ctx: &Ctx) -> gtk::Widget {
    let head = gtk::Label::builder()
        .label(say("compaction.summary", &[]))
        .css_classes(["sysnote"])
        .build();
    if !summary.tools.is_empty() {
        head.set_tooltip_text(Some(&summary.tools.join(", ")));
    }
    let expander = gtk::Expander::builder().label_widget(&head).build();
    expander.add_css_class("summary-fold");
    let (text, ctx_) = (summary.text.clone(), ctx.clone());
    let built = Cell::new(false);
    let build = move |e: &gtk::Expander| {
        if !built.replace(true) {
            let body = column(6);
            body.set_margin_start(18);
            body.set_margin_bottom(6);
            body.append(&markdown(&text, &ctx_));
            e.set_child(Some(&body));
        }
    };
    if ctx.is_open(&key) {
        build(&expander);
        expander.set_expanded(true);
    }
    let ctx_ = ctx.clone();
    expander.connect_expanded_notify(move |e| {
        ctx_.set_open(&key, e.is_expanded());
        if e.is_expanded() {
            build(e);
        }
        opened_summary(e, e.is_expanded());
    });
    if expander.is_expanded() {
        opened_summary(&expander, true);
    }
    expander.upcast()
}

thread_local! {
    /// The summaries open in any chat (SummaryPin looks among them), and the pins.
    static OPENED: RefCell<Vec<glib::WeakRef<gtk::Expander>>> = const { RefCell::new(Vec::new()) };
    static PINS: RefCell<Vec<glib::WeakRef<gtk::Expander>>> = const { RefCell::new(Vec::new()) };
}

fn opened_summary(fold: &gtk::Expander, open: bool) {
    OPENED.with_borrow_mut(|all| {
        all.retain(|w| w.upgrade().is_some_and(|w| &w != fold));
        if open {
            all.push(fold.downgrade());
        }
    });
    PINS.with_borrow(|pins| {
        for pin in pins.iter().filter_map(|p| p.upgrade()) {
            pin.queue_allocate();
            if let Some(scroller) = pin
                .parent()
                .and_then(|o| o.first_child())
                .and_downcast::<gtk::ScrolledWindow>()
            {
                place_pin(&pin, &scroller);
            }
        }
    });
}

/// An open compaction summary's heading, pinned at the top of the chat while the heading's scrolled above it and the
/// summary's still in view (chatparts.SummaryPin): the same heading, opened; clicked, the summary folds and the chat's
/// scrolled back to its mark. Goes over the chat's scroller, in an overlay.
pub fn summary_pin(scroller: &gtk::ScrolledWindow) -> gtk::Expander {
    let head = gtk::Label::builder()
        .label(say("compaction.summary", &[]))
        .css_classes(["sysnote"])
        .build();
    let pin = gtk::Expander::builder()
        .label_widget(&head)
        .expanded(true)
        .visible(false)
        .valign(gtk::Align::Start)
        .halign(gtk::Align::Start)
        .css_classes(["summary-pin"])
        .build();
    PINS.with_borrow_mut(|p| p.push(pin.downgrade()));
    let adj = scroller.vadjustment();
    for signal in ["value-changed", "changed"] {
        let (pin, scroller) = (pin.downgrade(), scroller.downgrade());
        adj.connect_local(signal, false, move |_| {
            if let (Some(pin), Some(scroller)) = (pin.upgrade(), scroller.upgrade()) {
                // (looked at once the frame's laid out: a scroll moves what's in the chat only then)
                let (pin, scroller) = (pin.downgrade(), scroller.downgrade());
                glib::idle_add_local_once(move || {
                    if let (Some(pin), Some(scroller)) = (pin.upgrade(), scroller.upgrade()) {
                        place_pin(&pin, &scroller);
                    }
                });
            }
            None
        });
    }
    let scroller_ = scroller.downgrade();
    pin.connect_expanded_notify(move |pin| {
        if pin.is_expanded() {
            return;
        }
        pin.set_expanded(true); // (it stays the heading of an open summary; the summary itself folds)
        pin.set_visible(false);
        let Some(scroller) = scroller_.upgrade() else {
            return;
        };
        if let Some(fold) = pin_target(&scroller) {
            let mark = fold
                .parent()
                .filter(|p| p.has_css_class("compact-mark"))
                .unwrap_or(fold.clone().upcast());
            let top = mark
                .compute_point(&scroller, &gtk::graphene::Point::zero())
                .map(|p| p.y() as f64);
            fold.set_expanded(false);
            if let Some(top) = top {
                let adj = scroller.vadjustment();
                adj.set_value((adj.value() + top).max(0.0));
            }
        }
    });
    pin
}

/// The open summary whose heading's above the chat's top, the rest of it in view, if one is.
fn pin_target(scroller: &gtk::ScrolledWindow) -> Option<gtk::Expander> {
    OPENED.with_borrow(|all| {
        all.iter().filter_map(|w| w.upgrade()).find(|fold| {
            fold.is_mapped()
                && fold.is_ancestor(scroller)
                && fold
                    .compute_point(scroller, &gtk::graphene::Point::zero())
                    .is_some_and(|top| {
                        top.y() < 0.0 && top.y() + fold.height() as f32 > 1.0_f32.max(30.0)
                    })
        })
    })
}

fn place_pin(pin: &gtk::Expander, scroller: &gtk::ScrolledWindow) {
    match pin_target(scroller) {
        Some(fold) => {
            let x = fold
                .compute_point(scroller, &gtk::graphene::Point::zero())
                .map_or(0.0, |p| p.x());
            pin.set_margin_start(x.round().max(0.0) as i32);
            pin.set_size_request(fold.width(), -1);
            pin.set_visible(true);
        }
        None => pin.set_visible(false),
    }
}

/// Where Claude Code compacted the conversation (chatparts.CompactMark): a quiet line between two rules, dots while
/// it runs, its summary folded under it.
fn compact_mark(
    state: &Compaction,
    summary: Option<&Summary>,
    key: String,
    ctx: &Ctx,
) -> gtk::Widget {
    let col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_top(6)
        .margin_bottom(6)
        .css_classes(["compact-mark"])
        .tooltip_text(say("compaction.tooltip", &[]))
        .build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let said = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let (text, error, running) = match state {
        Compaction::Running(Some(n)) => (
            say("compaction.running_written", &[("written", (*n).into())]),
            false,
            true,
        ),
        Compaction::Running(None) => (say("compaction.running", &[]), false, true),
        Compaction::Done(text) => (text.clone(), false, false),
        Compaction::Failed(text) => (text.clone(), true, false),
    };
    let label = gtk::Label::builder()
        .label(&text)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .selectable(true)
        .css_classes(["sysnote"])
        .build();
    if error {
        label.add_css_class("error");
    }
    said.append(&label);
    if running {
        let dots = working_dots();
        dots.add_css_class("sysnote");
        dots.set_margin_start(2);
        said.append(&dots);
    }
    row.append(
        &gtk::Separator::builder()
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build(),
    );
    row.append(&said);
    row.append(
        &gtk::Separator::builder()
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build(),
    );
    col.append(&row);
    if let Some(summary) = summary {
        col.append(&summary_fold(summary, key, ctx));
    }
    col.upcast()
}

/// Working dots (widgets.WorkingDots): •, ••, ••• cycling, 10 a second at most, still when unmapped.
fn working_dots() -> gtk::Label {
    let dots = gtk::Label::builder()
        .label("•")
        .width_chars(3)
        .xalign(0.0)
        .build();
    let step = Rc::new(Cell::new(0u32));
    let weak = dots.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
        let Some(dots) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if dots.is_mapped() {
            let n = step.get() % 3 + 1;
            step.set(n);
            dots.set_label(&"•".repeat(n as usize));
        }
        glib::ControlFlow::Continue
    });
    dots
}

/// A background task's ending whose card isn't drawn (task_note_widget): one quiet line, red when it failed.
fn task_note(note: &model::TaskNote, ctx: &Ctx) -> gtk::Widget {
    let e = |t: &str| glib::markup_escape_text(t).to_string();
    let markup = format!(
        "<b>{}</b> · {} — {}",
        e(&note.what),
        e(&note.description),
        e(&note.ending)
    );
    let w = sel_label(&markup, vec![], ctx);
    w.add_css_class(if note.failed { "error" } else { "dim-label" });
    w.add_css_class("task-note");
    w.set_halign(gtk::Align::Start);
    if !note.summary.is_empty() {
        w.set_tooltip_text(Some(&note.summary));
    }
    w
}

/// The sign-in card in place of the turn's error (chatinput.LoginCard).
fn login_card(login: &model::Login, ctx: &Ctx) -> gtk::Widget {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .css_classes(["perm-card"])
        .build();
    card.append(
        &gtk::Label::builder()
            .label(format!(
                "<b>{}</b>",
                glib::markup_escape_text(&login.title())
            ))
            .use_markup(true)
            .xalign(0.0)
            .build(),
    );
    let line = login.line();
    if !line.is_empty() {
        card.append(
            &gtk::Label::builder()
                .label(&line)
                .xalign(0.0)
                .wrap(true)
                .css_classes(["dim-label"])
                .build(),
        );
    }
    if let Some((words, link, url)) = login.page_line() {
        // (the sign-in page: opened in the browser here, its link to open it again; another machine's, its link)
        let link = format!("<a href=\"L0\">{}</a>", glib::markup_escape_text(&link));
        let text = words
            .split('\0')
            .map(|part| glib::markup_escape_text(part).to_string())
            .collect::<Vec<_>>()
            .join(&link);
        card.append(&sel_label(&text, vec![Link::Web(url)], ctx));
    }
    if login.code_box() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let entry = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(say("sign_in.code_hint", &[]))
            .build();
        let send = gtk::Button::builder()
            .label(say("common.continue", &[]))
            .sensitive(false)
            .css_classes(["suggested-action"])
            .build();
        {
            let send = send.clone();
            entry.connect_changed(move |e| send.set_sensitive(!e.text().trim().is_empty()));
        }
        let paste: Rc<dyn Fn(&gtk::Entry)> = {
            let actions = Rc::clone(&ctx.actions);
            Rc::new(move |e: &gtk::Entry| {
                let code = e.text().trim().to_owned();
                if !code.is_empty() {
                    e.set_text("");
                    actions.login_code(&code);
                }
            })
        };
        {
            let paste = Rc::clone(&paste);
            entry.connect_activate(move |e| paste(e));
        }
        {
            let entry = entry.clone();
            send.connect_clicked(move |_| paste(&entry));
        }
        row.append(&entry);
        row.append(&send);
        card.append(&row);
    }
    if login.can_cancel() {
        let cancel = gtk::Button::builder()
            .label(say("common.cancel", &[]))
            .halign(gtk::Align::Start)
            .build();
        let actions = Rc::clone(&ctx.actions);
        cancel.connect_clicked(move |_| actions.login_cancel());
        card.append(&cancel);
    }
    if let Some(word) = login.button() {
        let button = gtk::Button::builder()
            .label(&word)
            .halign(gtk::Align::Start)
            .css_classes(["suggested-action"])
            .build();
        let actions = Rc::clone(&ctx.actions);
        button.connect_clicked(move |_| actions.sign_in());
        card.append(&button);
    }
    card.upcast()
}

/// "Cut short by a restart" and Continue at the chat's end; "Continuing…" with a spinner after it's clicked.
fn cut_short(continuing: bool, ctx: &Ctx) -> gtk::Widget {
    let row = gtk::Box::builder()
        .spacing(8)
        .css_classes(["cut-note"])
        .build();
    if continuing {
        row.append(&spinner());
        row.append(
            &gtk::Label::builder()
                .label(say("cut_short.continuing", &[]))
                .css_classes(["dim-label"])
                .build(),
        );
        return row.upcast();
    }
    row.append(
        &gtk::Label::builder()
            .label(say("cut_short.line", &[]))
            .css_classes(["dim-label"])
            .build(),
    );
    let button = gtk::Button::builder()
        .label(say("common.continue", &[]))
        .tooltip_text(say(
            "cut_short.tip",
            &[("message", say("cut_short.message", &[]).into())],
        ))
        .build();
    let actions = Rc::clone(&ctx.actions);
    button.connect_clicked(move |_| actions.continue_turn());
    row.append(&button);
    row.upcast()
}

/// One item drawn.
pub fn item(item: &Item, index: usize, ctx: &Ctx) -> gtk::Widget {
    match item {
        Item::User(turn) => user_turn(turn, ctx, turn.sender.is_some()),
        Item::StartPrompt(turn) => start_prompt(turn, ctx),
        Item::Reply { text, .. } => markdown(&crate::side_panel::signal::linked(text), ctx).upcast(),
        Item::Thinking { text, .. } => {
            let view = markdown(text, ctx);
            view.add_css_class("thinking");
            view.upcast()
        }
        Item::Tool(call) => tool_card(call, ctx),
        Item::ApiError(text) => api_error(text, ctx),
        Item::Note { text, link } => note(text, link.as_ref(), ctx),
        Item::Compact { state, summary } => {
            compact_mark(state, summary.as_ref(), format!("summary:{index}"), ctx)
        }
        Item::LoneSummary(summary) => summary_fold(summary, format!("summary:{index}"), ctx),
        Item::TaskNote(note) => task_note(note, ctx),
        Item::CiEvent { title, text } => {
            let (text, ctx_) = (text.clone(), ctx.clone());
            let e = gtk::Expander::builder()
                .label(title)
                .css_classes(["sysnote"])
                .build();
            let built = Cell::new(false);
            e.connect_expanded_notify(move |e| {
                if e.is_expanded() && !built.replace(true) {
                    e.set_child(Some(&markdown(&text, &ctx_)));
                }
            });
            e.upcast()
        }
        Item::Artifact { url, title } => artifact_line(url, title, None, ctx, true),
        Item::Login(login) => login_card(login, ctx),
        Item::CutShort { continuing } => cut_short(*continuing, ctx),
    }
}

/// One row drawn: an item, a group of calls ("› 5 tool calls, 1 failed"), or folded thoughts.
pub fn row(history: &History, row: &Row, ctx: &Ctx) -> gtk::Widget {
    match row {
        Row::One(i) => item(&history.items[*i], *i, ctx),
        Row::Group(items) => {
            let calls = history.calls(row);
            let (line, running) = model::group_line(&calls);
            let opens = model::group_opens(&calls);
            let key = format!("group:{}", calls.first().map_or("", |c| c.id.as_str()));
            let cards: Vec<ToolCall> = calls.into_iter().cloned().collect();
            let ctx_ = ctx.clone();
            let _ = items;
            fold(&line, key, ctx, opens, running, move || {
                let col = column(4);
                for call in &cards {
                    col.append(&tool_card(call, &ctx_));
                }
                col.upcast()
            })
        }
        Row::Thoughts(items) => {
            let texts: Vec<String> = items
                .iter()
                .filter_map(|i| match &history.items[*i] {
                    Item::Thinking { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect();
            let line = model::thoughts_line(&texts.iter().map(String::as_str).collect::<Vec<_>>());
            let key = format!("thoughts:{}", items[0]);
            let ctx_ = ctx.clone();
            fold(&line, key, ctx, false, false, move || {
                let col = column(6);
                for text in &texts {
                    let v = markdown(text, &ctx_);
                    v.add_css_class("thinking");
                    col.append(&v);
                }
                col.upcast()
            })
        }
    }
}

// ------------------------------------------------------------------------------------------------ the chat

/// How many rows a chunk holds: a long chat is drawn a chunk at a time, only those near the view (P329).
const CHUNK: usize = 40;

/// The chat's transcript drawn into its box: its rows a chunk at a time, chunks far from the view stood in for by
/// placeholders their height (3 screens either side while scrolling, 20 still), drawn again as they come near
/// (windowview.cull_chunks, fill_frame); only what changed redrawn as more comes.
pub struct TranscriptView {
    pub root: gtk::Box,
    scroller: gtk::ScrolledWindow,
    /// What each drawn row was drawn from (its items), to keep what didn't change.
    shown: RefCell<Vec<(Row, Vec<Item>)>>,
    /// The chunks' boxes, and whether each is drawn (else a placeholder its last height).
    chunks: RefCell<Vec<Chunk>>,
    still: Cell<Option<glib::SourceId>>,
    moving: Cell<bool>,
    /// Following the chat's end (the window's: kept there as what's drawn grows).
    stick: Rc<Cell<bool>>,
    /// The row at the view's top, where it was, the chat's width then, and how far into it the top was (a fraction,
    /// or pixels for a row taller than the view): windowview.note_view_anchor.
    anchor: RefCell<Option<(gtk::Widget, f32, i32, Into)>>,
    /// When it was last scrolled by hand: a reflow meanwhile isn't held (they're scrolling).
    read_at: Cell<Option<std::time::Instant>>,
    /// Blank room left under the last row after a toggle closed near the end (set_slack): its least height.
    slack: Cell<Option<i32>>,
    holding: Cell<bool>,
    /// What older chunks not built yet are built from (a long chat opened: its newest drawn first, the rest a chunk
    /// a frame from the bottom up, a spinner atop what's still to come: windowview.load_history, earlier_spin_at).
    pending: RefCell<Option<(History, Ctx)>>,
    /// A selection across its text (chatfind.ChatSelection).
    selection: Rc<crate::chat_select::ChatSelection>,
}

/// How many of a chat's last chunks are drawn at once as it opens; the rest come a frame at a time.
const FIRST_CHUNKS: usize = 2;
/// A chunk not built yet stands in at this height a row (it's drawn into from its bottom up).
const ROW_GUESS: i32 = 60;
/// Between the spinner and the top of the part in view of a chunk not built yet (SPIN_PAD).
const SPIN_PAD: i32 = 16;

#[derive(Clone, Copy)]
enum Into {
    Fraction(f32),
    Pixels(f32),
}

struct Chunk {
    slot: gtk::Box,
    drawn: bool,
    height: i32,
    widgets: Vec<gtk::Widget>,
    /// Not built yet: its first row's index, and the spinner standing in its place.
    todo: Option<(usize, gtk::Spinner)>,
}

impl TranscriptView {
    pub fn new(root: gtk::Box, scroller: gtk::ScrolledWindow, stick: Rc<Cell<bool>>) -> Rc<Self> {
        let view = Rc::new(Self {
            root: root.clone(),
            scroller: scroller.clone(),
            shown: RefCell::default(),
            chunks: RefCell::default(),
            still: Cell::new(None),
            moving: Cell::new(false),
            stick,
            anchor: RefCell::default(),
            read_at: Cell::new(None),
            slack: Cell::new(None),
            holding: Cell::new(false),
            pending: RefCell::default(),
            selection: crate::chat_select::ChatSelection::new(root.upcast_ref(), &scroller),
        });
        // (after each frame's layout: the view held to the row at its top, then that row noted again)
        let weak = Rc::downgrade(&view);
        root.add_tick_callback(move |_, _| {
            let Some(view) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            view.build_one();
            view.place_spin();
            view.hold_anchor();
            view.note_anchor();
            glib::ControlFlow::Continue
        });
        let weak = Rc::downgrade(&view);
        scroller.vadjustment().connect_value_changed(move |_| {
            if let Some(view) = weak.upgrade() {
                if !view.holding.get() {
                    view.read_at.set(Some(std::time::Instant::now()));
                    view.trim_slack();
                }
                view.moving.set(true);
                view.cull();
                if let Some(id) = view.still.take() {
                    id.remove();
                }
                let weak = Rc::downgrade(&view);
                view.still.set(Some(glib::timeout_add_local_once(
                    std::time::Duration::from_millis(400),
                    move || {
                        if let Some(view) = weak.upgrade() {
                            view.still.set(None);
                            view.moving.set(false);
                            view.cull();
                        }
                    },
                )));
            }
        });
        view
    }

    /// The history drawn: rows that didn't change kept, the rest drawn again. reset: all of it again.
    /// The drawn row holding the tool call id, if it's drawn (the Git page's "show the command").
    pub fn tool_row(&self, id: &str) -> Option<gtk::Widget> {
        let at = self.shown.borrow().iter().position(|(_, items)| {
            items.iter().any(|i| matches!(i, Item::Tool(t) if t.id == id))
        })?;
        let chunks = self.chunks.borrow();
        chunks.get(at / CHUNK)?.widgets.get(at % CHUNK).cloned()
    }

    pub fn show(&self, history: &History, ctx: &Ctx, reset: bool) {
        // (another chat: nothing selected; more of this one: its labels read again for what's selected next)
        if reset {
            self.selection.clear();
        } else {
            self.selection.forget_labels();
        }
        let rows = history.rows();
        let now: Vec<(Row, Vec<Item>)> = rows
            .iter()
            .map(|r| {
                (
                    r.clone(),
                    r.items()
                        .iter()
                        .map(|i| history.items[*i].clone())
                        .collect(),
                )
            })
            .collect();
        let mut shown = self.shown.borrow_mut();
        let keep = if reset {
            0
        } else {
            shown.iter().zip(&now).take_while(|(a, b)| a == b).count()
        };
        if keep == shown.len() && keep == now.len() {
            return;
        }
        self.trim_slack();
        let mut chunks = self.chunks.borrow_mut();
        // (rows from keep on dropped: their chunks' widgets taken out)
        let first_chunk = keep / CHUNK;
        for chunk in chunks.drain(first_chunk..) {
            self.root.remove(&chunk.slot);
        }
        // (the chunk keep falls in drawn again from its start; of a long chat opened, only its last few at once)
        let start = first_chunk * CHUNK;
        let parts: Vec<_> = rows[start..].chunks(CHUNK).collect();
        let later = if first_chunk == 0 {
            parts.len().saturating_sub(FIRST_CHUNKS)
        } else {
            0
        };
        for (n, part) in parts.iter().enumerate() {
            let slot = column(10);
            let mut widgets = Vec::new();
            let mut todo = None;
            if n < later {
                let spin = gtk::Spinner::builder()
                    .spinning(true)
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Start)
                    .margin_top(SPIN_PAD)
                    .width_request(16)
                    .height_request(16)
                    .build();
                slot.append(&spin);
                slot.set_height_request(part.len() as i32 * ROW_GUESS);
                todo = Some((start + n * CHUNK, spin));
            } else {
                for r in *part {
                    let w = row(history, r, ctx);
                    slot.append(&w);
                    widgets.push(w);
                }
            }
            self.root.append(&slot);
            chunks.push(Chunk {
                slot,
                drawn: todo.is_none(),
                height: 0,
                widgets,
                todo,
            });
        }
        let waiting = chunks.iter().any(|c| c.todo.is_some());
        self.pending
            .replace(waiting.then(|| (history.clone(), ctx.clone())));
        *shown = now;
        drop(chunks);
        drop(shown);
        glib::idle_add_local_once({
            let root = self.root.clone();
            move || root.queue_allocate()
        });
    }

    /// The lowest chunk not built yet built (a frame's worth: one), its stand-in's spinner gone.
    fn build_one(&self) {
        let pending = self.pending.borrow();
        let Some((history, ctx)) = pending.as_ref() else {
            return;
        };
        let rows = history.rows();
        let mut chunks = self.chunks.borrow_mut();
        let Some(chunk) = chunks.iter_mut().rev().find(|c| c.todo.is_some()) else {
            drop(chunks);
            drop(pending);
            self.pending.replace(None);
            return;
        };
        let (first, spin) = chunk.todo.take().unwrap();
        chunk.slot.remove(&spin);
        chunk.slot.set_height_request(-1);
        for r in rows.iter().skip(first).take(CHUNK) {
            let w = row(history, r, ctx);
            chunk.slot.append(&w);
            chunk.widgets.push(w);
        }
        chunk.drawn = true;
    }

    /// The spinner of what's still to come shown at the top of the part of it in view, the rest hidden.
    fn place_spin(&self) {
        let Some((top, _)) = self.view_top() else {
            return;
        };
        let mut placed = false;
        for chunk in self.chunks.borrow().iter() {
            let Some((_, spin)) = &chunk.todo else {
                continue;
            };
            let Some(b) = chunk.slot.compute_bounds(&self.root) else {
                continue;
            };
            let into = (top - b.y()).max(0.0) as i32;
            let shown = !placed && (into as f32) < b.height() - (SPIN_PAD + 16) as f32;
            placed |= shown;
            spin.set_visible(shown);
            if shown && spin.margin_top() != into + SPIN_PAD {
                spin.set_margin_top(into + SPIN_PAD);
            }
        }
    }

    /// The view's top, in the chat box's coordinates, and the page's height.
    fn view_top(&self) -> Option<(f32, f32)> {
        let p = self
            .root
            .compute_point(&self.scroller, &gtk::graphene::Point::zero())?;
        Some((-p.y(), self.scroller.height() as f32))
    }

    fn rows_drawn(&self) -> Vec<gtk::Widget> {
        self.chunks
            .borrow()
            .iter()
            .filter(|c| c.drawn)
            .flat_map(|c| c.widgets.clone())
            .collect()
    }

    fn note_anchor(&self) {
        if self.stick.get() || self.root.width() <= 0 {
            self.anchor.replace(None);
            return;
        }
        let Some((top, page)) = self.view_top() else {
            return;
        };
        let found = self.rows_drawn().into_iter().find_map(|w| {
            let b = w.compute_bounds(&self.root)?;
            (b.y() + b.height() > top + 1.0).then_some((w, b))
        });
        self.anchor.replace(found.map(|(w, b)| {
            let into = if b.height() > page && page > 0.0 {
                Into::Pixels(top - b.y())
            } else {
                Into::Fraction(if b.height() > 0.0 {
                    (top - b.y()) / b.height()
                } else {
                    0.0
                })
            };
            (w, b.y(), self.root.width(), into)
        }));
    }

    /// The view moved by as much as the row noted at its top has: reflowed to a new width, as far into it as it was
    /// (#559); else by how much it moved (what's above grew or shrank).
    fn hold_anchor(&self) {
        let Some((row, y, width, into)) = self.anchor.borrow().clone() else {
            return;
        };
        if self.stick.get() || !row.is_ancestor(&self.root) {
            return;
        }
        let Some(b) = row.compute_bounds(&self.root) else {
            return;
        };
        let Some((top, _)) = self.view_top() else {
            return;
        };
        let adj = self.scroller.vadjustment();
        let now = self.root.width();
        let shift = if width != now {
            if self
                .read_at
                .get()
                .is_some_and(|t| t.elapsed().as_secs_f32() < 0.5)
            {
                return;
            }
            let want = b.y()
                + match into {
                    Into::Fraction(f) => f * b.height(),
                    Into::Pixels(px) => px.min(b.height()),
                };
            want - top
        } else {
            b.y() - y
        };
        if shift.abs() >= 0.5 {
            self.holding.set(true);
            adj.set_value(adj.value() + shift as f64);
            self.holding.set(false);
        }
    }

    /// A toggle clicked (a card's, a group's arrow): it stays where it is on screen and what it opens pushes what's
    /// below down, closing pulls it up (windowview.hold_toggle). The end isn't followed from then on; closed with less
    /// below the view than it closes, blank room's left under the last row instead of the view jumping (set_slack),
    /// trimmed as it's scrolled or more comes.
    pub fn hold_toggle(&self, revealer: &gtk::Revealer, opening: bool) {
        self.stick.set(false);
        let adj = self.scroller.vadjustment();
        let below = adj.upper() - adj.value() - adj.page_size();
        if !opening && revealer.height() as f64 > below + 0.5 {
            let least = (self.root.height() as f64 - below).ceil() as i32;
            self.slack.set(Some(least));
            self.root.set_size_request(-1, least);
        }
    }

    fn trim_slack(&self) {
        if self.slack.take().is_some() {
            self.root.set_size_request(-1, -1);
        }
    }

    /// Chunks far from the view stood in for by their height; near ones drawn back (a jump into an undrawn part
    /// draws it).
    fn cull(&self) {
        let adj = self.scroller.vadjustment();
        let page = adj.page_size().max(1.0);
        let reach = if self.moving.get() { 3.0 } else { 20.0 } * page;
        let (top, bottom) = (adj.value() - reach, adj.value() + page + reach);
        let mut chunks = self.chunks.borrow_mut();
        for chunk in chunks.iter_mut().filter(|c| c.todo.is_none()) {
            let Some(bounds) = chunk.slot.compute_bounds(&self.root) else {
                continue;
            };
            let (y0, y1) = (bounds.y() as f64, (bounds.y() + bounds.height()) as f64);
            let near = y1 >= top && y0 <= bottom;
            if near && !chunk.drawn {
                chunk.slot.set_height_request(-1);
                for w in &chunk.widgets {
                    chunk.slot.append(w);
                }
                chunk.drawn = true;
            } else if !near && chunk.drawn && chunk.slot.height() > 0 {
                chunk.height = chunk.slot.height();
                chunk.slot.set_height_request(chunk.height);
                while let Some(child) = chunk.slot.first_child() {
                    chunk.slot.remove(&child);
                }
                chunk.drawn = false;
            }
        }
    }
}
