//! The Files page (schema/ui/Files.panel.json): the chat's folder as a tree (folders first, then
//! files, by name; .git left out; what git ignores dimmed), or one folder at a time as a gallery (its folders as
//! buttons, then its pictures in justified rows, then the rest as tiles). Read from the disk off the frontends' main
//! loops; the thumbnails are the system's (thumbs).

pub mod thumbs;
pub mod watch;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde::{Deserialize, Serialize};

use crate::copy::say;

/// What the Files page keeps per chat: the tree's root, the folders open, the row picked, and the gallery's folder.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChatFiles {
    pub root: Option<String>,
    pub open: Vec<String>,
    pub selected: Option<String>,
    /// The folder the gallery shows (None: the tree).
    pub gallery: Option<String>,
}

/// Whether the gallery was last on, kept for the next folder too ("files_gallery").
pub fn gallery_on() -> bool {
    settings().files_gallery == Some(true)
}

/// The gallery's on/off kept for the next folder.
pub fn keep_gallery(on: bool) {
    change_settings(|settings| settings.files_gallery = Some(on));
}

/// A row's thumbnail's size, a little over an icon (FilesPage.THUMB), and its tooltip's (PREVIEW).
pub const THUMB: u32 = 20;
pub const PREVIEW: u32 = 240;
/// The gallery's rows: this tall (a little more to fill one out), this far apart (FilesPage.ROW, GAP).
pub const ROW: f32 = 120.;
pub const GAP: f32 = 4.;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

/// A folder's entries: folders first, then files, by name (case-insensitive, then as written); .git left out.
/// An unreadable folder has none.
pub fn children(folder: &str) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name != ".git").then(|| Entry {
                is_dir: std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()),
                path: e.path().to_string_lossy().into_owned(),
                name,
            })
        })
        .collect();
    sort(&mut out);
    out
}

pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        (!a.is_dir, a.name.to_lowercase(), &a.name).cmp(&(
            !b.is_dir,
            b.name.to_lowercase(),
            &b.name,
        ))
    });
}

/// git, as Baude runs it (BAUDE_GIT for tests, else on PATH).
pub fn git() -> Command {
    let mut cmd = Command::new(std::env::var("BAUDE_GIT").unwrap_or_else(|_| "git".into()));
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    cmd
}

/// git's answer in folder, trimmed; None if it failed.
pub fn git_out(folder: &str, args: &[&str]) -> Option<String> {
    let out = git().arg("-C").arg(folder).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
}

/// The checkout a folder's in: its top folder, and the .git its worktrees share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    pub top: PathBuf,
    pub common: PathBuf,
}

/// The checkout folder's in, or None: as git rev-parse says (--show-toplevel, --git-common-dir), but read from its .git
/// where that's set up the usual way. It's asked on the window's thread as a chat's opened, and starting git there held
/// the window up for as long as git took (BaudeInternal#582).
pub fn checkout(folder: &str) -> Option<Checkout> {
    read_checkout(folder).unwrap_or_else(|_| {
        let top = PathBuf::from(git_out(folder, &["rev-parse", "--show-toplevel"]).filter(|t| !t.is_empty())?);
        let common = Path::new(folder).join(git_out(folder, &["rev-parse", "--git-common-dir"])?);
        Some(Checkout { top: std::fs::canonicalize(&top).unwrap_or(top), common: std::fs::canonicalize(&common).unwrap_or(common) })
    })
}

/// Its .git says something of where its files are that's for git to make out.
#[derive(Debug, PartialEq)]
struct AskGit;

