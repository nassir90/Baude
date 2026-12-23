//! Patterns written where they're used, each compiled once in this process and kept.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use regex::Regex;

/// The pattern, compiled the first time it's asked for. (Kept for good: they're the fixed few the code has.)
pub(crate) fn re(pattern: &'static str) -> &'static Regex {
    static KEPT: LazyLock<Mutex<HashMap<&'static str, &'static Regex>>> = LazyLock::new(Mutex::default);
    KEPT.lock()
        .unwrap()
        .entry(pattern)
        .or_insert_with(|| Box::leak(Box::new(Regex::new(pattern).expect("a pattern of this code's"))))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pattern_is_compiled_once() {
        assert!(std::ptr::eq(super::re(r"^once \d+$"), super::re(r"^once \d+$")));
        assert!(super::re(r"^once \d+$").is_match("once 1"));
    }
}
