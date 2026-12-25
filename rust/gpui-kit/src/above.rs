//! What a window draws over its content (menus, lists, popovers, tooltips): where each is, kept as it's laid out. A
//! native view (a web page) is drawn over everything gpui draws, so whatever places one asks here, once the whole
//! frame's laid out, whether something's over it, and puts it out of sight if so. Anything that floats is made with
//! this module's anchored in place of gpui's (or wrapped in above), and is known without the page being told of it.

use std::{cell::RefCell, collections::HashMap};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, Window,
    WindowId, px,
};

thread_local! {
    static ABOVE: RefCell<HashMap<WindowId, Vec<(Bounds<Pixels>, Over)>>> = RefCell::default();
}

/// What floats over a place, if anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Over {
    #[default]
    Nothing,
    /// Gone by itself, and never given the keys: a tooltip, a toast.
    Passing,
    /// A menu, a list, a view over the window.
    Held,
}

/// A window's next frame begins: nothing's over it yet (Root).
pub(crate) fn begin(window: &Window) {
    let id = window.window_handle().window_id();
    ABOVE.with_borrow_mut(|all| {
        all.entry(id).or_default().clear();
        // (windows closed since: theirs are empty or were never cleared; a few at most, let go of together)
        if all.len() > 64 {
            all.retain(|w, _| *w == id);
        }
    });
}

/// What floats over bounds in the frame being drawn. Asked as it's painted: by then all of it's laid out.
pub fn over(window: &Window, bounds: Bounds<Pixels>) -> Over {
    let id = window.window_handle().window_id();
    ABOVE.with_borrow(|all| all.get(&id).into_iter().flatten().filter(|(at, _)| at.intersects(&bounds)).map(|(_, over)| *over).max().unwrap_or_default())
}

/// el, drawn over the window's content: its place kept (over).
pub fn above(el: impl IntoElement) -> Above {
    Above(el.into_any_element(), Over::Held)
}

/// el, a tooltip or a toast: drawn over the window's content for a moment.
pub fn passing(el: impl IntoElement) -> Above {
    Above(el.into_any_element(), Over::Passing)
}

pub struct Above(AnyElement, Over);

impl Element for Above {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            let id = window.window_handle().window_id();
            ABOVE.with_borrow_mut(|all| all.entry(id).or_default().push((bounds, self.1)));
        }
        self.0.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.paint(window, cx);
    }
}

/// gpui's anchored, what's in it known to be over the window's content (above).
pub fn anchored() -> Anchored {
    Anchored(gpui::anchored())
}

pub struct Anchored(gpui::Anchored);

impl Anchored {
    pub fn anchor(self, anchor: gpui::Anchor) -> Self {
        Self(self.0.anchor(anchor))
    }
    pub fn position(self, at: gpui::Point<Pixels>) -> Self {
        Self(self.0.position(at))
    }
    pub fn offset(self, by: gpui::Point<Pixels>) -> Self {
        Self(self.0.offset(by))
    }
    pub fn snap_to_window(self) -> Self {
        Self(self.0.snap_to_window())
    }
    pub fn snap_to_window_with_margin(self, edges: impl Into<gpui::Edges<Pixels>>) -> Self {
        Self(self.0.snap_to_window_with_margin(edges))
    }
}

impl ParentElement for Anchored {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements.into_iter().map(|el| above(el).into_any_element()));
    }
}

impl IntoElement for Anchored {
    type Element = gpui::Anchored;
    fn into_element(self) -> gpui::Anchored {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, Context, Render, Styled as _, TestAppContext, canvas, deferred, div, point, size};
    use std::{cell::Cell, rc::Rc};

    /// A page at the right of the window, and a list that floats at x, or none.
    struct Page {
        list: Option<f32>,
        tip: bool,
        covered: Rc<Cell<Option<Over>>>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let covered = self.covered.clone();
            div().size_full()
                .child(div().absolute().left(px(400.)).top_0().w(px(200.)).h(px(300.)).child(
                    // (drawn first: what floats over it is laid out after it, and known all the same)
                    canvas(|_, _, _| (), move |bounds, _, window, _| covered.set(Some(over(window, bounds)))).size_full(),
                ))
                .children(self.tip.then(|| div().absolute().left(px(380.)).top_0().child(passing(div().w(px(60.)).h(px(20.))))))
                .children(self.list.map(|x| deferred(anchored().position(point(px(x), px(20.))).child(div().w(px(150.)).h(px(80.))))))
        }
    }

    #[gpui::test]
    fn a_list_over_the_page_is_known_in_its_first_frame_and_forgotten_with_it(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let covered = Rc::new(Cell::new(None));
        let mut page = None;
        let window = cx.open_window(size(px(600.), px(300.)), |window, cx| {
            let view = cx.new(|_| Page { list: None, tip: false, covered: covered.clone() });
            page = Some(view.clone());
            crate::Root::new(view, window, cx)
        });
        let page = page.unwrap();
        let mut seen = |list, tip| {
            page.update(cx, |p, cx| { p.list = list; p.tip = tip; cx.notify(); });
            cx.update_window(window.into(), |_, window, cx| { window.refresh(); window.draw(cx).clear(cx); }).unwrap();
            covered.get()
        };
        assert_eq!(seen(None, false), Some(Over::Nothing));
        assert_eq!(seen(Some(300.), false), Some(Over::Held), "its right end is over the page");
        assert_eq!(seen(Some(100.), false), Some(Over::Nothing), "beside the page");
        assert_eq!(seen(Some(450.), false), Some(Over::Held));
        assert_eq!(seen(None, true), Some(Over::Passing), "a tooltip over its edge");
        assert_eq!(seen(Some(450.), true), Some(Over::Held), "and a list as well");
        assert_eq!(seen(None, false), Some(Over::Nothing), "closed");
    }
}
