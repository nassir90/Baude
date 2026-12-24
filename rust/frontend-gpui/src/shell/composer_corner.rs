//! The buttons over the bottom-right corner of a box you write in, and its text wrapped round them. One way for the
//! chat's box, Meta's and an Inbox reply's, whatever voice is doing: the buttons never take a column of their own
//! beside the text, so one growing (Space held) moves only words it would cover (BaudeInternal#730).

use frontend_gpui::theme::number_or;
use gpui::{App, Div, Pixels, Styled, px};
use gpui_kit::input::Input;

/// A held key's chip's words ("Dictate", "Configure") at their full width, beside its icon.
pub(super) const HOLD_WORDS: f32 = 80.;

/// What's in the corner: how many square buttons, and whether a held key's chip is there too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Corner {
    pub buttons: usize,
    pub chip: bool,
}

/// A button's side, and the gap between two and to the box's edges (composer.button, composer.inset).
pub(super) fn sizes(cx: &App) -> (f32, f32) {
    (number_or("composer.button", 28., cx), number_or("composer.inset", 4., cx))
}

impl Corner {
    /// Its width, with the gap that keeps the text off it. A chip counts at its full width from its first frame: the
    /// words in its way move once, not again and again as it grows.
    pub fn width(self, cx: &App) -> Pixels {
        let (side, gap) = sizes(cx);
        let squares = self.buttons + usize::from(self.chip);
        px(squares as f32 * (side + gap) + if self.chip { HOLD_WORDS } else { 0. })
    }

    /// The box's text, wrapped round it. `beside`: the box's own padding on the right, already between them.
    pub fn wrap(self, input: Input, beside: Pixels, cx: &App) -> Input {
        input.bottom_right((self.width(cx) - beside).max(px(0.)), px(sizes(cx).0))
    }
}

/// The buttons' row, over the box's corner (the box is .relative()).
pub(super) fn buttons(cx: &App) -> Div {
    let gap = px(sizes(cx).1);
    super::view::row().gap(gap).absolute().bottom(gap).right(gap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Window, div};
    use gpui_kit::input::InputState;

    struct Field {
        input: Entity<InputState>,
        corner: Corner,
    }

    impl Render for Field {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let side = px(sizes(cx).0);
            let input = self.corner.wrap(Input::new(&self.input).appearance(false).px(px(0.)).py(px(4.)), px(0.), cx);
            let chip = self.corner.chip.then(|| div().h(side).w(side + px(HOLD_WORDS)));
            super::super::view::row().relative().w_full()
                .child(div().flex_1().min_w_0().debug_selector(|| "text".into()).child(input))
                .child(buttons(cx).debug_selector(|| "buttons".into())
                    .children((0..self.corner.buttons).map(|_| div().size(side))).children(chip))
        }
    }

    #[gpui::test]
    fn holding_space_moves_only_the_words_under_the_chip(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let idle = Corner { buttons: 2, chip: false };
        let held = Corner { buttons: 1, chip: true };
        let mut made = None;
        let window = cx.add_window(|window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 10));
            let field = cx.new(|_| Field { input, corner: idle });
            made = Some(field.clone());
            gpui_kit::Root::new(field, window, cx)
        });
        let field = made.unwrap();
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(gpui::size(px(600.), px(400.)));
        let look = |corner: Corner, cx: &mut gpui::VisualTestContext| {
            field.update(cx, |f, cx| { f.corner = corner; cx.notify(); });
            // (a frame for the width, one for the lines it makes)
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update(|window, _| window.refresh());
            }
            cx.run_until_parked();
            (cx.debug_bounds("text").unwrap(), cx.debug_bounds("buttons").unwrap())
        };
        let write = |text: &str, cx: &mut gpui::VisualTestContext| {
            let input = field.read_with(cx, |f, _| f.input.clone());
            cx.update(|window, cx| input.update(cx, |i, cx| i.set_transcript(text.to_owned(), window, cx)));
        };
        // (a long line, then one that ends well short of the buttons)
        write(&format!("{}\nshort", "some words that go on ".repeat(12)), cx);
        let (rest, small) = look(idle, cx);
        let (grown, wide) = look(held, cx);
        assert!(wide.size.width > small.size.width);
        assert_eq!(rest, grown, "the text keeps its place, width and height as the chip grows");
        assert_eq!(rest.size.width, px(600.), "no column is taken for the buttons");
        assert_eq!(look(idle, cx).0, rest);
        // (the row reserved is the row drawn)
        for corner in [idle, held] {
            let drawn = look(corner, cx).1.size.width;
            assert_eq!(cx.update(|_, cx| corner.width(cx)), drawn + px(4.));
        }
    }
}
