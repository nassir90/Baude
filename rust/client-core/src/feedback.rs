//! Send Feedback (feedback.py, fixes.py's gh helpers) as both desktop frontends use it: a draft (the note,
//! captures of the window with the text that was on screen and the regions marked on them, whether to attach the
//! open chats' transcripts), saved to feedback/<time>/ under the app's data folder (feedback.md, capture-N.png,
//! capture-N-marked.png, capture-N.txt, captures.json), then filed as a GitHub issue with gh (its captures put on
//! the issues repo's feedback-shots branch), a note gh won't take now filed by a look every minute. With the disk
//! full, filed straight from memory.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::{copy::say, prefs};

pub const GH_CHECKED_S: u64 = 300;
pub const FILE_EVERY_S: u64 = 60;
pub const FILE_AFTER_S: u64 = 90;
pub const FILING_STALE_S: u64 = 300;
pub const NOT_TAKEN_WAIT_S: u64 = 3600;
pub const ISSUE_BODY_MOST: usize = 65000;
pub const ISSUE_REGIONS_MOST: usize = 20000;
pub const REPORT_MOST: usize = ISSUE_BODY_MOST - 15000;
const SENT_FROM: &str = "_Sent from Baude's Send Feedback…_";
pub const NOTE_PICTURES_BRANCH: &str = "feedback-shots";
/// Where a checkout's feedback goes when gh shows you its private repository.
const PRIVATE_FEEDBACK: [(&str, &str); 1] = [("nassir90/Baude", "nassir90/BaudeInternal")];

/// A line of text that was on screen in a capture: where it was, which part of the window, its words.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Item {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub w: f64,
    #[serde(default)]
    pub h: f64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub area: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<(String, f64, f64)>>,
}

/// A region marked on a capture: x, y, width, height in the capture's pixels.
pub type Region = (i32, i32, i32, i32);

/// One capture of the window for feedback.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Capture {
    #[serde(with = "png_b64")]
    pub png: Vec<u8>,
    pub width: i32,
    pub height: i32,
    pub items: Vec<Item>,
    pub regions: Vec<Region>,
}

mod png_b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(png: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(png))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(serde::de::Error::custom)
    }
}

impl Capture {
    /// The on-screen text in a region, line by line: of each line whose middle runs through it, the words it's over.
    pub fn text_in(&self, region: Region) -> Vec<String> {
        let (rx, ry, rw, rh) = (
            f64::from(region.0),
            f64::from(region.1),
            f64::from(region.2),
            f64::from(region.3),
        );
        let mut out = vec![];
        for it in &self.items {
            let (x, y, w, h) = (it.x, it.y, it.w, it.h);
            let middle = y + h / 2.0;
            if !(ry <= middle && middle <= ry + rh) {
                continue;
            }
            match &it.words {
                None => {
                    if x < rx + rw && rx < x + w {
                        out.push(it.text.clone());
                    }
                }
                Some(words) => {
                    let hit: String = words
                        .iter()
                        .filter(|(_, x0, x1)| *x0 < rx + rw && rx < *x1)
                        .map(|(word, _, _)| word.as_str())
                        .collect();
                    if !hit.trim().is_empty() {
                        out.push(hit.trim().to_owned());
                    }
                }
            }
        }
        out
    }

    /// Everything that was on screen, area by area, top to bottom.
    pub fn page_text(&self) -> String {
        let mut items: Vec<&Item> = self.items.iter().collect();
        let key = |i: &Item| {
            let top_y = i.top.map_or(i.y, |t| t[0]);
            let top_x = i.top.map_or(i.x, |t| t[1]);
            (
                i.area.clone(),
                top_y as i64,
                top_x as i64,
                i.y as i64,
                i.x as i64,
            )
        };
        items.sort_by_key(|i| key(i));
        let mut out = vec![];
        let mut area = None;
        for it in items {
            if area.as_deref() != Some(it.area.as_str()) {
                out.push(format!("\n## {}\n", it.area));
                area = Some(it.area.clone());
            }
            out.push(it.text.clone());
        }
        out.join("\n").trim().to_owned() + "\n"
    }

