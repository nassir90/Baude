//! Two rows or two columns of tiles. Opposite segments may split independently,
//! but never stagger both axes at once (that would leave a hole at the joint).
use client_core::frame::Cuts;
use gtk4::{self as gtk, gdk, prelude::*};
use std::{cell::Cell, rc::Rc};
pub fn make(panes: [gtk::Widget; 4]) -> gtk::Overlay {
    let gap = crate::widgets::px("gap.inside").max(1);
    let root = gtk::Overlay::builder()
        .hexpand(true)
        .vexpand(true)
        .margin_top(gap)
        .margin_bottom(gap)
        .margin_start(gap)
        .margin_end(gap)
        .css_classes(["frame-grid"])
        .build();
    let cuts = Rc::new(Cell::new(Cuts([0.5; 4])));
    let mut children = panes.to_vec();
    let grips: [gtk::Box; 4] = std::array::from_fn(|i| {
        let grip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        grip.set_cursor_from_name(Some(if i < 2 { "col-resize" } else { "row-resize" }));
        grip.add_css_class("frame-grip");
        children.push(grip.clone().upcast());
        grip
    });
    for child in &children {
        root.add_overlay(child);
        root.set_clip_overlay(child, true);
    }
    for (i, grip) in grips.iter().enumerate() {
        let motion = gtk::EventControllerMotion::new();
        let other = grips[i ^ 1].downgrade();
        let state = cuts.clone();
        let peer = other.clone();
        motion.connect_motion(move |c, _, _| {
            if let Some(peer) = peer.upgrade() {
                if state.get().linked(i)
                    && !c
                        .current_event_state()
                        .contains(gdk::ModifierType::SHIFT_MASK)
                {
                    peer.add_css_class("linked")
                } else {
                    peer.remove_css_class("linked")
                }
            }
        });
        motion.connect_leave(move |_| {
            if let Some(other) = other.upgrade() {
                other.remove_css_class("linked")
            }
        });
        grip.add_controller(motion);
        let drag = gtk::GestureDrag::new();
        let initial = Rc::new(Cell::new((cuts.get(), false, None)));
        let (start, state) = (initial.clone(), cuts.clone());
        drag.connect_drag_begin(move |gesture, _, _| {
            start.set((
                state.get(),
                gesture
                    .current_event_state()
                    .contains(gdk::ModifierType::SHIFT_MASK),
                gesture.current_event().and_then(|e| e.position()),
            ));
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        let (weak, state) = (root.downgrade(), cuts.clone());
        drag.connect_drag_update(move |gesture, dx, dy| {
            let Some(root) = weak.upgrade() else { return };
            let (start, narrow, origin) = initial.get();
            // The handle itself moves. Surface coordinates keep the pointer
            // anchored instead of subtracting the previous allocation twice.
            let (dx, dy) = match (origin, gesture.current_event().and_then(|e| e.position())) {
                (Some((x, y)), Some((a, b))) => (a - x, b - y),
                _ => (dx, dy),
            };
            let (delta, n) = if i < 2 {
                (dx, root.width())
            } else {
                (dy, root.height())
            };
            let next = start.moved(i, delta, n - gap, narrow);
            if state.replace(next) != next {
                root.queue_allocate()
            }
        });
        grip.add_controller(drag);
    }
    let ids = children.iter().map(|w| w.as_ptr()).collect::<Vec<_>>();
    root.connect_get_child_position(move |root, child| {
        let i = ids.iter().position(|&id| id == child.as_ptr())?;
        let [x, y, w, h] = cuts.get().rect(i, root.width(), root.height(), gap);
        Some(gdk::Rectangle::new(x, y, w, h))
    });
    root
}
