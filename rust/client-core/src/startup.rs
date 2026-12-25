//! What Baude's companion programs (Emission, Multiplex, Record) do alike as they start: a window's size read from
//! their command line, a virtual display made where there's none, and (Baude too) a graphics driver that can't draw
//! their windows left out.

#[cfg(target_os = "linux")]
pub use graphics::{can_draw as graphics_can_draw, ours as graphics_ours};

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

/// Mesa's software Vulkan driver (lavapipe: what draws where there's no graphics card) sends an X11 window 24-bit
/// pictures whatever its depth up to Mesa 23.3, and GPUI's windows are 32-bit: each is refused, and the window stays
/// black (BaudeInternal#789: Debian 12, Ubuntu 22.04). With it left out GPUI draws by OpenGL there, in software too.
#[cfg(target_os = "linux")]
mod graphics {
    use std::{
        env, fs,
        ffi::OsString,
        path::{Path, PathBuf},
    };

    /// What Vulkan takes its drivers from in place of looking for them: their manifests, a colon between each. The
    /// second's its newer name, which wins.
    const DRIVERS: [&str; 2] = ["VK_ICD_FILENAMES", "VK_DRIVER_FILES"];
    /// The Vulkan headers' version of Mesa 24.0, the first that's right: a manifest's api_version ends in it.
    const RIGHT: u32 = 274;

    /// Set beside it (to 1): the choice is this one's, not a person's.
    const OURS: &str = "BAUDE_GRAPHICS_DRIVERS";

    #[derive(serde::Deserialize)]
    struct Manifest {
        #[serde(rename = "ICD")]
        icd: Driver,
    }

    #[derive(serde::Deserialize)]
    struct Driver {
        library_path: String,
        api_version: String,
    }

    impl Driver {
        fn cant_draw(&self) -> bool {
            self.library_path.contains("vulkan_lvp") && self.api_version.rsplit('.').next().and_then(|v| v.parse().ok()).is_some_and(|v: u32| v < RIGHT)
        }
    }

    /// The driver that can't draw a window left out, if it's here. For the start of a program that has windows, before
    /// any thread of its own is started.
    pub fn can_draw() {
        // (one made before a restart, or by the program that started this one: made again, as the drivers are now)
        for key in ours() {
            // SAFETY: before any thread that reads them is started.
            unsafe { env::remove_var(key) };
        }
        let set = |key: &str| env::var_os(key).filter(|v| !v.is_empty());
        // (a Wayland window's pictures are right, and drivers someone has picked stay picked)
        if set("DISPLAY").is_none() || ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().chain(&DRIVERS).any(|key| set(key).is_some()) {
            return;
        }
        if let Some(others) = others(&folders(set), set("VK_ADD_DRIVER_FILES")) {
            // SAFETY: as above.
            unsafe {
                env::set_var(DRIVERS[0], others);
                env::set_var(OURS, "1");
            }
        }
    }

