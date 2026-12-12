mod format;
mod inline;
mod node;
mod style;
mod text_view;
mod utils;

use gpui::App;
pub use style::*;
pub use text_view::*;
pub use node::set_web_image_filter;

pub(crate) fn init(cx: &mut App) {
    text_view::init(cx);
}