    /// The image with its regions outlined and numbered in the accent (what a reader of the feedback sees).
    pub fn marked_png(&self, accent: [f32; 3]) -> Vec<u8> {
        if self.regions.is_empty() {
            return self.png.clone();
        }
        let colour = format!(
            "rgb({},{},{})",
            (accent[0] * 255.0) as u8,
            (accent[1] * 255.0) as u8,
            (accent[2] * 255.0) as u8
        );
        let image = base64::engine::general_purpose::STANDARD.encode(&self.png);
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><image width="{w}" height="{h}" xlink:href="data:image/png;base64,{image}"/>"#,
            w = self.width,
            h = self.height
        );
        for (n, (x, y, w, h)) in self.regions.iter().enumerate() {
            let label = (n + 1).to_string();
            let (tw, th) = (8 * label.len() as i32, 15);
            let top = if *y >= th + 4 { y - (th + 4) } else { *y };
            let left = x + w - (tw + 10);
            svg.push_str(&format!(
                r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="3" fill="none" stroke="{colour}" stroke-width="3"/><rect x="{left}" y="{top}" width="{}" height="{}" fill="{colour}"/><text x="{}" y="{}" font-family="sans-serif" font-size="13" font-weight="bold" fill="white">{label}</text>"#,
                tw + 10,
                th + 4,
                left + 5,
                top + th
            ));
        }
        svg.push_str("</svg>");
        let mut options = resvg::usvg::Options::default();
        options.fontdb_mut().load_system_fonts();
        let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &options) else {
            return self.png.clone();
        };
        let Some(mut pixmap) = resvg::tiny_skia::Pixmap::new(self.width as u32, self.height as u32)
        else {
            return self.png.clone();
        };
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        pixmap.encode_png().unwrap_or_else(|_| self.png.clone())
    }

    /// Its tag: "click to mark regions", "1 region", "N regions".
    pub fn tag(&self) -> String {
        if self.regions.is_empty() {
            say("feedback.click_to_mark", &[])
        } else {
            say("feedback.regions", &[("n", self.regions.len().into())])
        }
    }
}

/// A window's feedback draft: kept while the dialog's closed for a capture, cleared by Cancel.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Draft {
    pub text: String,
    pub captures: Vec<Capture>,
    pub send_transcript: bool,
}

impl Draft {
    /// Save is enabled once there's text or a capture.
    pub fn can_save(&self) -> bool {
        !self.text.trim().is_empty() || !self.captures.is_empty()
    }
}

/// Where notes are kept: the app's data folder's feedback/.
pub fn feedback_dir() -> Option<PathBuf> {
    use etcetera::BaseStrategy;
    Some(
        etcetera::choose_base_strategy()
            .ok()?
            .data_dir()
            .join("baude/feedback"),
    )
}

/// A note's files, as saved: feedback.md (the note, its context, the text in each region quoted, each capture),
/// capture-N.png, capture-N-marked.png, capture-N.txt and captures.json. context: its "- session: …" lines and,
/// when asked, the open chats' transcripts.
pub fn note_files(draft: &Draft, context: &[String], accent: [f32; 3]) -> Vec<(String, Vec<u8>)> {
    let stamp = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string();
    let text = draft.text.trim();
    let mut lines = vec![
        format!("# Feedback {stamp}"),
        String::new(),
        if text.is_empty() {
            "(no text)".to_owned()
        } else {
            text.to_owned()
        },
        String::new(),
    ];
    if !context.is_empty() || draft.captures.iter().any(|c| !c.regions.is_empty()) {
        lines.extend(["## Context".to_owned(), String::new()]);
        lines.extend(context.iter().cloned());
        lines.push(String::new());
    }
    for (n, cap) in draft.captures.iter().enumerate() {
        for (r, region) in cap.regions.iter().enumerate() {
            let (x, y, w, h) = region;
            lines.push(format!(
                "### Region {} of capture {} (x {x}, y {y}, {w}×{h} px)",
                r + 1,
                n + 1
            ));
            lines.push(String::new());
            let texts = cap.text_in(*region);
            if texts.is_empty() {
                lines.push("(no text in it)".into());
            }
            for t in texts {
                lines.push(
                    t.lines()
                        .map(|l| format!("> {l}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
            lines.push(String::new());
        }
    }
    let mut files = vec![];
    for (i, cap) in draft.captures.iter().enumerate() {
        let n = i + 1;
        files.push((format!("capture-{n}.png"), cap.png.clone()));
        files.push((format!("capture-{n}.txt"), cap.page_text().into_bytes()));
        let marked = if cap.regions.is_empty() {
            ""
        } else {
            "-marked"
        };
        lines.extend([
            format!("## Capture {n}"),
            String::new(),
            format!("![capture {n}](capture-{n}{marked}.png)"),
            format!("Screen text: [capture-{n}.txt](capture-{n}.txt)"),
            String::new(),
        ]);
        if !cap.regions.is_empty() {
            files.push((format!("capture-{n}-marked.png"), cap.marked_png(accent)));
        }
    }
    files.push(("feedback.md".into(), lines.join("\n").into_bytes()));
    #[derive(Serialize)]
    struct CaptureMeta<'a> {
        image: String,
        size: [i32; 2],
        regions: &'a [Region],
        text: &'a [Item],
    }
    let captures: Vec<CaptureMeta<'_>> = draft
        .captures
        .iter()
        .enumerate()
        .map(|(i, c)| CaptureMeta {
            image: format!("capture-{}.png", i + 1),
            size: [c.width, c.height],
            regions: &c.regions,
            text: &c.items,
        })
        .collect();
    files.push((
        "captures.json".into(),
        serde_json::to_vec_pretty(&captures).unwrap_or_default(),
    ));
    files
}

/// A note that couldn't be written (the disk full): its name and files, to be filed from memory.
pub struct Unsaved {
    pub name: String,
    pub files: Vec<(String, Vec<u8>)>,
}

/// What saving came to.
pub enum Saved {
    Folder(PathBuf),
    Unsaved(Unsaved),
    Failed(String),
}

fn disk_full(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(28) | Some(122))
        || error.kind() == std::io::ErrorKind::StorageFull
}

/// feedback/<time>/ with the note's files; the files kept in memory if the disk's full.
pub fn save(files: Vec<(String, Vec<u8>)>) -> Saved {
    let Some(root) = feedback_dir() else {
        return Saved::Failed("no data folder".into());
    };
    let stamp = jiff::Zoned::now().strftime("%Y%m%d-%H%M%S").to_string();
    let mut folder = root.join(&stamp);
    let mut n = 1;
    while folder.exists() {
        n += 1;
        folder = root.join(format!("{stamp}-{n}"));
    }
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&folder)?;
        for (name, data) in &files {
            crate::files::write_atomic(&folder.join(name), data)?;
        }
        Ok(())
    })();
    match written {
        Ok(()) => Saved::Folder(folder),
        Err(error) if disk_full(&error) || std::env::var_os("BAUDE_FAKE_DISK_FULL").is_some() => {
            let _ = std::fs::remove_dir_all(&folder);
            Saved::Unsaved(Unsaved {
                name: folder
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(stamp),
                files,
            })
        }
        Err(error) => Saved::Failed(error.to_string()),
    }
}

