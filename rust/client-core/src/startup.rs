//! What Baude's companion programs (Emission, Multiplex, Record) do alike as they start: a window's size read from
//! their command line, and a virtual display made where there's none.

/// --size's WIDTHxHEIGHT, both more than nothing.
pub fn window_size(text: &str) -> Result<(i32, i32), String> {
    text.split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|(w, h): &(i32, i32)| *w > 0 && *h > 0)
        .ok_or_else(|| "Use --size WIDTHxHEIGHT".into())
}

/// The virtual display a program makes for itself.
pub struct VirtualDisplay {
    /// The program, as it's said.
    pub app: &'static str,
    /// Set (to 1) in the run under it, which makes no other.
    pub mark: &'static str,
    pub screen: (u32, u32),
    /// Made whatever display there is (an agent's window isn't put on anyone's screen), not only where there's none.
    pub always: bool,
}

impl VirtualDisplay {
    fn wanted(&self, set: impl Fn(&str) -> bool) -> bool {
        !set(self.mark) && (self.always || !(set("DISPLAY") || set("WAYLAND_DISPLAY")))
    }

    /// On Linux, where one's wanted: this run again under it (xvfb-run), or why it can't be. None: carry on as it is.
    pub fn start(&self) -> Option<String> {
        if !cfg!(target_os = "linux") || !self.wanted(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty())) {
            return None;
        }
        self.run_again()
    }

    #[cfg(unix)]
    fn run_again(&self) -> Option<String> {
        use std::os::unix::process::CommandExt;
        let app = self.app;
        let Ok(me) = std::env::current_exe() else { return Some(format!("{app}: no display")) };
        let (w, h) = self.screen;
        let error = std::process::Command::new("xvfb-run")
            .args(["--auto-servernum", &format!("--server-args=-screen 0 {w}x{h}x24")])
            .arg(me)
            .args(std::env::args_os().skip(1))
            .env(self.mark, "1")
            .env("GDK_BACKEND", "x11")
            .exec();
        Some(format!("{app} needs a display, or xvfb-run to make one: {error}"))
    }

    #[cfg(not(unix))]
    fn run_again(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_two_numbers_more_than_nothing() {
        assert_eq!(window_size("1280x800"), Ok((1280, 800)));
        for bad in ["", "1280", "1280x", "0x800", "1280x-1", "axb"] {
            assert!(window_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_display_is_made_once_and_only_where_theres_none_unless_always() {
        let one = |always| VirtualDisplay { app: "Emission", mark: "MARK", screen: (1, 1), always };
        let with = |there: &'static [&'static str]| move |k: &str| there.contains(&k);
        assert!(one(false).wanted(with(&[])));
        assert!(!one(false).wanted(with(&["DISPLAY"])));
        assert!(!one(false).wanted(with(&["WAYLAND_DISPLAY"])));
        assert!(one(true).wanted(with(&["DISPLAY"])));
        assert!(!one(true).wanted(with(&["MARK"])));
    }
}
