//! What a chat's marked by, drawn alike in Baude's chats, Meta's and Record's: the prompt it was started with from
//! outside, at its top (schema/ui/StartPrompt.element.json), and where it was compacted, with the summary that stands
//! in for what came before (CompactMark.element.json), its heading kept at the top of the chat while it's read.

use std::{cell::RefCell, rc::Rc};

use client_core::{copy::say, history::{CompactState, Compaction}};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, point, prelude::FluentBuilder, px, size,
};
use gpui_kit::ActiveTheme as _;

use crate::ui::{column, icon, row};

/// Past this, the prompt a chat was started with scrolls in its own box.
const PROMPT_TALLEST: f32 = 260.;
/// The longer side at most of a picture sent with it.
pub const THUMB: f32 = 96.;
/// Small text (a heading's, a mark's) against the chat's.
pub const SMALL: f32 = 0.85;

/// The prompt a chat was started with from outside: a dim heading, the prompt (said: drawn as Markdown by the caller) in
/// a box that scrolls once it's long, the pictures sent with it first (each THUMB at most), a rule under it. body: the
/// chat's text size.
pub fn start_prompt(
    id: impl Into<ElementId>, pictures: Vec<AnyElement>, said: AnyElement, body: f32, window: &mut Window, cx: &mut App,
) -> AnyElement {
    let said = column()
        .w_full()
        .gap(px(6.))
        .when(!pictures.is_empty(), |el| el.child(div().flex().flex_wrap().gap(px(6.)).children(pictures)))
        .child(said)
        .into_any_element();
    let rule = div().h(px(1.)).my(px(6.)).bg(cx.theme().border);
    column()
        .w_full()
        .gap(px(6.))
        .child(
            div().opacity(0.6).text_size(px(body * SMALL)).font_weight(FontWeight::BOLD).child(say("chat_turns.started_with_prompt", &[])),
        )
        .child(gpui_kit::inner_scroll::inner_scroll(id.into(), px(PROMPT_TALLEST), said, window, cx))
        .child(rule)
        .into_any_element()
}

/// Where a chat was compacted, how it went said on a quiet line, its summary (as the caller folds it) under that. open:
/// the key its summary's kept open by, while it is: its heading's pinned as it's read (pinned).
pub fn compact_mark(
    index: usize, compaction: &Compaction, summary: Option<AnyElement>, open: Option<String>, body: f32, cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let line = compact_line(
        compaction.line(),
        matches!(compaction.state, CompactState::Failed(_) | CompactState::Unfinished),
        matches!(compaction.state, CompactState::Running(_)),
        body,
        cx,
    );
    let noted = open.map(|key| note_open(key, index, client_core::history::tools_said(&compaction.tools)));
    column()
        .id(("compact", index))
        .w_full()
        // (as tall as its open summary, in a column that scrolls)
        .flex_shrink_0()
        .gap(px(2.))
        .py(px(6.))
        .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("compaction.tooltip", &[])).build(window, cx))
        // (one whose place isn't read: its summary alone)
        .when(compaction.state != CompactState::Unmarked, |el| el.child(line))
        .children(summary.map(|summary| div().relative().w_full().child(summary).children(noted)))
}

/// A summary folded under its heading, a click on that opening or folding it; open: its text (said) under it, 18px in.
pub fn folded_summary(
    id: String, compaction: &Compaction, said: Option<AnyElement>, body: f32,
    toggle: impl Fn(&mut Window, &mut App) + 'static, cx: &App,
) -> AnyElement {
    let head = summary_heading(SharedString::from(id), said.is_some(), client_core::history::tools_said(&compaction.tools), body, cx)
        .on_click(move |_, window, cx| toggle(window, cx));
    column().w_full().child(head).children(said.map(|said| div().pl(px(18.)).pb(px(6.)).child(said))).into_any_element()
}

/// What a compaction's summary is kept open by, where it has no id of its own.
pub fn compaction_key(compaction: &Compaction) -> String {
    format!("compaction:{:x}", crate::ui::hash(compaction.summary.as_deref().unwrap_or("")))
}

