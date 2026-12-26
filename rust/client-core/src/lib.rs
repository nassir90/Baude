//! Baude's protocol client and shared application and view state, for every frontend: the desktop ones
//! natively, and the web one in WebAssembly.

pub mod access;
pub mod account_picker;
#[cfg(not(target_arch = "wasm32"))]
pub mod app_list;
pub mod counters;
#[cfg(not(target_arch = "wasm32"))]
pub mod crash;
// (what looks at a window's thread is macOS's alone)
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub mod freezes;
pub mod encoded;
#[cfg(not(target_arch = "wasm32"))]
pub mod pictures;
#[cfg(not(target_arch = "wasm32"))]
pub mod app_start;
#[cfg(not(target_arch = "wasm32"))]
pub mod app_update;
#[cfg(not(target_arch = "wasm32"))]
pub mod chat_login;
pub mod chat_tiles;
pub mod wells;
pub mod filesend;
pub mod folder_browser;
pub mod folders;
#[cfg(not(target_arch = "wasm32"))]
pub mod paste;
#[cfg(not(target_arch = "wasm32"))]
pub mod bot_settings;
pub mod butterbench;
pub mod botmemory;
pub mod boxdraft;
pub mod chat;
#[cfg(not(target_arch = "wasm32"))]
pub mod chat_line;
#[cfg(not(target_arch = "wasm32"))]
pub mod code_apart;
#[cfg(not(target_arch = "wasm32"))]
pub mod wedged;
#[cfg(not(target_arch = "wasm32"))]
pub mod code_context;
#[cfg(not(target_arch = "wasm32"))]
pub mod code_view;
pub mod codex_relay;
pub mod composer;
pub mod markdown_box;
pub mod connection;
pub mod copy;
pub mod db_view;
pub mod deps_page;
pub mod desktop;
#[cfg(not(target_arch = "wasm32"))]
pub mod disk;
#[cfg(not(target_arch = "wasm32"))]
pub mod dock;
pub mod macos_cursor;
#[cfg(target_os = "macos")]
pub mod mac_input;
#[cfg(not(target_arch = "wasm32"))]
pub mod docs;
pub mod dots;
#[cfg(not(target_arch = "wasm32"))]
pub mod opening;
pub mod follow;
pub mod keys;
pub mod kube_contexts;
pub mod kube_view;
pub mod sender;
#[cfg(not(target_arch = "wasm32"))]
pub mod emission;
#[cfg(not(target_arch = "wasm32"))]
pub mod feedback;
#[cfg(not(target_arch = "wasm32"))]
pub mod fixes_page;
#[cfg(not(target_arch = "wasm32"))]
mod files;
#[cfg(not(target_arch = "wasm32"))]
pub mod find;
pub mod fonts;
pub mod glow;
pub mod history;
pub mod left;
pub mod mirror;
#[cfg(not(target_arch = "wasm32"))]
pub mod notify;
pub mod size;
#[cfg(not(target_arch = "wasm32"))]
pub mod slash;
pub mod host_ask;
pub mod host_filter;
pub mod hosts;
pub mod inbox;
pub mod inboxask;
/// What ⌘K and the @ list search: every host's chats and the open folder's names, ranked as typed.
#[cfg(not(target_arch = "wasm32"))]
pub mod ref_search;
#[cfg(not(target_arch = "wasm32"))]
pub mod folder_names;
pub mod mesh_card;
/// What in a reply's text is a link: web addresses, and paths of files that exist.
#[cfg(not(target_arch = "wasm32"))]
pub mod links;
#[cfg(not(target_arch = "wasm32"))]
pub mod pull_links;
/// An HTML file linked in a chat opened as a page: this machine's in the browser, another host's served here
/// through it and opened in Emission (BaudeInternal#695).
#[cfg(not(target_arch = "wasm32"))]
pub mod html_links;
/// The pictures, videos, sounds and PDFs a reply links, shown with it.
#[cfg(not(target_arch = "wasm32"))]
pub mod linked_media;
/// Another host's files looked for, and brought here to be shown.
#[cfg(not(target_arch = "wasm32"))]
pub mod host_files;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_stream;
/// Images, PDFs and paths attached to a message as it's written.
#[cfg(not(target_arch = "wasm32"))]
pub mod attach;
#[cfg(not(target_arch = "wasm32"))]
pub mod lines;
#[cfg(not(target_arch = "wasm32"))]
pub mod main_menu;
#[cfg(not(target_arch = "wasm32"))]
pub mod markdown_page;
#[cfg(not(target_arch = "wasm32"))]
pub mod mesh_versions;
#[cfg(not(target_arch = "wasm32"))]
pub mod meta;
#[cfg(not(target_arch = "wasm32"))]
pub mod meta_access;
#[cfg(not(target_arch = "wasm32"))]
pub mod meta_forms;
pub mod meta_talk;
#[cfg(not(target_arch = "wasm32"))]
pub mod meta_models;
#[cfg(not(target_arch = "wasm32"))]
pub mod meta_themes;
pub mod meta_settings;
pub mod models;
pub mod provider_picker;
pub mod network;
pub mod prefs;
pub mod operators;
pub mod outbox;
pub mod presence;
pub mod panes;
pub mod queue;
pub mod held;
pub mod reach;
pub mod reader;
pub mod resend;
#[cfg(not(target_arch = "wasm32"))]
pub mod unsent;
pub mod usage;
#[cfg(not(target_arch = "wasm32"))]
pub mod record_launch;
pub mod resources;
#[cfg(not(target_arch = "wasm32"))]
pub mod restart;
pub mod revert;
pub mod restart_status;
pub mod row_menu;
#[cfg(not(target_arch = "wasm32"))]
pub mod review;
pub mod rt;
pub mod side_panel;
pub mod startup;
pub mod state;
pub mod subscriptions;
#[cfg(not(target_arch = "wasm32"))]
pub mod telemetry_events;
pub mod telemetry_page;
#[cfg(not(target_arch = "wasm32"))]
pub mod terminal;
#[cfg(not(target_arch = "wasm32"))]
pub mod themes;
pub mod tool_view;
#[cfg(not(target_arch = "wasm32"))]
pub mod transcript_report;
#[cfg(not(target_arch = "wasm32"))]
pub mod transcript_search;
#[cfg(not(target_arch = "wasm32"))]
pub mod unsaved_pages;
#[cfg(not(target_arch = "wasm32"))]
pub mod warm;
pub mod when;

