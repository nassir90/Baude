//! A page's box written in and pointed at while what it draws isn't what its source says (display_map).

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AppContext as _, Bounds, Context, Entity, HighlightStyle, IntoElement, Modifiers, MouseButton, ParentElement as _,
    EntityInputHandler as _, Pixels, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
};

use super::{Copy, Input, InputState, LineSpans, MoveDown, MoveLeft, MoveRight, MoveUp, PageLine, Redo, Search, Undo, state::{
    Backspace, Delete, DeleteToBeginningOfLine, DeleteToEndOfLine, DeleteToPreviousWordStart, SelectToStartOfLine,
}};
use crate::actions::SelectRight;

struct Page {
    input: Entity<InputState>,
    read_only: bool,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(300.)).child(Input::new(&self.input).disabled(self.read_only).appearance(false).px_0().py_0().text_size(px(12.)).line_height(px(20.)))
    }
}

type Spans = Rc<RefCell<Vec<(usize, LineSpans)>>>;

/// An input in a window of its own, the keyboard in it.
fn shown(
    cx: &mut TestAppContext,
    make: impl FnOnce(&mut Window, &mut Context<InputState>) -> InputState,
) -> (Entity<InputState>, &mut VisualTestContext) {
    shown_as(false, cx, make)
}

fn shown_as(
    read_only: bool,
    cx: &mut TestAppContext,
    make: impl FnOnce(&mut Window, &mut Context<InputState>) -> InputState,
) -> (Entity<InputState>, &mut VisualTestContext) {
    cx.update(crate::init);
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let input = cx.new(|cx| make(window, cx));
        made = Some(input.clone());
        let page = cx.new(|_| Page { input, read_only });
        crate::Root::new(page, window, cx)
    });
    let input = made.expect("made");
    input.update_in(cx, |i, window, cx| i.focus(window, cx));
    cx.run_until_parked();
    (input, cx)
}

/// A page of text: "** " markup-like stars hidden off the caret's line, and each line's own spans (put) over that.
fn page<'a>(text: &str, put: &Spans, cx: &'a mut TestAppContext) -> (Entity<InputState>, &'a mut VisualTestContext) {
    let put = put.clone();
    let text = text.to_owned();
    shown(cx, move |window, cx| {
        InputState::new(window, cx)
            .auto_grow(1, 1000)
            .page_layout(move |text, shown, _| {
                text.split('\n')
                    .enumerate()
                    .map(|(n, line)| {
                        let mut out = PageLine::default();
                        if let Some((_, spans)) = put.borrow().iter().find(|(row, _)| *row == n) {
                            out.spans = spans.clone();
                        }
                        if !shown.contains(&n) {
                            line.match_indices("**").for_each(|(i, m)| out.spans.hide(i..i + m.len()));
                        }
                        out
                    })
                    .collect()
            })
            .default_value(text)
    })
}

fn act(input: &Entity<InputState>, cx: &mut VisualTestContext, f: impl FnOnce(&mut InputState, &mut Window, &mut Context<InputState>)) {
    input.update_in(cx, f);
    cx.run_until_parked();
}

fn caret(input: &Entity<InputState>, cx: &mut VisualTestContext) -> usize {
    input.read_with(cx, |i, _| i.cursor())
}

fn at(input: &Entity<InputState>, cx: &mut VisualTestContext, offset: usize) -> Bounds<Pixels> {
    input.read_with(cx, |i, _| i.bounds_for_offset(offset)).expect("drawn")
}