/// The gh CLI, or None (BAUDE_GH: a stand-in, or empty for none).
pub fn gh_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("BAUDE_GH") {
        return (!path.is_empty()).then(|| PathBuf::from(path));
    }
    if let Some(paths) = std::env::var_os("PATH")
        && let Some(found) = std::env::split_paths(&paths)
            .map(|d| d.join("gh"))
            .find(|p| p.is_file())
    {
        return Some(found);
    }
    ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// gh, given body on its stdin: (it worked, what it printed or its error).
pub fn gh(args: &[&str], body: Option<&str>) -> (bool, String) {
    let Some(path) = gh_path() else {
        return (
            false,
            say(
                "deps.needs",
                &[
                    (
                        "feature",
                        say("fixes.send_feedback", &[]).trim_end_matches('…').into(),
                    ),
                    ("dep", "GitHub CLI".into()),
                ],
            ),
        );
    };
    let child = Command::new(path)
        .args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(if body.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return (false, "gh didn't start".into());
    };
    if let (Some(body), Some(mut stdin)) = (body, child.stdin.take()) {
        use std::io::Write;
        let _ = stdin.write_all(body.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) if out.status.success() => {
            (true, String::from_utf8_lossy(&out.stdout).trim().to_owned())
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            let said = if err.is_empty() {
                String::from_utf8_lossy(&out.stdout).trim().to_owned()
            } else {
                err
            };
            (false, said)
        }
        Err(error) => (false, error.to_string()),
    }
}

/// Whether a link is to an issue where Baude's own feedback is kept (fixview.open_github): Ongoing Feedback shows it.
pub fn is_feedback_issue(url: &str) -> bool {
    crate::pull_links::issue_url(url)
        .is_some_and(|(repo, _)| PRIVATE_FEEDBACK.iter().any(|(code, private)| [code, private].iter().any(|r| r.eq_ignore_ascii_case(repo))))
}

/// owner/name of the GitHub repository the checkout came from.
pub fn code_repo() -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(prefs::checkout())
        .args(["config", "--get", "remote.origin.url"])
        .output()
        .ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let re = regex::Regex::new(r"github\.com[:/]([\w.-]+/[\w.-]+?)(?:\.git)?/?$").ok()?;
    re.captures(&url).map(|c| c[1].to_owned())
}

