//! A list to pick from as you type, the focus left in the text (widgets.PickList): the box's / and @ lists. Its rows
//! are RefRows (a logo, a name, a dim line about it, what was typed lit); under them how many there are at the right,
//! dots at the left while more are coming. ↑ ↓ Page Up and Page Down move in it; Enter or Tab, or a click, take the
//! row picked.

use std::{cell::RefCell, rc::Rc};

use client_core::composer::mentions::find_spans;
use gtk::{gdk, glib, graphene, pango, prelude::*};
use gtk4 as gtk;

/// Its width, and the height past which it scrolls (PickList.WIDTH, HEIGHT).
pub const WIDTH: i32 = 520;
pub const HEIGHT: i32 = 360;

/// What a row shows.
pub use client_core::composer::boxed::ListRow as Row;

pub struct PickList {
    pub pop: gtk::Popover,
    list: gtk::ListView,
    model: gtk::StringList,
    selection: gtk::SingleSelection,
    scroll: gtk::ScrolledWindow,
    note: gtk::Label,
    dots: gtk::Label,
    rows: Rc<RefCell<Vec<Row>>>,
    on_pick: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    on_highlight: Rc<RefCell<Option<Box<dyn Fn(Option<(String, String)>)>>>>,
}

type BotPicLookup = Rc<dyn Fn(&str, &str) -> Option<gdk::Texture>>;

thread_local! {
    static BOT_PIC_LOOKUP: RefCell<Option<BotPicLookup>> = const { RefCell::new(None) };
}

/// Register the window's Bot picture lookup so @ list rows show Bot pictures (P841).
pub fn set_bot_picture_lookup(lookup: impl Fn(&str, &str) -> Option<gdk::Texture> + 'static) {
    BOT_PIC_LOOKUP.with(|slot| *slot.borrow_mut() = Some(Rc::new(lookup)));
}

