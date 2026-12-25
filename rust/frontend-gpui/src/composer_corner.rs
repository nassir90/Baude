//! The buttons over the bottom-right corner of a box you write in, and its text wrapped round them. One way for the
//! chat's box, Meta's and an Inbox reply's, whatever voice is doing: the buttons never take a column of their own
//! beside the text, so one growing (Space held) moves only words it would cover (BaudeInternal#730).

use crate::theme::number_or;
use gpui::{AnyElement, App, Div, IntoElement, ParentElement, Pixels, Styled, px};
use gpui_kit::input::Input;

/// A held key's chip's words ("Dictate", "Configure") at their full width, beside its icon.
pub const HOLD_WORDS: f32 = 80.;

/// What's in the corner, left to right: square buttons, and a held key's chip. The room kept for them is told from what's
/// put in, so the two can't differ.
#[derive(Default)]
pub struct Corner {
    parts: Vec<AnyElement>,
    chip: bool,
    line: Pixels,
}

/// A button's side, and the gap between two and to the box's edges (composer.button, composer.inset).
pub fn sizes(cx: &App) -> (f32, f32) {
    (number_or("composer.button", 28., cx), number_or("composer.inset", 4., cx))
}

impl Corner {
    /// How tall a line of its text is: the buttons are centred on one taller than they are.
    pub fn line(mut self, line: Pixels) -> Self {
        self.line = line;
        self
    }

    pub fn button(mut self, button: Option<impl IntoElement>) -> Self {
        self.parts.extend(button.map(IntoElement::into_any_element));
        self
    }

    pub fn chip(mut self, chip: Option<AnyElement>) -> Self {
        self.chip |= chip.is_some();
        self.button(chip)
    }

    /// Its width, with the gap that keeps the text off it. A chip counts at its full width from its first frame: the
    /// word in its way moves once, not again and again as it grows.
    fn width(&self, cx: &App) -> Pixels {
        let (side, gap) = sizes(cx);
        px(self.parts.len() as f32 * (side + gap) + if self.chip { HOLD_WORDS } else { 0. })
    }

    /// The box's text, wrapped round it. `beside`: the box's own padding on the right, already between them.
    pub fn wrap(&self, input: Input, beside: Pixels, cx: &App) -> Input {
        input.bottom_right((self.width(cx) - beside).max(px(0.)), px(sizes(cx).0).max(self.line))
    }

    pub fn row(self, cx: &App) -> Div {
        crate::ui::row().gap(px(sizes(cx).1)).children(self.parts)
    }

    /// The row, over the box's corner (the box is .relative()).
    pub fn over(self, cx: &App) -> Div {
        let (side, gap) = sizes(cx);
        let up = ((self.line - px(side)) / 2.).max(px(0.));
        self.row(cx).absolute().bottom(px(gap) + up).right(px(gap))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Context, Entity, InteractiveElement, Render, Window, div};
    use gpui_kit::input::InputState;

    struct Field {
        input: Entity<InputState>,
        held: bool,
    }

    impl Render for Field {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let side = px(sizes(cx).0);
            let chip = self.held.then(|| div().h(side).w(side + px(HOLD_WORDS)).into_any_element());
            let corner = Corner::default().button(Some(div().size(side))).chip(chip)
                .button((!self.held).then(|| div().size(side)));
            let input = corner.wrap(Input::new(&self.input).appearance(false).px(px(0.)).py(px(4.)), px(0.), cx);
            let kept = corner.width(cx);
            crate::ui::row().relative().w_full()
                .child(div().flex_1().min_w_0().debug_selector(|| "text".into()).child(input))
                .child(corner.over(cx).debug_selector(|| "buttons".into()))
                .child(div().absolute().top_0().right_0().h(side).w(kept).debug_selector(|| "kept".into()))
        }
    }

    #[gpui::test]
    fn holding_space_moves_only_the_word_under_the_chip(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let mut made = None;
        let window = cx.add_window(|window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 10));
            let field = cx.new(|_| Field { input, held: false });
            made = Some(field.clone());
            gpui_kit::Root::new(field, window, cx)
        });
        let field = made.unwrap();
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(gpui::size(px(600.), px(400.)));
        let look = |text: &str, held: bool, cx: &mut gpui::VisualTestContext| {
            let input = field.update(cx, |f, cx| { f.held = held; cx.notify(); f.input.clone() });
            cx.update(|window, cx| input.update(cx, |i, cx| if i.value().as_ref() != text {
                i.set_transcript(text.to_owned(), window, cx);
            }));
            // (a frame for the width, one for the lines it makes)
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update(|window, _| window.refresh());
            }
            cx.run_until_parked();
            let [text, buttons, kept] = ["text", "buttons", "kept"].map(|s| cx.debug_bounds(s).unwrap());
            assert_eq!(text.size.width, px(600.), "no column is taken for the buttons");
            assert_eq!(kept.size.width, buttons.size.width + px(sizes_now(cx).1), "the room kept is the row drawn");
            (text, buttons.size.width)
        };
        fn sizes_now(cx: &mut gpui::VisualTestContext) -> (f32, f32) { cx.update(|_, cx| sizes(cx)) }
        // (a long line, then one that ends well short of the buttons)
        let draft = format!("{}\nshort", "some words that go on ".repeat(12));
        let (rest, small) = look(&draft, false, cx);
        let (grown, wide) = look(&draft, true, cx);
        assert!(wide > small);
        assert_eq!(rest, grown, "the text keeps its place, width and height as the chip grows");
        assert_eq!(look(&draft, false, cx).0, rest);
        // (the last line longer and longer: the chip never costs more than one line, given back as it goes)
        let mut moved = 0;
        for n in 1..60 {
            let draft = format!("above\n{}", "word ".repeat(n));
            let (rest, _) = look(&draft, false, cx);
            let (grown, _) = look(&draft, true, cx);
            let line = f32::from(grown.size.height - rest.size.height);
            assert!((0. ..=20.5).contains(&line), "{n} words: {line}");
            moved += usize::from(line > 0.);
            assert_eq!(look(&draft, false, cx).0, rest);
        }
        assert!(moved > 0, "some of them end where the chip comes");
    }
}