fn gh_seen() -> &'static Mutex<Option<(Instant, Option<String>)>> {
    static SEEN: OnceLock<Mutex<Option<(Instant, Option<String>)>>> = OnceLock::new();
    SEEN.get_or_init(Mutex::default)
}

/// Where notes are filed: the private feedback repository if gh shows it you, else the checkout's own; None without
/// gh or GitHub. Slow the first time: off the main loop.
pub fn issues_repo() -> Option<String> {
    if let Some((at, repo)) = gh_seen().lock().unwrap().clone()
        && at.elapsed() < Duration::from_secs(GH_CHECKED_S)
    {
        return repo;
    }
    let mut repo = gh_path().and(code_repo()).and_then(|code| {
        match PRIVATE_FEEDBACK.iter().find(|(c, _)| *c == code) {
            None => Some(code),
            Some((_, private)) => {
                let (ok, out) = gh(&["repo", "view", private, "--json", "name"], None);
                if ok {
                    Some((*private).to_owned())
                } else if out.contains("Could not resolve to a Repository") {
                    Some(code)
                } else {
                    None
                }
            }
        }
    });
    if let Some(r) = &repo
        && !gh(&["api", &format!("repos/{r}"), "--silent"], None).0
    {
        repo = None;
    }
    *gh_seen().lock().unwrap() = Some((Instant::now(), repo.clone()));
    repo
}

pub fn forget_gh() {
    *gh_seen().lock().unwrap() = None;
}

/// An issue's title: the note's first line (90 characters at most), else how many captures it has.
pub fn issue_title(text: &str, captures: usize) -> String {
    let first = text
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if first.is_empty() {
        return format!(
            "Feedback: {captures} screen capture{}",
            if captures == 1 { "" } else { "s" }
        );
    }
    let chars: Vec<char> = first.chars().collect();
    if chars.len() <= 90 {
        first.to_owned()
    } else {
        chars[..89].iter().collect::<String>().trim_end().to_owned() + "…"
    }
}

pub fn note_mark(name: &str) -> String {
    format!("baude-note-{name}")
}

/// md's region blocks ("### Region N of capture M …" up to the next ## or ### heading): (start, end) byte ranges.
fn region_blocks(md: &str) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut at = 0;
    let mut open: Option<usize> = None;
    for line in md.split_inclusive('\n') {
        let heading = line.starts_with("## ") || line.starts_with("### ");
        if heading && let Some(start) = open.take() {
            out.push((start, at));
        }
        if line.starts_with("### Region ") && line.contains(" of capture ") {
            open = Some(at);
        }
        at += line.len();
    }
    if let Some(start) = open {
        out.push((start, md.len()));
    }
    out
}

