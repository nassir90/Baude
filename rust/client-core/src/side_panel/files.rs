//! The Files page (sidepanel.FilesPage, schema/ui/Files.panel.json).

use serde::{Deserialize, Serialize};

/// What the Files page keeps per chat: the folders open and the gallery toggle.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatFiles {
    pub open: Vec<String>,
    pub gallery: bool,
}
