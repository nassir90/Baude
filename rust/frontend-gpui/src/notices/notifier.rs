//! macOS's notifications: posted by a small app of Baude's own, and one of Record's (tools/notifier/main.swift, compiled
//! into both by build.rs), so they show the app's name and logo and a Bot's picture, and a click opens the chat. It's put in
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
    time::{Duration, Instant},
};

use client_core::{app_list, notify, state::HostItem};
use futures::StreamExt;
use gpui::{AnyWindowHandle, App, Global, WindowId};
use serde::{Deserialize, Serialize};

use super::Sender;

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/notifier"));
const SOURCE: &str = include_str!("../../../../tools/notifier/main.swift");
const SIGN: &str = include_str!("../../../../tools/macos-sign.sh");

/// The notifier as an app on this Mac.
#[derive(Clone)]
struct Bundle {
    icon: &'static str,
    /// What its notifications are credited to.
    name: String,
    id: String,
    folder: PathBuf,
}

impl Bundle {
    fn of(by: &'static Sender) -> Self {
        Self {
            icon: by.icon,
            name: by.name.into(),
            id: format!("{}.Notifier", by.id),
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
        let mut sign = tempfile::NamedTempFile::new()?;
        sign.write_all(SIGN.as_bytes())?;
        let certificate = Command::new("/bin/sh").arg(sign.path()).arg("--identity").stdin(Stdio::null()).output()?;
        let signer = String::from_utf8_lossy(&certificate.stdout).trim().to_owned();
        self.make(certificate.status.success().then_some((sign.path(), signer.as_str())), app_list::register)
    }

    /// signer: the script that signs with the certificate, and which that is; register: macOS told of a new one.
    fn make(&self, signer: Option<(&Path, &str)>, register: impl Fn(&Path)) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.folder)?;
        // (one Baude at a time makes it: another starting at once waits, then finds it made)
        let lock = fs::File::create(self.folder.join(".lock"))?;
        lock.lock()?;
        // (the logo as the app's own icon has it, whatever the accent: a new one would sign it anew)
        let logo = app_list::logo(self.icon, None);
        let stamp = app_list::sha1_hex(&[SOURCE, &self.plist(), &logo, signer.map_or("-", |(_, certificate)| certificate)].join("\0"));
        let built = "Contents/Resources/built";
        if fs::read_to_string(self.path().join(built)).is_ok_and(|was| was == stamp) && self.program().is_file() {
            return Ok(self.program());
        }
        let work = tempfile::Builder::new().prefix(".build-").tempdir_in(&self.folder)?;
        let app = work.path().join("new.app");
        fs::create_dir_all(app.join("Contents/MacOS"))?;
        fs::create_dir_all(app.join("Contents/Resources"))?;
        let program = app.join("Contents/MacOS/notifier");
        fs::write(&program, PROGRAM)?;
        fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        fs::write(app.join("Contents/Resources/notifier.icns"), app_list::icns(&logo))?;
        fs::write(app.join(built), &stamp)?;
        fs::write(app.join("Contents/Info.plist"), self.plist())?;
        let certified = signer.is_some_and(|(script, _)| match signed(Command::new("/bin/sh").arg(script).arg(&app)) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("baude: the notifier: signed ad hoc, not with the certificate: {error}");
                false
            }
        });
        if !certified {
            signed(Command::new("/usr/bin/codesign").args(["--force", "--options", "runtime", "--sign", "-"]).arg(&app))?;
        }
        if self.path().exists() {
            fs::rename(self.path(), work.path().join("old.app"))?;
        }
        fs::rename(&app, self.path())?;
        register(&self.path());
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

fn signed(by: &mut Command) -> io::Result<()> {
    let out = by.stdin(Stdio::null()).output()?;
    if out.status.success() { Ok(()) } else { Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned())) }
}

