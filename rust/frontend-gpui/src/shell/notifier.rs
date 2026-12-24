//! macOS's notifications: posted by a small app of Baude's own (tools/notifier/main.swift, compiled into this program by
//! build.rs), so they show Baude's name and logo and a Bot's picture, and a click opens the chat. It's put in
//! ~/.local/state/baude/notifier (Notification Center ignores an app in a temporary folder) and signed there: with the
//! certificate tools/macos-sign.sh made, if there is one, else ad hoc. What it can't show, osascript does (credited to
//! Script Editor, with no picture and no click).

use std::{
    collections::HashMap,
    fs, io,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
    sync::mpsc,
};

use client_core::{app_list, notify, state::HostItem};
use futures::StreamExt;
use gpui::{AnyWindowHandle, App, Global, WindowId};
use serde::{Deserialize, Serialize};

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/notifier"));
const SOURCE: &str = include_str!("../../../../tools/notifier/main.swift");
const SIGN: &str = include_str!("../../../../tools/macos-sign.sh");

/// The notifier as an app on this Mac.
#[derive(Clone)]
struct Bundle {
    /// What its notifications are credited to.
    name: String,
    id: String,
    folder: PathBuf,
}

impl Bundle {
    fn baude() -> Self {
        Self {
            name: "Baude".into(),
            id: format!("{}.Notifier", app_list::BAUDE_DESKTOP_ID),
            folder: client_core::folders::state().join("baude/notifier"),
        }
    }

    fn path(&self) -> PathBuf {
        self.folder.join(format!("{} Notifier.app", self.name))
    }

    fn program(&self) -> PathBuf {
        self.path().join("Contents/MacOS/notifier")
    }

    /// Its program, the app made and signed first unless it's there already from the same source, logo and signer.
    /// (By the source, not the compiled program: a new Baude with the same notifier leaves it, and its permission, be.)
    fn build(&self) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.folder)?;
        let work = tempfile::Builder::new().prefix(".build-").tempdir_in(&self.folder)?;
        let sign = work.path().join("macos-sign.sh");
        fs::write(&sign, SIGN)?;
        let certificate = Command::new("/bin/sh").arg(&sign).arg("--identity").stdin(Stdio::null()).output()?;
        let signer = certificate.status.success().then(|| String::from_utf8_lossy(&certificate.stdout).trim().to_owned());
        // (the logo as the app's own icon has it, whatever the accent: a new one would sign it anew)
        let logo = app_list::baude_logo(None);
        let stamp = app_list::sha1_hex(&[SOURCE, &self.name, &self.id, &logo, signer.as_deref().unwrap_or("-")].join("\0"));
        let built = "Contents/Resources/built";
        if fs::read_to_string(self.path().join(built)).is_ok_and(|was| was == stamp) && self.program().is_file() {
            return Ok(self.program());
        }
        let app = work.path().join("new.app");
        fs::create_dir_all(app.join("Contents/MacOS"))?;
        fs::create_dir_all(app.join("Contents/Resources"))?;
        let program = app.join("Contents/MacOS/notifier");
        fs::write(&program, PROGRAM)?;
        fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        fs::write(app.join("Contents/Resources/notifier.icns"), app_list::icns(&logo))?;
        fs::write(app.join(built), &stamp)?;
        fs::write(app.join("Contents/Info.plist"), self.plist())?;
        let mut signing = if signer.is_some() {
            let mut command = Command::new("/bin/sh");
            command.arg(&sign);
            command
        } else {
            let mut command = Command::new("/usr/bin/codesign");
            command.args(["--force", "--options", "runtime", "--sign", "-"]);
            command
        };
        let signed = signing.arg(&app).stdin(Stdio::null()).output()?;
        if !signed.status.success() {
            return Err(io::Error::other(format!("signing it: {}", String::from_utf8_lossy(&signed.stderr).trim())));
        }
        if self.path().exists() {
            fs::rename(self.path(), work.path().join("old.app"))?;
        }
        fs::rename(&app, self.path())?;
        app_list::register(&self.path());
        Ok(self.program())
    }

    fn plist(&self) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDisplayName</key>
	<string>{name}</string>
	<key>CFBundleExecutable</key>
	<string>notifier</string>
	<key>CFBundleIconFile</key>
	<string>notifier</string>
	<key>CFBundleIdentifier</key>
	<string>{id}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{name}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>1</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>LSMinimumSystemVersion</key>
	<string>13.0</string>
	<key>LSUIElement</key>
	<true/>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
"#,
            name = self.name,
            id = self.id
        )
    }
}

/// One notification.
pub(super) struct Post {
    pub title: String,
    pub body: String,
    pub chat: HostItem,
    /// The Bot's picture, kept till Notification Center has it.
    pub picture: Option<tempfile::NamedTempFile>,
}

/// What's said to the notifier: a line of JSON each.
#[derive(Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Ask<'a> {
    Post {
        n: u64,
        key: String,
        title: &'a str,
        body: &'a str,
        open_label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        picture: Option<&'a Path>,
        chat: &'a HostItem,
        open: [String; 6],
    },
}

/// What it says back.
#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum Said {
    Posted { n: u64 },
    Failed { n: u64, error: String },
    Clicked { chat: HostItem },
}

enum Do {
    Serve,
    Post(Post),
    Said(Said),
    /// The notifier of this run quit.
    Gone(u64),
}

/// The command that starts Baude on a chat, for a click once it's quit: through the login shell, as its launcher's.
fn opens(chat: &HostItem) -> [String; 6] {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let baude = app_list::command("baude").display().to_string();
    [shell, "-lc".into(), "exec \"$0\" \"$@\"".into(), baude, "--session".into(), chat.id.clone()]
}