fn longest_backticks(text: &str) -> usize {
    let mut best = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

/// md, at most this long, with its regions' words each in a code fence (GitHub links and pings nothing in one),
/// each saying what it had to leave out, the last how many regions there was no room for.
fn regions_within(md: &str, most: usize) -> String {
    let blocks = region_blocks(md);
    let rest_len = md.len() - blocks.iter().map(|(s, e)| e - s).sum::<usize>();
    let mut room = most as i64 - rest_len as i64 - 60;
    let mut words = ISSUE_REGIONS_MOST as i64;
    let (mut dropped, total) = (0usize, blocks.len());
    let mut out = String::new();
    let mut last = 0;
    for (i, (start, end)) in blocks.iter().enumerate() {
        out.push_str(&md[last..*start]);
        last = *end;
        let block = &md[*start..*end];
        let (head, text) = block.split_once('\n').unwrap_or((block, ""));
        let head = head.split(" (x ").next().unwrap_or(head);
        let text = text.trim();
        let quoted = text.starts_with('>');
        let text = if quoted {
            text.lines()
                .map(|l| {
                    l.strip_prefix("> ")
                        .or_else(|| l.strip_prefix('>'))
                        .unwrap_or(l)
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            text.to_owned()
        };
        let run = longest_backticks(&text).max(2) + 1;
        let fixed = (head.len() + 2 * run + 8 + 80) as i64;
        let mut piece = String::new();
        if dropped > 0 || room < fixed {
            dropped += 1;
        } else {
            let fits = words.min(room - fixed).max(0) as usize;
            let (mut kept, mut left) = (text.clone(), String::new());
            if text.len() > fits {
                let cut = text[..fits.min(text.len())]
                    .rfind('\n')
                    .filter(|c| *c > 0)
                    .unwrap_or(fits);
                let cut = (0..=cut.min(text.len()))
                    .rev()
                    .find(|c| text.is_char_boundary(*c))
                    .unwrap_or(0);
                kept = text[..cut].to_owned();
                left = format!(
                    "_(The other {} characters of its text are kept with the note.)_",
                    text.len() - kept.len()
                );
            }
            words -= kept.len() as i64;
            if quoted && !kept.is_empty() {
                let fence = "`".repeat(longest_backticks(&kept).max(2) + 1);
                kept = format!("{fence}\n{kept}\n{fence}");
            }
            piece = [head.to_owned(), kept, left]
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
                + "\n\n";
            room -= piece.len() as i64;
        }
        if i + 1 == total && dropped > 0 {
            piece.push_str(&format!(
                "_(The words in {dropped} more region{} are kept with the note.)_\n\n",
                if dropped == 1 { "" } else { "s" }
            ));
        }
        out.push_str(&piece);
    }
    out.push_str(&md[last..]);
    out
}

/// feedback.md as an issue's body, always short enough for GitHub: the heading left to the title, each capture's
/// picture (pictures: number → its address; one not uploaded said to be kept with the note), its screen text's link
/// left out, the regions' words fenced. The note's mark is its last line.
pub fn issue_body(md: &str, mark: &str, pictures: &BTreeMap<usize, String>) -> String {
    let mut md = if md.starts_with("# Feedback") {
        md.split_once('\n').map_or("", |(_, r)| r).to_owned()
    } else {
        md.to_owned()
    };
    let picture = regex::Regex::new(r"(?m)^!\[capture (\d+)\]\([^)]*\)$").unwrap();
    md = picture
        .replace_all(&md, |c: &regex::Captures| {
            let n: usize = c[1].parse().unwrap_or(0);
            match pictures.get(&n) {
                Some(url) => format!("![capture {n}]({url})"),
                None => format!("_(Capture {n}: kept with the note in Baude, not uploaded.)_"),
            }
        })
        .into_owned();
    md = regex::Regex::new(r"(?m)^Screen text: \[[^\]]*\]\([^)]*\)\n?")
        .unwrap()
        .replace_all(&md, "")
        .into_owned();
    let end = format!("\n\n{SENT_FROM} `{mark}`\n");
    let mut md = regions_within(&md, ISSUE_BODY_MOST - end.len())
        .trim()
        .to_owned();
    if md.len() > ISSUE_BODY_MOST - end.len() {
        let cut = "\n\n_(The rest is kept with the note.)_";
        let mut at = ISSUE_BODY_MOST - end.len() - cut.len();
        while !md.is_char_boundary(at) {
            at -= 1;
        }
        md.truncate(at);
        md.push_str(cut);
    }
    md + &end
}

fn note_pictures_branch(repo: &str) -> bool {
    let branch = format!("repos/{repo}/git/ref/heads/{NOTE_PICTURES_BRANCH}");
    if gh(&["api", &branch], None).0 {
        return true;
    }
    let (ok, default) = gh(
        &["api", &format!("repos/{repo}"), "--jq", ".default_branch"],
        None,
    );
    if !ok || default.is_empty() {
        return false;
    }
    let head = format!("repos/{repo}/git/ref/heads/{default}");
    let (mut ok, mut sha) = gh(&["api", &head, "--jq", ".object.sha"], None);
    if !ok && sha.to_lowercase().contains("empty") {
        let readme = base64::engine::general_purpose::STANDARD.encode(
            b"Pictures of notes filed by Baude's Send Feedback, on the feedback-shots branch.\n",
        );
        #[derive(Serialize)]
        struct PutReadme<'a> {
            message: &'a str,
            content: String,
        }
        let body = serde_json::to_string(&PutReadme {
            message: "Pictures of Send Feedback's notes",
            content: readme,
        })
        .unwrap_or_default();
        gh(
            &[
                "api",
                "-X",
                "PUT",
                &format!("repos/{repo}/contents/README.md"),
                "--input",
                "-",
            ],
            Some(&body),
        );
        (ok, sha) = gh(&["api", &head, "--jq", ".object.sha"], None);
    }
    if !ok || sha.is_empty() {
        return false;
    }
    let made = gh(
        &[
            "api",
            "-X",
            "POST",
            &format!("repos/{repo}/git/refs"),
            "-f",
            &format!("ref=refs/heads/{NOTE_PICTURES_BRANCH}"),
            "-f",
            &format!("sha={sha}"),
        ],
        None,
    )
    .0;
    made || gh(&["api", &branch], None).0
}

/// A note's captures (each one's marked picture where it has one) put on repo's feedback-shots branch under its
/// mark: number → address, those that went. Never to the code's own public repo.
pub fn upload_pictures(
    files: &[(String, Vec<u8>)],
    repo: &str,
    mark: &str,
) -> BTreeMap<usize, String> {
    let mut made = BTreeMap::new();
    if code_repo().as_deref() == Some(repo) {
        return made;
    }
    let re = regex::Regex::new(r"^capture-(\d+)(?:-marked)?\.png$").unwrap();
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    let mut pics: BTreeMap<usize, (&str, &[u8])> = BTreeMap::new();
    for (name, data) in files {
        if let Some(c) = re.captures(name) {
            let n: usize = c[1].parse().unwrap_or(0);
            let marked = name.ends_with("-marked.png");
            if marked || !names.contains(&format!("capture-{n}-marked.png").as_str()) {
                pics.insert(n, (name, data));
            }
        }
    }
    if pics.is_empty() || !note_pictures_branch(repo) {
        return made;
    }
    for (n, (name, data)) in pics {
        let path = format!("{mark}/{name}");
        #[derive(Serialize)]
        struct PutPicture<'a> {
            message: String,
            content: String,
            branch: &'a str,
        }
        let body = serde_json::to_string(&PutPicture {
            message: format!("{mark}: {name}"),
            content: base64::engine::general_purpose::STANDARD.encode(data),
            branch: NOTE_PICTURES_BRANCH,
        })
        .unwrap_or_default();
        let (ok, out) = gh(
            &[
                "api",
                "-X",
                "PUT",
                &format!("repos/{repo}/contents/{path}"),
                "--input",
                "-",
            ],
            Some(&body),
        );
        if ok || out.contains("wasn't supplied") {
            made.insert(
                n,
                format!("https://github.com/{repo}/blob/{NOTE_PICTURES_BRANCH}/{path}?raw=true"),
            );
        }
    }
    made
}

/// A note's issue made on repo from its feedback.md, its pictures put up first: (url, number), or gh's error.
fn create_issue(
    md: &str,
    repo: &str,
    mark: &str,
    files: &[(String, Vec<u8>)],
) -> Result<(String, Option<u64>), String> {
    let text = md
        .split_once('\n')
        .map(|(_, rest)| {
            rest.split("\n## ")
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned()
        })
        .unwrap_or_default();
    let captures = files
        .iter()
        .filter(|(n, _)| {
            regex::Regex::new(r"^capture-\d+\.png$")
                .unwrap()
                .is_match(n)
        })
        .count();
    let pictures = if captures > 0 {
        upload_pictures(files, repo, mark)
    } else {
        BTreeMap::new()
    };
    let title = issue_title(if text == "(no text)" { "" } else { &text }, captures);
    let body = issue_body(md, mark, &pictures);
    let (ok, out) = gh(
        &[
            "issue",
            "create",
            "--repo",
            repo,
            "--title",
            &title,
            "--body-file",
            "-",
        ],
        Some(&body),
    );
    let url = ok
        .then(|| {
            out.lines()
                .find(|l| l.starts_with("https://"))
                .map(str::to_owned)
        })
        .flatten();
    let Some(url) = url else {
        return Err(if out.is_empty() {
            say("host_errors.gh_create_failed", &[])
        } else {
            out
        });
    };
    let number = url
        .rsplit_once("/issues/")
        .and_then(|(_, n)| n.parse().ok());
    Ok((url, number))
}

fn folder_files(folder: &Path) -> Vec<(String, Vec<u8>)> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.starts_with("capture-") && name.ends_with(".png"))
                .then(|| std::fs::read(e.path()).ok().map(|d| (name, d)))
                .flatten()
        })
        .collect()
}

