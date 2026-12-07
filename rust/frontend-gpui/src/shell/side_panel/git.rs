//! The Git page (schema/ui/Git.panel.json). Placeholder until its builder draws it.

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

/// A link to a commit or branch under the pointer (rev, sha): its row lit while it's there, None: unlit
/// (windowsignal.hover_link). The Git page's builder fills this in.
pub fn hover(_shell: &mut Shell, _rev: Option<&str>, _sha: Option<&str>) {}

/// The Git page showing a branch's history (rev) or a commit highlighted (sha), another repository's (folder)
/// (windowsignal.show_git). The Git page's builder fills this in.
pub fn focus(_shell: &mut Shell, _rev: Option<&str>, _sha: Option<&str>, _folder: Option<&str>) {}
