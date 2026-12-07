//! A list page whose rows open into a page of their own (panels.ExpandStack): the row clicked goes up to be the
//! page's header, the rows above it pushed up off the page and those below down off it, the page's square (its darker
//! inside) growing under it; back reverses it. What moves is a picture of the page as it was, so nothing in it is lit
//! by the pointer on the way (BaudeInternal#212).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

const MS: u32 = 260;

struct Inner {
    overlay: gtk::Overlay,
    stack: gtk::Stack,
    layer: gtk::Fixed,
    list: gtk::Widget,
    detail: gtk::Widget,
    /// The name of the row the page was opened from (to close back into).
    origin: RefCell<Option<String>>,
    /// Its rectangle as it was clicked (opening).
    row_rect: Cell<Option<gtk::graphene::Rect>>,
    list_image: RefCell<Option<gtk::gdk::Paintable>>,
    anim: RefCell<Option<adw::TimedAnimation>>,
}

#[derive(Clone)]
pub struct Expand(Rc<Inner>);

impl Expand {
    pub fn new(list: &impl IsA<gtk::Widget>, detail: &impl IsA<gtk::Widget>) -> Self {
        let stack = gtk::Stack::builder()
            .hexpand(true)
            .vexpand(true)
            .hhomogeneous(false)
            .build();
        stack.add_named(list, Some("list"));
        stack.add_named(detail, Some("detail"));
        let overlay = gtk::Overlay::builder()
            .child(&stack)
            .overflow(gtk::Overflow::Hidden)
            .build();
        let layer = gtk::Fixed::builder()
            .can_target(false)
            .visible(false)
            .build();
        overlay.add_overlay(&layer);
        overlay.set_clip_overlay(&layer, true);
        Self(Rc::new(Inner {
            overlay,
            stack,
            layer,
            list: list.clone().upcast(),
            detail: detail.clone().upcast(),
            origin: RefCell::default(),
            row_rect: Cell::default(),
            list_image: RefCell::default(),
            anim: RefCell::default(),
        }))
    }

    pub fn root(&self) -> gtk::Widget {
        self.0.overlay.clone().upcast()
    }

    pub fn showing_page(&self) -> bool {
        self.0.stack.visible_child_name().as_deref() == Some("detail")
    }

    /// The page's about to be opened from row (clicked): where it is, and the list as it looks, kept for the move.
    pub fn from_row(&self, row: &gtk::Widget) {
        let me = &self.0;
        *me.origin.borrow_mut() = Some(row.widget_name().to_string());
        me.row_rect.set(row.compute_bounds(&me.overlay));
        *me.list_image.borrow_mut() =
            Some(gtk::WidgetPaintable::new(Some(&me.list)).current_image());
    }

    /// The row named name is the one the page is of (opened by the scenes, or from another part of the window: no
    /// move).
    pub fn set_origin(&self, name: &str) {
        *self.0.origin.borrow_mut() = Some(name.to_owned());
    }

    /// The page shown: opening out of its row if it was clicked just now, else at once. square: the page's darker
    /// inside, which grows out from under the row.
    pub fn show_page(&self, square: &impl IsA<gtk::Widget>) {
        let me = &self.0;
        if self.showing_page() {
            return;
        }
        let (Some(rect), Some(image)) = (me.row_rect.take(), me.list_image.borrow_mut().take())
        else {
            me.stack.set_visible_child_name("detail");
            return;
        };
        me.stack.set_opacity(0.);
        me.stack.set_visible_child_name("detail");
        let this = self.clone();
        let square = square.clone().upcast::<gtk::Widget>();
        me.overlay.add_tick_callback(move |_, _| {
            this.run(true, image.clone(), rect, &square);
            gtk::glib::ControlFlow::Break
        });
    }

    /// The list shown: the page closing back into its row (animate), if that's in sight.
    pub fn show_list(&self, animate: bool) {
        let me = &self.0;
        if !self.showing_page() {
            return;
        }
        let origin = me.origin.borrow_mut().take();
        let square = me.detail.last_child();
        if !animate || origin.is_none() || !me.overlay.is_mapped() || square.is_none() {
            me.stack.set_visible_child_name("list");
            return;
        }
        let detail_image = gtk::WidgetPaintable::new(Some(&me.detail)).current_image();
        let square_rect = square.as_ref().and_then(|s| s.compute_bounds(&me.overlay));
        me.stack.set_opacity(0.);
        me.stack.set_visible_child_name("list");
        let this = self.clone();
        me.overlay.add_tick_callback(move |_, _| {
            let me = &this.0;
            let row = find_named(&me.list, origin.as_deref().unwrap_or(""));
            let rect = row.and_then(|r| r.compute_bounds(&me.overlay));
            match (rect, square_rect) {
                (Some(rect), Some(square_rect)) => {
                    let image = gtk::WidgetPaintable::new(Some(&me.list)).current_image();
                    this.animate(false, image, detail_image.clone(), rect, square_rect);
                }
                _ => me.stack.set_opacity(1.),
            }
            gtk::glib::ControlFlow::Break
        });
    }