fn click(cx: &mut VisualTestContext, b: Bounds<Pixels>, dx: f32) {
    let to = point(b.origin.x + px(dx), b.origin.y + b.size.height / 2.);
    cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn markup_shows_on_the_carets_line_only(cx: &mut TestAppContext) {
    let (input, cx) = page("one\n**two**\nsix", &Spans::default(), cx);
    // "one\n" is 4 bytes: the bold line's words are at 6..9.
    let left = at(&input, cx, 0).origin.x;
    assert_eq!(at(&input, cx, 6).origin.x, left, "its ** isn't drawn");
    act(&input, cx, |i, w, cx| i.down(&MoveDown, w, cx));
    assert_eq!(caret(&input, cx), 6, "beside the first letter, past the hidden **");
    assert!(at(&input, cx, 6).origin.x > left, "drawn, the caret on its line");
    act(&input, cx, |i, w, cx| i.left(&MoveLeft, w, cx));
    assert_eq!(caret(&input, cx), 5, "and walked through a character at a time");
    act(&input, cx, |i, w, cx| {
        i.set_cursor(0, w, cx);
    });
    assert_eq!(at(&input, cx, 6).origin.x, left, "hidden again");
}

#[gpui::test]
fn a_click_on_a_hidden_line_lands_by_the_letter_clicked(cx: &mut TestAppContext) {
    let (input, cx) = page("one\n**two**\nsix", &Spans::default(), cx);
    let w = at(&input, cx, 7);
    click(cx, w, 1.);
    assert_eq!(caret(&input, cx), 7);
}

#[gpui::test]
fn left_and_right_step_over_what_stays_hidden(cx: &mut TestAppContext) {
    let mut spans = LineSpans::default();
    spans.hide(1..4);
    let (input, cx) = page("aXXXb", &Rc::new(RefCell::new(vec![(0, spans)])), cx);
    act(&input, cx, |i, w, cx| {
        i.set_cursor(1, w, cx);
        i.right(&MoveRight, w, cx);
    });
    assert_eq!(caret(&input, cx), 4);
    act(&input, cx, |i, w, cx| i.left(&MoveLeft, w, cx));
    assert_eq!(caret(&input, cx), 1);
    act(&input, cx, |i, w, cx| i.select_right(&SelectRight, w, cx));
    assert_eq!(input.read_with(cx, |i, _| i.selection_range()), 1..4);
}

#[gpui::test]
fn an_insert_is_drawn_and_never_in_the_text(cx: &mut TestAppContext) {
    let put = Spans::default();
    let (input, cx) = page("on Tuesday at noon\nend", &put, cx);
    let before = at(&input, cx, 11);
    act(&input, cx, |i, w, cx| i.replace_range(18..18, "!".to_owned(), w, cx));
    let mut spans = LineSpans::default();
    spans.insert(10, "Wednesday", HighlightStyle::default());
    *put.borrow_mut() = vec![(0, spans)];
    act(&input, cx, |i, _, cx| i.refresh_page_layout(cx));

    assert_eq!(input.read_with(cx, |i, _| i.value().to_string()), "on Tuesday at noon!\nend");
    let (caret_at, after) = (at(&input, cx, 10), at(&input, cx, 11));
    assert!(after.origin.x > before.origin.x + px(20.), "what follows is moved along");
    // Anywhere in it is where it was put.
    click(cx, caret_at, 25.);
    assert_eq!(caret(&input, cx), 10);
    act(&input, cx, |i, w, cx| i.right(&MoveRight, w, cx));
    assert_eq!(caret(&input, cx), 11);

    act(&input, cx, |i, w, cx| {
        i.select_all_text(cx);
        i.copy(&Copy, w, cx);
    });
    let copied = cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("on Tuesday at noon!\nend"));

    act(&input, cx, |i, w, cx| i.undo(&Undo, w, cx));
    assert_eq!(input.read_with(cx, |i, _| i.value().to_string()), "on Tuesday at noon\nend", "the typing, not the insert");
    assert_eq!(at(&input, cx, 11).origin.x, after.origin.x, "still drawn");

    put.borrow_mut().clear();
    act(&input, cx, |i, _, cx| i.refresh_page_layout(cx));
    assert_eq!(at(&input, cx, 11).origin.x, before.origin.x);
}

#[gpui::test]
fn up_and_down_pass_rows_that_are_all_insert(cx: &mut TestAppContext) {
    let mut spans = LineSpans::default();
    spans.insert(3, "\nput\nin\n", HighlightStyle::default());
    let (input, cx) = page("onetwo\nend", &Rc::new(RefCell::new(vec![(0, spans)])), cx);
    // one / put / in / two / end
    let line = |cx: &mut VisualTestContext, offset| f32::from(at(&input, cx, offset).origin.y - at(&input, cx, 0).origin.y) / 20.;
    assert_eq!((line(cx, 3), line(cx, 4), line(cx, 7)), (0., 3., 4.));
    act(&input, cx, |i, w, cx| {
        i.set_cursor(1, w, cx);
        i.update_preferred_column();
        i.down(&MoveDown, w, cx);
    });
    assert_eq!(caret(&input, cx), 4);
    act(&input, cx, |i, w, cx| i.down(&MoveDown, w, cx));
    assert!((7..=10).contains(&caret(&input, cx)));
    act(&input, cx, |i, w, cx| i.up(&MoveUp, w, cx));
    act(&input, cx, |i, w, cx| i.up(&MoveUp, w, cx));
    assert_eq!(caret(&input, cx), 1);
}