impl PickList {
    /// A list hanging from parent; commands: the / list's (names in bold, as typed, and what each does cut at its end,
    /// SlashCompleter's), else a list of names (cut in the middle).
    pub fn new(parent: &gtk::Widget, commands: bool) -> Self {
        let pop = gtk::Popover::builder()
            .autohide(false)
            .has_arrow(false)
            .position(gtk::PositionType::Top)
            .can_focus(false)
            .css_classes(["ref-pop"])
            // (its left side on the / or @: over)
            .halign(gtk::Align::Start)
            .build();
        // (a clear gap above the input box)
        pop.set_offset(0, -10);
        let model = gtk::StringList::new(&[]);
        let selection = gtk::SingleSelection::builder()
            .model(&model)
            .autoselect(false)
            .can_unselect(true)
            .build();
        let rows: Rc<RefCell<Vec<Row>>> = Rc::default();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let row = ref_row();
            if commands {
                if let Some(name) = row.first_child().and_then(|i| i.next_sibling()) {
                    name.add_css_class("heading");
                }
                if let Some(about) = row.last_child().and_downcast::<gtk::Label>() {
                    about.set_ellipsize(pango::EllipsizeMode::End);
                }
            }
            item.set_child(Some(&row));
        });
        let shown = Rc::clone(&rows);
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let (Some(child), Some(i)) = (
                item.child().and_downcast::<gtk::Box>(),
                item.item()
                    .and_downcast::<gtk::StringObject>()
                    .and_then(|s| s.string().parse::<usize>().ok()),
            ) else {
                return;
            };
            if let Some(row) = shown.borrow().get(i) {
                show_row(&child, row);
            }
        });
        let list = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
            .single_click_activate(true)
            .can_focus(false)
            .css_classes(["ref-list"])
            .build();
        let on_pick: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::default();
        let picked = Rc::clone(&on_pick);
        let chosen = selection.clone();
        list.connect_activate(move |_, i| {
            chosen.set_selected(i);
            if let Some(pick) = picked.borrow().as_ref() {
                pick();
            }
        });
        let scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(HEIGHT)
            .width_request(WIDTH)
            .build();
        let note = gtk::Label::builder()
            .xalign(1.0)
            .hexpand(true)
            .css_classes(["dim-label", "caption"])
            .build();
        let dots = gtk::Label::builder()
            .xalign(0.0)
            .visible(false)
            .css_classes(["dim-label"])
            .build();
        let foot = gtk::Box::builder()
            .spacing(6)
            .margin_start(4)
            .margin_end(4)
            .build();
        foot.append(&dots);
        foot.append(&note);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
        column.append(&scroll);
        column.append(&foot);
        pop.set_child(Some(&column));
        pop.set_parent(parent);
        // (the pointer picks a row only once it's moved over the list: resting where the list came up as you typed, it
        // picked the row that came under it)
        list.set_can_target(false);
        let moves = gtk::EventControllerMotion::new();
        let rest: Rc<RefCell<Option<(f64, f64)>>> = Rc::default();
        let (target, at) = (list.clone(), Rc::clone(&rest));
        moves.connect_motion(move |_, x, y| {
            let mut rest = at.borrow_mut();
            match *rest {
                None => *rest = Some((x, y)),
                Some((rx, ry)) if (x - rx).abs() + (y - ry).abs() > 2.0 => {
                    target.set_can_target(true)
                }
                _ => {}
            }
        });
        pop.add_controller(moves);
        let on_highlight: Rc<RefCell<Option<Box<dyn Fn(Option<(String, String)>)>>>> = Rc::default();
        {
            let hl = Rc::clone(&on_highlight);
            let rows_hl = Rc::clone(&rows);
            let pop_hl = pop.clone();
            selection.connect_selected_notify(move |sel| {
                if !pop_hl.is_visible() {
                    return;
                }
                let chat = (sel.selected() != gtk::INVALID_LIST_POSITION)
                    .then(|| rows_hl.borrow().get(sel.selected() as usize).and_then(|r| r.chat.clone()))
                    .flatten();
                if let Some(cb) = hl.borrow().as_ref() {
                    cb(chat);
                }
            });
        }
        let (target, at, hl_close) = (list.clone(), rest, Rc::clone(&on_highlight));
        pop.connect_closed(move |_| {
            target.set_can_target(false);
            at.borrow_mut().take();
            if let Some(cb) = hl_close.borrow().as_ref() {
                cb(None);
            }
        });
        // (the dots step while more are coming)
        let stepping = dots.downgrade();
        glib::timeout_add_local(std::time::Duration::from_millis(350), move || {
            let Some(dots) = stepping.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if dots.is_visible() {
                let n = (dots.text().chars().filter(|c| *c == '•').count() % 3) + 1;
                dots.set_text(&"•".repeat(n));
            }
            glib::ControlFlow::Continue
        });
        Self {
            pop,
            list,
            model,
            selection,
            scroll,
            note,
            dots,
            rows,
            on_pick,
            on_highlight,
        }
    }

    pub fn connect_pick(&self, pick: impl Fn() + 'static) {
        *self.on_pick.borrow_mut() = Some(Box::new(pick));
    }

    /// Called when the highlighted row changes or the list closes (P841: light picked chat in sidebar).
    pub fn connect_highlight(&self, cb: impl Fn(Option<(String, String)>) + 'static) {
        *self.on_highlight.borrow_mut() = Some(Box::new(cb));
    }

    /// rows shown, at picked (None: none), note under them; coming: more on their way; up, pointing at pointing_to.
    pub fn show(
        &self,
        rows: Vec<Row>,
        at: Option<usize>,
        note: &str,
        coming: bool,
        pointing_to: Option<gdk::Rectangle>,
    ) {
        let n = rows.len();
        *self.rows.borrow_mut() = rows;
        let names: Vec<String> = (0..n).map(|i| i.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.model.splice(0, self.model.n_items(), &names);
        self.list.set_can_target(false);
        // (a few, as tall as they are: a scrollbar's least height is more than two rows')
        self.scroll.set_policy(
            gtk::PolicyType::Never,
            if n as i32 * 48 <= HEIGHT {
                gtk::PolicyType::Never
            } else {
                gtk::PolicyType::Automatic
            },
        );
        match at.filter(|_| n > 0) {
            Some(i) => {
                self.selection.set_selected(i as u32);
                self.list
                    .scroll_to(i as u32, gtk::ListScrollFlags::NONE, None);
            }
            None => self.selection.set_selected(gtk::INVALID_LIST_POSITION),
        }
        self.scroll.set_visible(n > 0);
        self.note.set_text(note);
        self.dots.set_visible(coming);
        if coming && self.dots.text().is_empty() {
            self.dots.set_text("•");
        }
        if let Some(rect) = pointing_to {
            self.pop.set_pointing_to(Some(&rect));
        }
        if !self.pop.is_visible() {
            self.pop.popup();
        }
        let lit = at
            .and_then(|i| self.rows.borrow().get(i).and_then(|r| r.chat.clone()));
        if let Some(cb) = self.on_highlight.borrow().as_ref() {
            cb(lit);
        }
    }

    pub fn hide(&self) {
        if self.pop.is_visible() {
            self.pop.popdown();
        }
    }

    pub fn is_open(&self) -> bool {
        self.pop.is_visible()
    }

    pub fn picked(&self) -> Option<usize> {
        let i = self.selection.selected();
        (i != gtk::INVALID_LIST_POSITION && i < self.model.n_items()).then_some(i as usize)
    }

    /// The pick moved step rows (none picked: the first), kept in sight; it stops at either end.
    pub fn step(&self, step: i32) {
        let n = self.model.n_items();
        if n == 0 {
            return;
        }
        let i = self.selection.selected();
        let i = if i == gtk::INVALID_LIST_POSITION {
            0
        } else {
            (i as i32 + step).clamp(0, n as i32 - 1) as u32
        };
        self.selection.set_selected(i);
        self.list.scroll_to(i, gtk::ListScrollFlags::NONE, None);
    }

    /// Its width capped to the box's (less its margins), else WIDTH.
    pub fn fit(&self, anchor: &impl IsA<gtk::Widget>) {
        let wide = anchor.width() - 10;
        self.scroll
            .set_size_request(if wide > 0 { WIDTH.min(wide) } else { WIDTH }, -1);
    }

    /// Where a list over view points, in card's coordinates (the card it hangs from): its left side at the
    /// character at offset (the / or @ that began it), the card's height (PickList.over).
    pub fn over(
        view: &gtk::TextView,
        offset: usize,
        card: &impl IsA<gtk::Widget>,
    ) -> gdk::Rectangle {
        let buffer = view.buffer();
        let (strong, _) = view.cursor_locations(Some(&buffer.iter_at_offset(offset as i32)));
        let (x, _) =
            view.buffer_to_window_coords(gtk::TextWindowType::Widget, strong.x(), strong.y());
        let at = view
            .compute_point(card, &graphene::Point::new(x as f32, 0.0))
            .map_or(0, |p| p.x().round() as i32);
        gdk::Rectangle::new(at, 0, 1, card.height())
    }
}