    fn run(
        &self,
        opening: bool,
        list_image: gtk::gdk::Paintable,
        rect: gtk::graphene::Rect,
        square: &gtk::Widget,
    ) {
        let me = &self.0;
        let Some(square_rect) = square.compute_bounds(&me.overlay) else {
            me.stack.set_opacity(1.);
            return;
        };
        let detail_image = gtk::WidgetPaintable::new(Some(&me.detail)).current_image();
        self.animate(opening, list_image, detail_image, rect, square_rect);
    }

    /// The move: the list's picture cut into what's above the row, the row, and what's below; the page's header (its
    /// picture over the square) taking the row's place as it goes up; the square growing under it.
    fn animate(
        &self,
        opening: bool,
        list_image: gtk::gdk::Paintable,
        detail_image: gtk::gdk::Paintable,
        row: gtk::graphene::Rect,
        square: gtk::graphene::Rect,
    ) {
        let me = &self.0;
        if let Some(anim) = me.anim.borrow_mut().take() {
            anim.skip();
        }
        let (w, h) = (me.overlay.width() as f32, me.overlay.height() as f32);
        while let Some(child) = me.layer.first_child() {
            me.layer.remove(&child);
        }
        let piece = |image: &gtk::gdk::Paintable, top: f32, height: f32| {
            let clip = gtk::Fixed::builder()
                .overflow(gtk::Overflow::Hidden)
                .width_request(w as i32)
                .height_request(height.max(0.) as i32)
                .build();
            let picture = gtk::Picture::builder()
                .paintable(image)
                .can_shrink(false)
                .content_fit(gtk::ContentFit::Fill)
                .width_request(image.intrinsic_width().max(1))
                .height_request(image.intrinsic_height().max(1))
                .build();
            clip.put(&picture, 0., -top as f64);
            me.layer.put(&clip, 0., top as f64);
            clip
        };
        let header_h = square.y().max(1.);
        let above = piece(&list_image, 0., row.y());
        let below = piece(
            &list_image,
            row.y() + row.height(),
            h - row.y() - row.height(),
        );
        let fill = gtk::Box::builder()
            .css_classes(["baude-inside"])
            .width_request(1)
            .height_request(1)
            .build();
        me.layer
            .put(&fill, row.x() as f64, (row.y() + row.height()) as f64);
        let row_piece = piece(&list_image, row.y(), row.height());
        let header = piece(&detail_image, 0., header_h);
        let body = piece(&detail_image, square.y(), h - square.y());
        me.layer.set_visible(true);
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let layer = me.layer.clone();
        let target = adw::CallbackAnimationTarget::new(move |t| {
            let t = t as f32;
            layer.move_(&above, 0., (-t * (row.y() + row.height())) as f64);
            let below_y = lerp(row.y() + row.height(), h, t);
            layer.move_(&below, 0., below_y as f64);
            let row_y = lerp(row.y(), (header_h - row.height()).max(0.) / 2., t);
            layer.move_(&row_piece, 0., row_y as f64);
            row_piece.set_opacity((1. - t * 1.6).clamp(0., 1.) as f64);
            layer.move_(
                &header,
                0.,
                lerp(row.y() + (row.height() - header_h) / 2., 0., t) as f64,
            );
            header.set_opacity((t * 1.6 - 0.6).clamp(0., 1.) as f64);
            let x = lerp(row.x(), square.x(), t);
            let y = lerp(row.y() + row.height(), square.y(), t);
            let sw = lerp(row.width(), square.width(), t);
            let sh = lerp(0., square.height(), t);
            fill.set_size_request(sw.max(1.) as i32, sh.max(1.) as i32);
            layer.move_(&fill, x as f64, y as f64);
            layer.move_(&body, 0., square.y() as f64);
            body.set_opacity(((t - 0.85) / 0.15).clamp(0., 1.) as f64);
        });
        let anim = adw::TimedAnimation::builder()
            .widget(&me.overlay)
            .value_from(if opening { 0. } else { 1. })
            .value_to(if opening { 1. } else { 0. })
            .duration(MS)
            .easing(adw::Easing::EaseOutCubic)
            .target(&target)
            .build();
        let this = Rc::downgrade(&self.0);
        anim.connect_done(move |_| {
            if let Some(me) = this.upgrade() {
                me.layer.set_visible(false);
                while let Some(child) = me.layer.first_child() {
                    me.layer.remove(&child);
                }
                me.stack.set_opacity(1.);
            }
        });
        *me.anim.borrow_mut() = Some(anim.clone());
        let _ = w;
        anim.play();
    }
}

/// The widget named name under root (a row the page was opened from).
pub fn find_named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    let mut stack = vec![root.clone()];
    while let Some(widget) = stack.pop() {
        if widget.widget_name() == name && widget.is::<gtk::ListBoxRow>() {
            return Some(widget);
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    None
}
