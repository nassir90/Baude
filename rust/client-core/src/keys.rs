//! The keys every app's boxes share: what sends or submits what's typed in one (BaudeInternal#643, #644).

/// Whether a key sends what's in a box (the chat's, a side question's, a dialog's): Enter with ⌘ on a Mac, or with
/// Ctrl anywhere. Enter alone is a new line.
pub fn submits(enter: bool, command: bool, control: bool) -> bool {
    enter && (control || (cfg!(target_os = "macos") && command))
}

/// The send key as the app shows it: ⌘↩ on a Mac, Ctrl+Enter elsewhere (composer.send_key_mac, composer.send_key).
pub fn submit_key() -> String {
    crate::copy::say(
        if cfg!(target_os = "macos") { "composer.send_key_mac" } else { "composer.send_key" },
        &[],
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn enter_alone_is_a_new_line() {
        assert!(!super::submits(true, false, false));
        assert!(super::submits(true, false, true));
        assert_eq!(super::submits(true, true, false), cfg!(target_os = "macos"));
        assert!(!super::submits(false, true, true));
    }
}