#[gpui::test]
fn a_selection_is_drawn_over_its_words_and_not_an_insert_at_its_edge(cx: &mut TestAppContext) {
    let mut spans = LineSpans::default();
    spans.hide(0..2);
    spans.insert(5, "PUT", HighlightStyle::default());
    let (input, cx) = page("one\n--abcdef", &Rc::new(RefCell::new(vec![(1, spans)])), cx);
    input.read_with(cx, |i, _| {
        let line = i.last_layout.as_ref().unwrap().line(1).unwrap();
        let x = |offset| line.position_for_index(offset, px(20.)).unwrap().x;
        let ink = |r| line.ink(&r, false, px(20.));
        let before = ink(0..5);
        assert_eq!((before.len(), before[0].left(), before[0].right()), (1, px(0.), x(5)));
        let after = ink(5..7);
        assert!(after[0].left() > x(5) && after[0].right() == x(7));
        assert!(ink(0..2).is_empty(), "hidden words have no ink");
    });
}

/// A double click whose first showed the line's markup, moving its words from under the pointer.
#[gpui::test]
fn a_double_click_takes_the_word_first_clicked(cx: &mut TestAppContext) {
    let (input, cx) = page("one\n**a** **b** word more", &Spans::default(), cx);
    let b = at(&input, cx, 17);
    let to = point(b.origin.x + px(1.), b.origin.y + b.size.height / 2.);
    click(cx, b, 1.);
    assert!(at(&input, cx, 17).origin.x > b.origin.x + px(5.), "its ** is drawn now");
    cx.simulate_event(gpui::MouseDownEvent { button: MouseButton::Left, position: to, click_count: 2, ..Default::default() });
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    assert_eq!(input.read_with(cx, |i, _| i.selected_text().to_string()), "word");
}

#[gpui::test]
fn past_a_lines_last_word_is_past_its_hidden_end(cx: &mut TestAppContext) {
    let (input, cx) = page("one\nsee **two**\nsix", &Spans::default(), cx);
    let end = at(&input, cx, 13);
    click(cx, end, 40.);
    assert_eq!(caret(&input, cx), 15);
}

/// A line that's all markup (an empty quote): what's typed goes after it.
#[gpui::test]
fn a_line_all_hidden_is_typed_in_at_its_end(cx: &mut TestAppContext) {
    let (input, cx) = page("one\n**\nsix", &Spans::default(), cx);
    act(&input, cx, |i, w, cx| i.down(&MoveDown, w, cx));
    assert_eq!(caret(&input, cx), 6);
}

