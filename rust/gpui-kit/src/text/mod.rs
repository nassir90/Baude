mod passages;
pub use passages::PassageMarks;
mod format;
mod found;
mod hooks;
mod inline;
mod node;
mod shared_text;
mod style;
mod text_view;
mod utils;

use gpui::App;
pub use style::*;
pub use text_view::*;
pub use shared_text::SharedText;
pub use found::{FindMarks, FoundAt, FoundIn, FoundSpot, findable, found_in};
pub use hooks::{PICTURE_CURSOR, WordFinder, ask_word_at, set_code_colours, set_link_finder, set_link_menu, set_link_opener, set_table_words, set_tables_unwrapped, set_picture_opener, set_plain_code_fonts, without_ligatures, set_chat_selection, set_shared_lane, set_shared_selection, shared_pieces, take_word};
pub use node::{pending_picture, set_local_image_filter, set_web_image_filter};

pub(crate) fn init(cx: &mut App) {
    text_view::init(cx);
}