pub use baude_wire as wire;
#[cfg(not(target_arch = "wasm32"))]
pub mod record;
#[cfg(not(target_arch = "wasm32"))]
pub mod voice_route;
#[cfg(not(target_arch = "wasm32"))]
pub mod frame;

/// The acceptance checks (rust/parity/checks/, a file each, and the older ones in checks.jsonl): each has the id its
/// file is named for, and no two share one (two PRs merged at once both took C-839, 2026-12-17). Here so every worker's
/// usual `cargo test -p client-core --lib` catches it before a merge.
#[cfg(test)]
mod parity_checks {
    #[test]
    fn no_two_checks_share_an_id() {
        let parity = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../parity");
        let mut checks = Vec::new();
        for (n, line) in std::fs::read_to_string(parity.join("checks.jsonl")).unwrap().lines().enumerate() {
            if !line.trim().is_empty() {
                checks.push((format!("checks.jsonl line {}", n + 1), line.to_owned(), None));
            }
        }
        for file in std::fs::read_dir(parity.join("checks")).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue; // (Finder's .DS_Store)
            }
            let stem = name.strip_suffix(".json").unwrap_or_else(|| panic!("checks/{name}: not a .json file"));
            let text = std::fs::read_to_string(&path).unwrap();
            checks.push((format!("checks/{name}"), text, Some(stem.to_owned())));
        }
        let mut seen = std::collections::BTreeMap::new();
        for (at, text, named) in checks {
            let row: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{at}: {e}"));
            let id = row["id"].as_str().unwrap_or_else(|| panic!("{at}: no id")).to_owned();
            if let Some(named) = named {
                assert_eq!(id, named, "{at}: a check's file is named for its id");
            }
            if let Some(first) = seen.insert(id.clone(), at.clone()) {
                panic!("{id} is in {first} and {at}: give the newer one another id");
            }
        }
    }
}