/// Where a chat was compacted: a quiet line between two rules. failed: in the theme's red; running: a spinner after it.
fn compact_line(line: String, failed: bool, running: bool, body: f32, cx: &App) -> gpui::Div {
    use gpui_kit::Sizable as _;
    let theme = cx.theme();
    let rule = || div().flex_1().h(px(1.)).bg(theme.border);
    row()
        .gap(px(10.))
        .w_full()
        .child(rule())
        .child(
            row()
                .gap(px(4.))
                .flex_shrink(1.)
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .text_center()
                        .text_size(px(body * SMALL))
                        .text_color(if failed { theme.danger } else { theme.foreground })
                        .opacity(if failed { 1. } else { 0.6 })
                        .child(line),
                )
                .when(running, |el| el.child(gpui_kit::spinner::Spinner::new().small().color(theme.muted_foreground))),
        )
        .child(rule())
}

/// The header of anything folded in a chat: its arrow (› closed, ⌄ open), then its words; its click is the caller's. on: the row
/// it's made on (ui::row()).
pub fn disclosure(on: gpui::Div, id: impl Into<ElementId>, open: bool, arrow: gpui::Hsla, words: gpui::Div) -> gpui::Stateful<gpui::Div> {
    on.id(id)
        .gap(px(6.))
        .cursor_pointer()
        .child(icon(if open { "adwaita/pan-down-symbolic.svg" } else { "adwaita/pan-end-symbolic.svg" }).text_color(arrow))
        .child(words)
}

/// A summary's heading, folded or open. tools: the tools the conversation had used, said as it's pointed at.
pub fn summary_heading(id: impl Into<ElementId>, open: bool, tools: String, body: f32, cx: &App) -> gpui::Stateful<gpui::Div> {
    disclosure(row(), id, open, cx.theme().foreground, div().opacity(0.6).child(say("compaction.summary", &[])))
        .text_size(px(body * SMALL))
        .when(!tools.is_empty(), |el| {
            el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tools.clone()).build(window, cx))
        })
}

/// An open summary as it's laid out this frame, its heading at its top.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    /// What it's kept open by, and its block's place in the chat.
    pub key: String,
    pub index: usize,
    pub tools: String,
    bounds: Bounds<Pixels>,
}

thread_local! {
    /// The open summaries of the chat being laid out, in order (pinned's begin to its end).
    static OPEN: RefCell<Option<Vec<Open>>> = const { RefCell::new(None) };
}

