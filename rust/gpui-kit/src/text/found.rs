//! Find's marks: a message drawn through [`found_in`] has every occurrence of the words looked for shaded in its text
//! views, the current one stronger. Only what's drawn through it is: another conversation in the window, or its lists
//! and boxes, isn't. Where the current one was painted is kept, for whatever scrolls the conversation to bring it into
//! view.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels,
    ScrollHandle, SharedString, Window,
};

use super::inline::{Inline, InlineState};

/// What's looked for, and the tints of its matches and of the current one.
#[derive(Clone)]
pub struct FindMarks {
    pub words: SharedString,
    pub found: Hsla,
    pub current: Hsla,
}

/// Where the current match was last painted, and the box in its message it's in that scrolls by itself (a code block's).
#[derive(Clone, Debug)]
pub struct FoundAt {
    pub bounds: Bounds<Pixels>,
    pub inside: Option<ScrollHandle>,
}

/// The current match's place, shared with who asked for it (None: not painted since it was last cleared).
pub type FoundSpot = Rc<RefCell<Option<FoundAt>>>;

struct Marking {
    marks: FindMarks,
    /// Which of the matches painted under this is the current one, if one is; and how many have been painted.
    nth: Option<usize>,
    painted: Cell<usize>,
    spot: FoundSpot,
}

thread_local! {
    static MARKING: RefCell<Option<Rc<Marking>>> = const { RefCell::new(None) };
    /// The scrolling box being painted, if one is.
    static INSIDE: RefCell<Option<ScrollHandle>> = const { RefCell::new(None) };
}

/// child, with marks' words shaded in it: its nth match (counted as they're painted) the current one, its place left
/// in spot.
pub fn found_in(marks: FindMarks, nth: Option<usize>, spot: FoundSpot, child: AnyElement) -> FoundIn {
    FoundIn { marking: Rc::new(Marking { marks, nth, painted: Cell::new(0), spot }), child, placed: None }
}

pub struct FoundIn {
    marking: Rc<Marking>,
    child: AnyElement,
    placed: Option<Box<dyn Fn(Bounds<Pixels>)>>,
}

impl FoundIn {
    /// Told where it is as it's laid out.
    pub fn placed(mut self, told: impl Fn(Bounds<Pixels>) + 'static) -> Self {
        self.placed = Some(Box::new(told));
        self
    }
}

/// Text drawn as any is, its words shaded where they're looked for (a note between messages: no view of its own).
pub fn findable(id: impl Into<ElementId>, text: impl Into<SharedString>) -> AnyElement {
    let mut state = InlineState::default();
    state.set_text(text.into());
    Inline::new(id, Arc::new(Mutex::new(state)), Vec::new(), Vec::new()).into_any_element()
}

/// What's looked for in what's being painted; None: nothing.
pub(super) fn words() -> Option<SharedString> {
    MARKING.with_borrow(|m| m.as_ref().map(|m| m.marks.words.clone()))
}

/// A match painted at bounds: its tint.
pub(super) fn paint_match(bounds: Bounds<Pixels>) -> Hsla {
    let Some(m) = MARKING.with_borrow(Clone::clone) else { return gpui::transparent_black() };
    let n = m.painted.replace(m.painted.get() + 1);
    if m.nth != Some(n) {
        return m.marks.found;
    }
    *m.spot.borrow_mut() = Some(FoundAt { bounds, inside: INSIDE.with_borrow(Clone::clone) });
    m.marks.current
}

/// child, in a box that scrolls by itself: a match in it is brought into view there too.
pub(super) fn scrolling_box(handle: ScrollHandle, child: impl IntoElement) -> ScrollingBox {
    ScrollingBox { handle, child: child.into_any_element() }
}

pub(super) struct ScrollingBox {
    handle: ScrollHandle,
    child: AnyElement,
}

macro_rules! draws_child {
    ($name:ty, |$this:ident, $window:ident, $cx:ident| $paint:block, |$laid:ident, $bounds:ident| $placed:expr) => {
        impl IntoElement for $name {
            type Element = Self;
            fn into_element(self) -> Self {
                self
            }
        }

        impl Element for $name {
            type RequestLayoutState = ();
            type PrepaintState = ();

            fn id(&self) -> Option<ElementId> {
                None
            }

            fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
                None
            }

            fn request_layout(
                &mut self,
                _: Option<&GlobalElementId>,
                _: Option<&InspectorElementId>,
                window: &mut Window,
                cx: &mut App,
            ) -> (LayoutId, ()) {
                (self.child.request_layout(window, cx), ())
            }

            fn prepaint(
                &mut self,
                _: Option<&GlobalElementId>,
                _: Option<&InspectorElementId>,
                $bounds: Bounds<Pixels>,
                _: &mut (),
                window: &mut Window,
                cx: &mut App,
            ) {
                let $laid = &*self;
                $placed;
                self.child.prepaint(window, cx);
            }

            fn paint(
                &mut self,
                _: Option<&GlobalElementId>,
                _: Option<&InspectorElementId>,
                _: Bounds<Pixels>,
                _: &mut (),
                _: &mut (),
                $window: &mut Window,
                $cx: &mut App,
            ) {
                let $this = self;
                $paint
            }
        }
    };
}

draws_child!(FoundIn, |this, window, cx| {
    let before = MARKING.replace(Some(Rc::clone(&this.marking)));
    this.child.paint(window, cx);
    MARKING.set(before);
}, |this, bounds| if let Some(told) = &this.placed { told(bounds) });

draws_child!(ScrollingBox, |this, window, cx| {
    let before = INSIDE.replace(Some(this.handle.clone()));
    this.child.paint(window, cx);
    INSIDE.set(before);
}, |_this, _bounds| ());
