//! The sessions list's measures (schema/tokens rows.*, gap.avatar…, as GTK's .session-sidebar rows) and its tree's
//! lines: one joined L per parent, down from under its picture or name to its last child's middle,
//! then a corner across to it. Drawn in pieces, each row the part that crosses it.

pub use client_core::tree_lines::*;
use gpui::{InteractiveElement, StatefulInteractiveElement, AnyElement, IntoElement, ParentElement, Div, Hsla, Styled, div, px};

pub const FOLD_SIZE: f32 = 20.;

/// Shared disclosure button for Baude’s group headings and Record’s drawer.
/// GPUI activates focused click handlers with Space or Enter.
pub fn fold_button(id: impl Into<gpui::ElementId>, folded: bool, ink: Hsla) -> gpui::Stateful<Div> {
    let action = client_core::copy::say(if folded { "common.expand" } else { "common.collapse" }, &[]);
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(action.clone())
        .tab_index(0)
        .size(px(FOLD_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |s| s.bg(ink.opacity(0.08)))
        .focus_visible(move |s| s.opacity(1.).bg(ink.opacity(0.14)))
        .child(crate::ui::tinted(
            if folded { "adwaita/pan-end-symbolic.svg" } else { "adwaita/pan-down-symbolic.svg" }, ink,
        ))
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(action.clone()).build(window, cx))
}

/// A muted warning sign at a row's end; said: its tip, and what a screen reader says.
pub fn warning_mark(id: impl Into<gpui::ElementId>, said: String, color: Hsla) -> gpui::Stateful<Div> {
    div().id(id).role(gpui::Role::Image).aria_label(said.clone())
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(said.clone()).build(window, cx))
        .child(gpui_kit::Icon::empty().path("adwaita/dialog-warning-symbolic.svg")
            .size(gpui_kit::icon_pixels(14.)).text_color(color))
}

/// Keep the inter-row gap inside the lines, outside the highlight.
pub fn wrap(inner: AnyElement, segments: Vec<Div>) -> AnyElement {
    div().relative().pt(px(SPACE)).px(px(MARGIN)).child(inner).children(segments).into_any_element()
}

/// Single-line content. The caller owns selection and input handlers.
pub fn line(depth: usize) -> Div {
    div().flex().items_center().min_w_0().h(px(ROW)).pl(px(PAD_H + start(depth))).pr(px(PAD_H + END)).gap(px(GAP))
}

/// A tree's lines (client_core::tree_lines) as this head draws them.
pub trait Drawn {
    /// The pieces of line crossing a row of no set height, its own middle (its first line's) `middle` down: the
    /// lines through it to its foot whatever its height.
    fn drawn_filling(&self, middle: f32, colour: Hsla) -> Vec<Div>;
    /// The pieces of line crossing a row this tall (its space above it included), in colour.
    fn drawn(&self, height: f32, colour: Hsla) -> Vec<Div>;
}

impl Drawn for Geometry {
    fn drawn_filling(&self, middle: f32, colour: Hsla) -> Vec<Div> {
        let bar = |x: f32| div().absolute().left(px(x)).w(px(1.)).bg(colour);
        let mut out = Vec::new();
        for (x, down) in &self.downs {
            match down {
                Down::Through => out.push(bar(*x).top_0().bottom_0()),
                Down::ToMiddle => {
                    out.push(bar(*x).top_0().h(px(middle + 1.)));
                    out.push(
                        div().absolute().left(px(x + 1.)).top(px(middle)).h(px(1.))
                            .w(px((self.corner_end - x - 1.).max(2.))).bg(colour),
                    );
                }
            }
        }
        if let Some((x, below)) = self.stem {
            out.push(bar(x).top(px(middle + below)).bottom_0());
        }
        out
    }

    fn drawn(&self, height: f32, colour: Hsla) -> Vec<Div> {
        self.segments(height)
            .into_iter()
            .map(|p| div().absolute().left(px(p.x)).top(px(p.y)).w(px(p.w)).h(px(p.h)).bg(colour))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen reader is told what the sign is about, as its tip says.
    #[gpui::test]
    fn a_warning_mark_says_its_tip(cx: &mut gpui::TestAppContext) {
        struct Row;
        impl gpui::Render for Row {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div().child(super::warning_mark("mark", "Unsent changes to Plan.".into(), gpui::black()))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Row);
        cx.simulate_accessibility_activation();
        let tree = cx.update(|window, _| window.debug_a11y_tree_json()).expect("a tree");
        assert!(tree.contains("Unsent changes to Plan."), "{tree}");
        assert!(tree.to_lowercase().contains("image"), "{tree}");
    }
}
