//! The Side questions page (schema/ui/SideQuestions.panel.json). Placeholder until its builder draws it.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, Window, div};

use super::super::{Shell, skin::Skin, view::Metrics};

/// What the page keeps while another is shown.
#[derive(Default)]
pub struct State {}

pub fn render(
    _shell: &mut Shell,
    _skin: &Rc<Skin>,
    _metrics: Metrics,
    _window: &mut Window,
    _cx: &mut Context<Shell>,
) -> AnyElement {
    div().into_any_element()
}
