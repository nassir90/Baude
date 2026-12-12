mod format;
mod hooks;
mod inline;
mod node;
mod style;
mod text_view;
mod utils;

use gpui::App;
pub use style::*;
pub use text_view::*;
pub use hooks::{set_code_colours, set_link_finder, set_link_opener, set_shared_selection, shared_pieces};
pub use node::{set_local_image_filter, set_web_image_filter};

pub(crate) fn init(cx: &mut App) {
    text_view::init(cx);
}