/// One notification.
pub(super) struct Post {
    pub title: String,
    pub body: String,
    pub chat: HostItem,
    /// The command that starts the app for a click once it's quit (opens).
    pub open: Vec<String>,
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
        open: &'a [String],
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

/// The command that starts an app (on a chat, if it opens them so), for a click once it's quit.
pub(super) fn opens(by: &Sender, chat: &HostItem) -> Vec<String> {
    let me = std::env::current_exe().unwrap_or_default();
    let mut open = opens_from(&me, &app_list::command(by.icon));
    open.extend(by.chat_flag.into_iter().flat_map(|flag| [flag.to_owned(), chat.id.clone()]));
    open
}

/// A packaged app as an app of its own, not the notifier's child (macOS would ask the notifier for its microphone);
/// else its command (me, where that isn't there) through the login shell, as its launcher's.
fn opens_from(me: &Path, command: &Path) -> Vec<String> {
    let bundle = me.parent().filter(|dir| dir.ends_with("Contents/MacOS")).and_then(|dir| dir.ancestors().nth(2));
    match bundle {
        Some(app) => ["/usr/bin/open", "-n", "-a", &app.to_string_lossy(), "--args"].map(str::to_owned).into(),
        None => {
            let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
            let baude = if command.is_file() { command } else { me };
            vec![shell, "-lc".into(), "exec \"$0\" \"$@\"".into(), baude.display().to_string()]
        }
    }
}

/// A notifier that quits sooner than this isn't started again till there's a post for it.
const SETTLED: Duration = Duration::from_secs(10);

/// The thread that runs the notifier and posts through it, off the window's: started with program's answer, and again
/// if it quits (at once if it had run a while, else for the next post). instead: a post it couldn't show; clicked: a click on one, whichever Baude posted it.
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
        let mut since = Instant::now();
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
                    since = Instant::now();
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
                    // (with none, a click would have macOS start one that starts another Baude)
                    if since.elapsed() > SETTLED {
                        let _ = back.send(Do::Serve);
                    }
                }
                Do::Gone(_) => {}
            }
        }
    });
    to
}

fn serve(program: &Path, run: u64, back: mpsc::Sender<Do>) -> io::Result<ChildStdin> {
    let mut child = Command::new(program).arg("--serve").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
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
        open: &post.open,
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
    /// A new window on a chat, where none is open.
    another: Open,
    /// The window that told of each chat last.
    told: HashMap<HostItem, WindowId>,
}

impl Global for Notifier {}

