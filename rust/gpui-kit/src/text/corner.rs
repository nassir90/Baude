//! What's over a code block's top right corner: its language, Copy.

use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Corners, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior,
    Hsla, InspectorElementId, IntoElement, LayoutId, MouseMoveEvent, ParentElement as _, Pixels, Position, Style, Styled as _,
    Window, div, fill, linear_color_stop, linear_gradient, point, px, relative, size,
};

use super::{inline::InlineState, style::code_shade};

/// How far the corner fades in over the line under it, px.
const FADE: f32 = 14.;

/// A code block's corner, laid over the whole block (the block's box is relative). Clear of the first line it stands on
/// the block as it is; over it, it's shown only while the pointer's on the block, filled as the block is where it's on
/// `on` and faded in from the left, so the line runs under it, not through it.
pub struct CodeCorner {
    on: Hsla,
    radius: Pixels,
    /// The block's text, which knows where its first line ended; None: taken to be under the corner.
    line: Option<Arc<Mutex<InlineState>>>,
    shown: AnyElement,
}

impl CodeCorner {
    pub fn new(on: Hsla, radius: Pixels, shown: impl IntoElement) -> Self {
        let shown = div().absolute().top_0().right_0().pl(px(FADE)).child(shown).into_any_element();
        Self { on, radius, line: None, shown }
    }

    pub(super) fn over(mut self, line: Arc<Mutex<InlineState>>) -> Self {
        self.line = Some(line);
        self
    }
}

pub struct Laid {
    hitbox: Hitbox,
    corner: Bounds<Pixels>,
    covers: bool,
}

impl Element for CodeCorner {
    type RequestLayoutState = LayoutId;
    type PrepaintState = Laid;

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
    ) -> (LayoutId, LayoutId) {
        let corner = self.shown.request_layout(window, cx);
        let mut style = Style { position: Position::Absolute, ..Style::default() };
        style.inset.top = px(0.).into();
        style.inset.left = px(0.).into();
        style.size = size(relative(1.).into(), relative(1.).into());
        (window.request_layout(style, [corner], cx), corner)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        corner: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) -> Laid {
        let corner = window.layout_bounds(*corner);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.shown.prepaint(window, cx);
        // (the text's laid out by now: it's drawn before its corner)
        let covers = self.line.as_ref().is_none_or(|line| {
            line.lock().ok().and_then(|line| line.first_line_end).is_some_and(|end| end > corner.left())
        });
        Laid { hitbox, corner, covers }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !laid.covers {
            self.shown.paint(window, cx);
            return;
        }
        let (hitbox, view) = (laid.hitbox.clone(), window.current_view());
        let hovered = hitbox.is_hovered(window);
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hitbox.is_hovered(window) != hovered {
                cx.notify(view);
            }
        });
        if !hovered {
            return;
        }
        let colour = self.on.blend(code_shade(cx));
        let fade = linear_gradient(90., linear_color_stop(colour.opacity(0.), 0.), linear_color_stop(colour, 1.));
        let from = laid.corner.left() + px(FADE);
        window.paint_quad(fill(Bounds::from_corners(laid.corner.origin, point(from, laid.corner.bottom())), fade));
        window.paint_quad(gpui::quad(
            Bounds::from_corners(point(from, laid.corner.top()), laid.corner.bottom_right()),
            Corners { top_right: self.radius, ..Corners::default() },
            colour,
            px(0.),
            gpui::transparent_black(),
            BorderStyle::default(),
        ));
        self.shown.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{Context, Render, TestAppContext, canvas};

    use super::*;

    struct Page {
        line: Arc<Mutex<InlineState>>,
        drawn: Rc<Cell<bool>>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.drawn.set(false);
            let drawn = self.drawn.clone();
            let copy = canvas(|_, _, _| (), move |_, _, _, _| drawn.set(true)).w(px(40.)).h(px(20.));
            div().size_full().child(
                div()
                    .relative()
                    .w(px(300.))
                    .h(px(60.))
                    .child(CodeCorner::new(gpui::white(), px(4.), copy).over(self.line.clone())),
            )
        }
    }

    #[gpui::test]
    fn over_the_first_line_its_there_only_under_the_pointer(cx: &mut TestAppContext) {
        cx.update(crate::init);
        for (end, clear) in [(100., true), (280., false)] {
            let line = Arc::new(Mutex::new(InlineState::default()));
            line.lock().unwrap().first_line_end = Some(px(end));
            let drawn = Rc::new(Cell::new(false));
            let seen = drawn.clone();
            let (_, cx) = cx.add_window_view(|_, _| Page { line, drawn });
            let mut at = |x: f32, y: f32| {
                cx.simulate_mouse_move(point(px(x), px(y)), None, gpui::Modifiers::default());
                cx.run_until_parked();
                seen.get()
            };
            // (off the block, on its far end from the corner, off again)
            assert_eq!([at(500., 200.), at(10., 50.), at(500., 200.)], [clear, true, clear], "ends at {end}");
        }
    }
}
