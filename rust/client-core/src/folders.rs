//! The user's own folders, as the apps look for them: $HOME, and under it (or where the XDG variables say) what's
//! kept, cached and set.

use std::path::PathBuf;

/// The user's home folder ($HOME, else the system's word for it), else the root.
pub fn home() -> PathBuf {
    set("HOME").or_else(std::env::home_dir).filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| "/".into())
}

/// $XDG_DATA_HOME, else ~/.local/share.
pub fn data() -> PathBuf {
    set("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share"))
}

/// $XDG_CACHE_HOME, else ~/.cache.
pub fn cache() -> PathBuf {
    set("XDG_CACHE_HOME").unwrap_or_else(|| home().join(".cache"))
}

/// $XDG_CONFIG_HOME, else ~/.config.
pub fn config() -> PathBuf {
    set("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config"))
}

/// $XDG_STATE_HOME, else ~/.local/state.
pub fn state() -> PathBuf {
    set("XDG_STATE_HOME").unwrap_or_else(|| home().join(".local/state"))
}

/// The folder a variable names, if it's set to one.
pub fn set(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable).filter(|d| !d.is_empty()).map(PathBuf::from)
}
