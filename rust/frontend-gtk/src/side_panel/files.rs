//! The Files page (codeview.FilesPage, schema/ui/Files.panel.json): the chat's folder as a tree (closed and open folder
//! icons, no expanders; joined tree lines from each open folder to its last row; what git ignores dimmed; the system's
//! thumbnails), or one folder at a time as a gallery (its folders as buttons, then its pictures in justified rows).
//! What's read and laid out is client_core::side_panel::files'.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

use adw::prelude::*;
use client_core::{
    side_panel::files::{self as core, ChatFiles, Copy, Entry, GalleryRow, thumbs},
    state::HostItem,
};
use gtk::{gdk, gio, glib, graphene};
use gtk4 as gtk;
use libadwaita as adw;

use super::PanelPage;
use crate::{app::Shell, widgets::off_main};

/// A thumbnail as a texture.
pub fn texture(thumb: &thumbs::Thumb) -> gdk::Texture {
    gdk::MemoryTexture::new(
        thumb.width as i32,
        thumb.height as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from(&thumb.rgba),
        thumb.width as usize * 4,
    )
    .upcast()
}

/// done(texture) on the main loop, once path's thumbnail at px is made (never, if it can't be).
pub fn thumbnail(path: &str, px: u32, done: impl FnOnce(gdk::Texture) + 'static) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    thumbs::thumbnail(
        path,
        px,
        move |thumb| {
            let _ = tx.send(thumb);
        },
        None,
    );
    glib::spawn_future_local(async move {
        if let Ok(Some(thumb)) = rx.await {
            done(texture(&thumb));
        }
    });
}

fn home() -> Option<String> {
    std::env::var("HOME").ok()
}

struct Inner {
    toasts: adw::ToastOverlay,
    title: gtk::Label,
    where_: gtk::Label,
    up: gtk::Button,
    mode: gtk::ToggleButton,
    modes: gtk::Stack,
    view: gtk::ListView,
    lines: gtk::DrawingArea,
    selection: RefCell<Option<gtk::SingleSelection>>,
    tree: RefCell<Option<gtk::TreeListModel>>,
    grid_scroll: gtk::ScrolledWindow,
    grid: gtk::Box,
    gallery_empty: gtk::Label,
    /// Each path listed: a folder or not.
    dirs: RefCell<HashMap<String, bool>>,
    ignored: RefCell<BTreeSet<String>>,
    root: RefCell<Option<String>>,
    gallery: RefCell<Option<String>>,
    gallery_entries: RefCell<Option<(Vec<Entry>, Vec<(Entry, f32, bool)>)>>,
    laid_out_at: Cell<i32>,
    /// The chat whose state it shows, and each chat's (its root, open folders, picked row, gallery).
    chat: RefCell<Option<HostItem>>,
    chats: RefCell<HashMap<HostItem, ChatFiles>>,
    toggling: Cell<bool>,
    /// The scenes' asks acted on.
    scened: RefCell<BTreeSet<String>>,
}

#[derive(Clone)]
pub struct View(Rc<Inner>);

