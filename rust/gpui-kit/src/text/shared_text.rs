//! (Baude) Text drawn as it's given (its own colours, no Markdown read into it) under the shared selection across
//! views (hooks::set_shared_selection), as a shared TextView's paragraphs are: a code box's text (an output, a file, a
//! diff) selected and copied by the same drag as the Markdown around it.

use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, GlobalElementId, HighlightStyle, InspectorElementId,
    IntoElement as _, LayoutId, Pixels, SharedString, Window,
};

use super::{
    inline::{Inline, InlineState},
    text_view::TextViewState,
};
use crate::global_state::GlobalState;

/// Text with its highlights, selectable by the shared selection.
pub struct SharedText {
    id: ElementId,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    mono: Vec<Range<usize>>,
    /// A line of the lines around it (copied with one line break between, as a code box's): else a paragraph of its
    /// own (a blank line between).
    lines: bool,
    pills: Vec<super::PlacedPill>,
    moves: Option<std::rc::Rc<super::Moves>>,
    inline: Arc<Mutex<InlineState>>,
    state: Entity<TextViewState>,
}

impl SharedText {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let id: ElementId = id.into();
        let state = window.use_keyed_state(SharedString::from(format!("{id}/shared-text")), cx, |_, cx| {
            TextViewState::new(cx)
        });
        let inline = Arc::new(Mutex::new(InlineState::default()));
        inline.lock().expect("fresh").set_text(text.into());
        Self { id, highlights, mono: Vec::new(), lines: true, pills: Vec::new(), moves: None, inline, state }
    }

    /// These ranges in the code font (a highlight can't change the font): laid out as the same text drawn with them.
    pub fn mono(mut self, ranges: Vec<Range<usize>>) -> Self {
        self.mono = ranges;
        self
    }

    /// Its links that are pills, written into its text already (place_pills).
    pub fn pills(mut self, pills: Vec<super::PlacedPill>, moves: super::Moves) -> Self {
        self.pills = pills;
        self.moves = Some(std::rc::Rc::new(moves));
        self
    }

    /// Whether it's a line of the lines around it (true, as a code box's), or a paragraph of its own.
    pub fn lines(mut self, lines: bool) -> Self {
        self.lines = lines;
        self
    }
}

impl Element for SharedText {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut inner = Inline::new(self.id.clone(), self.inline.clone(), vec![], self.highlights.clone())
            .mono(self.mono.clone())
            .placed(self.pills.clone(), self.moves.clone())
            .into_any_element();
        let layout = inner.request_layout(window, cx);
        (layout, inner)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        inner: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        inner.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        inner: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let entity = window.current_view();
        self.state.update(cx, |state, _| state.set_shared(entity, bounds));
        GlobalState::global_mut(cx).text_view_state_stack.push(self.state.clone());
        super::hooks::painting_lines(self.lines);
        inner.paint(window, cx);
        super::hooks::painting_lines(false);
        GlobalState::global_mut(cx).text_view_state_stack.pop();
    }
}