fn read_checkout(folder: &str) -> Result<Option<Checkout>, AskGit> {
    let Ok(folder) = std::fs::canonicalize(folder) else { return Ok(None) };
    // (the path a file of git's own names, from the folder it's relative to)
    let named = |file: &Path, from: &Path| {
        let text = std::fs::read_to_string(file).ok()?;
        Some(from.join(text.strip_prefix("gitdir:").unwrap_or(&text).trim()))
    };
    for top in folder.ancestors() {
        // (in a repository's own .git there's no checkout, but for a worktree put there: met first)
        if top.file_name().is_some_and(|n| n == ".git") && top.join("HEAD").exists() {
            return Ok(None);
        }
        let dot = top.join(".git");
        // (a worktree's or a submodule's is a file that says where it is: gone from there, it's in no checkout)
        let linked = dot.is_file();
        let dir = if linked { named(&dot, top).ok_or(AskGit)? } else { dot };
        if dir.join("HEAD").exists() {
            let shared = named(&dir.join("commondir"), &dir);
            // (a worktree's files are where its .git is, whatever the repository's own settings say)
            let settings = [shared.is_none().then(|| dir.join("config")), Some(dir.join("config.worktree"))];
            if settings.into_iter().flatten().any(|file| elsewhere(&file, &dir, top)) {
                return Err(AskGit);
            }
            let common = shared.unwrap_or(dir);
            return Ok(Some(Checkout { top: top.to_owned(), common: std::fs::canonicalize(&common).unwrap_or(common) }));
        } else if linked {
            return Ok(None);
        }
    }
    Ok(None)
}

/// Whether a repository's settings (file, of the .git at dir) may put its files anywhere but top: it's bare, or its
/// work tree's named and isn't top, or more settings are read from another file.
fn elsewhere(file: &Path, dir: &Path, top: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    let mut core = false;
    text.lines().map(str::trim).any(|line| {
        let mut line = line;
        if let Some(rest) = line.strip_prefix('[') {
            let (section, after) = rest.split_once(']').unwrap_or((rest, ""));
            let section = section.trim().to_lowercase();
            if section.starts_with("include") {
                return true;
            }
            core = section == "core";
            line = after.trim();
        }
        let (key, value) = line.split_once('=').map_or((line, "true"), |(k, v)| (k.trim(), v.trim()));
        core && match key.to_lowercase().as_str() {
            "bare" => !value.eq_ignore_ascii_case("false"),
            "worktree" => std::fs::canonicalize(dir.join(value)).ok().as_deref() != Some(top),
            _ => false,
        }
    })
}