impl View {
    pub fn new() -> Self {
        let head = gtk::Box::builder()
            .spacing(6)
            .margin_start(10)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(4)
            .build();
        let titles = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        let title = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let where_ = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::Start)
            .selectable(true)
            .css_classes(["dim-label", "caption"])
            .build();
        titles.append(&title);
        titles.append(&where_);
        let up = gtk::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(Copy::up())
            .visible(false)
            .css_classes(["flat"])
            .build();
        head.append(&up);
        head.append(&titles);
        let mode = gtk::ToggleButton::builder()
            .icon_name("view-grid-symbolic")
            .tooltip_text(Copy::show_gallery())
            .css_classes(["flat"])
            .build();
        head.append(&mode);
        let refresh = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text(Copy::read_again())
            .css_classes(["flat"])
            .build();
        let manager = gtk::Button::builder()
            .icon_name("folder-open-symbolic")
            .tooltip_text(Copy::file_manager())
            .css_classes(["flat"])
            .build();
        head.append(&refresh);
        head.append(&manager);
        let factory = gtk::SignalListItemFactory::new();
        let view = gtk::ListView::builder()
            .factory(&factory)
            .single_click_activate(true)
            .css_classes(["navigation-sidebar", "file-tree"])
            .build();
        // (the tree's lines over it, drawn from where its rows are: pickers.TreeListView)
        let lines = gtk::DrawingArea::builder().can_target(false).build();
        let tree_overlay = gtk::Overlay::builder().child(&view).build();
        tree_overlay.add_overlay(&lines);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&tree_overlay)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let grid = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(core::GAP as i32)
            .css_classes(["gallery"])
            .valign(gtk::Align::Start)
            .build();
        let grid_scroll = gtk::ScrolledWindow::builder()
            .child(&grid)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let gallery = gtk::Overlay::builder().child(&grid_scroll).build();
        let gallery_empty = super::widgets::empty(&Copy::empty_folder());
        gallery_empty.set_visible(false);
        gallery_empty.set_valign(gtk::Align::Start);
        gallery_empty.set_can_target(false);
        gallery.add_overlay(&gallery_empty);
        let modes = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .vexpand(true)
            .build();
        modes.add_named(&scroll, Some("tree"));
        modes.add_named(&gallery, Some("gallery"));
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&head);
        page.append(&modes);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&page));
        let inner = Rc::new(Inner {
            toasts,
            title,
            where_,
            up: up.clone(),
            mode: mode.clone(),
            modes,
            view: view.clone(),
            lines: lines.clone(),
            selection: RefCell::default(),
            tree: RefCell::default(),
            grid_scroll: grid_scroll.clone(),
            grid,
            gallery_empty,
            dirs: RefCell::default(),
            ignored: RefCell::default(),
            root: RefCell::default(),
            gallery: RefCell::default(),
            gallery_entries: RefCell::default(),
            laid_out_at: Cell::new(0),
            chat: RefCell::default(),
            chats: RefCell::default(),
            toggling: Cell::new(false),
            scened: RefCell::default(),
        });
        let this = View(inner);
        this.setup_factory(&factory);
        {
            let weak = Rc::downgrade(&this.0);
            lines.set_draw_func(move |area, cr, _w, _h| {
                if let Some(inner) = weak.upgrade() {
                    View(inner).draw_lines(area, cr);
                }
            });
        }
        for adj in [scroll.vadjustment()] {
            let lines = lines.clone();
            adj.connect_value_changed(move |_| lines.queue_draw());
        }
        let weak = Rc::downgrade(&this.0);
        view.connect_activate(move |_, pos| {
            if let Some(inner) = weak.upgrade() {
                View(inner).activate(pos);
            }
        });
        let weak = Rc::downgrade(&this.0);
        mode.connect_toggled(move |b| {
            if let Some(inner) = weak.upgrade()
                && !inner.toggling.get()
            {
                View(inner).show_gallery(b.is_active(), None, true);
            }
        });
        let weak = Rc::downgrade(&this.0);
        up.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                View(inner).gallery_up();
            }
        });
        let weak = Rc::downgrade(&this.0);
        refresh.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                View(inner).read_again();
            }
        });
        let weak = Rc::downgrade(&this.0);
        manager.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                let target = inner
                    .gallery
                    .borrow()
                    .clone()
                    .or_else(|| View(inner.clone()).selected())
                    .or_else(|| inner.root.borrow().clone());
                if let Some(path) = target {
                    core::launch(&path, true);
                }
            }
        });
        let weak = Rc::downgrade(&this.0);
        grid_scroll
            .hadjustment()
            .connect_page_size_notify(move |_| {
                if let Some(inner) = weak.upgrade() {
                    View(inner).relayout_soon();
                }
            });
        this
    }

    fn setup_factory(&self, factory: &gtk::SignalListItemFactory) {
        let weak = Rc::downgrade(&self.0);
        factory.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            // (a folder's open or closed icon says it: no expander)
            let exp = gtk::TreeExpander::builder()
                .indent_for_icon(false)
                .hide_expander(true)
                .build();
            let line = gtk::Box::builder().spacing(6).build();
            let icon = gtk::Image::builder()
                .width_request(core::THUMB as i32)
                .css_classes(["tree-anchor"])
                .build();
            let label = gtk::Label::builder()
                .xalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .hexpand(true)
                .build();
            line.append(&icon);
            line.append(&label);
            exp.set_child(Some(&line));
            exp.set_has_tooltip(true);
            let weak_t = weak.clone();
            exp.connect_query_tooltip(move |exp, _, _, _, tip| {
                weak_t
                    .upgrade()
                    .is_some_and(|inner| View(inner).tooltip(exp, tip))
            });
            let click = gtk::GestureClick::builder().button(3).build();
            let weak_m = weak.clone();
            let exp_m = exp.clone();
            click.connect_pressed(move |_, _, x, y| {
                if let Some(inner) = weak_m.upgrade() {
                    View(inner).menu(&exp_m, x, y);
                }
            });
            exp.add_controller(click);
            item.set_child(Some(&exp));
        });
        let weak = Rc::downgrade(&self.0);
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(inner) = weak.upgrade() else { return };
            let Some(row) = item.item().and_downcast::<gtk::TreeListRow>() else {
                return;
            };
            let Some(exp) = item.child().and_downcast::<gtk::TreeExpander>() else {
                return;
            };
            exp.set_list_row(Some(&row));
            let path = row
                .item()
                .and_downcast::<gtk::StringObject>()
                .map(|s| s.string().to_string())
                .unwrap_or_default();
            exp.set_widget_name(&path);
            let Some(line) = exp.child().and_downcast::<gtk::Box>() else {
                return;
            };
            let icon = line.first_child().and_downcast::<gtk::Image>().unwrap();
            let label = line.last_child().and_downcast::<gtk::Label>().unwrap();
            let is_dir = inner.dirs.borrow().get(&path).copied().unwrap_or(false);
            let name = core::base(&path);
            label.set_label(&name);
            icon.set_pixel_size(-1);
            icon.remove_css_class("file-thumb");
            if is_dir {
                icon.set_icon_name(Some(core::folder_icon(row.is_expanded())));
            } else {
                icon.set_icon_name(Some(core::file_icon(&name)));
                if thumbs::wanted(&path) {
                    let scale = exp.scale_factor().max(1) as u32;
                    let (exp2, want) = (exp.clone(), path.clone());
                    thumbnail(&path, core::THUMB * scale, move |tex| {
                        if exp2.widget_name() == want.as_str()
                            && let Some(line) = exp2.child().and_downcast::<gtk::Box>()
                            && let Some(icon) = line.first_child().and_downcast::<gtk::Image>()
                        {
                            icon.set_paintable(Some(&tex));
                            icon.set_pixel_size(core::THUMB as i32);
                            icon.add_css_class("file-thumb");
                        }
                    });
                }
            }
            exp.set_opacity(if inner.ignored.borrow().contains(&path) {
                0.55
            } else {
                1.
            });
        });
    }

    fn selected(&self) -> Option<String> {
        let sel = self.0.selection.borrow();
        let row = sel
            .as_ref()?
            .selected_item()
            .and_downcast::<gtk::TreeListRow>()?;
        row.item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string())
    }

    /// A folder's entries as the tree's model (each listed folder's kept as one), listed off the main loop and its
    /// rows added as they come; what git ignores marked a moment later, off the main loop too (FileIgnores).
    fn children_model(&self, folder: &str) -> gio::ListStore {
        let store = gio::ListStore::new::<gtk::StringObject>();
        let (weak, filling, folder) = (Rc::downgrade(&self.0), store.clone(), folder.to_owned());
        off_main(
            move || core::children(&folder),
            move |entries| {
                let Some(inner) = weak.upgrade() else { return };
                {
                    let mut dirs = inner.dirs.borrow_mut();
                    for e in &entries {
                        dirs.insert(e.path.clone(), e.is_dir);
                    }
                }
                let objects: Vec<gtk::StringObject> = entries
                    .iter()
                    .map(|e| gtk::StringObject::new(&e.path))
                    .collect();
                filling.extend_from_slice(&objects);
                let paths: Vec<String> = entries.into_iter().map(|e| e.path).collect();
                if paths.is_empty() {
                    return;
                }
                let weak = Rc::downgrade(&inner);
                off_main(
                    move || core::ignored(&paths),
                    move |hits| {
                        if let Some(inner) = weak.upgrade()
                            && !hits.is_empty()
                        {
                            inner.ignored.borrow_mut().extend(hits);
                            View(inner).dim_shown();
                        }
                    },
                );
            },
        );
        store
    }

    /// The rows in sight dimmed as git's ignores say.
    fn dim_shown(&self) {
        let ignored = self.0.ignored.borrow();
        let mut child = self.0.view.first_child();
        while let Some(w) = child {
            if let Some(exp) = w.first_child().and_downcast::<gtk::TreeExpander>() {
                exp.set_opacity(if ignored.contains(exp.widget_name().as_str()) {
                    0.55
                } else {
                    1.
                });
            }
            child = w.next_sibling();
        }
    }

    /// root's tree shown, the folders in open opened again (in the tree's order: a folder's parent's open by then).
    fn set_root(&self, root: &str, open: &[String]) {
        let new = self.0.root.borrow().as_deref() != Some(root);
        *self.0.root.borrow_mut() = Some(root.to_owned());
        self.0.dirs.borrow_mut().insert(root.to_owned(), true);
        let weak = Rc::downgrade(&self.0);
        let top = self.children_model(root);
        let tree = gtk::TreeListModel::new(top, false, false, move |item| {
            let inner = weak.upgrade()?;
            let path = item
                .downcast_ref::<gtk::StringObject>()?
                .string()
                .to_string();
            if !inner.dirs.borrow().get(&path).copied().unwrap_or(false) {
                return None;
            }
            Some(View(inner).children_model(&path).upcast())
        });
        // (a folder's icon open or closed as its row is, and the lines drawn again as rows come and go)
        let lines = self.0.lines.clone();
        tree.connect_items_changed(move |_, _, _, _| lines.queue_draw());
        let selection = gtk::SingleSelection::builder()
            .model(&tree)
            .autoselect(false)
            .can_unselect(true)
            .build();
        self.0.view.set_model(Some(&selection));
        *self.0.selection.borrow_mut() = Some(selection);
        *self.0.tree.borrow_mut() = Some(tree);
        let (title, where_) = core::header(root, home().as_deref());
        if self.0.gallery.borrow().is_none() {
            self.0.title.set_label(&title);
            self.0.where_.set_label(&where_);
        }
        for path in open {
            if let Some(pos) = self.find(path) {
                self.expand(pos, true);
            }
        }
        if new && core::gallery_on() {
            self.show_gallery(true, Some(root.to_owned()), false);
        }
    }

    fn row_at(&self, pos: u32) -> Option<gtk::TreeListRow> {
        self.0.tree.borrow().as_ref()?.row(pos)
    }

    fn find(&self, path: &str) -> Option<u32> {
        let tree = self.0.tree.borrow();
        let tree = tree.as_ref()?;
        (0..tree.n_items()).find(|i| {
            tree.row(*i)
                .and_then(|r| r.item().and_downcast::<gtk::StringObject>())
                .is_some_and(|s| s.string() == path)
        })
    }

    fn expand(&self, pos: u32, open: bool) {
        if let Some(row) = self.row_at(pos) {
            row.set_expanded(open);
            // (its icon: the row's widget bound again shows it open or closed)
            let path = row
                .item()
                .and_downcast::<gtk::StringObject>()
                .map(|s| s.string().to_string())
                .unwrap_or_default();
            let mut child = self.0.view.first_child();
            while let Some(w) = child {
                if let Some(exp) = w.first_child().and_downcast::<gtk::TreeExpander>()
                    && exp.widget_name() == path.as_str()
                    && let Some(line) = exp.child().and_downcast::<gtk::Box>()
                    && let Some(icon) = line.first_child().and_downcast::<gtk::Image>()
                {
                    icon.set_icon_name(Some(core::folder_icon(open)));
                }
                child = w.next_sibling();
            }
            self.0.lines.queue_draw();
        }
    }

    fn open_folders(&self) -> Vec<String> {
        let tree = self.0.tree.borrow();
        let Some(tree) = tree.as_ref() else {
            return Vec::new();
        };
        (0..tree.n_items())
            .filter_map(|i| tree.row(i))
            .filter(|r| r.is_expanded())
            .filter_map(|r| r.item().and_downcast::<gtk::StringObject>())
            .map(|s| s.string().to_string())
            .collect()
    }

    fn activate(&self, pos: u32) {
        let Some(row) = self.row_at(pos) else { return };
        let Some(path) = row
            .item()
            .and_downcast::<gtk::StringObject>()
            .map(|s| s.string().to_string())
        else {
            return;
        };
        if self.0.dirs.borrow().get(&path).copied().unwrap_or(false) {
            self.expand(pos, !row.is_expanded());
        } else {
            open_clicked(&self.0.view, &path);
        }
    }

    /// A row's path, and over it a file's thumbnail large (made when it's first asked for: shown on the next).
    fn tooltip(&self, exp: &gtk::TreeExpander, tip: &gtk::Tooltip) -> bool {
        let path = exp.widget_name().to_string();
        if path.is_empty() {
            return false;
        }
        let text = client_core::desktop::pretty_path(&path, home().as_deref());
        let is_dir = self.0.dirs.borrow().get(&path).copied().unwrap_or(false);
        if is_dir || !thumbs::wanted(&path) {
            tip.set_text(Some(&text));
            return true;
        }
        let px = core::PREVIEW * exp.scale_factor().max(1) as u32;
        let key = format!("{path}\u{1}{px}");
        thread_local! {
            static BIG: RefCell<HashMap<String, gdk::Texture>> = RefCell::default();
        }
        if let Some(tex) = BIG.with(|b| b.borrow().get(&key).cloned()) {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
            let (w, h) = fit(tex.width(), tex.height(), core::PREVIEW as i32);
            column.append(
                &gtk::Picture::builder()
                    .paintable(&tex)
                    .width_request(w)
                    .height_request(h)
                    .can_shrink(false)
                    .content_fit(gtk::ContentFit::Contain)
                    .build(),
            );
            column.append(
                &gtk::Label::builder()
                    .label(&text)
                    .xalign(0.)
                    .ellipsize(gtk::pango::EllipsizeMode::Middle)
                    .max_width_chars(40)
                    .build(),
            );
            tip.set_custom(Some(&column));
            return true;
        }
        let exp2 = exp.clone();
        thumbnail(&path, px, move |tex| {
            BIG.with(|b| {
                let mut b = b.borrow_mut();
                if b.len() > 64 {
                    b.clear();
                }
                b.insert(key, tex);
            });
            exp2.trigger_tooltip_query();
        });
        tip.set_text(Some(&text));
        true
    }

    fn menu(&self, exp: &gtk::TreeExpander, x: f64, y: f64) {
        let path = exp.widget_name().to_string();
        if path.is_empty() {
            return;
        }
        let is_dir = self.0.dirs.borrow().get(&path).copied().unwrap_or(false);
        let pop = gtk::Popover::builder().has_arrow(false).build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let mut items: Vec<(String, Box<dyn Fn()>)> = Vec::new();
        if is_dir {
            let (this, p) = (self.clone(), path.clone());
            items.push((
                Copy::show_gallery(),
                Box::new(move || this.show_gallery(true, Some(p.clone()), true)),
            ));
        }
        let (this, p) = (self.clone(), path.clone());
        items.push((
            Copy::copy_path(),
            Box::new(move || {
                this.0.view.clipboard().set_text(&p);
                this.toast(&Copy::path_copied());
            }),
        ));
        let p = path.clone();
        items.push((
            Copy::file_manager(),
            Box::new(move || core::launch(&p, true)),
        ));
        // (each item a key of its own, shown at its end as a native menu's shortcut, pressed alone to pick it:
        // BaudeInternal#626)
        let keys = client_core::menu_keys::menu_keys(&items.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>());
        let actions: Rc<Vec<(Option<char>, gtk::Button)>> = Rc::new(
            items
                .into_iter()
                .zip(keys)
                .map(|((label, action), key)| {
                    let line = gtk::Box::new(gtk::Orientation::Horizontal, 24);
                    line.append(
                        &gtk::Label::builder()
                            .label(client_core::menu_keys::mnemonic(&label, key))
                            .use_underline(true)
                            .xalign(0.)
                            .hexpand(true)
                            .build(),
                    );
                    if let Some((k, _)) = key {
                        line.append(
                            &gtk::Label::builder()
                                .label(k.to_uppercase().to_string())
                                .css_classes(["dim-label", "accelerator"])
                                .build(),
                        );
                    }
                    let button = gtk::Button::builder().child(&line).css_classes(["flat"]).build();
                    let pop2 = pop.clone();
                    button.connect_clicked(move |_| {
                        pop2.popdown();
                        action();
                    });
                    column.append(&button);
                    (key.map(|(k, _)| k), button)
                })
                .collect(),
        );
        let keyed = gtk::EventControllerKey::new();
        let picks = Rc::clone(&actions);
        keyed.connect_key_pressed(move |_, key, _, mods| {
            if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::META_MASK) {
                return glib::Propagation::Proceed;
            }
            let Some(c) = key.to_unicode().map(|c| c.to_lowercase().next().unwrap_or(c)) else {
                return glib::Propagation::Proceed;
            };
            match picks.iter().find(|(k, _)| *k == Some(c)) {
                Some((_, button)) => {
                    button.emit_clicked();
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        pop.add_controller(keyed);
        pop.set_child(Some(&column));
        pop.set_parent(exp);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }

    pub fn toast(&self, text: &str) {
        self.0
            .toasts
            .add_toast(adw::Toast::builder().title(text).timeout(3).build());
    }

    fn read_again(&self) {
        let Some(root) = self.0.root.borrow().clone() else {
            return;
        };
        if let Some(folder) = self.0.gallery.borrow().clone() {
            self.set_gallery(&folder, true);
            return;
        }
        let picked = self.selected();
        let open = self.open_folders();
        self.0.ignored.borrow_mut().clear();
        self.set_root_again(&root, &open);
        if let Some(p) = picked
            && let Some(pos) = self.find(&p)
            && let Some(sel) = self.0.selection.borrow().as_ref()
        {
            sel.set_selected(pos);
        }
    }

    fn set_root_again(&self, root: &str, open: &[String]) {
        let gallery = self.0.gallery.borrow().clone();
        self.set_root(root, open);
        *self.0.gallery.borrow_mut() = gallery;
    }

    // ---- the gallery

    /// The gallery (of folder, or the tree's root), or the tree again; which one stays (settings' files_gallery).
    fn show_gallery(&self, on: bool, folder: Option<String>, save: bool) {
        if self.0.mode.is_active() != on {
            self.0.toggling.set(true);
            self.0.mode.set_active(on);
            self.0.toggling.set(false);
        }
        if save {
            // Free-form user preferences stored in settings.json.
            core::keep_gallery(on);
        }
        let root = self.0.root.borrow().clone();
        match (on, root) {
            (true, Some(root)) => self.set_gallery(&folder.unwrap_or(root), false),
            (_, root) => {
                *self.0.gallery.borrow_mut() = None;
                self.0.modes.set_visible_child_name("tree");
                self.0.up.set_visible(false);
                self.0.mode.set_tooltip_text(Some(&Copy::show_gallery()));
                self.0.mode.set_icon_name("view-grid-symbolic");
                if let Some(root) = root {
                    let (title, where_) = core::header(&root, home().as_deref());
                    self.0.title.set_label(&title);
                    self.0.where_.set_label(&where_);
                }
            }
        }
        self.keep();
    }

    /// folder's gallery: read (the pictures' shapes off the main loop), then laid out.
    fn set_gallery(&self, folder: &str, keep_place: bool) {
        let Some(root) = self.0.root.borrow().clone() else {
            return;
        };
        *self.0.gallery.borrow_mut() = Some(folder.to_owned());
        self.0.modes.set_visible_child_name("gallery");
        self.0.mode.set_tooltip_text(Some(&Copy::show_tree()));
        self.0.mode.set_icon_name("view-list-symbolic");
        self.0.up.set_visible(true);
        self.0
            .up
            .set_sensitive(folder.trim_end_matches('/') != root.trim_end_matches('/'));
        let (title, where_) = core::header(folder, home().as_deref());
        self.0.title.set_label(&title);
        self.0.where_.set_label(&where_);
        let at = if keep_place {
            self.0.grid_scroll.vadjustment().value()
        } else {
            0.
        };
        let weak = Rc::downgrade(&self.0);
        let (f1, f2) = (folder.to_owned(), folder.to_owned());
        off_main(
            move || core::gallery_entries(&f1),
            move |found| {
                let Some(inner) = weak.upgrade() else { return };
                if inner.gallery.borrow().as_deref() != Some(f2.as_str()) {
                    return;
                }
                *inner.gallery_entries.borrow_mut() = Some(found);
                View(inner).relayout(at);
            },
        );
        self.keep();
    }

    fn gallery_up(&self) {
        let (Some(folder), Some(root)) = (
            self.0.gallery.borrow().clone(),
            self.0.root.borrow().clone(),
        ) else {
            return;
        };
        if folder.trim_end_matches('/') != root.trim_end_matches('/') {
            self.set_gallery(&core::parent(&folder), false);
        }
    }

    fn gallery_width(&self) -> i32 {
        let page = self.0.grid_scroll.hadjustment().page_size() as i32;
        let page = if page > 0 {
            page
        } else {
            self.0.grid_scroll.width()
        };
        (page - 16).max(120)
    }

    fn relayout_soon(&self) {
        if self.0.gallery.borrow().is_none() {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        glib::idle_add_local_once(move || {
            if let Some(inner) = weak.upgrade() {
                let this = View(inner);
                if (this.gallery_width() - this.0.laid_out_at.get()).abs() > 1 {
                    let at = this.0.grid_scroll.vadjustment().value();
                    this.relayout(at);
                }
            }
        });
    }

    fn relayout(&self, at: f64) {
        let entries = self.0.gallery_entries.borrow();
        let Some((folders, files)) = entries.as_ref() else {
            return;
        };
        self.0
            .gallery_empty
            .set_visible(folders.is_empty() && files.is_empty());
        let width = self.gallery_width();
        self.0.laid_out_at.set(width);
        while let Some(c) = self.0.grid.first_child() {
            self.0.grid.remove(&c);
        }
        let scale = self.0.grid.scale_factor().max(1) as f32;
        for row in core::justify(folders, files, width as f32) {
            match row {
                GalleryRow::Folders(folders) => {
                    let flow = gtk::FlowBox::builder()
                        .selection_mode(gtk::SelectionMode::None)
                        .hexpand(true)
                        .row_spacing(core::GAP as u32)
                        .column_spacing(core::GAP as u32)
                        .homogeneous(false)
                        .max_children_per_line(30)
                        .build();
                    for e in folders {
                        let button = gtk::Button::builder()
                            .tooltip_text(&e.name)
                            .css_classes(["gallery-folder"])
                            .build();
                        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                        line.append(&gtk::Image::from_icon_name("folder-symbolic"));
                        line.append(
                            &gtk::Label::builder()
                                .label(&e.name)
                                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                                .max_width_chars(18)
                                .build(),
                        );
                        button.set_child(Some(&line));
                        let this = self.clone();
                        button.connect_clicked(move |_| this.set_gallery(&e.path, false));
                        flow.insert(&button, -1);
                    }
                    self.0.grid.append(&flow);
                }
                GalleryRow::Tiles(tiles) => {
                    let line = gtk::Box::new(gtk::Orientation::Horizontal, core::GAP as i32);
                    for tile in tiles {
                        let (w, h) = (tile.width as i32, tile.height as i32);
                        let button = gtk::Button::builder()
                            .tooltip_text(&tile.entry.name)
                            .width_request(w)
                            .height_request(h)
                            .css_classes(["gallery-tile"])
                            .build();
                        let stack = gtk::Overlay::new();
                        let icon = gtk::Image::builder()
                            .icon_name(core::file_icon(&tile.entry.name))
                            .pixel_size(32)
                            .css_classes(["dim-label"])
                            .build();
                        if tile.thumbnailed {
                            stack.set_child(Some(&icon));
                            let pic = gtk::Picture::builder()
                                .content_fit(gtk::ContentFit::Cover)
                                .can_shrink(true)
                                .width_request(w)
                                .height_request(h)
                                .css_classes(["gallery-tile-pic"])
                                .build();
                            stack.add_overlay(&pic);
                            let px = (tile.width.max(tile.height) * scale) as u32;
                            let icon2 = icon.clone();
                            thumbnail(&tile.entry.path, px, move |tex| {
                                pic.set_paintable(Some(&tex));
                                icon2.set_visible(false);
                            });
                        } else {
                            let column = gtk::Box::builder()
                                .orientation(gtk::Orientation::Vertical)
                                .spacing(4)
                                .valign(gtk::Align::Center)
                                .build();
                            column.append(&icon);
                            column.append(
                                &gtk::Label::builder()
                                    .label(&tile.entry.name)
                                    .ellipsize(gtk::pango::EllipsizeMode::Middle)
                                    .max_width_chars(10)
                                    .css_classes(["caption"])
                                    .build(),
                            );
                            stack.set_child(Some(&column));
                        }
                        button.set_child(Some(&stack));
                        let path = tile.entry.path.clone();
                        let grid = self.0.grid.clone();
                        button.connect_clicked(move |_| open_clicked(&grid, &path));
                        line.append(&button);
                    }
                    self.0.grid.append(&line);
                }
            }
        }
        let adj = self.0.grid_scroll.vadjustment();
        glib::idle_add_local_once(move || adj.set_value(at));
    }

    // ---- the tree's lines (pickers.TreeListView.tree_lines)

    fn draw_lines(&self, area: &gtk::DrawingArea, cr: &gtk::cairo::Context) {
        const LINE_X: f32 = core::THUMB as f32 / 2.;
        let view = &self.0.view;
        let height = view.height() as f32;
        // (the rows in sight, by place: their row, their widget's bounds and their icon's)
        let mut shown: HashMap<u32, (gtk::TreeListRow, graphene::Rect, graphene::Rect)> =
            HashMap::new();
        let mut step = 0f32;
        let mut child = view.first_child();
        while let Some(w) = child {
            child = w.next_sibling();
            let Some(exp) = w.first_child().and_downcast::<gtk::TreeExpander>() else {
                continue;
            };
            let Some(row) = exp.list_row() else { continue };
            let anchor = exp
                .child()
                .and_then(|line| line.first_child())
                .unwrap_or_else(|| exp.clone().upcast());
            let (Some(wb), Some(ab)) = (w.compute_bounds(view), anchor.compute_bounds(view)) else {
                continue;
            };
            if w.is_drawable() && wb.y() < height && wb.y() + wb.height() > 0. {
                if step == 0.
                    && row.depth() > 0
                    && let Some(kb) = exp.child().and_then(|c| c.compute_bounds(&exp))
                {
                    step = kb.x() / row.depth() as f32;
                }
                shown.insert(row.position(), (row, wb, ab));
            }
        }
        if shown.is_empty() {
            return;
        }
        let first = *shown.keys().min().unwrap();
        let last = *shown.keys().max().unwrap();
        let top = shown
            .values()
            .map(|(_, wb, _)| wb.y())
            .fold(f32::MAX, f32::min);
        let bottom = shown
            .values()
            .map(|(_, wb, _)| wb.y() + wb.height())
            .fold(f32::MIN, f32::max);
        let mut parents: HashMap<u32, (gtk::TreeListRow, graphene::Rect, u32)> = HashMap::new();
        for (row, _, ab) in shown.values() {
            let depth = row.depth();
            let mut p = row.parent();
            while let Some(parent) = p {
                if parents.contains_key(&parent.position()) {
                    break;
                }
                p = parent.parent();
                parents.insert(parent.position(), (parent, *ab, depth));
            }
        }
        let color = area.color();
        cr.set_source_rgba(
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
            color.alpha() as f64 * 0.3,
        );
        for (pos, (p, ub, depth)) in &parents {
            let n = p.children().map_or(0, |k| k.n_items());
            let end = if n > 0 {
                p.child_row(n - 1).map_or(-1, |r| r.position() as i64)
            } else {
                -1
            };
            if end < first as i64 || *pos > last {
                continue;
            }
            let (x, y) = if let Some((_, _, pb)) = shown.get(pos) {
                (pb.x() + LINE_X, pb.y() + pb.height() + 1.)
            } else {
                (
                    ub.x() - (depth - p.depth()) as f32 * step + LINE_X,
                    top - 1.,
                )
            };
            let (x, y) = (x.round(), y.round());
            if let Some((_, _, cb)) = shown.get(&(end as u32)) {
                let mid = (cb.y() + cb.height() / 2.).round();
                let to = (cb.x() - 4.).round();
                if mid > y && to > x {
                    cr.rectangle(x as f64, y as f64, 1., (mid - y + 1.) as f64);
                    cr.rectangle((x + 1.) as f64, mid as f64, (to - x - 1.) as f64, 1.);
                }
            } else {
                let mid = (bottom + 1.).round();
                if mid > y {
                    cr.rectangle(x as f64, y as f64, 1., (mid - y + 1.) as f64);
                }
            }
        }
        let _ = cr.fill();
    }

    // ---- per chat

    /// What the page shows kept for the chat it's for.
    /// A folder shown from its top (Record's panel: the chat read's folder, BaudeInternal#674); the same one again
    /// left as it is.
    pub fn show_folder(&self, folder: &str) {
        // (from its repository's top, as Baude's page shows a chat's folder)
        let root = core::root_for_chat(folder);
        if self.0.root.borrow().as_deref() == Some(root.as_str()) {
            return;
        }
        *self.0.gallery.borrow_mut() = None;
        *self.0.root.borrow_mut() = None;
        self.set_root(&root, &[]);
        self.show_gallery(false, None, false);
    }

    /// What it's drawn in, to put in a window that isn't Baude's.
    pub fn widget(&self) -> gtk::Widget {
        self.0.toasts.clone().upcast()
    }

    fn keep(&self) {
        let Some(chat) = self.0.chat.borrow().clone() else {
            return;
        };
        let state = ChatFiles {
            root: self.0.root.borrow().clone(),
            open: self.open_folders(),
            selected: self.selected(),
            gallery: self.0.gallery.borrow().clone(),
        };
        self.0.chats.borrow_mut().insert(chat, state);
    }

    /// The Files page on path (a folder link's, a code tab's Show in Files): the tree opened down to it, select picked.
    pub fn reveal(&self, path: &str, select: Option<&str>) {
        if self.0.gallery.borrow().is_some() {
            self.show_gallery(false, None, false);
        }
        let current = self.0.root.borrow().clone();
        let roots: Vec<&str> = current.as_deref().into_iter().collect();
        let root = core::root_for(path, &roots);
        if current.as_deref() != Some(root.as_str()) {
            self.set_root(&root, &[]);
        }
        let target = select.unwrap_or(path);
        for folder in core::reveal(&root, target) {
            if folder != target || std::path::Path::new(path).is_dir() {
                if let Some(pos) = self.find(&folder) {
                    self.expand(pos, true);
                }
            }
        }
        if let Some(pos) = self.find(target)
            && let Some(sel) = self.0.selection.borrow().as_ref()
        {
            sel.set_selected(pos);
            self.0.view.scroll_to(pos, gtk::ListScrollFlags::NONE, None);
        }
        self.keep();
    }
}

fn fit(w: i32, h: i32, most: i32) -> (i32, i32) {
    let s = (most as f32 / w.max(h).max(1) as f32).min(1.);
    ((w as f32 * s) as i32, (h as f32 * s) as i32)
}

/// A file clicked on the page: a picture large, with its folder's others to go through; anything else in its app
/// (the Code page isn't in this app yet).
pub fn open_file(widget: &impl IsA<gtk::Widget>, path: &str) {
    if core::is_picture(path) {
        let (paths, at) = core::pictures_beside(path);
        lightbox(widget, paths, at);
    } else {
        core::launch(path, false);
    }
}

/// A file clicked on the page: a picture large; anything else in a code tab (views::open_code).
fn open_clicked(widget: &impl IsA<gtk::Widget>, path: &str) {
    if core::is_picture(path) {
        open_file(widget, path);
    } else {
        super::views::open_code(widget, path, None);
    }
}

/// The large view (Lightbox.open_files): one picture as big as the window lets it be, ‹ and › (and the arrow keys) to
/// go through the others, Esc to close.
pub fn lightbox(widget: &impl IsA<gtk::Widget>, paths: Vec<String>, at: usize) {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .can_shrink(true)
        .hexpand(true)
        .vexpand(true)
        .build();
    let name = gtk::Label::builder()
        .css_classes(["dim-label", "caption"])
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .build();
    let at = Rc::new(Cell::new(at));
    let paths = Rc::new(paths);
    let show = {
        let (picture, name, at, paths) = (picture.clone(), name.clone(), at.clone(), paths.clone());
        Rc::new(move |step: i64| {
            let n = paths.len() as i64;
            if n == 0 {
                return;
            }
            let i = ((at.get() as i64 + step).rem_euclid(n)) as usize;
            at.set(i);
            picture.set_filename(Some(&paths[i]));
            name.set_label(&format!("{} · {}/{}", core::base(&paths[i]), i + 1, n));
        })
    };
    show(0);
    let overlay = gtk::Overlay::builder().child(&picture).build();
    for (icon, step, align) in [
        ("go-previous-symbolic", -1i64, gtk::Align::Start),
        ("go-next-symbolic", 1, gtk::Align::End),
    ] {
        let button = gtk::Button::builder()
            .icon_name(icon)
            .halign(align)
            .valign(gtk::Align::Center)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["osd", "circular"])
            .visible(paths.len() > 1)
            .build();
        let show = show.clone();
        button.connect_clicked(move |_| show(step));
        overlay.add_overlay(&button);
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&overlay);
    column.append(&name);
    column.set_margin_bottom(8);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&column));
    let window = widget.root().and_downcast::<gtk::Window>();
    let (w, h) = window.as_ref().map_or((900, 700), |w| {
        (
            (w.width() as f64 * 0.9) as i32,
            (w.height() as f64 * 0.9) as i32,
        )
    });
    let dialog = adw::Dialog::builder()
        .child(&toolbar)
        .content_width(w)
        .content_height(h)
        .build();
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, _| match key {
        gdk::Key::Left => {
            show(-1);
            glib::Propagation::Stop
        }
        gdk::Key::Right => {
            show(1);
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    });
    dialog.add_controller(keys);
    dialog.present(window.as_ref());
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.0.toasts.clone().upcast()
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let item = shell.view.borrow().selected_chat.clone();
        let cwd = shell
            .current_chat()
            .and_then(|c| c.cwd.clone().flatten())
            .unwrap_or_else(|| shell.cwd.borrow().to_string_lossy().into_owned());
        if !shell.changed("files", (&item, &cwd)) && self.0.root.borrow().is_some() {
            return;
        }
        // (the chat before's kept, this one's shown as it was left, or its folder the first time: FilesPage.ensure)
        self.keep();
        *self.0.chat.borrow_mut() = item.clone();
        let kept = item
            .as_ref()
            .and_then(|i| self.0.chats.borrow().get(i).cloned())
            .unwrap_or_default();
        *self.0.gallery.borrow_mut() = None;
        let root = kept
            .root
            .clone()
            .unwrap_or_else(|| core::root_for_chat(&cwd));
        *self.0.root.borrow_mut() = None;
        self.set_root(&root, &kept.open);
        if let Some(p) = &kept.selected
            && let Some(pos) = self.find(p)
            && let Some(sel) = self.0.selection.borrow().as_ref()
        {
            sel.set_selected(pos);
        }
        if let Some(folder) = kept.gallery {
            self.show_gallery(true, Some(folder), false);
        } else if self.0.gallery.borrow().is_none() {
            self.show_gallery(false, None, false);
        }
        // (the scenes' asks: open:PATH opens the tree down to it, gallery shows the gallery, gallery:PATH that one's)
        for ask in &shell.scene {
            if !self.0.scened.borrow_mut().insert(ask.clone()) {
                continue;
            }
            if let Some(path) = ask.strip_prefix("files-open:") {
                let full = core::join(&root, path);
                self.reveal(&full, None);
            } else if ask == "files-gallery" {
                self.show_gallery(true, None, false);
            } else if let Some(path) = ask.strip_prefix("files-gallery:") {
                self.show_gallery(true, Some(core::join(&root, path)), false);
            } else if let Some(path) = ask.strip_prefix("files-tip:") {
                let full = core::join(&root, path);
                if let Some(pos) = self.find(&full)
                    && let Some(sel) = self.0.selection.borrow().as_ref()
                {
                    sel.set_selected(pos);
                }
            }
        }
    }
}