/// The thread that runs the notifier and posts through it, off the window's: started with program's answer, and again
/// for the next post if it quits. instead: a post it couldn't show; clicked: a click on one, whichever Baude posted it.
fn start(
    program: impl Fn() -> io::Result<PathBuf> + Send + 'static,
    instead: impl Fn(&Post) + Send + 'static,
    clicked: impl Fn(HostItem) + Send + 'static,
) -> mpsc::Sender<Do> {
    let (to, todo) = mpsc::channel();
    let back = to.clone();
    std::thread::spawn(move || {
        let mut serving: Option<ChildStdin> = None;
        let (mut run, mut n) = (0, 0);
        let mut sent: HashMap<u64, Post> = HashMap::new();
        let serve = |run: u64| match program().and_then(|program| serve(&program, run, back.clone())) {
            Ok(stdin) => Some(stdin),
            Err(error) => {
                eprintln!("baude: the notifier: {error}");
                None
            }
        };
        for what in todo {
            match what {
                Do::Serve | Do::Post(_) if serving.is_none() => {
                    run += 1;
                    serving = serve(run);
                }
                _ => {}
            }
            match what {
                Do::Serve => {}
                Do::Post(post) => {
                    n += 1;
                    if serving.as_mut().is_some_and(|stdin| say(stdin, n, &post).is_ok()) {
                        sent.insert(n, post);
                    } else {
                        instead(&post);
                    }
                }
                Do::Said(Said::Posted { n }) => drop(sent.remove(&n)),
                Do::Said(Said::Failed { n, error }) => {
                    eprintln!("baude: the notifier: {error}");
                    if let Some(post) = sent.remove(&n) {
                        instead(&post);
                    }
                }
                Do::Said(Said::Clicked { chat }) => clicked(chat),
                Do::Gone(which) if which == run => {
                    serving = None;
                    sent.drain().for_each(|(_, post)| instead(&post));
                }
                Do::Gone(_) => {}
            }
        }
    });
    to
}

fn serve(program: &Path, run: u64, back: mpsc::Sender<Do>) -> io::Result<ChildStdin> {
    let mut child = Command::new(program).arg("--serve").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let (Some(stdin), Some(stdout)) = (stdin, stdout) else { return Err(io::Error::other("no pipes")) };
    std::thread::spawn(move || {
        for line in io::BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(said) = serde_json::from_str(&line) {
                let _ = back.send(Do::Said(said));
            }
        }
        let _ = child.wait();
        let _ = back.send(Do::Gone(run));
    });
    Ok(stdin)
}

fn say(stdin: &mut ChildStdin, n: u64, post: &Post) -> io::Result<()> {
    let mut line = serde_json::to_vec(&Ask::Post {
        n,
        key: notify::Watch::key(&post.chat),
        title: &post.title,
        body: &post.body,
        open_label: client_core::copy::say("common.open", &[]),
        picture: post.picture.as_ref().map(|file| file.path()),
        chat: &post.chat,
        open: opens(&post.chat),
    })?;
    line.push(b'\n');
    stdin.write_all(&line)
}

fn osascript(post: &Post) {
    let script = notify::macos_script(&post.title, &post.body);
    let _ = Command::new("osascript").args(["-e", &script]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

type Open = std::rc::Rc<dyn Fn(HostItem, &mut App)>;

/// The app's one notifier, and its windows.
struct Notifier {
    to: mpsc::Sender<Do>,
    windows: Vec<(AnyWindowHandle, Open)>,
    /// The window that told of each chat last.
    told: HashMap<HostItem, WindowId>,
}

impl Global for Notifier {}

/// A window that can open a chat clicked on in a notification. The first starts the notifier if it's been made before,
/// so a click on one posted before a restart reaches this Baude; else the first post does.
pub(super) fn join(window: AnyWindowHandle, open: impl Fn(HostItem, &mut App) + 'static, cx: &mut App) {
    if !cx.has_global::<Notifier>() {
        let bundle = Bundle::baude();
        let made = bundle.program().is_file();
        let (click, mut clicks) = futures::channel::mpsc::unbounded();
        let to = start(move || bundle.build(), osascript, move |chat| drop(click.unbounded_send(chat)));
        if made {
            let _ = to.send(Do::Serve);
        }
        cx.set_global(Notifier { to, windows: Vec::new(), told: HashMap::new() });
        cx.spawn(async move |cx| {
            while let Some(chat) = clicks.next().await {
                cx.update(|cx| clicked(chat, cx));
            }
        })
        .detach();
    }
    cx.global_mut::<Notifier>().windows.push((window, std::rc::Rc::new(open)));
}

pub(super) fn post(post: Post, window: AnyWindowHandle, cx: &mut App) {
    if cx.has_global::<Notifier>() {
        let notifier = cx.global_mut::<Notifier>();
        notifier.told.insert(post.chat.clone(), window.window_id());
        let _ = notifier.to.send(Do::Post(post));
    }
}

/// The chat opened in the window that told of it, else the one in front, else any still open.
fn clicked(chat: HostItem, cx: &mut App) {
    let there = cx.windows();
    let front = cx.active_window().map(|window| window.window_id());
    let notifier = cx.global_mut::<Notifier>();
    notifier.windows.retain(|(window, _)| there.contains(window));
    let told = notifier.told.get(&chat).copied();
    let is = |id: Option<WindowId>| notifier.windows.iter().find(|(window, _)| Some(window.window_id()) == id);
    if let Some((_, open)) = is(told).or_else(|| is(front)).or(notifier.windows.first()).cloned() {
        open(chat, cx);
    }
}