#[gpui::test]
fn a_drag_let_go_outside_the_box_still_shows_the_line(cx: &mut TestAppContext) {
    let (input, cx) = page("one\n**two**\nsix", &Spans::default(), cx);
    let b = at(&input, cx, 7);
    let hidden = b.origin.x;
    let on = point(b.origin.x, b.origin.y + b.size.height / 2.);
    cx.simulate_mouse_down(on, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(on + point(px(0.), px(900.)), MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    assert!(at(&input, cx, 7).origin.x > hidden);
}

/// Down from a line whose markup came to show under the caret goes by where the caret is seen.
#[gpui::test]
fn down_goes_by_where_the_caret_is_seen(cx: &mut TestAppContext) {
    let (input, cx) = page("one\n****************two\nllllllllllllllllllllllllllllll", &Spans::default(), cx);
    let two = at(&input, cx, 21);
    click(cx, two, 0.);
    assert_eq!(caret(&input, cx), 21);
    let seen = at(&input, cx, 21).origin.x;
    act(&input, cx, |i, w, cx| i.down(&MoveDown, w, cx));
    let now = caret(&input, cx);
    assert!((at(&input, cx, now).origin.x - seen).abs() < px(6.));
}

#[gpui::test]
fn another_themes_colours_are_asked_for(cx: &mut TestAppContext) {
    let (input, cx) = shown(cx, |window, cx| {
        InputState::new(window, cx).auto_grow(1, 9).default_value("a\nb").page_layout(|text, _, cx| {
            let line = PageLine { mark: super::LineMark::Shade(crate::ActiveTheme::theme(cx).border), ..Default::default() };
            vec![line; text.split('\n').count()]
        })
    });
    let other = gpui::hsla(0.4, 1., 0.5, 1.);
    cx.update(|window, cx| {
        crate::Theme::global_mut(cx).border = other;
        window.refresh();
    });
    cx.run_until_parked();
    input.read_with(cx, |i, _| assert_eq!(i.text_wrapper.blocks[1].mark, super::LineMark::Shade(other)));
}

/// A page whose quotes' >s are leads, as page_looks has them.
fn quotes<'a>(text: &'static str, cx: &'a mut TestAppContext) -> (Entity<InputState>, &'a mut VisualTestContext) {
    shown(cx, move |window, cx| {
        InputState::new(window, cx)
            .auto_grow(1, 9)
            .page_layout(|text, _, _| {
                text.split('\n')
                    .map(|line| {
                        let mut out = PageLine::default();
                        let len = line.len() - line.trim_start_matches("> ").len();
                        out.spans.lead(len, len.saturating_sub(2));
                        out
                    })
                    .collect()
            })
            .default_value(text)
    })
}

fn value(input: &Entity<InputState>, cx: &mut VisualTestContext) -> String {
    input.read_with(cx, |i, _| i.value().to_string())
}

/// A quote's "> ", drawn as its bar: never in the caret's way, and taken whole.
#[gpui::test]
fn the_caret_is_never_before_the_mark_a_line_starts_with(cx: &mut TestAppContext) {
    // one 0..3, > two 4..9, "> " 10..12, end 13..16
    let (input, cx) = quotes("one\n> two\n> \nend", cx);
    act(&input, cx, |i, w, cx| {
        i.set_cursor(3, w, cx);
        i.right(&MoveRight, w, cx);
    });
    assert_eq!(caret(&input, cx), 6, "from the line above: by its first letter");
    act(&input, cx, |i, w, cx| i.home(&super::MoveHome, w, cx));
    assert_eq!(caret(&input, cx), 6);
    act(&input, cx, |i, w, cx| i.down(&MoveDown, w, cx));
    assert_eq!(caret(&input, cx), 12, "an empty quote: past its mark");
    act(&input, cx, |i, w, cx| {
        i.set_cursor(6, w, cx);
        i.left(&MoveLeft, w, cx);
    });
    assert_eq!(caret(&input, cx), 3, "back to the end of the line above");
    for shifted in [false, true] {
        act(&input, cx, |i, w, cx| {
            i.set_cursor(3, w, cx);
            if shifted {
                i.select_right(&SelectRight, w, cx);
            }
            i.delete(&Delete, w, cx);
        });
        assert_eq!(value(&input, cx), "onetwo\n> \nend", "the line below, without its mark");
        act(&input, cx, |i, w, cx| i.undo(&Undo, w, cx));
        assert_eq!(value(&input, cx), "one\n> two\n> \nend");
    }
    act(&input, cx, |i, w, cx| {
        i.set_cursor(3, w, cx);
        i.delete_to_end_of_line(&DeleteToEndOfLine, w, cx);
    });
    assert_eq!(value(&input, cx), "onetwo\n> \nend");
    act(&input, cx, |i, w, cx| {
        i.undo(&Undo, w, cx);
        i.set_cursor(6, w, cx);
        i.backspace(&Backspace, w, cx);
    });
    assert_eq!(value(&input, cx), "one\ntwo\n> \nend", "its mark taken whole");
    assert_eq!(caret(&input, cx), 4);
}

/// The first line a quote in a quote: the caret starts past both marks, and each delete takes one, then nothing.
#[gpui::test]
fn deleting_back_through_nested_marks(cx: &mut TestAppContext) {
    type Key = fn(&mut InputState, &mut Window, &mut Context<InputState>);
    let keys: [Key; 3] = [
        |i, w, cx| i.backspace(&Backspace, w, cx),
        |i, w, cx| i.delete_to_beginning_of_line(&DeleteToBeginningOfLine, w, cx),
        |i, w, cx| i.delete_previous_word(&DeleteToPreviousWordStart, w, cx),
    ];
    for key in keys {
        let (input, cx) = quotes("> > foo", cx);
        assert_eq!(caret(&input, cx), 4);
        for (want, at) in [("> foo", 2), ("foo", 0), ("foo", 0)] {
            act(&input, cx, key);
            assert_eq!((value(&input, cx).as_str(), caret(&input, cx)), (want, at));
        }
    }
}

/// An empty line over a quote taken away: the quote stays one, and the caret's in its words.
#[gpui::test]
fn an_empty_line_over_a_quote_goes_alone(cx: &mut TestAppContext) {
    type Key = fn(&mut InputState, &mut Window, &mut Context<InputState>);
    let keys: [Key; 2] =
        [|i, w, cx| i.delete(&Delete, w, cx), |i, w, cx| i.delete_to_end_of_line(&DeleteToEndOfLine, w, cx)];
    for key in keys {
        let (input, cx) = quotes("\n> foo", cx);
        act(&input, cx, key);
        assert_eq!((value(&input, cx).as_str(), caret(&input, cx)), ("> foo", 2));
    }
}

/// Shift+Home and typing replaces a quote's words, not its mark.
#[gpui::test]
fn selecting_to_a_quotes_start_leaves_its_mark(cx: &mut TestAppContext) {
    let (input, cx) = quotes("one\n> two", cx);
    act(&input, cx, |i, w, cx| {
        i.set_cursor(9, w, cx);
        i.select_to_start_of_line(&SelectToStartOfLine, w, cx);
    });
    assert_eq!(input.read_with(cx, |i, _| i.selection_range()), 6..9);
}

/// Text being composed (Japanese, an accent held) on a line below one with hidden markup: marked where it is in the
/// source, and its candidates' window put where it's drawn.
#[gpui::test]
fn composed_text_is_marked_where_it_is_drawn(cx: &mut TestAppContext) {
    let (input, cx) = page("**two**\nsix **b** end", &Spans::default(), cx);
    // "six **b** end" starts at 8: past the bold, at " end" (17), in the source.
    act(&input, cx, |i, w, cx| {
        i.set_cursor(17, w, cx);
        i.replace_and_mark_text_in_range(None, "に", None, w, cx);
    });
    act(&input, cx, |i, w, cx| i.replace_and_mark_text_in_range(None, "にほ", None, w, cx));
    assert_eq!(input.read_with(cx, |i, _| i.value().to_string()), "**two**\nsix **b**にほ end");
    let (start, end) = (at(&input, cx, 17), at(&input, cx, 23));
    act(&input, cx, |i, w, cx| {
        let marked = i.marked_text_range(w, cx).expect("composing");
        assert_eq!(marked, 17..19, "in UTF-16, of the source");
        let bounds = i.last_bounds.expect("drawn");
        let drawn = i.bounds_for_range(marked, bounds, w, cx).expect("drawn");
        assert_eq!((drawn.left(), drawn.top(), drawn.right()), (start.left(), start.top(), end.left()));
        i.replace_text_in_range(None, "日本", w, cx);
        assert!(i.marked_text_range(w, cx).is_none());
    });
    assert_eq!(input.read_with(cx, |i, _| i.value().to_string()), "**two**\nsix **b**日本 end");
}

/// What Find matches in hidden markup is shown while Find is open; a match in the words shows nothing more.
#[gpui::test]
fn a_find_match_in_hidden_markup_shows_its_line(cx: &mut TestAppContext) {
    for (from, len, shown) in [(4, 2, true), (6, 3, false)] {
        let (input, cx) = page("one\n**two**\n**six**", &Spans::default(), cx);
        input.update(cx, |i, _| i.searchable = true);
        act(&input, cx, |i, w, cx| i.set_cursor(from, w, cx));
        act(&input, cx, |i, w, cx| {
            for _ in 0..len {
                i.select_right(&SelectRight, w, cx);
            }
            i.on_action_search(&Search, w, cx);
        });
        act(&input, cx, |_, _, cx| cx.notify());
        let left = at(&input, cx, 0).origin.x;
        assert_eq!((at(&input, cx, 6).origin.x > left, at(&input, cx, 14).origin.x > left), (shown, shown));
    }
}

/// A composer or a search field: not one of the page's structures is made for it, so it's as it was before there were any.
#[gpui::test]
fn an_input_with_no_page_layout_has_no_map(cx: &mut TestAppContext) {
    let (input, cx) = shown(cx, |window, cx| {
        InputState::new(window, cx).auto_grow(1, 9).default_value("# **as** it is, and long enough that it wraps\n> two")
    });
    input.read_with(cx, |i, _| {
        let w = &i.text_wrapper;
        assert!(w.page_layout.is_none() && w.blocks.is_empty() && w.revealed.is_empty() && w.tables.is_empty());
        assert!(w.lines.iter().all(|l| l.page.is_none()));
        let layout = i.last_layout.as_ref().unwrap();
        assert!(layout.lines.iter().all(|l| !l.is_page() && l.map().is_none()));
        assert!(w.lines[0].lines_len() > 1);
        // Its rows are a line height each, one under another, end to end in the source.
        let line = &layout.lines[0];
        for (n, row) in w.lines[0].wrapped_lines.iter().enumerate() {
            let at = line.position_for_index(row.start, px(20.)).unwrap();
            assert_eq!(at, point(px(0.), n as f32 * px(20.)));
            assert_eq!(line.closest_index_for_position(at + point(px(0.), px(5.)), px(20.)), Some(row.start));
        }
        assert_eq!(line.size(px(20.)).height, w.lines[0].lines_len() as f32 * px(20.));
    });
}

#[gpui::test]
fn review_controls_follow_their_own_insert_and_leave_no_bytes(cx: &mut TestAppContext) {
    let put = Spans::default();
    let mut list = LineSpans::default();
    list.insert(0, "• ", HighlightStyle::default());
    *put.borrow_mut() = vec![(0, list)];
    let source = "Tuesday at noon\nBring a map";
    let (input, cx) = page(source, &put, cx);
    let insert = |at, text: &'static str| (0, super::Insert { at, text: text.into(), style: HighlightStyle::default() });
    let before = at(&input, cx, 16);
    act(&input, cx, |i, _, cx| i.set_page_inserts(vec![
        insert(7, "Wednesday"), insert(7, "   "), insert(15, "\n"), insert(15, "After lunch"),
    ], cx));
    input.read_with(cx, |i, _| {
        let green = i.insert_bounds(0)[0];
        let buttons = i.insert_bounds(1)[0];
        assert!(green.size.width > buttons.size.width && buttons.size.width > px(0.));
        assert_eq!(green.right(), buttons.left());
        assert_eq!(green.top(), buttons.top());
        assert!(i.insert_bounds(3)[0].top() > green.top());
    });
    assert!(at(&input, cx, 16).top() > before.top());
    act(&input, cx, |i, w, cx| {
        i.select_all_text(cx);
        i.copy(&Copy, w, cx);
        i.set_page_inserts(vec![], cx);
    });
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some(source));
    assert_eq!(at(&input, cx, 16), before);
    assert!(input.read_with(cx, |i, _| i.insert_bounds(0).is_empty()));
}