/// The note in folder filed on repo, once (a claim keeps Baude and Record from both filing it): its url, kept in the
/// folder's issue.json. again: it may have been before without its being known.
pub fn file_issue(folder: &Path, repo: &str, again: bool) -> Result<String, String> {
    let claim = folder.join(".filing");
    if let Ok(meta) = std::fs::metadata(&claim)
        && meta
            .modified()
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_some_and(|d| d.as_secs() > FILING_STALE_S)
    {
        let _ = std::fs::remove_file(&claim);
    }
    if std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&claim)
        .is_err()
    {
        return Err(say("feedback.filing_elsewhere", &[]));
    }
    let result = file_claimed(folder, repo, again);
    let _ = std::fs::remove_file(&claim);
    result
}

fn file_claimed(folder: &Path, repo: &str, again: bool) -> Result<String, String> {
    #[derive(Serialize, Deserialize)]
    struct KeptIssue {
        url: String,
        #[serde(default)]
        number: Option<u64>,
        #[serde(default)]
        repo: Option<String>,
    }
    #[derive(Deserialize)]
    struct ListedIssue {
        #[serde(default)]
        url: String,
        #[serde(default)]
        number: Option<u64>,
        #[serde(default)]
        body: String,
    }
    let kept = folder.join("issue.json");
    if let Ok(bytes) = std::fs::read(&kept)
        && let Ok(issue) = serde_json::from_slice::<KeptIssue>(&bytes)
        && !issue.url.is_empty()
    {
        return Ok(issue.url);
    }
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mark = note_mark(&name);
    if again {
        let (ok, out) = gh(
            &[
                "issue",
                "list",
                "--repo",
                repo,
                "--state",
                "all",
                "--limit",
                "5",
                "--search",
                &format!("\"{mark}\" in:body"),
                "--json",
                "number,url,body",
            ],
            None,
        );
        if !ok {
            return Err(out);
        }
        let last = format!("{SENT_FROM} `{mark}`");
        let found: Vec<ListedIssue> = serde_json::from_str(&out).unwrap_or_default();
        if let Some(issue) = found.into_iter().find(|i| {
            i.body
                .trim_end()
                .rsplit('\n')
                .next()
                .is_some_and(|l| l.trim() == last)
        }) {
            let record = KeptIssue {
                url: issue.url.clone(),
                number: issue.number,
                repo: Some(repo.to_owned()),
            };
            let _ = std::fs::write(&kept, serde_json::to_string(&record).unwrap_or_default());
            return Ok(issue.url);
        }
    }
    let md = std::fs::read_to_string(folder.join("feedback.md")).map_err(|e| e.to_string())?;
    let (url, number) = create_issue(&md, repo, &mark, &folder_files(folder))?;
    let record = KeptIssue {
        url: url.clone(),
        number,
        repo: Some(repo.to_owned()),
    };
    let _ = std::fs::write(&kept, serde_json::to_string(&record).unwrap_or_default());
    Ok(url)
}