/// A window that can open a chat clicked on in a notification. The first starts the notifier if it's been made before,
/// so a click on one posted before a restart reaches this Baude; else the first post does.
pub fn join(
    by: &'static Sender,
    window: AnyWindowHandle,
    open: impl Fn(HostItem, &mut App) + 'static,
    another: impl Fn(HostItem, &mut App) + 'static,
    cx: &mut App,
) {
    if !cx.has_global::<Notifier>() {
        let bundle = Bundle::of(by);
        let made = bundle.program().is_file();
        let (click, mut clicks) = futures::channel::mpsc::unbounded();
        let to = start(move || bundle.build(), osascript, move |chat| drop(click.unbounded_send(chat)));
        if made {
            let _ = to.send(Do::Serve);
        }
        cx.set_global(Notifier { to, windows: Vec::new(), another: std::rc::Rc::new(another), told: HashMap::new() });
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

/// The chat opened in the window that told of it, else the one in front, else any still open, else a new one.
fn clicked(chat: HostItem, cx: &mut App) {
    let there = cx.windows();
    let front = cx.active_window().map(|window| window.window_id());
    let notifier = cx.global_mut::<Notifier>();
    notifier.windows.retain(|(window, _)| there.contains(window));
    let told = notifier.told.get(&chat).copied();
    let is = |id: Option<WindowId>| notifier.windows.iter().find(|(window, _)| Some(window.window_id()) == id);
    let open = is(told).or_else(|| is(front)).or(notifier.windows.first()).map_or(&notifier.another, |(_, open)| open).clone();
    crate::app_window::activate(cx);
    open(chat, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str) -> HostItem {
        HostItem { host: "h".into(), id: id.into() }
    }

    fn told(id: &str, picture: Option<tempfile::NamedTempFile>) -> Post {
        Post { title: format!("Bot {id}"), body: "2 * 3 in \"__init__.py\"".into(), chat: chat(id), open: opens(&super::super::BAUDE, &chat(id)), picture }
    }

    /// A stand-in for the notifier: what it's asked kept in asked, and script's answer given.
    fn stand_in(folder: &Path, script: &str) -> PathBuf {
        let program = folder.join("notifier");
        fs::write(&program, format!("#!/bin/sh\ncd {}\n{script}\n", folder.display())).unwrap();
        fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        program
    }

    struct Heard {
        to: mpsc::Sender<Do>,
        instead: mpsc::Receiver<HostItem>,
        clicked: mpsc::Receiver<HostItem>,
    }

    fn through(program: PathBuf) -> Heard {
        let (instead, instead_heard) = mpsc::channel();
        let (click, clicked) = mpsc::channel();
        let to = start(
            move || if program.is_file() { Ok(program.clone()) } else { Err(io::Error::other("none here")) },
            move |post| instead.send(post.chat.clone()).unwrap(),
            move |chat| click.send(chat).unwrap(),
        );
        Heard { to, instead: instead_heard, clicked }
    }

    const WAIT: Duration = Duration::from_secs(20);

    #[test]
    fn a_click_says_its_chat_and_the_picture_goes_with_the_post() {
        let folder = tempfile::tempdir().unwrap();
        let program = stand_in(
            folder.path(),
            r#"read -r line; printf '%s' "$line" >asked
echo '{"event":"posted","n":1}'; echo '{"event":"later"}'; echo '{"event":"clicked","chat":{"host":"h","id":"older"}}'; cat >/dev/null"#,
        );
        let heard = through(program);
        let picture = tempfile::NamedTempFile::new().unwrap();
        let path = picture.path().to_owned();
        heard.to.send(Do::Post(told("a", Some(picture)))).unwrap();
        assert_eq!(heard.clicked.recv_timeout(WAIT).unwrap(), chat("older"), "one an earlier Baude posted opens too");
        assert!(!path.exists(), "the picture's gone once it's posted");
        assert!(heard.instead.try_recv().is_err());
        let asked: serde_json::Value = serde_json::from_slice(&fs::read(folder.path().join("asked")).unwrap()).unwrap();
        assert_eq!(asked["op"], "post");
        assert_eq!(asked["key"], "chat-h-a");
        assert_eq!(asked["title"], "Bot a");
        assert_eq!(asked["body"], "2 * 3 in \"__init__.py\"");
        assert_eq!(asked["picture"], path.display().to_string());
        let open: Vec<_> = asked["open"].as_array().unwrap().iter().rev().take(2).collect();
        assert_eq!(open, ["a", "--session"]);
    }

    #[test]
    fn what_the_notifier_cannot_show_is_said_another_way_once() {
        let folder = tempfile::tempdir().unwrap();
        // (turned away; then it quits with one unanswered, and is started again for the next)
        let heard = through(stand_in(folder.path(), r#"echo >>starts; read -r line
n=${line#*\"n\":}; echo "{\"event\":\"failed\",\"n\":${n%%,*},\"error\":\"off\"}"; read -r line"#));
        for id in ["a", "b", "c"] {
            heard.to.send(Do::Post(told(id, None))).unwrap();
            assert_eq!(heard.instead.recv_timeout(WAIT).unwrap(), chat(id));
        }
        assert!(heard.instead.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(fs::read(folder.path().join("starts")).unwrap().len(), 2, "started again for the third");
        let none = through(folder.path().join("nowhere"));
        none.to.send(Do::Post(told("c", None))).unwrap();
        assert_eq!(none.instead.recv_timeout(WAIT).unwrap(), chat("c"));
    }

    #[test]
    fn a_packaged_baude_is_started_as_its_own_app() {
        let packaged = opens_from(Path::new("/x/Baude GPUI.app/Contents/MacOS/frontend-gpui"), Path::new("/nowhere/baude"));
        assert_eq!(packaged, ["/usr/bin/open", "-n", "-a", "/x/Baude GPUI.app", "--args"]);
        let built = opens_from(Path::new("/x/target/release/frontend-gpui"), Path::new("/nowhere/baude"));
        assert_eq!(built[3..], ["/x/target/release/frontend-gpui"]);
        // (Record's Meta is with it as it starts: no chat to name)
        assert_eq!(opens(&super::super::RECORD, &chat("a")).len() + 2, opens(&super::super::BAUDE, &chat("a")).len());
    }

    #[test]
    fn two_at_once_make_one_and_a_failing_certificate_leaves_it_signed_ad_hoc() {
        let folder = tempfile::tempdir().unwrap();
        let bundle = Bundle { icon: "baude", name: "Baude Test".into(), id: "dev.baude.test.Unregistered".into(), folder: folder.path().join("notifier") };
        let refuses = folder.path().join("sign");
        fs::write(&refuses, "echo no key >&2; exit 1").unwrap();
        let registered = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let register = |_: &Path| { registered.fetch_add(1, std::sync::atomic::Ordering::SeqCst); };
                    bundle.make(Some((&refuses, "a certificate")), register).unwrap();
                });
            }
        });
        assert_eq!(registered.into_inner(), 1);
        assert!(Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(bundle.path()).status().unwrap().success());
    }

    #[test]
    fn the_app_is_signed_and_left_be_till_its_source_changes() {
        let folder = tempfile::tempdir().unwrap();
        let bundle = Bundle { icon: "baude", name: "Baude Test".into(), id: "dev.baude.test.Unregistered".into(), folder: folder.path().join("notifier") };
        let program = bundle.make(None, |_| {}).unwrap();
        let verified = Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(bundle.path()).status().unwrap();
        assert!(verified.success());
        let made = || std::os::unix::fs::MetadataExt::ino(&fs::metadata(&program).unwrap());
        let first = made();
        bundle.make(None, |_| panic!("nothing to register again")).unwrap();
        assert_eq!(made(), first);
        fs::write(bundle.path().join("Contents/Resources/built"), "another source").unwrap();
        bundle.make(None, |_| {}).unwrap();
        assert_ne!(made(), first);
        assert_eq!(fs::read_dir(&bundle.folder).unwrap().count(), 2, "only its lock left beside it");
    }

    #[gpui::test]
    fn a_click_opens_the_window_that_told_else_one_still_open_else_a_new_one(cx: &mut gpui::TestAppContext) {
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let windows: Vec<AnyWindowHandle> = (0..2).map(|_| cx.add_empty_window().update(|window, _| window.window_handle())).collect();
        cx.update(|cx| {
            let windows = windows.iter().enumerate().map(|(n, window)| {
                let opened = opened.clone();
                (*window, std::rc::Rc::new(move |chat: HostItem, _: &mut App| opened.borrow_mut().push((n, chat.id))) as Open)
            });
            let windows = windows.collect();
            let opened = opened.clone();
            let another = std::rc::Rc::new(move |chat: HostItem, _: &mut App| opened.borrow_mut().push((9, chat.id)));
            cx.set_global(Notifier { to: mpsc::channel().0, windows, another, told: HashMap::new() });
        });
        cx.update(|cx| {
            post(told("a", None), windows[0], cx);
            post(told("b", None), windows[1], cx);
            clicked(chat("b"), cx);
            clicked(chat("a"), cx);
        });
        cx.update(|cx| windows[0].update(cx, |_, window, _| window.remove_window())).unwrap();
        cx.update(|cx| {
            clicked(chat("a"), cx);
            clicked(chat("from an earlier run"), cx);
        });
        cx.update(|cx| windows[1].update(cx, |_, window, _| window.remove_window())).unwrap();
        cx.update(|cx| clicked(chat("b"), cx));
        let expected = [(1, "b"), (0, "a"), (1, "a"), (1, "from an earlier run"), (9, "b")];
        assert_eq!(*opened.borrow(), expected.map(|(n, id)| (n, id.to_owned())));
    }

    /// A real one, to look at: the app made, signed and registered under an identifier of its own (BAUDE_NOTIFIER_TEST,
    /// in the folder BAUDE_NOTIFIER_FOLDER: not a temporary one), macOS's question answered by whoever is watching.
    #[test]
    #[ignore = "posts on this Mac's screen"]
    fn a_real_notification() {
        let id = std::env::var("BAUDE_NOTIFIER_TEST").unwrap();
        let folder = std::env::var("BAUDE_NOTIFIER_FOLDER").unwrap().into();
        let bundle = Bundle { icon: "baude", name: "Baude Test".into(), id, folder };
        let clock = std::time::Instant::now();
        let said = move |what: &str, chat: &HostItem| println!("{:.1}s {what} {}", clock.elapsed().as_secs_f32(), chat.id);
        let to = start(move || bundle.build(), move |post| said("osascript's instead", &post.chat), move |chat| said("clicked", &chat));
        for n in 0..5 {
            let face = image::RgbaImage::from_pixel(256, 256, image::Rgba([230, 90, 60, 255]));
            let post = Post {
                title: "Test Bot".into(),
                body: format!("Test notification {n}, with synthetic text"),
                chat: chat(&format!("test-{n}")),
                open: Vec::new(),
                picture: notify::picture(face, None),
            };
            println!("{:.1}s posting test-{n}, picture {}", clock.elapsed().as_secs_f32(), post.picture.is_some());
            to.send(Do::Post(post)).unwrap();
            std::thread::sleep(Duration::from_secs(9));
        }
    }
}