/// Room under a line: the lines below move down by it, and it's the line's own to click in and nothing's to draw in.
#[gpui::test]
fn room_under_a_line_moves_what_follows(cx: &mut TestAppContext) {
    let (input, cx) = page("one\ntwo\nsix", &Spans::default(), cx);
    let before = at(&input, cx, 8);
    act(&input, cx, |i, _, cx| i.set_page_rooms(vec![(1, px(50.))], cx));
    let two = at(&input, cx, 4);
    assert_eq!(at(&input, cx, 8).top(), before.top() + px(50.));
    input.read_with(cx, |i, _| {
        assert_eq!(i.line_spot(1), Some((px(20.), px(40.))));
        assert_eq!(i.line_spot(2), Some((px(90.), px(110.))));
    });
    let in_room = Bounds::new(two.origin + point(px(0.), px(40.)), two.size);
    click(cx, in_room, 2.);
    assert!((4..=7).contains(&caret(&input, cx)), "the line the room's under");
    act(&input, cx, |i, w, cx| i.down(&MoveDown, w, cx));
    assert!(caret(&input, cx) >= 8);
    act(&input, cx, |i, _, cx| i.set_page_rooms(vec![], cx));
    assert_eq!(at(&input, cx, 8), before);
    assert_eq!(input.read_with(cx, |i, _| i.value().to_string()), "one\ntwo\nsix");
}

