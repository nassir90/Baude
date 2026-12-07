//! Ongoing Feedback's page (fixview.FixesPage): schema/ui OngoingFeedback.page.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use super::{Shell, skin::Skin, view::Metrics};

#[derive(Default)]
pub(super) struct FeedbackState {}

impl FeedbackState {
    pub(super) fn new(_window: &mut Window, _cx: &mut Context<Shell>) -> Self {
        Self::default()
    }
}

impl Shell {
    /// One of a scene's --do actions on Ongoing Feedback.
    pub(super) fn feedback_act(&mut self, _what: &str, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Drawn in the main area (or, for Meta shell, under it) while it's shown.
    pub(super) fn feedback_view(
        &mut self,
        _skin: &Rc<Skin>,
        _metrics: Metrics,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().size_full().into_any_element()
    }
}
