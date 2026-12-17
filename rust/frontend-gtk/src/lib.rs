//! What the other apps' gtk-rs windows (Multiplex, Emission, Record) share with Baude's: its look (the stylesheet,
//! a theme package over it, its skin and its scene behind the window) and its small widget helpers.

#[cfg(feature = "gtk")]
mod app;
pub use app::snapshot_popovers;
pub use dialogs::{AppWindow, FeedbackHost, changelog, mesh, open_feedback_on, restart_daemon};
pub use fixes_page::FixesPage;
#[cfg(feature = "gtk")]
mod html_links;
#[cfg(feature="gtk")]
mod frames;
#[cfg(feature="gtk")]
mod frame_grid;
#[cfg(feature = "gtk")]
mod attachments;
mod app_update;
mod chat_login;
mod meta_forms;
#[cfg(all(feature = "gtk", target_os = "macos"))]
mod emission_host;
#[cfg(feature = "gtk")]
mod fade_label;
#[cfg(feature = "gtk")]
mod fit_picture;
#[cfg(feature = "gtk")]
use emission_gtk::host_list;
#[cfg(feature = "gtk")]
mod fixes_page;
#[cfg(feature = "gtk")]
mod host_draft;
#[cfg(feature = "gtk")]
pub mod palette;
#[cfg(feature = "gtk")]
mod transcript_search;
#[cfg(feature = "gtk")]
mod slash_list;
#[cfg(feature = "gtk")]
mod model_palette;
#[cfg(feature = "gtk")]
mod pointers;
#[cfg(feature = "gtk")]
mod chat_select;
/// The voice widget (BaudeInternal#667): a call shown on its own while the window doesn't show it.
mod voice_widget;
/// Bookmarks (BaudeInternal#621): Bookmark… on a selection, the Bot's list (Record offers it too).
pub mod bookmarks;
#[cfg(feature = "gtk")]
mod lightbox;
#[cfg(feature = "gtk")]
mod lightbox_flight;
#[cfg(feature = "gtk")]
mod fuzz;
#[cfg(feature = "gtk")]
mod row_menu;
#[cfg(feature = "gtk")]
pub mod chat;
#[cfg(feature = "gtk")]
mod follow;
#[cfg(feature = "gtk")]
mod dialogs;
#[cfg(feature = "gtk")]
mod window_place;
#[cfg(feature = "gtk")]
mod docs_pane;
#[cfg(feature = "gtk")]
mod find;

mod host_ask;

mod inbox;
#[cfg(feature = "gtk")]
pub mod main_menu;
pub mod markdown_input;
#[cfg(feature = "gtk")]
pub mod page_editor;
#[cfg(feature = "gtk")]
pub mod page_box;
#[cfg(feature = "gtk")]
pub mod review_bar;
#[cfg(feature = "gtk")]
mod draft_voice;
#[cfg(feature = "gtk")]
mod main_scene;
#[cfg(feature = "gtk")]
mod meta_page;
pub mod scene;
#[cfg(feature = "gtk")]
mod settings;
pub use settings::size_group;
#[cfg(feature = "gtk")]
pub mod side_panel;
#[cfg(feature = "gtk")]
pub mod sidebar;
#[cfg(feature = "gtk")]
pub mod skin;
#[cfg(feature = "gtk")]
pub mod style;
#[cfg(feature = "gtk")]
#[cfg(not(windows))]
pub mod resources;
#[cfg(feature = "gtk")]
#[cfg(not(windows))]
pub mod terminal;
#[cfg(feature = "gtk")]
pub mod widgets;

#[cfg(feature = "gtk")]
pub fn run() -> std::process::ExitCode {
    app::run()
}