/// A decision's text goes into a box that's only read, and what was before it can be forgotten.
#[gpui::test]
fn a_review_is_applied_to_a_box_only_read(cx: &mut TestAppContext) {
    let (input, cx) = page("one", &Spans::default(), cx);
    act(&input, cx, |i, w, cx| {
        i.replace_range(3..3, " more".to_owned(), w, cx);
        i.disabled = true;
        i.apply_review(0..3, "two".to_owned(), w, cx);
        assert!(i.disabled);
        i.disabled = false;
    });
    assert_eq!(value(&input, cx), "two more");
    act(&input, cx, |i, w, cx| {
        i.forget_history();
        i.undo(&Undo, w, cx);
    });
    assert_eq!(value(&input, cx), "two more");
}

/// What another writes in the page meanwhile goes in without moving the caret off its words, and undo takes back only
/// what was typed here.
#[gpui::test]
fn anothers_edits_go_in_round_whats_typed(cx: &mut TestAppContext) {
    let (input, cx) = page("map\nTuesday\neight", &Spans::default(), cx);
    act(&input, cx, |i, w, cx| {
        i.replace_range(11..11, "!".to_owned(), w, cx);
        i.history.break_group();
        i.replace_range(0..3, "chart".to_owned(), w, cx);
        i.set_cursor(14, w, cx);
        i.put_elsewhere(&[(0..0, "one\n".to_owned()), (15..20, "nine".to_owned())], w, cx);
    });
    assert_eq!(value(&input, cx), "one\nchart\nTuesday!\nnine");
    assert_eq!(caret(&input, cx), 18, "still after the !");
    act(&input, cx, |i, w, cx| i.undo(&Undo, w, cx));
    assert_eq!(value(&input, cx), "one\nmap\nTuesday!\nnine");
    act(&input, cx, |i, w, cx| {
        i.put_elsewhere(&[(4..4, "two\n".to_owned())], w, cx);
        i.undo(&Undo, w, cx);
    });
    assert_eq!(value(&input, cx), "one\ntwo\nmap\nTuesday\nnine");
    act(&input, cx, |i, w, cx| {
        i.put_elsewhere(&[(0..8, String::new())], w, cx);
        i.redo(&Redo, w, cx);
        i.redo(&Redo, w, cx);
    });
    assert_eq!(value(&input, cx), "chart\nTuesday!\nnine");
    // (what was typed, written over by another: not to be undone any more, nor what was typed before it)
    act(&input, cx, |i, w, cx| {
        i.put_elsewhere(&[(1..3, "oa".to_owned())], w, cx);
        i.undo(&Undo, w, cx);
    });
    assert_eq!(value(&input, cx), "coart\nTuesday!\nnine");
}

