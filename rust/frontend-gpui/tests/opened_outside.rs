//! What Baude opens in the person's own programs on Windows, opened for real (BaudeInternal#842): a file, a page's
//! address, a folder, and the folder of a file to be shown in it. The file's kind and the address's are this test's own,
//! registered for its user to open with this same program, which writes down what it was given; the folders are asked
//! of Explorer.

#[cfg(not(windows))]
fn main() {
    println!("skipped: a Mac's and Linux's openers would come up on the screen of whoever's working there");
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(at) = args.iter().position(|a| a == "--opened") {
        return windows::opened(&args[at + 1], &args[at + 2]);
    }
    windows::ours();
}

#[cfg(windows)]
mod windows {
    use std::{
        io::Write,
        path::Path,
        process::Command,
        time::{Duration, Instant},
    };

    const FILE: &str = "BaudeTestFile";
    const ADDRESS: &str = "baudetest";

    /// This program as what opens them: what it's given, a line of what was opened.
    pub fn opened(to: &str, what: &str) {
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(to).unwrap();
        writeln!(file, "{what}").unwrap();
    }

    fn reg(args: &[&str]) {
        let ran = Command::new("reg").args(args).output().unwrap();
        assert!(ran.status.success(), "reg {args:?}: {}", String::from_utf8_lossy(&ran.stderr));
    }

    fn class(name: &str) -> String {
        format!(r"HKCU\Software\Classes\{name}")
    }

    /// The registered kinds, taken away again.
    struct Registered;

    impl Registered {
        fn new(to: &Path) -> Self {
            // (there before the first's written, so that one's taken away too if the next can't be)
            let registered = Self;
            let command = format!("\"{}\" --opened \"{}\" \"%1\"", std::env::current_exe().unwrap().display(), to.display());
            reg(&["add", &class(".baudetest"), "/ve", "/d", FILE, "/f"]);
            for kind in [FILE, ADDRESS] {
                reg(&["add", &format!(r"{}\shell\open\command", class(kind)), "/ve", "/d", &command, "/f"]);
            }
            reg(&["add", &class(ADDRESS), "/v", "URL Protocol", "/d", "", "/f"]);
            registered
        }
    }

    impl Drop for Registered {
        fn drop(&mut self) {
            for kind in [".baudetest", FILE, ADDRESS] {
                let _ = Command::new("reg").args(["delete", &class(kind), "/f"]).output();
            }
        }
    }

    /// Explorer's windows: each one's folder, then what's selected in it. (That's said, not checked: on GitHub's runner
    /// Explorer selects nothing, whichever of Windows' own ways it's asked, though one selected by hand is read here.)
    fn explorer(then: &str) -> String {
        let script = format!(
            "foreach ($w in @((New-Object -ComObject Shell.Application).Windows())) {{ \
             $w.Document.Folder.Self.Path + ' | ' + (($w.Document.SelectedItems() | % {{ $_.Path }}) -join ', '); {then} }}"
        );
        let ran = Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
        String::from_utf8_lossy(&ran.stdout).into_owned()
    }

    pub fn ours() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        // (Windows' own form of it, not \\?\)
        let home = home.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
        let folder = Path::new(&home).join("a folder");
        let shown = Path::new(&home).join("another");
        let (whole, left) = (Path::new(&home).join("a whole path"), Path::new(&home).join("one left"));
        for made in [&folder, &shown, &whole, &left] {
            std::fs::create_dir(made).unwrap();
        }
        let (file, picked) = (folder.join("a file.baudetest"), shown.join("picked.txt"));
        std::fs::write(&file, "").unwrap();
        std::fs::write(&picked, "").unwrap();
        std::fs::write(shown.join("other.txt"), "").unwrap();
        let said = Path::new(&home).join("said");
        let _registered = Registered::new(&said);

        // (Files writes them with /)
        let written = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let (open, reveal, folder_too) = (written(&file), written(&picked), written(&folder));
        // (as canonicalize gives a chat's folder; and a file that's gone since it was listed)
        let (as_canonical, gone) = (whole.canonicalize().unwrap().to_string_lossy().into_owned(), written(&left.join("gone.txt")));
        assert!(as_canonical.starts_with(r"\\?\"), "{as_canonical}");
        frontend_gpui::app_window::application().run(move |cx| {
            frontend_gpui::outside::open(&open, cx);
            frontend_gpui::outside::page("baudetest:hello", cx);
            frontend_gpui::outside::reveal(&reveal, cx);
            frontend_gpui::outside::reveal(&folder_too, cx);
            frontend_gpui::outside::reveal(&as_canonical, cx);
            frontend_gpui::outside::reveal(&gone, cx);
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(10)).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });

        let wanted = [file.display().to_string(), "baudetest:hello".to_owned()];
        let windows = [&shown, &folder, &whole, &left].map(|opened| opened.display().to_string());
        let until = Instant::now() + Duration::from_secs(40);
        loop {
            let opened = std::fs::read_to_string(&said).unwrap_or_default();
            let explored = explorer("");
            let all = wanted.iter().all(|w| opened.lines().any(|line| line == w))
                && windows.iter().all(|w| explored.lines().any(|line| line.split(" | ").next() == Some(w.as_str())));
            if all || Instant::now() > until {
                println!("opened:\n{opened}\nExplorer's windows:\n{explored}");
                // (only those this opened)
                let ours = [&shown, &folder, &whole, &left].map(|f| format!("'{}'", f.display())).join(", ");
                explorer(&format!("if (@({ours}) -contains $w.Document.Folder.Self.Path) {{ $w.Quit() }}"));
                assert!(all, "wanted {wanted:?} opened and {windows:?} in Explorer");
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}