/// In an open summary's box (its heading and its text): where that is, for its heading to be pinned.
fn note_open(key: String, index: usize, tools: String) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            OPEN.with_borrow_mut(|open| {
                if let Some(open) = open {
                    open.push(Open { key, index, tools, bounds });
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// The one whose heading is above the view's top with the rest of it still in view, tall (the pinned heading) clear of
/// its end.
fn above(open: &[Open], view: Bounds<Pixels>, tall: Pixels) -> Option<&Open> {
    open.iter().find(|o| o.bounds.top() < view.top() && o.bounds.bottom() > view.top() + tall)
}

/// A chat (what scrolls, filling its box) with an open summary's heading pinned over its top while that's scrolled above
/// it and the summary's still in view. Folded: told which summary, by the heading pinned being clicked: the caller folds
/// it and scrolls back to its mark. Nothing's drawn, or looked for, while none is open.
pub fn pinned(chat: AnyElement, ground: gpui::Hsla, body: f32, fold: impl Fn(&Open, &mut Window, &mut App) + 'static) -> gpui::Div {
    let fold = Rc::new(fold);
    let begin = canvas(|_, _, _| OPEN.with_borrow_mut(|open| *open = Some(Vec::new())), |_, _, _, _| {});
    let pin = canvas(
        move |view, window, cx| {
            let open = OPEN.with_borrow_mut(Option::take).filter(|open| !open.is_empty())?;
            let mut made = None;
            // (as tall as it's drawn: told from the first, they're all alike)
            let mut tall = px(0.);
            for _ in 0..2 {
                let Some(found) = above(&open, view, tall).cloned() else { return None };
                let (told, fold) = (found.clone(), Rc::clone(&fold));
                let mut head = div()
                    .w(found.bounds.size.width)
                    .py(px(4.))
                    .bg(ground)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    // (the wheel over it still the chat's)
                    .block_mouse_except_scroll()
                    .child(
                        summary_heading(SharedString::from(format!("pinned:{}", found.key)), true, found.tools.clone(), body, cx)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                fold(&told, window, cx);
                            }),
                    )
                    .into_any_element();
                tall = head.layout_as_root(size(AvailableSpace::Definite(found.bounds.size.width), AvailableSpace::MinContent), window, cx).height;
                made = Some((head, found.bounds.left()));
            }
            let (mut head, left) = made?;
            head.prepaint_at(point(left, view.top()), window, cx);
            Some(head)
        },
        |_, head, window, cx| {
            if let Some(mut head) = head {
                head.paint(window, cx);
            }
        },
    );
    div()
        .relative()
        .flex()
        .flex_col()
        .child(begin.absolute().size(px(0.)))
        .child(chat)
        .child(pin.absolute().inset_0().size_full())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_only_while_its_read_with_its_heading_gone() {
        let at = |top: f32, tall: f32| Open {
            key: String::new(), index: 0, tools: String::new(),
            bounds: Bounds { origin: point(px(20.), px(top)), size: size(px(400.), px(tall)) },
        };
        let view = Bounds { origin: point(px(0.), px(100.)), size: size(px(600.), px(500.)) };
        let pin = |open: &[Open]| above(open, view, px(24.)).map(|o| f32::from(o.bounds.top()));
        // (its heading in view, at the very top too)
        assert_eq!(pin(&[at(140., 2000.)]), None);
        assert_eq!(pin(&[at(100., 2000.)]), None);
        assert_eq!(pin(&[at(99., 2000.)]), Some(99.));
        // (its end about to pass under the pinned heading, then gone)
        assert_eq!(pin(&[at(-900., 1025.)]), Some(-900.));
        assert_eq!(pin(&[at(-900., 1024.)]), None);
        // (two open: the one being read)
        assert_eq!(pin(&[at(-900., 600.), at(-280., 700.)]), Some(-280.));
    }

    /// A list as a chat's: a line, a mark with its summary open, more after it.
    struct Chat { list: gpui::ListState, folded: Rc<RefCell<Vec<usize>>> }

    impl gpui::Render for Chat {
        fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let list = gpui::list(self.list.clone(), |index, _, cx| match index {
                1 => div().w_full().py(px(6.)).child(div().h(px(20.))).child(
                    div().relative().w_full().child(summary_heading("head", true, String::new(), 14., cx)).child(div().h(px(3000.)))
                        .child(note_open("summary".into(), index, String::new())),
                ).into_any_element(),
                // (taller than the window: the chat scrolls all the way past its summary)
                _ => div().w_full().h(px(3000.)).into_any_element(),
            }).flex_1().min_h_0().w_full();
            let folded = self.folded.clone();
            pinned(list.into_any_element(), gpui::white(), 14., move |open, _, _| folded.borrow_mut().push(open.index)).size_full()
        }
    }

    #[gpui::test]
    fn the_pinned_heading_is_there_to_click_only_while_its_summary_is_read(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let list = gpui::ListState::new(3, gpui::ListAlignment::Top, px(800.));
        let folded = Rc::new(RefCell::new(Vec::new()));
        let (chat, cx) = cx.add_window_view(|_, _| Chat { list: list.clone(), folded: folded.clone() });
        let mut click_top = |item_ix, offset: f32| {
            list.scroll_to(gpui::ListOffset { item_ix, offset_in_item: px(offset) });
            chat.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            cx.simulate_click(point(px(40.), px(12.)), gpui::Modifiers::default());
            folded.take()
        };
        // (its mark at the top, its heading under it; then being read, to near its end; then past)
        assert_eq!(click_top(1, 0.), [0; 0]);
        assert_eq!(click_top(1, 400.), [1]);
        assert_eq!(click_top(1, 2900.), [1]);
        assert_eq!(click_top(2, 100.), [0; 0]);
        // (the wheel over it scrolls the chat)
        click_top(1, 400.);
        cx.simulate_event(gpui::ScrollEvent {
            position: point(px(40.), px(12.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-50.))),
            ..Default::default()
        });
        assert_eq!(list.logical_scroll_top().offset_in_item, px(450.));
    }
}
