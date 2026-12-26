//! GPUI adapters for the shared Baude desktop models.

#[cfg(all(feature = "gpui", target_os = "macos"))]
pub mod large_blocks;
#[cfg(all(feature = "gpui", target_os = "macos"))]
#[global_allocator]
static ALLOCATOR: large_blocks::LargeBlocks = large_blocks::LargeBlocks;

#[cfg(feature = "gpui")]
pub mod assets;
#[cfg(feature = "gpui")]
pub mod fonts;
#[cfg(feature = "gpui")]
pub mod app_window;
#[cfg(feature = "gpui")]
pub mod scene;
#[cfg(feature = "gpui")]
pub mod theme;
#[cfg(feature = "gpui")]
pub mod accent;
#[cfg(feature = "gpui")]
pub mod header;
#[cfg(feature = "gpui")]
pub mod alert;
#[cfg(feature = "gpui")]
pub mod asked;
#[cfg(feature = "gpui")]
pub mod snapshot;
#[cfg(feature = "gpui")]
pub mod steps;
#[cfg(feature = "gpui")]
pub mod term;
#[cfg(feature = "gpui")]
pub mod term_bots;
#[cfg(feature = "gpui")]
pub mod term_pane;
#[cfg(feature = "gpui")]
pub mod term_view;
/// ☰ → Docker, Kubernetes and Databases: Baude's views, for Baude's window and Record's.
#[cfg(feature = "gpui")]
pub mod resources;

/// GPUI's own warnings and errors (a window it couldn't draw, a font it couldn't load) on stderr; RUST_LOG for more.
#[cfg(feature = "gpui")]
pub fn log_to_stderr() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).try_init();
}

#[cfg(feature="gpui")]
pub mod emission;

#[cfg(feature = "gpui")]
pub mod faces;
#[cfg(feature = "gpui")]
pub mod sidebar_tree;
#[cfg(feature = "gpui")]
pub mod fields;
#[cfg(feature = "gpui")]
pub mod host_list;
#[cfg(feature = "gpui")]
pub mod markdown_style;
#[cfg(feature = "gpui")]
pub mod markdown_file;
#[cfg(feature = "gpui")]
pub mod link_menu;
#[cfg(feature = "gpui")]
pub mod tab_strip;
#[cfg(feature = "gpui")]
pub mod code_view;
#[cfg(feature = "gpui")]
pub mod page_editor;
/// Settings' and the dialogs' pieces, as libadwaita draws them: Baude's Settings and Record's.
pub mod prefs_kit;

pub mod words;
/// A window grabbed as a PNG (a feedback note's capture).
pub mod capture;
/// Send Feedback…: Baude's dialog, captures and Mark Regions, for Baude's window and Record's.
pub mod feedback_ui;
/// ☰ → Ongoing Feedback: Baude's page, for Baude's window and Record's.
pub mod fixes_ui;
/// The @ list over a box, and the row every list of names draws: Baude's chat box and Record's pages.
#[cfg(feature = "gpui")]
pub mod ref_list;
/// Where a chat's being read, kept as its width changes: Record's reader.
#[cfg(feature = "gpui")]
pub mod reading_place;
#[cfg(feature = "gpui")]
pub mod wheel_glide;
#[cfg(feature = "gpui")]
pub mod menu_ui;
#[cfg(feature = "gpui")]
pub mod missing;
#[cfg(feature = "gpui")]
pub mod outside;
#[cfg(feature = "gpui")]
pub mod app_dialogs_ui;
pub mod update_dialog;
#[cfg(feature = "gpui")]
pub mod browser_pane;
/// Signal in a chat's window: names linked in replies, their popovers, the Signal page (Baude's chat, Record's reader).
#[cfg(feature = "gpui")]
pub mod signal_ui;
/// Pull requests' links as pills.
pub mod link_pills;
/// Settings' rows as Baude draws them, Baude's window's and Record's.
#[cfg(feature = "gpui")]
pub mod settings_ui;
/// The model palette (a search over the models by family): Baude's header's and both apps' Settings → Meta.
pub mod model_palette;
/// The one searchable list to pick from.
pub mod pick_list;
/// Settings' host pages (Subscriptions, Dependencies, Telemetry, Access), Baude's and Record's.
pub mod host_pages;
/// Access, a chat's Share, Operator and Usage.
pub mod operators_ui;
/// What opening a long conversation in Meta costs, Baude's and Record's.
#[cfg(feature = "snapshot")]
pub mod opening_probe;
/// A conversation's rows in a list, only what's in sight laid out: Baude's, and Record's Meta.
#[cfg(feature = "gpui")]
pub mod talk_list;
/// Find in a conversation (⌘F), Baude's and Record's.
pub mod chat_find;
/// A message of yours with its ⟳.
pub mod own_turn;

pub mod meta_forms;
/// Notifications on the desktop, Baude's and Record's.
#[cfg(feature = "gpui")]
pub mod notices;
/// The prompt a chat was started with and where it was compacted, in Baude's chats, Meta's and Record's.
#[cfg(feature = "gpui")]
pub mod chat_marks;
pub mod composer_corner;
pub mod message_box;
/// ⌘K, Baude's and Record's.
pub mod palette;
/// What the apps' pictures from the web are fetched with.
#[cfg(feature = "gpui")]
pub mod http;
/// What a picture's bytes are, for gpui to read.
pub mod picture;
/// Where a chat's picture is from: the link over it, and its menu, Baude's and Record's.
#[cfg(feature = "gpui")]
pub mod picture_links;
#[cfg(all(feature = "gpui", target_os = "macos"))]
pub mod mac_picture;
/// A chat's pictures opened large over the window, Baude's and Record's.
#[cfg(feature = "gpui")]
pub mod large_view;
/// Videos, sounds and PDFs shown and played here: a chat's (what its replies link), Files'.
#[cfg(feature = "gpui")]
pub mod media;
#[cfg(feature = "gpui")]
pub mod looping_video;
#[cfg(feature = "gpui")]
pub mod page_looks;
#[cfg(feature = "gpui")]
pub mod ui;
#[cfg(feature = "gpui")]
pub mod art;
#[cfg(feature = "gpui")]
pub mod skin;
#[cfg(feature = "gpui")]
pub mod working;
#[cfg(feature = "gpui")]
pub mod worn;
#[cfg(feature = "gpui")]
pub mod side_pages;

/// The keys GPUI's again (macOS), a click having come to GPUI's own content: a native page (a WKWebView laid over
/// the window: Emission's, the Browser page's) takes AppKit's first responder as it's clicked, and GPUI makes its view
/// the first responder only as its window's made, so from then on every key went to the page and no GPUI field got
/// any (GTK's Emission gives them back the same way: keys_to_gtk). A click on the page itself is the page's, never
/// GPUI's, so the page keeps them while it's the one used.
#[cfg(feature = "gpui")]
pub fn keys_to_gpui(window: &gpui::Window) {
    #[cfg(target_os = "macos")]
    {
        use objc2::{msg_send, runtime::AnyObject};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::AppKit(raw) = handle.as_raw() else { return };
        // SAFETY: GPUI's own view of this live window, on the main thread (a click's handler).
        unsafe {
            let view = raw.ns_view.as_ptr().cast::<AnyObject>();
            let win: *mut AnyObject = msg_send![view, window];
            if win.is_null() {
                return;
            }
            let first: *mut AnyObject = msg_send![win, firstResponder];
            if first != view {
                let _: objc2::runtime::Bool = msg_send![win, makeFirstResponder: view];
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}
