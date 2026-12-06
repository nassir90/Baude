//! The Git page (gitview.py, schema/ui/Git.panel.json).

use serde::{Deserialize, Serialize};

/// What the Git page keeps per chat (P141): its branches picked, pinned folder, every-branch toggle, open commit,
/// scroll.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatGit {
    pub branches: Vec<String>,
    pub folder: Option<String>,
    pub every_branch: bool,
    pub commit: Option<String>,
    pub scroll: f64,
}
