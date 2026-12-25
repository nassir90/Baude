//! What an app asks or says with `Window::prompt`, drawn as Baude's own questions are (prefs_kit::alert) where the
//! system draws none itself: GPUI's on Linux is a white box only a click answers (BaudeInternal#827).
//!
//! Enter gives the first answer, as the system's do elsewhere (a question whose answer can't be taken back has Cancel
//! first); Escape cancels; Tab goes round the buttons.

use gpui::{
    AnyElement, App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, PromptButton, PromptHandle, PromptLevel, PromptResponse, Render, RenderablePromptHandle,
    SharedString, Styled as _, Window, div,
};
use gpui_kit::ActiveTheme as _;

use crate::prefs_kit::{self as kit, Look, Response};

/// Every prompt of this app's drawn so.
pub fn init(cx: &mut App) {
    cx.set_prompt_builder(asked);
}

fn asked(
    _: PromptLevel,
    heading: &str,
    body: Option<&str>,
    answers: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let view = cx.new(|cx| Asked {
        heading: heading.to_owned().into(),
        body: body.map(|b| b.to_owned().into()),
        answers: answers.to_vec(),
        focus: cx.focus_handle(),
    });
    handle.with_view(view, window, cx)
}

struct Asked {
    heading: SharedString,
    body: Option<SharedString>,
    answers: Vec<PromptButton>,
    focus: FocusHandle,
}

/// The answer Escape gives: Cancel, or the only one there is.
fn cancels(answers: &[PromptButton]) -> Option<usize> {
    answers.iter().position(PromptButton::is_cancel).or((answers.len() == 1).then_some(0))
}

/// How an answer's button looks: the first the main one; with Cancel first, the others can't be taken back.
fn looks(answers: &[PromptButton], i: usize) -> Response {
    match (answers[i].is_cancel(), i) {
        (true, _) => Response::Plain,
        (_, 0) => Response::Suggested,
        _ if answers[0].is_cancel() => Response::Destructive,
        _ => Response::Plain,
    }
}

/// Whether the answers fit side by side at the card's foot, each given the same width.
fn fits(answers: &[PromptButton]) -> bool {
    answers.iter().all(|a| a.label().chars().count() * answers.len() <= 44)
}

impl Asked {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let answer = match event.keystroke.key.as_str() {
            "tab" => {
                kit::tab_in_dialog(&self.focus, !event.keystroke.modifiers.shift, window, cx);
                return cx.stop_propagation();
            }
            _ if event.is_held => None,
            "escape" => cancels(&self.answers),
            // (a button with the focus takes its own Enter)
            "enter" if self.focus.is_focused(window) => Some(0),
            _ => None,
        };
        if let Some(answer) = answer {
            cx.stop_propagation();
            cx.emit(PromptResponse(answer));
        }
    }
}

impl Render for Asked {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let button = |i: usize| {
            kit::response(("answer", i), self.answers[i].label().clone(), looks(&self.answers, i))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(i))))
        };
        let (cancel, others): (Vec<_>, Vec<_>) = (0..self.answers.len()).partition(|i| self.answers[*i].is_cancel());
        // (Cancel, then the others, side by side; where they don't fit so, a list over it)
        let (list, foot) = if !cancel.is_empty() && !fits(&self.answers) { (others, cancel) } else { (vec![], [cancel, others].concat()) };
        let list = (!list.is_empty()).then(|| {
            kit::column().gap(gpui::px(8.)).children(list.into_iter().map(|i| button(i).w_full().flex_none())).into_any_element()
        });
        let foot: Vec<AnyElement> = foot.into_iter().map(|i| button(i).into_any_element()).collect();
        // (drawn beside the window's Root, not in it: its font and colour said again, and kept off its shadow)
        let edge = gpui_kit::window_paddings(window);
        div()
            .id("asked")
            .size_full()
            .occlude()
            .track_focus(&self.focus)
            .tab_group()
            .on_key_down(cx.listener(Self::key))
            .font_family(cx.theme().font_family.clone())
            .text_color(cx.theme().foreground)
            .pt(edge.top)
            .pr(edge.right)
            .pb(edge.bottom)
            .pl(edge.left)
            .child(div().relative().size_full().child(kit::alert("asked-card", self.heading.clone(), self.body.clone(), list, foot, 420., look)))
    }
}

impl EventEmitter<PromptResponse> for Asked {}

impl Focusable for Asked {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::{cell::Cell, rc::Rc};

    struct Behind(FocusHandle, Rc<Cell<u32>>);
    impl Render for Behind {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let heard = self.1.clone();
            div().size_full().track_focus(&self.0).on_key_down(move |_, _, _| heard.set(heard.get() + 1))
        }
    }

    /// What's answered to a question with these answers once keys are pressed (none: it's still asked).
    fn answered(cx: &mut VisualTestContext, answers: &[&str], keys: &'static str) -> Option<usize> {
        let mut asked = cx.update(|window, cx| window.prompt(PromptLevel::Warning, "Clear history?", Some("It can't be undone."), answers, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        // (a button's pressed as the key comes up)
        let last = gpui::Keystroke::parse(keys.rsplit(' ').next().unwrap()).unwrap();
        cx.simulate_event(gpui::KeyUpEvent { keystroke: last });
        cx.run_until_parked();
        let got = asked.try_recv().ok().flatten();
        assert_eq!(cx.update(|window, _| window.has_active_prompt()), got.is_none(), "gone once answered");
        got
    }

    /// Given a question or a message over a window, when Enter or Escape is pressed, then it's answered as the system's
    /// own is, nothing behind it hears the key, and what had the focus has it again (BaudeInternal#827).
    #[gpui::test]
    fn enter_and_escape_answer_a_question(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
        });
        let heard = Rc::new(Cell::new(0));
        let behind = cx.update(|cx| cx.focus_handle());
        let view = Behind(behind.clone(), heard.clone());
        let (_, cx) = cx.add_window_view(|window, cx| gpui_kit::Root::new(cx.new(|_| view), window, cx));
        cx.update(|window, cx| window.focus(&behind, cx));
        cx.run_until_parked();

        assert_eq!(answered(cx, &["OK"], "enter"), Some(0));
        assert_eq!(answered(cx, &["OK"], "escape"), Some(0));
        let clear = ["Cancel", "Clear History"];
        assert_eq!(answered(cx, &clear, "escape"), Some(0));
        assert_eq!(answered(cx, &clear, "enter"), Some(0), "never what can't be taken back, unless it's picked");
        assert_eq!(answered(cx, &clear, "tab tab enter"), Some(1));
        let fill = ["Fill rowan", "Fill hazel", "Fill ash", "Cancel"];
        assert_eq!(answered(cx, &fill, "enter"), Some(0));
        assert_eq!(answered(cx, &fill, "escape"), Some(3));
        assert!(fits(&clear.map(PromptButton::from)) && !fits(&["Fill rowan@garden.example", "Cancel"].map(PromptButton::from)));
        assert_eq!(heard.get(), 0);
        assert!(cx.update(|window, _| behind.is_focused(window)));
        assert_eq!(answered(cx, &clear, "x"), None);
    }
}