    /// What can_draw set here, or in the program that started this one. Not for the programs run in a terminal, or a
    /// host that runs them: their drivers are the system's own.
    pub fn ours() -> &'static [&'static str] {
        if env::var_os(OURS).is_some() { &[DRIVERS[0], OURS] } else { &[] }
    }

    /// Where Vulkan looks for manifests, in its order.
    fn folders(set: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
        let home = |key: &str, under: &str| set(key).map(PathBuf::from).or_else(|| Some(PathBuf::from(set("HOME")?).join(under)));
        let each = |key: &str, or: &str| env::split_paths(&set(key).unwrap_or_else(|| or.into())).collect::<Vec<_>>();
        home("XDG_CONFIG_HOME", ".config")
            .into_iter()
            .chain(each("XDG_CONFIG_DIRS", "/etc/xdg"))
            .chain(["/usr/local/etc".into(), "/etc".into()])
            .chain(home("XDG_DATA_HOME", ".local/share"))
            .chain(each("XDG_DATA_DIRS", "/usr/local/share:/usr/share"))
            .map(|at| at.join("vulkan/icd.d"))
            .collect()
    }

    /// The manifests in folders but those of drivers that can't draw; None: there's none of those. After any added to
    /// them by name, which Vulkan reads no more once it's given a list.
    fn others(folders: &[PathBuf], added: Option<OsString>) -> Option<OsString> {
        let all: Vec<PathBuf> = folders
            .iter()
            .flat_map(|folder| fs::read_dir(folder).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .collect();
        let cant = |path: &Path| fs::read(path).ok().and_then(|text| serde_json::from_slice::<Manifest>(&text).ok()).is_some_and(|m| m.icd.cant_draw());
        let (left_out, mut kept): (Vec<PathBuf>, Vec<PathBuf>) = all.into_iter().partition(|path| cant(path));
        if left_out.is_empty() {
            return None;
        }
        kept.splice(..0, added.iter().flat_map(env::split_paths));
        if kept.is_empty() {
            // (nothing at all would be: look for them)
            kept.push("/dev/null".into());
        }
        env::join_paths(kept).ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn manifest(folder: &Path, name: &str, version: &str) -> PathBuf {
            fs::create_dir_all(folder).unwrap();
            let path = folder.join(format!("{name}_icd.x86_64.json"));
            fs::write(&path, format!(r#"{{"ICD": {{"api_version": "{version}", "library_path": "/usr/lib/libvulkan_{name}.so"}}, "file_format_version": "1.0.0"}}"#)).unwrap();
            path
        }

        #[test]
        fn a_software_driver_too_old_to_draw_is_left_out_and_every_other_kept() {
            let at = tempfile::tempdir().unwrap();
            let (system, card) = (at.path().join("share"), at.path().join("etc"));
            let folders = [card.clone(), at.path().join("none"), system.clone()];
            assert_eq!(others(&folders, None), None);
            let radeon = manifest(&system, "radeon", "1.3.230");
            assert_eq!(others(&folders, None), None);
            // (Debian 12's, Ubuntu 22.04's; then Mesa 24.0's and Debian 13's)
            for old in ["1.1.230", "1.1.255"] {
                manifest(&system, "lvp", old);
                assert_eq!(others(&folders, None), Some(radeon.clone().into_os_string()));
            }
            let nvidia = manifest(&card, "nvidia", "1.3.242");
            assert_eq!(others(&folders, None), Some(env::join_paths([&nvidia, &radeon]).unwrap()));
            for new in ["1.3.274", "1.4.305"] {
                manifest(&system, "lvp", new);
                assert_eq!(others(&folders, None), None);
            }
            manifest(&system, "lvp", "1.1.230");
            assert_eq!(others(&folders, Some("/a.json:/b.json".into())), Some(env::join_paths(["/a.json".as_ref(), "/b.json".as_ref(), nvidia.as_path(), &radeon]).unwrap()));
            // (alone: none's named, not no names)
            fs::remove_file(nvidia).unwrap();
            fs::remove_file(radeon).unwrap();
            manifest(&system, "lvp", "1.1.230");
            assert_eq!(others(&folders, None), Some("/dev/null".into()));
        }

        #[test]
        fn manifests_are_looked_for_where_vulkan_does() {
            let at = |set: &'static [(&'static str, &'static str)]| -> Vec<String> {
                let set = |key: &str| set.iter().find(|(k, _)| *k == key).map(|(_, v)| OsString::from(v));
                folders(set).iter().map(|f| f.to_string_lossy().trim_end_matches("/vulkan/icd.d").to_owned()).collect()
            };
            assert_eq!(at(&[("HOME", "/h")]), ["/h/.config", "/etc/xdg", "/usr/local/etc", "/etc", "/h/.local/share", "/usr/local/share", "/usr/share"]);
            assert_eq!(at(&[("XDG_DATA_DIRS", "/a:/b"), ("XDG_DATA_HOME", "/d")]), ["/etc/xdg", "/usr/local/etc", "/etc", "/d", "/a", "/b"]);
        }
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