/// An unsaved note filed from memory: its issue's url.
pub fn file_unsaved(note: &Unsaved, repo: &str) -> Result<String, String> {
    let md = note
        .files
        .iter()
        .find(|(n, _)| n == "feedback.md")
        .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
        .unwrap_or_default();
    create_issue(&md, repo, &note_mark(&note.name), &note.files).map(|(url, _)| url)
}

/// The oldest note not filed yet, filed, if gh can reach GitHub; its url. Not one just saved, nor one resolved.
pub fn file_next_saved() -> Option<String> {
    static NOT_TAKEN: OnceLock<Mutex<BTreeMap<PathBuf, Instant>>> = OnceLock::new();
    let not_taken = NOT_TAKEN.get_or_init(Mutex::default);
    let root = feedback_dir()?;
    let mut names: Vec<PathBuf> = std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    names.sort();
    let waiting: Vec<PathBuf> = names
        .into_iter()
        .filter(|f| !f.join("issue.json").exists() && !f.join("resolution.md").exists())
        .filter(|f| {
            not_taken
                .lock()
                .unwrap()
                .get(f)
                .is_none_or(|at| at.elapsed().as_secs() > NOT_TAKEN_WAIT_S)
        })
        .filter(|f| {
            std::fs::metadata(f.join("feedback.md"))
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|m| SystemTime::now().duration_since(m).ok())
                .is_some_and(|d| d.as_secs() > FILE_AFTER_S)
        })
        .collect();
    if waiting.is_empty() {
        return None;
    }
    let repo = issues_repo()?;
    for folder in waiting {
        match file_issue(&folder, &repo, true) {
            Ok(url) => return Some(url),
            Err(error) if error == say("feedback.filing_elsewhere", &[]) => continue,
            Err(_) => {
                forget_gh();
                if issues_repo().is_some() {
                    not_taken.lock().unwrap().insert(folder, Instant::now());
                }
                return None;
            }
        }
    }
    None
}

/// Notes not filed yet filed as they can be, a note a look every minute (started once; BAUDE_KEEP_FILING=0: not).
pub fn keep_filing() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if std::env::var("BAUDE_KEEP_FILING").as_deref() == Ok("0") || STARTED.set(()).is_err() {
        return;
    }
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(FILE_EVERY_S));
            let _ = file_next_saved();
        }
    });
}