/// The caret and a selection, with something put in right where they are.
#[gpui::test]
fn a_selection_stays_on_its_words(cx: &mut TestAppContext) {
    let (input, cx) = page("one two", &Spans::default(), cx);
    act(&input, cx, |i, w, cx| {
        i.restore_selection(4..7, true, cx);
        i.put_elsewhere(&[(4..4, "and ".to_owned()), (7..7, "s".to_owned())], w, cx);
        assert_eq!(i.selection_range(), 8..11);
        assert_eq!(i.cursor(), 8, "its active end too");
        i.set_cursor(12, w, cx);
        i.put_elsewhere(&[(12..12, "\nthree".to_owned())], w, cx);
        assert_eq!(i.cursor(), 12, "lines put in after the one it ends");
        i.set_cursor(0, w, cx);
        i.put_elsewhere(&[(0..0, "zero\n".to_owned())], w, cx);
        assert_eq!(i.cursor(), 5);
    });
}

/// Whatever's typed and whatever another writes, in any order: undoing everything never takes what's another's or
/// leaves half of it, and doing it all again gives the page as it was.
#[gpui::test]
fn undo_never_touches_whats_anothers(cx: &mut TestAppContext) {
    let (input, cx) = page("", &Spans::default(), cx);
    let mut seed = 7u64;
    let mut roll = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for round in 0..200 {
        act(&input, cx, |i, w, cx| {
            i.set_value("aaaa\nbbbb\ncccc", w, cx);
            i.forget_history();
            let mut anothers = 0;
            for _ in 0..12 {
                let len = i.value().len();
                let from = roll(len + 1);
                if roll(3) > 0 {
                    // (typed: lower case, or taken away; never of another's words, which are upper case)
                    let to = (from + roll(3)).min(len);
                    if !i.value()[from..to].contains('X') {
                        i.history.break_group();
                        i.replace_range(from..to, "typed"[..roll(6)].to_owned(), w, cx);
                    }
                } else {
                    let far = (from + roll(4)).min(len);
                    let mut edits = vec![(from..from, "X".to_owned())];
                    if far > from { edits.push((far..far, "X".to_owned())); }
                    anothers += edits.len();
                    i.put_elsewhere(&edits, w, cx);
                }
                assert_eq!(i.value().matches('X').count(), anothers, "round {round}");
            }
            let last = i.value().to_string();
            let undos = i.history.undos().len();
            for _ in 0..undos {
                i.undo(&Undo, w, cx);
                assert_eq!(i.value().matches('X').count(), anothers, "round {round}: {last:?}");
            }
            for _ in 0..undos { i.redo(&Redo, w, cx); }
            assert_eq!(i.value().as_ref(), last, "round {round}");
        });
    }
}

/// A page's box grows with its text and is scrolled by its page: the caret at its foot, or lines taken away, never
/// scroll it in itself.
#[gpui::test]
fn a_box_in_a_scrolled_page_never_scrolls_itself(cx: &mut TestAppContext) {
    let scroll = gpui::ScrollHandle::new();
    let (input, cx) = shown(cx, |window, cx| {
        InputState::new(window, cx)
            .auto_grow(1, 1000)
            .outer_scroll(&scroll)
            .page_layout(|text, _, _| vec![PageLine::default(); text.split('\n').count()])
            .default_value("1\n2\n3\n4\n5\n6")
    });
    let top = at(&input, cx, 0);
    act(&input, cx, |i, w, cx| i.set_cursor(11, w, cx));
    act(&input, cx, |i, w, cx| i.replace_range(11..11, "\n7\n8".to_owned(), w, cx));
    assert_eq!(at(&input, cx, 0), top);
    act(&input, cx, |i, w, cx| i.replace_range(4..15, String::new(), w, cx));
    assert_eq!(at(&input, cx, 0), top);
    assert_eq!(input.read_with(cx, |i, _| i.scroll_handle.offset()), Default::default());
}

struct Message {
    input: Entity<InputState>,
}

impl Render for Message {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let input = Input::new(&self.input).appearance(false).px_0().py_0().text_size(px(12.)).line_height(px(20.));
        div().w(px(310.)).child(input.bottom_right(px(110.), px(20.)))
    }
}

