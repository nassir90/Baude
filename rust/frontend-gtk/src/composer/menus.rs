//! The header's pickers for the chat (ChatView.make_header, pickers.ModelPicker/Palette, windowdrafts.sync_models,
//! sync_providers, sync_effort_choices, sync_mode): Fast, the provider, the model palette, Effort and Mode. What they
//! list is client-core's model_menus; this draws them and says what was picked.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::{
    copy::say,
    model_menus::{EffortMenu, ModeMenu, ModelMenu, ModelRow, heading_at, search},
};
use gtk::{glib, pango};
use gtk4 as gtk;
use libadwaita::prelude::*;

/// What a picker picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Model(String),
    /// A provider's copy of the chat's model (its value).
    Provider(String),
    Effort(String),
    Mode(String),
    Fast(bool),
}

/// The palette's most height and least width (Palette: 420, 280).
const MOST_HEIGHT: i32 = 420;
const LEAST_WIDTH: i32 = 280;
/// A name cut with … past this many characters (the model row's).
const NAME_CHARS: i32 = 40;

pub struct Menus {
    /// The pickers, right to left as the bar packs them: put at the bar's end.
    pub root: gtk::Box,
    pub fast: gtk::ToggleButton,
    pub provider: gtk::DropDown,
    pub model: gtk::MenuButton,
    model_icon: gtk::Image,
    model_label: gtk::Label,
    popover: gtk::Popover,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    empty: gtk::Label,
    pub effort: gtk::DropDown,
    pub mode: gtk::DropDown,
    menu: RefCell<ModelMenu>,
    efforts: RefCell<EffortMenu>,
    modes: RefCell<ModeMenu>,
    providers: RefCell<Vec<String>>,
    syncing: Cell<bool>,
    on: RefCell<Option<Rc<dyn Fn(Pick)>>>,
}

fn dropdown(tooltip: &str) -> gtk::DropDown {
    let dropdown = gtk::DropDown::builder()
        .tooltip_text(tooltip)
        .valign(gtk::Align::Center)
        .css_classes(["choice"])
        .build();
    dropdown.set_model(Some(&gtk::StringList::new(&[])));
    dropdown
}