/// The repository's top folder a path's in, or None.
pub fn repo_top(folder: &str) -> Option<String> {
    let top = checkout(folder)?.top.to_string_lossy().into_owned();
    // (as git writes a path there: C:/a, not \\?\C:\a)
    Some(if cfg!(windows) { top.trim_start_matches(r"\\?\").replace('\\', "/") } else { top })
}

/// What the page opens on, the first time: the repository's top if the chat's folder is in one, else the folder
/// (FilesPage.ensure: Signal's root, else the chat's folder).
pub fn root_for_chat(cwd: &str) -> String {
    repo_top(cwd).unwrap_or_else(|| cwd.to_owned())
}

/// The tree a path is shown in (FilesPage.root_for): the root shown, the chat's, if it's under one, else its own
/// repository, else its folder.
pub fn root_for(path: &str, roots: &[&str]) -> String {
    for root in roots {
        let r = root.trim_end_matches('/');
        if !r.is_empty() && (path == r || path.starts_with(&format!("{r}/"))) {
            return (*root).to_owned();
        }
    }
    let folder = if Path::new(path).is_dir() {
        path.to_owned()
    } else {
        parent(path)
    };
    repo_top(&folder).unwrap_or(folder)
}

/// Which of a folder's entries (paths) git ignores (FileIgnores: one git call per repository,
/// off the main loop). Paths as given.
pub fn ignored(paths: &[String]) -> BTreeSet<String> {
    let mut by_top: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut tops: Vec<String> = Vec::new();
    let mut folders: HashMap<String, Option<String>> = HashMap::new();
    for path in paths {
        let folder = parent(path);
        let real = std::fs::canonicalize(&folder)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(folder.clone());
        let top = folders
            .entry(folder.clone())
            .or_insert_with(|| {
                tops.iter()
                    .find(|t| real == **t || real.starts_with(&format!("{t}/")))
                    .cloned()
                    .or_else(|| repo_top(&folder))
            })
            .clone();
        let Some(top) = top else { continue };
        if !tops.contains(&top) {
            tops.push(top.clone());
        }
        let name = Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let Some(name) = name else { continue };
        let rel = Path::new(&real)
            .join(&name)
            .strip_prefix(&top)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(name);
        by_top.entry(top).or_default().push((rel, path.clone()));
    }
    let mut out = BTreeSet::new();
    for (top, named) in by_top {
        let Ok(mut child) = git()
            .args(["-C", &top, "check-ignore", "--stdin", "-z"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
        else {
            continue;
        };
        if let Some(mut input) = child.stdin.take() {
            let mut all = Vec::new();
            for (rel, _) in &named {
                all.extend_from_slice(rel.as_bytes());
                all.push(0);
            }
            let _ = input.write_all(&all);
        }
        let Ok(done) = child.wait_with_output() else {
            continue;
        };
        let hits: BTreeSet<&str> = done
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .filter_map(|s| std::str::from_utf8(s).ok())
            .collect();
        out.extend(
            named
                .into_iter()
                .filter(|(rel, _)| hits.contains(rel.as_str()))
                .map(|(_, path)| path),
        );
    }
    out
}

/// A path's folder.
pub fn parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => trimmed[..i].to_owned(),
        None => ".".into(),
    }
}

/// A path's last part (the folder's own name for a folder; the path itself for /).
pub fn base(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit('/').next() {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => path.to_owned(),
    }
}

/// A row of the tree as drawn: its entry, how deep, whether it's an open folder, and its tree lines.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeRow {
    pub entry: Entry,
    pub depth: usize,
    pub open: bool,
    /// At each level above it (0 = the root's children's line), whether that level's line goes on past this row.
    pub passing: Vec<bool>,
    /// Whether it's the last of its folder's entries (its line ends at it, in a corner).
    pub last: bool,
    /// An open folder with entries: a line runs down from under its icon.
    pub has_open_children: bool,
}

/// The tree's rows shown: root's entries, each open folder's under it (read with list), with what each row's tree
/// lines are (one joined line per open folder, from under its icon down to its last row).
pub fn tree_rows(
    root: &str,
    open: &BTreeSet<String>,
    list: &mut dyn FnMut(&str) -> Vec<Entry>,
) -> Vec<TreeRow> {
    fn walk(
        folder: &str,
        depth: usize,
        passing: &mut Vec<bool>,
        open: &BTreeSet<String>,
        list: &mut dyn FnMut(&str) -> Vec<Entry>,
        out: &mut Vec<TreeRow>,
    ) {
        let entries = list(folder);
        let n = entries.len();
        for (i, entry) in entries.into_iter().enumerate() {
            let last = i + 1 == n;
            let is_open = entry.is_dir && open.contains(&entry.path);
            let at = out.len();
            out.push(TreeRow {
                entry: entry.clone(),
                depth,
                open: is_open,
                passing: passing.clone(),
                last,
                has_open_children: false,
            });
            if is_open {
                passing.push(!last);
                let before = out.len();
                walk(&entry.path, depth + 1, passing, open, list, out);
                passing.pop();
                out[at].has_open_children = out.len() > before;
            }
        }
    }
    let mut out = Vec::new();
    walk(root, 0, &mut Vec::new(), open, list, &mut out);
    out
}

/// The folders to open to show path in the tree under root (FilesPage.reveal): each folder on the way, and path
/// itself if it's a folder.
pub fn reveal(root: &str, path: &str) -> Vec<String> {
    let root = root.trim_end_matches('/');
    let Some(rest) = path.strip_prefix(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cur = root.to_owned();
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    for (i, part) in parts.iter().enumerate() {
        cur = format!("{cur}/{part}");
        if i + 1 < parts.len() || Path::new(&cur).is_dir() {
            out.push(cur.clone());
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ the gallery --

/// A gallery's rows: its folders (one row of buttons, wrapping), then its files in rows of tiles.
#[derive(Clone, Debug, PartialEq)]
pub enum GalleryRow {
    Folders(Vec<Entry>),
    Tiles(Vec<Tile>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub entry: Entry,
    pub width: f32,
    pub height: f32,
    /// It has a thumbnail (a picture, a document…): else its icon over its name.
    pub thumbnailed: bool,
}

/// Only the worker for a requested thumbnail may read the original header.
pub fn shape(path: &str) -> Option<f32> {
    match imagesize::size(path) {
        Ok(s) if s.width > 0 && s.height > 0 => Some((s.width as f32 / s.height as f32).clamp(0.25, 4.)),
        // Native thumbnailers can hang on a malformed image. Only reject
        // formats with a required header known to the dimensions reader.
        _ if matches!(thumbs::mime_of(path).as_str(), "image/png" | "image/jpeg" | "image/gif") => None,
        _ => Some(1.),
    }
}

/// Keep the original grouping. Unknown dimensions are square until the
/// worker reports them, without opening files while listing the folder.
pub fn gallery_entries(folder: &str) -> (Vec<Entry>, Vec<(Entry, f32, bool)>) {
    let entries = children(folder);
    let folders = entries.iter().filter(|e| e.is_dir).cloned().collect();
    let mut files: Vec<(Entry, f32, bool)> = entries
        .into_iter()
        .filter(|e| !e.is_dir)
        .map(|e| {
            let wanted = thumbs::wanted(&e.path);
            let s = 1.;
            (e, s, wanted)
        })
        .collect();
    files.sort_by_key(|(_, _, wanted)| !*wanted);
    (folders, files)
}

/// The rows for a width (FilesPage.relayout): as many tiles in each as make it at least ROW tall across it, then all
/// of them as tall as fills the width; the last row left at ROW.
pub fn justify(folders: &[Entry], files: &[(Entry, f32, bool)], width: f32) -> Vec<GalleryRow> {
    let mut rows = Vec::new();
    if !folders.is_empty() {
        rows.push(GalleryRow::Folders(folders.to_vec()));
    }
    let mut line: Vec<&(Entry, f32, bool)> = Vec::new();
    for file in files {
        line.push(file);
        let total: f32 = line.iter().map(|f| f.1).sum();
        let gaps = GAP * (line.len() - 1) as f32;
        if total * ROW + gaps >= width {
            let height = (width - gaps) / total;
            rows.push(GalleryRow::Tiles(
                line.drain(..)
                    .map(|(e, s, t)| Tile {
                        entry: e.clone(),
                        width: s * height,
                        height,
                        thumbnailed: *t,
                    })
                    .collect(),
            ));
        }
    }
    if !line.is_empty() {
        rows.push(GalleryRow::Tiles(
            line.into_iter()
                .map(|(e, s, t)| Tile {
                    entry: e.clone(),
                    width: s * ROW,
                    height: ROW,
                    thumbnailed: *t,
                })
                .collect(),
        ));
    }
    rows
}

/// A folder button's name, middle-ellipsised to 18 characters (its tooltip the whole name).
pub fn short_name(name: &str, most: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= most {
        return name.to_owned();
    }
    let head = (most - 1).div_ceil(2);
    let tail = most - 1 - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

// ------------------------------------------------------------------------------------------ icons, opening --

/// A file's icon: the theme's generic one for its kind, so every text file has the same one;
/// only pictures, audio, video, PDFs and archives get another.
pub fn file_icon(name: &str) -> &'static str {
    let mime = thumbs::mime_of(name);
    let kind = mime.split('/').next().unwrap_or("");
    match (kind, mime.as_str()) {
        (_, "video/mp2t") => "text-x-generic-symbolic",
        ("image", _) => "image-x-generic-symbolic",
        ("audio", _) => "audio-x-generic-symbolic",
        ("video", _) => "video-x-generic-symbolic",
        (_, "application/pdf") => "x-office-document-symbolic",
        (
            _,
            "application/zip"
            | "application/x-tar"
            | "application/gzip"
            | "application/x-7z-compressed"
            | "application/x-bzip2"
            | "application/x-xz",
        ) => "package-x-generic-symbolic",
        _ => "text-x-generic-symbolic",
    }
}

/// A folder's icon, open or closed (P293: no expander arrows; the icon says it).
pub fn folder_icon(open: bool) -> &'static str {
    if open {
        "folder-open-symbolic"
    } else {
        "folder-symbolic"
    }
}

/// Whether path is a Markdown file (.md, .markdown): shown rendered rather than as its source (BaudeInternal#642).
pub fn is_markdown(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown")
}

/// Whether the large view shows it.
pub fn is_picture(path: &str) -> bool {
    thumbs::mime_of(path).starts_with("image/")
}

/// Whether the large view shows it: a picture, a video, a sound or a PDF.
pub fn is_shown_large(path: &str) -> bool {
    is_picture(path) || crate::linked_media::Kind::of(path).is_some()
}

/// The pictures (and videos, sounds and PDFs) in path's folder, by name as listed, to go through in the large view
/// (FilesPage.view_pictures).
pub fn pictures_beside(path: &str) -> (Vec<String>, usize) {
    let mut paths: Vec<String> = children(&parent(path))
        .into_iter()
        .filter(|e| !e.is_dir && is_shown_large(&e.path))
        .map(|e| e.path)
        .collect();
    if !paths.iter().any(|p| p == path) {
        paths.push(path.to_owned());
    }
    let at = paths.iter().position(|p| p == path).unwrap_or(0);
    (paths, at)
}

/// The system's opener for a path: a folder opened in the file manager, a file shown in its folder (FilesPage.launch:
/// Gtk.FileLauncher's open_containing_folder) or, with reveal false, opened in its app.
pub fn launch(path: &str, reveal: bool) {
    let is_dir = Path::new(path).is_dir();
    #[cfg(target_os = "macos")]
    let cmd = if !is_dir && reveal {
        Command::new("open").args(["-R", path]).spawn()
    } else {
        Command::new("open").arg(path).spawn()
    };
    #[cfg(not(target_os = "macos"))]
    let cmd = {
        let target = if !is_dir && reveal {
            parent(path)
        } else {
            path.to_owned()
        };
        Command::new("xdg-open").arg(target).spawn()
    };
    let _ = cmd.map(baude_children::leave);
}

/// The header's title and its caption (the folder it's in, with ~): the root's in the tree, the gallery's folder in
/// the gallery.
pub fn header(folder: &str, home: Option<&str>) -> (String, String) {
    let folder = folder.trim_end_matches('/');
    let folder = if folder.is_empty() { "/" } else { folder };
    (
        base(folder),
        crate::desktop::pretty_path(&parent(folder), home),
    )
}

/// The header's copy (schema/copy code_view).
pub struct Copy;
impl Copy {
    pub fn up() -> String {
        say("code_view.up_folder", &[])
    }
    pub fn show_gallery() -> String {
        say("code_view.show_gallery", &[])
    }
    pub fn show_tree() -> String {
        say("code_view.show_tree", &[])
    }
    pub fn read_again() -> String {
        say("code_view.read_folders_again", &[])
    }
    pub fn file_manager() -> String {
        say("code_view.open_file_manager", &[])
    }
    pub fn copy_path() -> String {
        say("code_view.copy_path", &[])
    }
    pub fn path_copied() -> String {
        say("code_view.path_copied", &[])
    }
    pub fn empty_folder() -> String {
        say("code_view.empty_folder", &[])
    }
}

/// settings.json as it is now, default settings where it can't be read.
pub fn settings() -> crate::state::Settings {
    crate::state::Settings::load_default().unwrap_or_default()
}

/// A change kept in settings.json, over what's there now.
pub fn change_settings(change: impl FnOnce(&mut crate::state::Settings)) {
    if let Ok(path) = crate::state::Settings::default_path()
        && let Ok(mut settings) = crate::state::Settings::load(&path)
    {
        change(&mut settings);
        let _ = settings.save(&path);
    }
}

/// The path, joined.
pub fn join(folder: &str, name: &str) -> String {
    PathBuf::from(folder)
        .join(name)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which checkout a folder's in is as git itself says, git not asked where the repository's set up the usual way: a
    /// repository, a folder in one, a worktree, a submodule, through a link, in none, in a .git, in one whose .git isn't
    /// whole; and where it isn't: a bare one with worktrees beside it, one whose files are said to be elsewhere.
    #[test]
    fn a_folders_checkout_is_as_git_says() {
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p).to_string_lossy().into_owned();
        let run = |folder: &str, args: &[&str]| {
            let who = ["-c", "user.name=a", "-c", "user.email=a@b", "-c", "protocol.file.allow=always"];
            let out = std::process::Command::new("git").arg("-C").arg(folder).args(who).args(args).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        for folder in ["one/src/deep", "two", "none/in", "one/broken/.git", "one/broken/in", "bare/notes", "moved/in", "files"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        for repo in ["one", "two", "moved"] {
            run(&at(repo), &["init", "-q"]);
            run(&at(repo), &["commit", "-q", "--allow-empty", "-m", "first"]);
        }
        run(&at("one"), &["worktree", "add", "-q", &at("tree")]);
        run(&at("one"), &["worktree", "add", "-q", &at("one/.git/trees/inside")]);
        run(&at("one"), &["submodule", "add", "-q", &at("two"), "sub"]);
        run(&at("one"), &["worktree", "add", "-q", &at("gone")]);
        std::fs::remove_dir_all(at("one/.git/worktrees/gone")).unwrap();
        std::fs::create_dir_all(at("tree/in")).unwrap();
        run(&at("two"), &["clone", "-q", "--bare", ".", &at("bare/.bare")]);
        std::fs::write(at("bare/.git"), "gitdir: ./.bare\n").unwrap();
        run(&at("bare"), &["worktree", "add", "-q", &at("bare/tree"), "HEAD"]);
        run(&at("moved"), &["config", "core.worktree", &at("files")]);
        let mut usual = vec!["one", "one/src/deep", "tree", "tree/in", "one/.git/trees/inside", "one/sub", "bare/tree", "none/in", "one/.git", "one/.git/refs", "one/broken/in", "gone", "missing"];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(at("one/src"), at("link")).unwrap();
            usual.push("link");
        }
        for (folder, read) in usual.iter().map(|f| (f, true)).chain(["bare", "bare/notes", "moved", "moved/in"].iter().map(|f| (f, false))) {
            let folder = at(folder);
            let git = git_out(&folder, &["rev-parse", "--show-toplevel"]).filter(|t| !t.is_empty()).map(|top| {
                let common = git_out(&folder, &["rev-parse", "--git-common-dir"]).unwrap();
                let whole = |p: PathBuf| std::fs::canonicalize(p).unwrap();
                Checkout { top: whole(top.into()), common: whole(Path::new(&folder).join(common)) }
            });
            assert_eq!(checkout(&folder), git, "{folder}");
            assert_eq!(read_checkout(&folder).is_ok(), read, "{folder}: read, not asked of git");
        }
    }

    fn e(name: &str, dir: bool) -> Entry {
        Entry {
            path: format!("/r/{name}"),
            name: name.into(),
            is_dir: dir,
        }
    }

    #[test]
    fn folders_first_then_by_name() {
        let mut v = vec![
            e("b.txt", false),
            e("Zed", true),
            e("a", true),
            e("A.txt", false),
        ];
        sort(&mut v);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a", "Zed", "A.txt", "b.txt"]);
    }

    #[test]
    fn corrupt_png_never_reaches_the_native_thumbnailer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.png");
        std::fs::write(&path, "not a picture").unwrap();
        assert_eq!(shape(path.to_str().unwrap()), None);
    }

    #[test]
    fn gallery_settles_from_square_placeholders_to_justified_shapes() {
        let mut files = vec![(e("wide.png",false),1.,true), (e("tall.png",false),1.,true)];
        let GalleryRow::Tiles(before) = &justify(&[], &files, 280.)[0] else { panic!() };
        assert_eq!(before[0].width, before[1].width);
        files[0].1 = 2.;
        files[1].1 = 0.5;
        let GalleryRow::Tiles(after) = &justify(&[], &files, 280.)[0] else { panic!() };
        assert_eq!(after[0].height, after[1].height);
        assert_eq!(after[0].width, 4. * after[1].width);
        assert!((after[0].width + after[1].width + GAP - 280.).abs() < 0.01);
    }

    #[test]
    fn justified_rows_fill_the_width() {
        let files: Vec<_> = (0..7)
            .map(|i| (e(&format!("{i}.png"), false), 1.5, true))
            .collect();
        let rows = justify(&[e("sub", true)], &files, 400.);
        assert!(matches!(rows[0], GalleryRow::Folders(_)));
        for row in &rows[1..rows.len() - 1] {
            let GalleryRow::Tiles(tiles) = row else {
                panic!()
            };
            let w: f32 =
                tiles.iter().map(|t| t.width).sum::<f32>() + GAP * (tiles.len() - 1) as f32;
            assert!((w - 400.).abs() < 0.5, "{w}");
            assert!(tiles[0].height <= ROW + 0.01);
        }
        let GalleryRow::Tiles(last) = rows.last().unwrap() else {
            panic!()
        };
        assert!(last.iter().all(|t| t.height == ROW));
        let n: usize = rows[1..]
            .iter()
            .map(|r| match r {
                GalleryRow::Tiles(t) => t.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(n, 7);
    }

    #[test]
    fn tree_lines_pass_and_end() {
        let open: BTreeSet<String> = ["/r/a".to_string()].into();
        let mut list = |f: &str| match f {
            "/r" => vec![e("a", true), e("z.txt", false)],
            "/r/a" => vec![
                Entry {
                    path: "/r/a/x".into(),
                    name: "x".into(),
                    is_dir: false,
                },
                Entry {
                    path: "/r/a/y".into(),
                    name: "y".into(),
                    is_dir: false,
                },
            ],
            _ => vec![],
        };
        let rows = tree_rows("/r", &open, &mut list);
        assert_eq!(rows.len(), 4);
        assert!(rows[0].open && rows[0].has_open_children);
        assert_eq!(rows[1].passing, vec![true]);
        assert!(!rows[1].last && rows[2].last);
        assert_eq!(rows[3].depth, 0);
    }

    #[test]
    fn names_shortened_in_the_middle() {
        assert_eq!(short_name("short", 18), "short");
        let s = short_name("a-very-long-folder-name-indeed", 18);
        assert_eq!(s.chars().count(), 18);
        assert!(s.contains('…') && s.starts_with("a-very") && s.ends_with("indeed"));
    }

    #[test]
    fn paths() {
        assert_eq!(parent("/a/b/c"), "/a/b");
        assert_eq!(parent("/a"), "/");
        assert_eq!(base("/a/b/"), "b");
        assert_eq!(reveal("/nowhere", "/elsewhere/x"), Vec::<String>::new());
    }
}