/// A message box formatted as a page is, with buttons in its corner: its last row, and only that, is wrapped round them
/// by what it draws; it stops growing at its rows and scrolls.
#[gpui::test]
fn a_message_boxs_last_row_goes_round_its_buttons(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let input = cx.new(|cx| {
            InputState::new(window, cx).auto_grow(1, 5).plain_tables().page_layout(|text, _, _| {
                text.split('\n')
                    .map(|line| {
                        let scale = if line.starts_with('#') { 2. } else { 1. };
                        let mut out = PageLine { above: 0.01, scale, ..Default::default() };
                        line.match_indices("**").for_each(|(i, m)| out.spans.hide(i..i + m.len()));
                        out
                    })
                    .collect()
            })
        });
        made = Some(input.clone());
        let page = cx.new(|_| Message { input });
        crate::Root::new(page, window, cx)
    });
    let input = made.expect("made");
    let widths = |cx: &mut VisualTestContext| -> Vec<f32> {
        input.read_with(cx, |i, _| {
            let layout = i.last_layout.as_ref().unwrap();
            layout.lines.iter().flat_map(|l| l.wrapped_lines.iter().map(|r| f32::from(r.width))).collect()
        })
    };
    let mut set = |text: &str, cx: &mut VisualTestContext| {
        let text = text.to_owned();
        input.update_in(cx, |i, w, cx| i.set_value(text, w, cx));
        cx.run_until_parked();
    };
    // (its hidden **s take no room: the words fit beside the buttons with them, or not at all)
    set("**aaa** **bbb** **ccc**", cx);
    assert_eq!(widths(cx).len(), 1);
    set("**aaa** bbb ccc ddd eee fff ggg hhh iii jjj kkk lll", cx);
    let rows = widths(cx);
    assert!(rows.len() > 1 && *rows.last().unwrap() <= 200. && rows[0] > 200., "{rows:?}");
    // The rows are the text, end to end, in the source and as drawn, split or joined again.
    let ends = |cx: &mut VisualTestContext| {
        input.read_with(cx, |i, _| {
            let line = &i.text_wrapper.lines[0];
            assert!(line.wrapped_lines.windows(2).all(|w| w[0].end == w[1].start));
            assert_eq!(line.wrapped_lines.last().unwrap().end, line.len());
            assert_eq!(line.wrapped_lines.len(), line.lines_len());
        })
    };
    ends(cx);
    input.update_in(cx, |i, w, cx| i.replace_range(3..3, "x".to_owned(), w, cx));
    cx.run_until_parked();
    ends(cx);
    set("1\n2\n3\n4\n5\n6\n7", cx);
    let height = input.read_with(cx, |i, _| i.last_bounds.unwrap().size.height);
    assert_eq!(height.round(), px(101.), "five rows of it");
    // (a heading's row is one of them, as tall as it's drawn; and the caret's row is all in sight, wherever that is)
    for (text, tall) in [("# 1\n2\n3\n4\n5\n6\n7", 121.), ("1\n2\n3\n4\n5\n6\n# 7", 101.)] {
        set(text, cx);
        input.update_in(cx, |i, w, cx| {
            let end = i.text.len();
            i.set_cursor(end, w, cx);
        });
        cx.run_until_parked();
        input.read_with(cx, |i, _| {
            let (height, all) = (i.last_bounds.unwrap().size.height, i.text_wrapper.page_height(px(20.), 1000));
            assert_eq!(height.round(), px(tall), "{text}");
            assert!((i.scroll_handle.offset().y + all - height).abs() < px(1.), "{text}: {:?} of {all}", i.scroll_handle.offset());
        });
    }
    set("a | b\n--|--\n1 | 2", cx);
    assert!(input.read_with(cx, |i, _| i.text_wrapper.tables.is_empty()));
}

/// A right-click asks for a link's items by the byte under it, in a box that's only read too.
#[gpui::test]
fn a_right_click_asks_for_what_the_link_under_it_has(cx: &mut TestAppContext) {
    for read_only in [false, true] {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let heard = asked.clone();
        let (input, cx) = shown_as(read_only, cx, move |window, cx| {
            let state = InputState::new(window, cx).auto_grow(1, 10).default_value("one\ntwo");
            state.link_items(move |at, text, _| {
                heard.borrow_mut().push((at, text.to_owned()));
                Vec::new()
            })
        });
        let b = at(&input, cx, 5);
        cx.simulate_mouse_down(point(b.origin.x + px(1.), b.center().y), MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(asked.take(), [(5, "one\ntwo".to_owned())], "read only: {read_only}");
    }
}