/// A row as every list of names shows it (widgets.RefRow): its logo, its name, a dim line about it.
pub(crate) fn ref_row() -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = gtk::Image::builder()
        .pixel_size(16)
        .valign(gtk::Align::Center)
        .build();
    icon.set_widget_name("");
    icon.connect_map(tint);
    // (a picked row's colour isn't an unpicked one's)
    icon.connect_state_flags_changed(|icon, _| tint(icon));
    row.append(&icon);
    row.append(
        &gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::Middle)
            .max_width_chars(36)
            .build(),
    );
    row.append(
        &gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(pango::EllipsizeMode::Middle)
            .css_classes(["dim-label", "caption"])
            .build(),
    );
    row
}

pub(crate) fn show_row(row: &gtk::Box, item: &Row) {
    let Some(icon) = row.first_child().and_downcast::<gtk::Image>() else {
        return;
    };
    let Some(name) = icon.next_sibling().and_downcast::<gtk::Label>() else {
        return;
    };
    let Some(about) = name.next_sibling().and_downcast::<gtk::Label>() else {
        return;
    };
    // (a Bot's picture in place of its icon: P841; else its link logo tinted in text colour)
    let bot_tex = item
        .bot
        .then(|| item.chat.as_ref())
        .flatten()
        .and_then(|(host, id)| {
            BOT_PIC_LOOKUP.with(|slot| slot.borrow().as_ref().and_then(|f| f(host, id)))
        });
    if let Some(tex) = bot_tex {
        icon.set_widget_name("");
        icon.set_paintable(Some(&tex));
    } else {
        icon.set_widget_name(item.icon.as_deref().unwrap_or(""));
        tint(&icon);
    }
    let words: Vec<&str> = item
        .words
        .iter()
        .map(String::as_str)
        .filter(|w| !w.is_empty())
        .collect();
    lit(&name, &item.name, &words, true);
    name.set_tooltip_text((item.name.chars().count() > 36).then_some(item.name.as_str()));
    lit(&about, &item.about, &words, false);
    about.set_tooltip_text(
        item.tip
            .as_deref()
            .or((item.about.chars().count() > 60).then_some(item.about.as_str())),
    );
    row.set_opacity(if item.faint { 0.6 } else { 1.0 });
}

