//! Meta shell (metashell.MetaShell): Ctrl+/ opens a one-line minibuffer under the main area to ask Meta. schema/ui MetaShell.region.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use super::{Shell, skin::Skin, view::Metrics};

#[derive(Default)]
pub(super) struct MetashellState {}

impl MetashellState {
    pub(super) fn new(_window: &mut Window, _cx: &mut Context<Shell>) -> Self {
        Self::default()
    }
}

impl Shell {
    /// Drawn in the main area (or, for Meta shell, under it) while it's shown.
    pub(super) fn metashell_view(
        &mut self,
        _skin: &Rc<Skin>,
        _metrics: Metrics,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().size_full().into_any_element()
    }
}