/// What the filing toast says: Filed as an issue on <repo>, or why not.
pub fn filed_said(repo: &str, result: &Result<String, String>) -> String {
    match result {
        Ok(_) => say("feedback.filed", &[("repo", repo.into())]),
        Err(error) => match error.lines().next() {
            Some(why) => say(
                "feedback.not_filed_why",
                &[
                    ("repo", repo.into()),
                    ("why", why.chars().take(100).collect::<String>().into()),
                ],
            ),
            None => say("feedback.not_filed", &[("repo", repo.into())]),
        },
    }
}

/// A note's Context lines for the transcripts open as it's sent: each in a code fence under a heading.
pub fn report_lines(sources: &[(String, String)]) -> Vec<String> {
    let most = REPORT_MOST / sources.len().max(1);
    let mut lines = vec![];
    for (name, text) in sources {
        if text.is_empty() {
            continue;
        }
        let text: String = text.chars().take(most).collect();
        let fence = "`".repeat(3.max(longest_backticks(&text) + 1));
        lines.extend([
            String::new(),
            format!("Transcript of {name}:"),
            String::new(),
            format!("{fence}text"),
            text.trim_end_matches('\n').to_owned(),
            fence,
        ]);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_bodies_fence_regions() {
        let md = "# Feedback 2026\n\nA note\n\n## Context\n\n### Region 1 of capture 1 (x 1, y 2, 3×4 px)\n\n> hello `x`\n\n## Capture 1\n\n![capture 1](capture-1-marked.png)\nScreen text: [capture-1.txt](capture-1.txt)\n";
        let body = issue_body(md, "baude-note-x", &BTreeMap::new());
        assert!(body.contains("```\nhello `x`\n```"), "{body}");
        assert!(body.contains("not uploaded"));
        assert!(!body.contains("Screen text"));
        assert!(body.trim_end().ends_with("`baude-note-x`"));
        assert_eq!(issue_title("", 2), "Feedback: 2 screen captures");
    }

    #[test]
    #[cfg(unix)]
    fn a_notes_captures_go_on_the_pictures_branch_and_show_in_its_issue() {
        // (P803: filed through a gh that only says what it was asked, the note's capture put on the issues repo's
        // feedback-shots branch under the note's mark, and its picture shown in the issue's body from there)
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("gh.log");
        let gh = dir.path().join("gh");
        std::fs::write(
            &gh,
            format!(
                "#!/bin/sh\n{{ echo \"ARGS $*\"; [ \"$1\" = issue ] || [ \"$2\" = -X ] && cat; echo; }} >> '{}'\n\
                 case \"$1 $2\" in\n  'issue create') echo https://github.com/acme/notes/issues/9 ;;\n  *) echo '{{}}' ;;\nesac\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: (only this test files through gh; nothing else here reads BAUDE_GH)
        unsafe { std::env::set_var("BAUDE_GH", &gh) };
        // (let go however the test ends, a panic too: no later test files through this gh)
        struct Unset;
        impl Drop for Unset {
            fn drop(&mut self) {
                unsafe { std::env::remove_var("BAUDE_GH") };
            }
        }
        let _unset = Unset;
        // (a 1×1 PNG)
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
            .unwrap();
        let draft = Draft {
            text: "The button's cut off".into(),
            captures: vec![Capture { png, width: 1, height: 1, ..Default::default() }],
            ..Default::default()
        };
        let folder = dir.path().join("20261217-120000");
        std::fs::create_dir(&folder).unwrap();
        for (name, data) in note_files(&draft, &[], [0.2, 0.4, 0.8]) {
            std::fs::write(folder.join(name), data).unwrap();
        }
        let url = file_issue(&folder, "acme/notes", false).unwrap();
        assert_eq!(url, "https://github.com/acme/notes/issues/9");
        let said = std::fs::read_to_string(&log).unwrap();
        let mark = "baude-note-20261217-120000";
        assert!(
            said.contains(&format!("ARGS api -X PUT repos/acme/notes/contents/{mark}/capture-1.png")),
            "the capture put up: {said}"
        );
        assert!(said.contains("\"branch\":\"feedback-shots\""), "on the pictures branch: {said}");
        assert!(
            said.contains(&format!(
                "![capture 1](https://github.com/acme/notes/blob/feedback-shots/{mark}/capture-1.png?raw=true)"
            )),
            "shown in the issue: {said}"
        );
        assert!(!said.contains("not uploaded"), "{said}");
    }

    #[test]
    fn region_text() {
        let cap = Capture {
            items: vec![Item {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 10.0,
                text: "one two".into(),
                words: Some(vec![("one ".into(), 0.0, 40.0), ("two".into(), 40.0, 100.0)]),
                ..Item::default()
            }],
            ..Default::default()
        };
        assert_eq!(cap.text_in((0, 0, 30, 10)), vec!["one"]);
    }
}