/// A label showing text with what was typed in it lit, as Find lights it: black on yellow (widgets.find_label).
fn lit(label: &gtk::Label, text: &str, words: &[&str], letters: bool) {
    label.set_label(text);
    if words.is_empty() {
        label.set_attributes(None);
        return;
    }
    let attrs = pango::AttrList::new();
    for (i, j) in find_spans(text, words, letters) {
        let (b0, b1) = (
            client_core::composer::text::byte_at(text, i) as u32,
            client_core::composer::text::byte_at(text, j) as u32,
        );
        let mut bg = pango::AttrColor::new_background(0xF6 * 257, 0xD3 * 257, 0x2D * 257);
        bg.set_start_index(b0);
        bg.set_end_index(b1);
        attrs.insert(bg);
        let mut fg = pango::AttrColor::new_foreground(0, 0, 0);
        fg.set_start_index(b0);
        fg.set_end_index(b1);
        attrs.insert(fg);
    }
    label.set_attributes(Some(&attrs));
}

/// A link's logo as a themed icon (baude-link-<name>-symbolic), drawn in the text's colour as Python draws it: the
/// links' SVGs copied once under that name into a folder the icon theme searches.
/// A row's logo (its key the image's name) in its text's colour.
fn tint(icon: &gtk::Image) {
    let key = icon.widget_name();
    if key.is_empty() {
        icon.set_icon_name(None);
        return;
    }
    match link_logo(&key, &icon.color()) {
        Some(logo) => icon.set_paintable(Some(&logo)),
        None => icon.set_icon_name(Some(&key)),
    }
}

fn link_logo(key: &str, color: &gdk::RGBA) -> Option<gdk::Texture> {
    thread_local! {
        static LOGOS: RefCell<std::collections::HashMap<(String, String), gdk::Texture>> = RefCell::default();
    }
    let hex = format!(
        "#{:02x}{:02x}{:02x}",
        (color.red() * 255.0).round() as u8,
        (color.green() * 255.0).round() as u8,
        (color.blue() * 255.0).round() as u8
    );
    let cached = LOGOS.with(|l| l.borrow().get(&(key.to_owned(), hex.clone())).cloned());
    if cached.is_some() {
        return cached;
    }
    let svg = std::fs::read_to_string(
        crate::app::icons_folder()
            .join("links")
            .join(format!("{key}.svg")),
    )
    .ok()?;
    // (drawn at twice its size, sharp on a HiDPI screen, shown at 16px)
    let svg = svg
        .replace("currentColor", &hex)
        .replacen("width=\"16\" height=\"16\"", "width=\"32\" height=\"32\"", 1);
    let logo = gdk::Texture::from_bytes(&glib::Bytes::from_owned(svg.into_bytes())).ok()?;
    LOGOS.with(|l| {
        l.borrow_mut()
            .insert((key.to_owned(), hex), logo.clone())
    });
    Some(logo)
}
