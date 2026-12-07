//! Desktop protocol client and shared application and view state.

pub mod ask_card;
pub mod banners;
pub mod chat;
pub mod chat_chrome;
pub mod code_view;
pub mod composer;
pub mod connection;
pub mod copy;
pub mod desktop;
pub mod dialogs;
pub mod disk;
mod files;
pub mod find;
pub mod format;
pub mod glossary;
pub mod groups;
pub mod header;
pub mod read_only;
pub mod hosts;
pub mod model_menus;
pub mod models;
pub mod network;
pub mod notify;
pub mod session_menu;
pub mod shortcuts;
pub mod state;
pub mod status;
pub mod tabs;
pub mod tiles;
pub mod transcript;
pub mod update_bar;

pub use baude_wire as wire;