impl Menus {
    pub fn new() -> Rc<Self> {
        let model_icon = gtk::Image::builder().pixel_size(16).visible(false).build();
        let model_label = gtk::Label::new(None);
        let face = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        face.append(&model_icon);
        face.append(&model_label);
        let search = gtk::SearchEntry::builder().hexpand(true).build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Browse)
            .css_classes(["model-list"])
            .build();
        let empty = gtk::Label::builder()
            .label(say("model_picker.none", &[]))
            .css_classes(["dim-label"])
            .vexpand(true)
            .valign(gtk::Align::Center)
            .visible(false)
            .margin_top(12)
            .margin_bottom(12)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .max_content_height(MOST_HEIGHT)
            .propagate_natural_height(true)
            .min_content_width(LEAST_WIDTH)
            .build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.append(&search);
        column.append(&scroll);
        column.append(&empty);
        let popover = gtk::Popover::builder()
            .child(&column)
            .css_classes(["model-palette"])
            .build();
        let model = gtk::MenuButton::builder()
            .child(&face)
            .popover(&popover)
            .tooltip_text(say("common.model", &[]))
            .always_show_arrow(true)
            .css_classes(["choice", "model-picker"])
            .build();
        let fast = gtk::ToggleButton::builder()
            .icon_name("baude-fast-symbolic")
            .tooltip_text(say("chat_header.fast_tip", &[]))
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        fast.add_css_class("baude-fast"); // (added: css_classes would drop a toggle's own "toggle")
        let provider = dropdown(&say("chat_header.provider_tip", &[]));
        provider.set_visible(false);
        let effort = dropdown(&say("chat_header.effort_tip", &[]));
        effort.set_sensitive(false);
        let mode = dropdown(&say("chat_header.mode_tip", &[]));
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for widget in [
            fast.upcast_ref::<gtk::Widget>(),
            provider.upcast_ref(),
            model.upcast_ref(),
            effort.upcast_ref(),
            mode.upcast_ref(),
        ] {
            root.append(widget);
        }
        let menus = Rc::new(Self {
            root,
            fast,
            provider,
            model,
            model_icon,
            model_label,
            popover,
            search,
            list,
            empty,
            effort,
            mode,
            menu: Default::default(),
            efforts: Default::default(),
            modes: Default::default(),
            providers: Default::default(),
            syncing: Cell::new(false),
            on: Default::default(),
        });
        menus.connect();
        menus
    }

    /// What's done with a pick.
    pub fn on_pick(&self, on: impl Fn(Pick) + 'static) {
        *self.on.borrow_mut() = Some(Rc::new(on));
    }

    fn picked(&self, pick: Pick) {
        if self.syncing.get() {
            return;
        }
        let on = self.on.borrow().clone();
        if let Some(on) = on {
            on(pick);
        }
    }

    fn connect(self: &Rc<Self>) {
        // (the palette opens empty and focused on its search, the picked model lit: Palette.popup)
        let weak = Rc::downgrade(self);
        self.popover.connect_show(move |_| {
            if let Some(me) = weak.upgrade() {
                me.search.set_text("");
                me.fill("");
                me.search.grab_focus();
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |entry| {
            if let Some(me) = weak.upgrade() {
                me.fill(&entry.text());
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_activate(move |_| {
            if let Some(me) = weak.upgrade()
                && let Some(row) = me.list.selected_row()
            {
                me.list.emit_by_name::<()>("row-activated", &[&row]);
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_stop_search(move |_| {
            if let Some(me) = weak.upgrade() {
                me.popover.popdown();
            }
        });
        // (Up and Down move the lit row from the search box: Palette's keys)
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(me) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let by = match key {
                gtk::gdk::Key::Down => 1,
                gtk::gdk::Key::Up => -1,
                _ => return glib::Propagation::Proceed,
            };
            let at = me.list.selected_row().map_or(-1, |r| r.index());
            let mut next = at + by;
            while let Some(row) = me.list.row_at_index(next) {
                if row.is_selectable() {
                    me.list.select_row(Some(&row));
                    row.grab_focus();
                    me.search.grab_focus();
                    break;
                }
                next += by;
            }
            glib::Propagation::Stop
        });
        self.search.add_controller(keys);
        let weak = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, row| {
            let Some(me) = weak.upgrade() else { return };
            let value = row.widget_name().to_string();
            if value.is_empty() {
                return;
            }
            me.popover.popdown();
            me.picked(Pick::Model(value));
        });
        let weak = Rc::downgrade(self);
        self.effort.connect_selected_notify(move |dropdown| {
            let Some(me) = weak.upgrade() else { return };
            let level = me
                .efforts
                .borrow()
                .levels
                .get(dropdown.selected() as usize)
                .map(|(value, _)| value.clone());
            if let Some(level) = level {
                me.picked(Pick::Effort(level));
            }
        });
        let weak = Rc::downgrade(self);
        self.mode.connect_selected_notify(move |dropdown| {
            let Some(me) = weak.upgrade() else { return };
            let mode = me
                .modes
                .borrow()
                .modes
                .get(dropdown.selected() as usize)
                .map(|(value, _)| (*value).to_owned());
            if let Some(mode) = mode {
                me.picked(Pick::Mode(mode));
            }
        });
        let weak = Rc::downgrade(self);
        self.provider.connect_selected_notify(move |dropdown| {
            let Some(me) = weak.upgrade() else { return };
            let key = me
                .providers
                .borrow()
                .get(dropdown.selected() as usize)
                .cloned();
            let value = key.and_then(|key| me.menu.borrow().alike.get(&key).cloned());
            if let Some(value) = value {
                me.picked(Pick::Provider(value));
            }
        });
        let weak = Rc::downgrade(self);
        self.fast.connect_toggled(move |button| {
            if let Some(me) = weak.upgrade() {
                me.picked(Pick::Fast(button.is_active()));
            }
        });
    }

    /// The palette's rows for a search: family headings over each family's first, a tick on the picked one, lit.
    fn fill(&self, query: &str) {
        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }
        let menu = self.menu.borrow();
        let shown = search(&menu.rows, query);
        self.empty.set_visible(shown.is_empty());
        let mut lit = None;
        for (at, &index) in shown.iter().enumerate() {
            let row = &menu.rows[index];
            if heading_at(&menu.rows, &shown, at) {
                let heading = gtk::Label::builder()
                    .label(&row.family)
                    .xalign(0.0)
                    .css_classes(["caption", "dim-label", "model-family"])
                    .margin_top(if at == 0 { 2 } else { 8 })
                    .margin_start(6)
                    .build();
                let item = gtk::ListBoxRow::builder()
                    .child(&heading)
                    .selectable(false)
                    .activatable(false)
                    .build();
                self.list.append(&item);
            }
            let item = model_row(row, menu.pick.as_deref() == Some(row.value.as_str()));
            self.list.append(&item);
            let first = query.is_empty() && menu.pick.as_deref() == Some(row.value.as_str());
            if lit.is_none() && (first || !query.is_empty()) {
                lit = Some(item);
            }
        }
        if lit.is_none() {
            lit = (0..)
                .map_while(|i| self.list.row_at_index(i))
                .find(|row| row.is_selectable());
        }
        self.list.select_row(lit.as_ref());
    }

    /// The pickers set from the chat as it is (sync_models, sync_providers, sync_effort_choices, sync_mode).
    pub fn update(
        &self,
        menu: ModelMenu,
        efforts: EffortMenu,
        modes: ModeMenu,
        fast: Option<bool>,
    ) {
        self.syncing.set(true);
        let picked = menu.picked().cloned();
        self.model_label
            .set_text(picked.as_ref().map_or("", |row| row.name.as_str()));
        self.model.set_tooltip_text(Some(
            &picked
                .as_ref()
                .map_or_else(|| say("common.model", &[]), |row| row.slug.clone()),
        ));
        let icon = picked.as_ref().and_then(|row| row.icon.clone());
        self.model_icon.set_icon_name(icon.as_deref());
        self.model_icon.set_visible(icon.is_some());
        // (the provider picker: only for a model run on a provider, one row per provider that has it)
        let rows: Vec<(String, String)> = menu
            .providers
            .iter()
            .flat_map(|(host, list)| {
                list.iter().map(move |(key, name)| {
                    (key.clone(), cut_middle(&format!("{host} / {name}"), 24))
                })
            })
            .collect();
        self.provider.set_visible(!rows.is_empty());
        self.provider.set_sensitive(!menu.provider_only());
        self.provider.set_tooltip_text(Some(&menu.provider_tip()));
        let strings = gtk::StringList::new(&[]);
        for (_, name) in &rows {
            strings.append(name);
        }
        self.provider.set_model(Some(&strings));
        self.provider.set_selected(
            menu.provider_pick
                .as_ref()
                .and_then(|pick| rows.iter().position(|(key, _)| key == pick))
                .map_or(gtk::INVALID_LIST_POSITION, |at| at as u32),
        );
        *self.providers.borrow_mut() = rows.into_iter().map(|(key, _)| key).collect();
        *self.menu.borrow_mut() = menu;
        if self.popover.is_visible() {
            self.fill(&self.search.text());
        }
        // Effort: the model's levels, else "Effort" greyed out with why
        let strings = gtk::StringList::new(&[]);
        if efforts.levels.is_empty() {
            strings.append(&efforts.face);
        }
        for (_, words) in &efforts.levels {
            strings.append(words);
        }
        self.effort.set_model(Some(&strings));
        self.effort.set_sensitive(efforts.sensitive);
        self.effort.set_visible(efforts.visible);
        self.effort.set_tooltip_text(Some(&efforts.tooltip));
        self.effort.set_selected(if efforts.levels.is_empty() {
            0
        } else {
            efforts
                .selected
                .as_ref()
                .and_then(|level| efforts.levels.iter().position(|(v, _)| v == level))
                .map_or(gtk::INVALID_LIST_POSITION, |at| at as u32)
        });
        *self.efforts.borrow_mut() = efforts;
        let strings = gtk::StringList::new(&[]);
        for (_, label) in &modes.modes {
            strings.append(label);
        }
        self.mode.set_model(Some(&strings));
        self.mode.set_visible(modes.visible);
        self.mode.set_selected(
            modes
                .selected
                .as_ref()
                .and_then(|mode| modes.modes.iter().position(|(v, _)| v == mode))
                .map_or(gtk::INVALID_LIST_POSITION, |at| at as u32),
        );
        *self.modes.borrow_mut() = modes;
        self.fast.set_visible(fast.is_some());
        self.fast.set_active(fast.unwrap_or(false));
        self.syncing.set(false);
    }
}

/// One model's row (pickers.ModelRow): its family's logo (or the room for one), its name cut past 40 characters with
/// its slug as the tooltip, a tick on the picked one.
fn model_row(row: &ModelRow, picked: bool) -> gtk::ListBoxRow {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    match &row.icon {
        Some(icon) => line.append(&gtk::Image::builder().icon_name(icon).pixel_size(16).build()),
        None => line.append(&gtk::Box::builder().width_request(16).build()),
    }
    let label = gtk::Label::builder()
        .label(&row.name)
        .xalign(0.0)
        .hexpand(true)
        .max_width_chars(NAME_CHARS)
        .ellipsize(pango::EllipsizeMode::End)
        .tooltip_text(&row.slug)
        .build();
    line.append(&label);
    let tick = gtk::Image::from_icon_name("object-select-symbolic");
    tick.set_opacity(if picked { 1.0 } else { 0.0 });
    line.append(&tick);
    let item = gtk::ListBoxRow::builder()
        .child(&line)
        .css_classes(["model-row"])
        .build();
    item.set_widget_name(&row.value);
    item
}

/// Text cut with … in the middle past n characters.
fn cut_middle(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= n {
        return text.to_owned();
    }
    let keep = n.saturating_sub(1);
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}
