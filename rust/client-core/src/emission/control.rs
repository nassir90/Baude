//! What a Bot's browser tools ask of an Emission window, worked out once for every engine:
//! a request (a JSON object, `op` and its arguments) answered with one. The page is read and driven with the shared
//! page script ([`super::page`]); input is real where the engine gives it (the pointer moved, then pressed; keys one
//! at a time). The frontend gives the window ([`Browser`]) and each tab's page ([`Web`]); this runs on its thread.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    future::Future,
    path::PathBuf,
    pin::Pin,
    rc::Rc,
    time::{Duration, Instant},
};

use base64::Engine as _;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
// (what javascript_tool's code returns: any JS value, the page's own)
use serde_json::Value;

/// What a script's answer is when it's only run for what it does.
type Ignored = serde::de::IgnoredAny;
use sha1::{Digest, Sha1};

use super::{
    address::{address, pdf_name, pdf_path},
    page::{
        EM_REF, FRAME_LISTED, FRAME_NOTE, FRAME_PAGE, FRAME_REF, FRAME_RUN, NO_OFFSET, Offset,
        PAGE_JS, REPL_RUN, RIGHT_CLICK_JS, another_site, frame_parts, repl_bodies, within,
    },
    protocol::{ConsoleEntry, FieldValue, NetworkEntry, PointerEvent,
        AddCookiesReply, AnswerPromptReply, CloseTabReply, ControlReply, ControlRequest, Cookie,
        DownloadInfo, ErrorReply, HoveredReply, PromptAnswer, PromptInfo, PromptsReply,
        ScrollWhere, ScrolledQuickReply, SitesReply, SizeReply, TabInfo, TabReply, TabsReply,
    },
};
use crate::wire::constants::{SHOT_MAX, SHOT_QUALITY, ZOOM_MAX, ZOOM_QUALITY};

pub type Fut<T> = Pin<Box<dyn Future<Output = T>>>;

/// Between keys, as a person's.
const KEY_GAP: Duration = Duration::from_millis(30);
/// Between characters typed.
const TYPE_GAP: Duration = Duration::from_millis(12);
/// A page's load waited for this long at most.
const LOAD_S: f64 = 30.0;
/// A script's end waited for this long at most.
const JS_S: u64 = 120;
const PDF_S: u64 = 60;
const SNAPSHOT_S: u64 = 10;
/// read_page: what's shown, and this many screens above and below it.
const NEAR: i64 = 1;
const CAME_LINES: i64 = 30;
const CAME_CHARS: i64 = 1500;
const WAIT_S: f64 = 10.0;
const WAIT_MAX_S: f64 = 30.0;
/// The virtual display a Linux agent's Emission is on: resize's limits fit in it.
pub const SCREEN: (i64, i64) = (3840, 2400);

/// What changes the page: done in the order it came.
const INPUT: &[&str] = &[
    "click",
    "drag",
    "hover",
    "type",
    "key",
    "scroll",
    "form_input",
    "navigate",
    "new_tab",
    "close_tab",
    "select_tab",
    "answer_prompt",
    "resize",
    "copy",
    "paste",
];
/// An agent's: answered with what changed.
const DIFFED: &[&str] = &["click", "type", "key", "form_input", "navigate", "wait"];

#[derive(Clone, Debug, Default)]
pub struct PageState {
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
}

/// A page as pixels, RGBA, w × h.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A webview can disappear without completing its native capture callback.
/// Stop waiting for that request without affecting later captures on this tab.
async fn wait_for_snapshot(shot: Fut<Result<Picture, String>>, deadline: Fut<()>) -> Result<Picture, String> {
    use futures_util::future::{Either, select};
    match select(shot, deadline).await {
        Either::Left((result, _)) => result.map_err(|why| format!("no screenshot: {why}")),
        Either::Right(_) => Err(format!("no screenshot after {SNAPSHOT_S} s")),
    }
}

/// A tab's page, as the engine has it.
pub trait Web {
    /// code run as an async function's body in the page (page: its own world; else Emission's, where PAGE_JS's em
    /// is): what it returned, as JSON text, or why it failed.
    fn run_js(&self, code: String, page: bool) -> Fut<Result<String, String>>;

    /// All engines dispatch evaluation immediately. The effect owns its own
    /// fade and must never hold up a tool waiting for a script result.
    fn show_activity(&self) {
        static SCRIPT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let script = SCRIPT.get_or_init(|| {
            let v = crate::glow::GlowTokens::default();
            let stops = (0..=v.reach.ceil() as usize)
                .map(|d| format!("rgba(55,155,255,{:.4}) {d}px", crate::glow::glow_at(&v, d as f64)))
                .collect::<Vec<_>>().join(",");
            let tokens = serde_json::json!({"stops":stops,
                "fadeIn":v.fade_in*1000., "hold":v.hold*1000., "fadeOut":v.fade_out*1000.});
            include_str!("activity.js").replace("__VIGNETTE__", &tokens.to_string())
        });
        drop(self.run_js(script.clone(), false));
    }
    /// code run in a frame from another site, by its path from the top: engines that can.
    fn run_js_in_frame(
        &self,
        // (the frames' indexes, from the top: FRAME_RUN's path)
        _path: Vec<u32>,
        _code: String,
        _page: bool,
    ) -> Option<Fut<Result<String, String>>> {
        None
    }
    fn alive(&self) -> bool;
    fn state(&self) -> PageState;
    fn load(&self, url: &str);
    fn back(&self);
    fn forward(&self);
    fn reload(&self);
    fn snapshot(&self) -> Fut<Result<Picture, String>>;
    fn pdf(&self, path: PathBuf) -> Fut<Result<(), String>>;
    /// The PDF viewer's text script, when a PDF is shown in Emission's own viewer.
    fn pdf_text(&self, _cap: i64) -> Option<String> {
        None
    }
    fn move_to(&self, x: f64, y: f64);
    fn click(
        &self,
        x: f64,
        y: f64,
        button: &str,
        count: u32,
        mods: &[String],
        press_ms: Option<u64>,
    );
    fn drag(&self, path: &[(f64, f64)]);
    fn key(&self, name: &str, mods: &[String]) -> Result<(), String>;
    /// A character typed as a key press, if a key here makes it (else the page's own editing puts it in).
    fn type_char(&self, ch: char) -> bool;
    /// A real wheel turned over x, y; Err if this engine has none (scrolled by script then).
    fn wheel(&self, x: f64, y: f64, dx: i64, dy: i64) -> Result<(), String>;
    /// Whether its window has the keys (else a click gives what's clicked focus by script).
    fn keyed(&self) -> bool {
        true
    }
}

/// The window, as the tools see it.
pub trait Browser {
    type Web: Web + 'static;
    fn tabs(&self) -> Vec<(String, Rc<Self::Web>)>;
    fn selected(&self) -> Option<String>;
    fn select(&self, id: &str);
    fn open(&self, url: &str) -> (String, Rc<Self::Web>);
    fn close(&self, id: &str);
    fn profile(&self) -> String;
    fn downloads(&self) -> Vec<DownloadInfo> {
        Vec::new()
    }
    /// A page's own prompts waiting (alert, confirm, prompt, a sign-in, files): tab None, every tab's.
    fn prompts(&self, _tab: Option<&str>) -> Vec<PromptInfo> {
        Vec::new()
    }
    fn answer_prompt(&self, _ans: &PromptAnswer) -> Result<(), String> {
        Err("no prompt is waiting".into())
    }
    /// The window's page made w × h CSS pixels (its size less its page's, plus that).
    fn resize(&self, _w: i64, _h: i64, _inner: (i64, i64)) {}
    fn cookies(&self) -> Fut<Result<Vec<Cookie>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn add_cookies(&self, _cookies: Vec<Cookie>) -> Fut<Result<usize, String>> {
        Box::pin(async { Err("this browser can't add cookies".to_string()) })
    }
    /// A pause on the frontend's own clock.
    fn sleep(&self, d: Duration) -> Fut<()>;
}

#[derive(Default)]
struct Kept {
    /// Each tab's last screenshot's pixels to the page's.
    scales: HashMap<String, f64>,
    /// Each tab's last read_page: what was asked and a hash of what it gave.
    reads: HashMap<String, (String, String)>,
    /// The tab an agent's at.
    acted: Option<String>,
    /// Input waiting its turn, and the one being done.
    queue: InputQueue,
    /// What the Bot last did with the mouse, numbered (watchers play it).
    pointer: VecDeque<PointerEvent>,
    pointer_seq: u64,
}

impl Kept {
    fn forget_tab(&mut self, id: &str) {
        self.reads.remove(id);
        self.scales.remove(id);
        if self.acted.as_deref() == Some(id) {
            self.acted = None;
        }
    }
}

/// A cancelled future must also release its place, even while waiting to run.
struct InputTicket<'a> {
    kept: &'a RefCell<Kept>,
    id: u64,
}

impl<'a> InputTicket<'a> {
    fn new(kept: &'a RefCell<Kept>) -> Self {
        Self { kept, id: kept.borrow_mut().queue.ticket() }
    }

    fn turn(&self) -> bool {
        self.kept.borrow_mut().queue.turn(self.id)
    }
}

impl Drop for InputTicket<'_> {
    fn drop(&mut self) {
        self.kept.borrow_mut().queue.done(self.id);
    }
}

/// The Bot's pointer's moves kept for watchers.
const POINTER_KEPT: usize = 8;

/// Input (what changes a page) done in the order it came, one at a time: each a
/// ticket, its turn once those before it are done, or let go of (go_on) once what was asked is done and only its
/// answer waits on the page (settle): a page loading never holds up the input after it (a streamed tab's switch).
#[derive(Debug, Default)]
struct InputQueue {
    waiting: VecDeque<u64>,
    next: u64,
    doing: Option<u64>,
}

impl InputQueue {
    /// A ticket for input come now: last in line.
    fn ticket(&mut self) -> u64 {
        self.next += 1;
        self.waiting.push_back(self.next);
        self.next
    }

    /// Whether it's t's turn (it's first in line): t is then the one being done.
    fn turn(&mut self, t: u64) -> bool {
        let first = self.doing.is_none() && self.waiting.front() == Some(&t);
        if first {
            self.doing = Some(t);
        }
        first
    }

    /// The one being done let go of before it's answered: the next one's turn.
    fn go_on(&mut self) {
        if let Some(t) = self.doing.take() {
            self.waiting.retain(|q| *q != t);
        }
    }

    /// t done (answered, or failed): out of line, if it's still in it.
    fn done(&mut self, t: u64) {
        self.waiting.retain(|q| *q != t);
        if self.doing == Some(t) {
            self.doing = None;
        }
    }
}

pub struct Control<B: Browser> {
    pub win: Rc<B>,
    kept: RefCell<Kept>,
}

type Res = Result<ControlReply, String>;

fn js_lit<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("serialize JS literal")
}

#[derive(Deserialize)]
struct FrameCross {
    #[serde(default)]
    frame: String,
    #[serde(default)]
    origin: String,
    /// The frames' indexes, from the top (forwarded to `Web::run_js_in_frame`).
    #[serde(default)]
    path: Vec<u32>,
    #[serde(default)]
    off: Vec<f64>,
    #[serde(rename = "ref", default)]
    ref_id: String,
    #[serde(default)]
    rest: Vec<String>,
}

/// What FRAME_RUN answers: the frame from another site it stopped at (cross), the frames' path to run the page's
/// own code in (at), or what the body gave (in, as T) and where its frame is (off).
#[derive(Deserialize)]
#[serde(bound = "T: Deserialize<'de>")]
struct FrameEnvelope<T> {
    #[serde(rename = "\u{2063}cross", default)]
    cross: Option<FrameCross>,
    #[serde(rename = "\u{2063}at", default)]
    at: Option<Vec<u32>>,
    #[serde(rename = "\u{2063}in", default = "Option::default")]
    value: Option<T>,
    #[serde(default)]
    off: Option<Vec<f64>>,
}

#[derive(Deserialize)]
struct FindResult {
    #[serde(default)]
    found: Vec<String>,
    #[serde(default)]
    partly: bool,
}

#[derive(Default, Deserialize)]
struct CopyResult {
    #[serde(default)]
    text: String,
    #[serde(default)]
    handled: bool,
}

#[derive(Default, Deserialize)]
struct ViewportWh {
    #[serde(default)]
    w: f64,
    #[serde(default)]
    h: f64,
}

#[derive(Default, Deserialize)]
struct CentreResult {
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    /// The element covering the target point, as em.centre says it (its line).
    #[serde(default)]
    covered: Option<String>,
}

#[derive(Default, Deserialize)]
struct ReadPageResult {
    #[serde(default)]
    text: String,
    #[serde(default)]
    cut: bool,
    #[serde(default)]
    above: i64,
    #[serde(default)]
    below: i64,
}

#[derive(Default, Deserialize)]
struct ReplCheckResult {
    #[serde(default)]
    at: Option<usize>,
    #[serde(default)]
    unchecked: bool,
    #[serde(default)]
    why: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplThrew {
    #[serde(rename = "\u{2063}threw")]
    threw: String,
}

#[derive(Default, Deserialize)]
struct ScrollSnap {
    /// em.snap()'s id, said back to em.changes().
    #[serde(default)]
    sid: String,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
}

#[derive(Deserialize)]
struct ScrollDone {
    #[serde(rename = "where")]
    place: ScrollWhere,
    /// What came into view, as em.changes() says it.
    #[serde(default)]
    came: String,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum WaitTarget<'a> {
    Ref(&'a str),
    Selector(&'a str),
    Text(&'a str),
}

impl<'a> WaitTarget<'a> {
    fn value(&self) -> &'a str {
        match self {
            Self::Ref(s) | Self::Selector(s) | Self::Text(s) => s,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WaitMet {
    Err(String),
    Bool(bool),
    Null,
    Other(serde::de::IgnoredAny),
}

/// A picture's part (x, y, w, h: its pixels) as a pw × ph JPEG on white, base64.
pub fn jpeg_of(
    pic: &Picture,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    pw: u32,
    ph: u32,
    quality: u8,
) -> Result<String, String> {
    use image::GenericImageView;
    let src = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(pic.width, pic.height, &pic.rgba)
        .ok_or("a picture of no size")?;
    let part = image::imageops::crop_imm(
        &src,
        x.max(0.0) as u32,
        y.max(0.0) as u32,
        (w as u32).max(1).min(pic.width),
        (h as u32).max(1).min(pic.height),
    );
    let on_white = |p: image::Rgba<u8>| {
        let a = u32::from(p[3]);
        let mix = |c: u8| if a == 255 { c } else { ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8 };
        image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    };
    let (pw, ph) = (pw.max(1), ph.max(1));
    let mut flat = image::RgbImage::new(pw, ph);
    if part.dimensions() == (pw, ph) {
        for ((_, _, p), q) in part.pixels().zip(flat.pixels_mut()) {
            *q = on_white(p);
        }
    } else {
        let scaled = image::imageops::resize(&*part, pw, ph, image::imageops::FilterType::Triangle);
        for (p, q) in scaled.pixels().zip(flat.pixels_mut()) {
            *q = on_white(*p);
        }
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&flat)
        .map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out))
}

impl<B: Browser + 'static> Control<B> {
    pub fn new(win: Rc<B>) -> Rc<Self> {
        Rc::new(Self {
            win,
            kept: RefCell::new(Kept::default()),
        })
    }

    /// The tab a Bot's tools last acted in (its tab glows, BaudeInternal#483).
    pub fn acted(&self) -> Option<String> {
        self.kept.borrow().acted.clone()
    }

    /// Also used when the person closes a tab outside the control protocol.
    pub fn forget_tab(&self, id: &str) {
        self.kept.borrow_mut().forget_tab(id);
    }

    fn tab(&self, msg: &ControlRequest) -> Result<(String, Rc<B::Web>), String> {
        let (id, t) = self.find_tab(msg)?;
        if !msg.from_pane {
            self.kept.borrow_mut().acted = Some(id.clone());
            t.show_activity();
        }
        Ok((id, t))
    }

    fn find_tab(&self, msg: &ControlRequest) -> Result<(String, Rc<B::Web>), String> {
        let want = msg.tab.as_deref();
        let selected = self.win.selected();
        for (id, t) in self.win.tabs() {
            let matches = match want {
                Some(w) => w == id,
                None => selected.as_deref() == Some(id.as_str()),
            };
            if matches {
                self.win.select(&id);
                return Ok((id, t));
            }
        }
        if let Some(want) = want {
            return Err(format!("no tab {want}: tabs_context lists them"));
        }
        Ok(self.win.open("about:blank"))
    }

    pub fn describe(&self, id: &str, t: &B::Web) -> TabInfo {
        let st = t.state();
        let prompts = self.win.prompts(Some(id));
        TabInfo {
            tab: id.to_owned(),
            title: st.title,
            url: st.url,
            loading: st.loading,
            selected: self.win.selected().as_deref() == Some(id),
            acted: (self.kept.borrow().acted.as_deref() == Some(id)).then_some(true),
            prompts: (!prompts.is_empty()).then_some(prompts),
        }
    }

    /// What the Bot did with the mouse (never the Browser page's own), for its pointer: kind hover, click, drag or
    /// scroll at x, y (the page's CSS pixels).
    fn pointed(&self, msg: &ControlRequest, mut ev: PointerEvent) {
        if msg.from_pane {
            return;
        }
        let mut kept = self.kept.borrow_mut();
        kept.pointer_seq += 1;
        ev.seq = kept.pointer_seq;
        let round = |v: f64| (v * 10.0).round() / 10.0;
        ev.x = round(ev.x);
        ev.y = round(ev.y);
        if let Some(path) = ev.path.as_mut() {
            path.truncate(40);
            for p in path.iter_mut() {
                *p = [round(p[0]), round(p[1])];
            }
        }
        kept.pointer.push_back(ev);
        while kept.pointer.len() > POINTER_KEPT {
            kept.pointer.pop_front();
        }
    }

    /// The Bot's pointer's last moves (the watch's state).
    pub fn pointer_log(&self) -> Vec<PointerEvent> {
        self.kept.borrow().pointer.iter().cloned().collect()
    }

    fn tab_reply(&self, id: &str, t: &B::Web) -> TabReply {
        TabReply::of(self.describe(id, t))
    }

    fn open_tab(&self, id: &str) -> bool {
        self.win.tabs().iter().any(|(i, _)| i == id)
    }

    /// A request answered. Input waits its turn behind input before it.
    pub fn run(self: &Rc<Self>, msg: ControlRequest) -> Fut<ControlReply> {
        let me = Rc::clone(self);
        Box::pin(async move {
            let op = msg.op.clone();
            let input = INPUT.contains(&op.as_str());
            let ticket = input.then(|| InputTicket::new(&me.kept));
            if let Some(t) = &ticket {
                while !t.turn() {
                    me.win.sleep(Duration::from_millis(5)).await;
                }
            }
            let result = if DIFFED.contains(&op.as_str()) && !msg.from_pane {
                me.diffed(&op, &msg).await
            } else {
                me.op(&op, &msg).await
            };
            drop(ticket);
            match result {
                Ok(v) => v,
                Err(why) => ControlReply::Error(ErrorReply {
                    error: why,
                    prompts: None,
                }),
            }
        })
    }

    /// What changed on screen meanwhile, after the op (em.snap before, em.changes after).
    async fn diffed(self: &Rc<Self>, op: &str, msg: &ControlRequest) -> Res {
        let (_, t) = self.tab(msg)?;
        let frame = frame_parts(msg.ref_id.as_deref(), msg.frame.as_deref())?;
        let sid = self
            .js::<Option<String>>(&t, "return em.snap()", frame.clone(), false)
            .await
            .ok()
            .and_then(|(v, _)| v);
        let mut reply = self.op(op, msg).await?;
        let Some(sid) = sid else {
            return Ok(reply);
        };
        if reply.is_error() || !t.alive() {
            return Ok(reply);
        }
        if let Ok((changed, _)) = self
            .js::<String>(
                &t,
                &format!("return await em.changes({}, {CAME_LINES}, {CAME_CHARS})", js_lit(&sid)),
                frame,
                false,
            )
            .await
        {
            reply.set_changed(changed);
        }
        Ok(reply)
    }

    // ---- scripts

    /// body run in t's page (Emission's world, or the page's own): what it returned, as T, and where the frame it
    /// ran in is on the page.
    async fn js<T: DeserializeOwned>(
        &self,
        t: &Rc<B::Web>,
        body: &str,
        frame: Option<Vec<String>>,
        page: bool,
    ) -> Result<(T, Offset), String> {
        match frame {
            Some(parts) => self.framed(t, body, page, parts).await,
            None => {
                let code = if page { body.to_string() } else { format!("{PAGE_JS}{body}") };
                let text = self.run_in(t, None, code, page).await?;
                Ok((decoded(&text)?, NO_OFFSET))
            }
        }
    }

    fn framed<'a, T: DeserializeOwned + 'a>(
        &'a self,
        t: &'a Rc<B::Web>,
        body: &'a str,
        page: bool,
        parts: Vec<String>,
    ) -> Pin<Box<dyn Future<Output = Result<(T, Offset), String>> + 'a>> {
        Box::pin(self.framed_measuring(t, body, page, parts, false))
    }

    /// Where a frame from another site was gone through, where the frame is is asked again after (what was run may
    /// have scrolled the page): measuring, that.
    async fn framed_measuring<T: DeserializeOwned>(
        &self,
        t: &Rc<B::Web>,
        body: &str,
        page: bool,
        parts: Vec<String>,
        measuring: bool,
    ) -> Result<(T, Offset), String> {
        let asked = parts.clone();
        // (the frames' indexes from the top, forwarded to `Web::run_js_in_frame`)
        let mut path: Vec<u32> = Vec::new();
        let mut off = NO_OFFSET;
        let mut root = String::new();
        let mut parts = parts;
        let mut page_js = PAGE_JS.to_string();
        let mut in_frame = false;
        loop {
            let code = FRAME_RUN
                .replace("__SPEC__", &js_lit(&parts))
                .replace("__ROOT__", &js_lit(&root))
                .replace("__PATHONLY__", if page { "true" } else { "false" })
                .replace("__PAGE__", &PAGE_JS.replace(EM_REF, FRAME_REF))
                .replace("__BODY__", if page { "" } else { body });
            let text = self.run_in(t, in_frame.then(|| path.clone()), format!("{page_js}{code}"), false).await?;
            let env: FrameEnvelope<T> = serde_json::from_str(&text).unwrap_or(FrameEnvelope {
                cross: None,
                at: None,
                value: None,
                off: None,
            });
            if let Some(c) = env.cross {
                if t.run_js_in_frame(Vec::new(), String::new(), false).is_none() {
                    return Err(format!(
                        "frame {} is {}: this system's browser can't reach into another site's frame",
                        c.frame,
                        another_site(&c.origin)
                    ));
                }
                path.extend(c.path);
                if c.off.len() == 4 {
                    off = within(off, (c.off[0], c.off[1], c.off[2], c.off[3]));
                }
                root = c.ref_id;
                parts = c.rest;
                page_js = PAGE_JS.replace(EM_REF, &format!("id = {} + '.' + (++n)", js_lit(&root)));
                in_frame = true;
                continue;
            }
            if page {
                let at = js_lit(&env.at.unwrap_or_default());
                let code = FRAME_PAGE.replace("__PATH__", &at).replace("__BODY__", body);
                let text = self.run_in(t, in_frame.then(|| path.clone()), code, true).await?;
                return Ok((decoded(&text)?, off));
            }
            // (what the body gave: as T, a body that gave nothing as JSON's null would be)
            let value = match env.value {
                Some(v) => v,
                None => decoded("null")?,
            };
            if in_frame && !measuring {
                let (_, off): (serde::de::IgnoredAny, Offset) =
                    Box::pin(self.framed_measuring(t, "return null", false, asked, true)).await?;
                return Ok((value, off));
            }
            let off = match env.off {
                Some(o) if o.len() == 4 => within(off, (o[0], o[1], o[2], o[3])),
                _ => off,
            };
            return Ok((value, off));
        }
    }

    /// code run (in a frame from another site, by path, if given): what it gave, as JSON text.
    async fn run_in(
        &self,
        t: &Rc<B::Web>,
        // (the frames' indexes from the top)
        frame: Option<Vec<u32>>,
        code: String,
        page: bool,
    ) -> Result<String, String> {
        if !t.alive() {
            return Err("the tab has closed: tabs_context lists the open ones".into());
        }
        let has_dialog = self.win.prompts(None).into_iter().any(|p| p.is_script_dialog());
        if has_dialog {
            return Err("the page is waiting on its prompt, and runs nothing till it's answered (answer_prompt)".into());
        }
        let run = match frame {
            Some(path) => t
                .run_js_in_frame(path, code, page)
                .ok_or("this browser can't reach into another site's frame")?,
            None => t.run_js(code, page),
        };
        let timeout = self.win.sleep(Duration::from_secs(JS_S));
        match futures_util::future::select(run, timeout).await {
            futures_util::future::Either::Left((got, _)) => got,
            futures_util::future::Either::Right(_) => Err(format!("the script hadn't finished after {JS_S} s")),
        }
    }

    /// The tab described (with extra fields applied) once its page has loaded, LOAD_S at most, after a moment to start.
    async fn settle(
        &self,
        id: &str,
        t: &Rc<B::Web>,
        msg: &ControlRequest,
        extra: impl FnOnce(&mut TabReply),
        started: Instant,
    ) -> Res {
        if !msg.from_pane {
            // (what was asked is done: the input after it isn't held while only its answer waits on the page)
            self.kept.borrow_mut().queue.go_on();
            loop {
                let waited = started.elapsed().as_secs_f64();
                let loading = t.alive() && t.state().loading;
                if waited >= 0.35
                    && (!loading || waited >= LOAD_S || !self.win.prompts(Some(id)).is_empty())
                {
                    break;
                }
                self.win.sleep(Duration::from_millis(100)).await;
            }
        }
        // Navigation replaces the document that received the initial pulse.
        if !msg.from_pane && t.alive() {
            self.kept.borrow_mut().acted = Some(id.to_owned());
            t.show_activity();
        }
        let mut reply = self.tab_reply(id, t);
        extra(&mut reply);
        Ok(ControlReply::Tab(Box::new(reply)))
    }

    // ---- the ops

    async fn op(self: &Rc<Self>, op: &str, msg: &ControlRequest) -> Res {
        match op {
            "tabs" => {
                let tabs: Vec<TabInfo> = self
                    .win
                    .tabs()
                    .iter()
                    .map(|(id, t)| self.describe(id, t))
                    .collect();
                let downloads = self.win.downloads();
                let skip = downloads.len().saturating_sub(10);
                Ok(ControlReply::Tabs(TabsReply {
                    profile: self.win.profile(),
                    tabs,
                    downloads: downloads[skip..].to_vec(),
                    note: None,
                }))
            }
            "select_tab" => {
                let (id, t) = self.tab(msg)?;
                Ok(ControlReply::Tab(Box::new(self.tab_reply(&id, &t))))
            }
            "new_tab" => {
                let (id, t) = self.win.open(&address(
                    msg.url.as_deref().unwrap_or("about:blank"),
                ));
                self.settle(&id, &t, msg, |_| {}, Instant::now()).await
            }
            "close_tab" => {
                let (id, _t) = self.tab(msg)?;
                if self.win.tabs().len() == 1 {
                    self.win.open("about:blank");
                }
                self.win.close(&id);
                self.forget_tab(&id);
                let tabs: Vec<TabInfo> = self
                    .win
                    .tabs()
                    .iter()
                    .filter(|(i, _)| *i != id)
                    .map(|(i, t)| self.describe(i, t))
                    .collect();
                Ok(ControlReply::CloseTab(CloseTabReply {
                    closed: id,
                    tabs,
                    note: None,
                }))
            }
            "navigate" => {
                let (id, t) = self.tab(msg)?;
                match msg.url.as_deref().unwrap_or("") {
                    "back" => t.back(),
                    "forward" => t.forward(),
                    "reload" => t.reload(),
                    url => t.load(&address(url)),
                }
                self.settle(&id, &t, msg, |_| {}, Instant::now()).await
            }
            "screenshot" => self.screenshot(msg).await,
            "zoom" => self.zoom(msg).await,
            "save_pdf" => self.save_pdf_op(msg).await,
            "read_page" => self.read_page(msg).await,
            "find" => {
                let (id, t) = self.tab(msg)?;
                let query = msg
                    .query
                    .as_deref()
                    .filter(|q| !q.trim().is_empty())
                    .ok_or("find needs a query")?;
                let limit = msg.limit.unwrap_or(10);
                let frame = frame_parts(msg.ref_id.as_deref(), msg.frame.as_deref())?;
                let (got, _) = self
                    .js::<FindResult>(
                        &t,
                        &format!("return em.find({}, {limit})", js_lit(&query)),
                        frame,
                        false,
                    )
                    .await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.found = Some(got.found);
                if got.partly {
                    reply.note = Some("nothing matches every word: the closest".into());
                }
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "get_text" => {
                let (id, t) = self.tab(msg)?;
                let cap = msg.max_chars.unwrap_or(50000);
                let frame = frame_parts(msg.ref_id.as_deref(), msg.frame.as_deref())?;
                if frame.is_none()
                    && let Some(pdf) = t.pdf_text(cap)
                {
                    let (text, _) = self.js::<Option<String>>(&t, &pdf, None, true).await?;
                    let mut reply = self.tab_reply(&id, &t);
                    reply.text = Some(text.unwrap_or_default());
                    return Ok(ControlReply::Tab(Box::new(reply)));
                }
                let body = format!(
                    "const el = document.querySelector('main, article, [role=main]') || document.body;const t = \
                     (el.innerText || ''); return t.length > {cap} ? t.slice(0, {cap}) + '\\n(… ' + (t.length - {cap}) + \
                     ' more characters)' : t"
                );
                let (text, _) = self
                    .js::<Option<String>>(&t, &body, frame, false)
                    .await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.text = Some(text.unwrap_or_default());
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "javascript" => self.javascript(msg).await,
            "click" => self.click(msg).await,
            "drag" => {
                let (id, t) = self.tab(msg)?;
                let scale = if msg.css { 1.0 } else { self.scale(&id) };
                let path: Vec<(f64, f64)> = msg
                    .drag_points()
                    .into_iter()
                    .map(|(x, y)| (x / scale, y / scale))
                    .collect();
                if path.len() < 2 {
                    return Err("a drag needs a path of two points at least".into());
                }
                let started = Instant::now();
                self.pointed(
                    msg,
                    PointerEvent::at("drag", path[0].0, path[0].1)
                        .with_path(path.iter().map(|p| [p.0, p.1]).collect()),
                );
                t.drag(&path);
                let n = path.len();
                self.settle(&id, &t, msg, |r| r.dragged = Some(n), started)
                    .await
            }
            "hover" => {
                let (id, t) = self.tab(msg)?;
                let (x, y, _) = self.point(&id, &t, msg).await?;
                self.pointed(msg, PointerEvent::at("hover", x, y));
                t.move_to(x, y);
                if msg.from_pane {
                    return Ok(ControlReply::Hovered(HoveredReply { hovered: true }));
                }
                self.win.sleep(Duration::from_millis(80)).await;
                Ok(ControlReply::Tab(Box::new(self.tab_reply(&id, &t))))
            }
            "type" => self.type_text(msg).await,
            "copy" => {
                let (id, t) = self.tab(msg)?;
                let cut = msg.cut;
                let body = format!(
                    "const el = document.activeElement;if (el && el.type === 'password') return {{text: '', handled: false}};\
                     const data = new DataTransfer();const ev = new ClipboardEvent({}, {{clipboardData: data, bubbles: true, \
                     cancelable: true}});const handled = !(el || document.body).dispatchEvent(ev);let text = \
                     data.getData('text/plain');if (!text && !handled) {{  if (el && 'value' in el && typeof \
                     el.selectionStart === 'number')    text = el.value.slice(el.selectionStart, el.selectionEnd);  else \
                     text = String(getSelection());  if (text && {cut}) document.execCommand('delete');}}return {{text: text \
                     || '', handled}}",
                    js_lit(&(if cut { "cut" } else { "copy" }))
                );
                let (r, _) = self.js::<CopyResult>(&t, &body, None, false).await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.text = Some(r.text);
                reply.handled = Some(r.handled);
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "paste" => {
                let (id, t) = self.tab(msg)?;
                let text = msg.text.as_deref().unwrap_or("");
                let body = format!(
                    "const text = {}, el = document.activeElement;const data = new DataTransfer(); \
                     data.setData('text/plain', text);const ev = new ClipboardEvent('paste', {{clipboardData: data, bubbles: \
                     true, cancelable: true}});if (!(el || document.body).dispatchEvent(ev)) return true;if \
                     (!em.editable(el)) return false;if (!document.execCommand('insertText', false, text) && 'value' in el)  \
                     em.setValue(el, el.value.slice(0, el.selectionStart) + text + el.value.slice(el.selectionEnd));return true",
                    js_lit(&text)
                );
                let (ok, _) = self.js::<Option<bool>>(&t, &body, None, false).await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.pasted = Some(ok.unwrap_or(false));
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "key" => self.key(msg).await,
            "scroll" => self.scroll(msg).await,
            "wait" => self.wait(msg).await,
            "console" => {
                let (id, t) = self.tab(msg)?;
                let body = format!(
                    "const log = window[Symbol.for('emission.console')] || [];const p = {};let re = null;try {{ re = p ? \
                     new RegExp(p) : null; }} catch (e) {{ re = {{test: x => x.includes(p)}}; }}const errors = {};const got \
                     = log.filter(e => (!re || re.test(e.text)) && (!errors || e.level === 'error')).slice(-{});if ({}) \
                     log.length = 0; return got",
                    js_lit(&msg.pattern.as_deref().unwrap_or("")),
                    msg.only_errors,
                    msg.limit.unwrap_or(100).max(1),
                    msg.clear
                );
                let (got, _) = self.js::<Vec<ConsoleEntry>>(&t, &body, None, true).await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.console = Some(got);
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "network" => {
                let (id, t) = self.tab(msg)?;
                let body = format!(
                    "const p = {}, K = Symbol.for('emission.network');const since = window[K] ?? -1;const got = \
                     [...performance.getEntriesByType('navigation'), ...performance.getEntriesByType('resource')].filter(e \
                     => e.startTime > since && (!p || e.name.includes(p))).slice(-{}).map(e => ({{url: e.name, type: \
                     e.initiatorType || e.entryType, status: e.responseStatus || null, ms: Math.round(e.duration), bytes: \
                     e.transferSize || null}}));if ({}) window[K] = performance.now(); return got",
                    js_lit(&msg.url_pattern.as_deref().unwrap_or("")),
                    msg.limit.unwrap_or(100).max(1),
                    msg.clear
                );
                let (got, _) = self.js::<Vec<NetworkEntry>>(&t, &body, None, false).await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.requests = Some(got);
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "resize" => {
                let (id, t) = self.tab(msg)?;
                let (w, h) = (
                    msg.width.unwrap_or(0.0) as i64,
                    msg.height.unwrap_or(0.0) as i64,
                );
                if !(200..=SCREEN.0 - 200).contains(&w) || !(200..=SCREEN.1 - 300).contains(&h) {
                    return Err(format!(
                        "width between 200 and {}, height between 200 and {}",
                        SCREEN.0 - 200,
                        SCREEN.1 - 300
                    ));
                }
                let (now, _) = self
                    .js::<ViewportWh>(&t, "return {w: innerWidth, h: innerHeight}", None, false)
                    .await?;
                self.win.resize(w, h, (now.w as i64, now.h as i64));
                if msg.from_pane {
                    // (what's done in the page next isn't held for it: its frames show its size)
                    return Ok(ControlReply::Tab(Box::new(self.tab_reply(&id, &t))));
                }
                self.win.sleep(Duration::from_millis(500)).await;
                let (size, _) = self
                    .js::<SizeReply>(
                        &t,
                        "return {width: innerWidth, height: innerHeight}",
                        None,
                        false,
                    )
                    .await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.size = Some(size);
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "form_input" => {
                let (id, t) = self.tab(msg)?;
                let r = msg
                    .ref_id
                    .as_deref()
                    .ok_or("form_input needs the field's ref")?;
                let val_lit = msg
                    .value
                    .as_ref()
                    .map(js_lit)
                    .unwrap_or_else(|| "null".into());
                let body = format!(
                    "const el = em.get({}), v = {val_lit};if (el.tagName === 'SELECT') {{  const o = [...el.options].find(o => \
                     o.value === String(v) || o.text.trim() === String(v));  if (!o) throw new Error('no option ' + v + ': ' \
                     + [...el.options].map(o => o.text.trim()).join(', '));  em.setValue(el, o.value); return o.text.trim(); \
                     }}if (el.type === 'checkbox' || el.type === 'radio') {{  const want = v === true || v === 'true' || v \
                     === 'on' || v === 1;  if (el.checked !== want) el.click(); return el.checked; }}if (!['INPUT', \
                     'TEXTAREA'].includes(el.tagName)) throw new Error({} + ' is a ' + el.tagName.toLowerCase() + ', not a \
                     field');em.setValue(el, String(v ?? '')); return el.value",
                    js_lit(&r),
                    js_lit(&r)
                );
                let frame = frame_parts(Some(r), msg.frame.as_deref())?;
                let (value, _) = self.js::<FieldValue>(&t, &body, frame, false).await?;
                let mut reply = self.tab_reply(&id, &t);
                reply.value = Some(value);
                Ok(ControlReply::Tab(Box::new(reply)))
            }
            "prompts" => Ok(ControlReply::Prompts(PromptsReply {
                prompts: self.win.prompts(None),
                note: None,
            })),
            "answer_prompt" => {
                self.win.answer_prompt(&msg.prompt_answer())?;
                self.win.sleep(Duration::from_millis(300)).await;
                let tabs: Vec<TabInfo> = self
                    .win
                    .tabs()
                    .iter()
                    .map(|(i, t)| self.describe(i, t))
                    .collect();
                Ok(ControlReply::AnswerPrompt(AnswerPromptReply {
                    ok: true,
                    tabs,
                    note: None,
                }))
            }
            "sites" => {
                let cookies = self.win.cookies().await?;
                Ok(ControlReply::Sites(SitesReply {
                    profile: self.win.profile(),
                    sites: sites_of(&cookies),
                    note: None,
                }))
            }
            "add_cookies" => {
                let n = self.win.add_cookies(msg.cookies.clone()).await?;
                Ok(ControlReply::AddCookies(AddCookiesReply { added: n }))
            }
            other => Err(format!("no such request: {other}")),
        }
    }

    fn scale(&self, id: &str) -> f64 {
        self.kept.borrow().scales.get(id).copied().unwrap_or(1.0)
    }

    /// Where an op points: a ref's centre (scrolled to first), or x and y as the last screenshot had them.
    async fn point(
        &self,
        id: &str,
        t: &Rc<B::Web>,
        msg: &ControlRequest,
    ) -> Result<(f64, f64, Option<String>), String> {
        if let Some(r) = msg.ref_id.as_deref() {
            let frame = frame_parts(Some(r), msg.frame.as_deref())?;
            let (c, off) = self
                .js::<CentreResult>(
                    t,
                    &format!("return await em.centre(em.get({}))", js_lit(&r)),
                    frame,
                    false,
                )
                .await?;
            return Ok((
                off.0 + off.2 * c.x,
                off.1 + off.3 * c.y,
                c.covered,
            ));
        }
        if let (Some(x), Some(y)) = (msg.x, msg.y) {
            let scale = if msg.css { 1.0 } else { self.scale(id) };
            return Ok((x / scale, y / scale, None));
        }
        Err("a ref, or x and y, says where".into())
    }

    async fn picture(&self, t: &Rc<B::Web>) -> Result<(Picture, (f64, f64)), String> {
        let (view, _) = self
            .js::<ViewportWh>(t, "return {w: innerWidth, h: innerHeight}", None, false)
            .await?;
        self.win.sleep(Duration::from_millis(120)).await;
        let pic = wait_for_snapshot(t.snapshot(), self.win.sleep(Duration::from_secs(SNAPSHOT_S))).await?;
        Ok((pic, (view.w.max(1.0), view.h.max(1.0))))
    }

    async fn screenshot(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let (pic, (w, h)) = self.picture(&t).await?;
        let scale = match msg.width {
            Some(width) => (width.max(100.0) / w).min(1.0),
            None => (SHOT_MAX as f64 / w.max(h)).min(1.0),
        };
        let (pw, ph) = (
            (w * scale).round().max(1.0) as u32,
            (h * scale).round().max(1.0) as u32,
        );
        let image = jpeg_of(
            &pic,
            0.0,
            0.0,
            pic.width as f64,
            pic.height as f64,
            pw,
            ph,
            SHOT_QUALITY as u8,
        )?;
        if t.alive() { self.kept.borrow_mut().scales.insert(id.clone(), scale); }
        let mut reply = self.tab_reply(&id, &t);
        reply.image = Some(image);
        reply.mime = Some("image/jpeg".into());
        reply.width = Some(pw);
        reply.height = Some(ph);
        reply.note = Some("x and y for click, scroll and zoom are this picture's pixels".into());
        Ok(ControlReply::Tab(Box::new(reply)))
    }

    async fn zoom(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let region = msg.region.as_deref().unwrap_or(&[]);
        if !(region.len() == 4 && region[2] > region[0] && region[3] > region[1]) {
            return Err("zoom needs a region: [x0, y0, x1, y1], the screenshot's pixels, x1 past x0, y1 past y0".into());
        }
        let Some(scale) = self.kept.borrow().scales.get(&id).copied() else {
            return Err("zoom is of a screenshot's region: take one first".into());
        };
        let (pic, (w, h)) = self.picture(&t).await?;
        let k = pic.width as f64 / w;
        let (x0, y0) = ((region[0] / scale).max(0.0), (region[1] / scale).max(0.0));
        let (x1, y1) = ((region[2] / scale).min(w), (region[3] / scale).min(h));
        if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
            return Err(format!(
                "that region is off the page (the screenshot is {} by {})",
                (w * scale).round(),
                (h * scale).round()
            ));
        }
        let (px, py, pw, ph) = (x0 * k, y0 * k, (x1 - x0) * k, (y1 - y0) * k);
        let fit = (ZOOM_MAX as f64 / pw.max(ph)).min(1.0);
        let (ow, oh) = (
            (pw * fit).round().max(1.0) as u32,
            (ph * fit).round().max(1.0) as u32,
        );
        let image = jpeg_of(&pic, px, py, pw, ph, ow, oh, ZOOM_QUALITY as u8)?;
        let region: Vec<i64> = region.iter().map(|v| v.round() as i64).collect();
        let mut reply = self.tab_reply(&id, &t);
        reply.image = Some(image);
        reply.mime = Some("image/jpeg".into());
        reply.width = Some(ow);
        reply.height = Some(oh);
        reply.region = Some(region);
        reply.note = Some("x and y for click and scroll are still the screenshot's pixels".into());
        Ok(ControlReply::Tab(Box::new(reply)))
    }

    /// t's page written to path as a PDF by its engine: Ok, or why not (PDF_S at most). The window's Save as PDF…
    /// and the tools' save_pdf both.
    pub async fn save_pdf(&self, t: &Rc<B::Web>, path: PathBuf) -> Result<(), String> {
        if !t.alive() {
            return Err("the tab has closed".into());
        }
        let made = match futures_util::future::select(
            t.pdf(path.clone()),
            self.win.sleep(Duration::from_secs(PDF_S)),
        )
        .await
        {
            futures_util::future::Either::Left((made, _)) => made,
            futures_util::future::Either::Right(_) => Err(format!("no PDF after {PDF_S} s")),
        };
        let empty = std::fs::metadata(&path)
            .map(|m| m.len() == 0)
            .unwrap_or(true);
        let made = match made {
            Ok(()) if empty => Err("the PDF came out empty".to_string()),
            other => other,
        };
        if made.is_err() && path.exists() && empty {
            let _ = std::fs::remove_file(&path);
        }
        made
    }

    async fn save_pdf_op(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let st = t.state();
        let temp = if msg.data {
            Some(
                tempfile::Builder::new()
                    .prefix("emission-pdf-")
                    .tempdir()
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let path = match &temp {
            Some(dir) => dir.path().join(pdf_name(&st.title, &st.url)),
            None => pdf_path(msg.file_path(), &st.title, &st.url)?,
        };
        self.save_pdf(&t, path.clone())
            .await
            .map_err(|why| format!("no PDF: {why}"))?;
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mut reply = self.tab_reply(&id, &t);
        reply.bytes = Some(size);
        if temp.is_some() {
            let data = std::fs::read(&path).map_err(|e| e.to_string())?;
            reply.name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            reply.data = Some(base64::engine::general_purpose::STANDARD.encode(data));
            return Ok(ControlReply::Tab(Box::new(reply)));
        }
        reply.path = Some(path.to_string_lossy().into_owned());
        Ok(ControlReply::Tab(Box::new(reply)))
    }

    async fn read_page(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let r = msg.ref_id.as_deref();
        let root = r.map_or("document.body".to_string(), |r| {
            format!("em.get({})", js_lit(&r))
        });
        let near = if r.is_some() {
            "null".to_string()
        } else {
            NEAR.to_string()
        };
        let all = msg.filter.as_deref() == Some("all");
        let max = msg.max_chars.unwrap_or(30000);
        let frame = frame_parts(r, msg.frame.as_deref())?;
        let (got, _) = self
            .js::<ReadPageResult>(
                &t,
                &format!("return em.read({root}, {all}, {max}, {near})"),
                frame,
                false,
            )
            .await?;
        let mut text = got.text;
        if got.cut {
            text.push_str("\n(… cut short: read a part with ref_id, or look with find)");
        }
        let off: Vec<String> = [("above", got.above), ("below", got.below)]
            .iter()
            .filter_map(|(side, n)| (*n > 0).then(|| format!("{n} {side}")))
            .collect();
        if !off.is_empty() {
            let joined = off.join(" and ").replacen(' ', " elements ", 1);
            text.push_str(&format!(
                "\n(Not listed: {joined}, more than a screen from what's shown. Scroll, or find, reaches them.)"
            ));
        }
        if text.contains(FRAME_LISTED) {
            text.push_str(FRAME_NOTE);
        }
        let asked = format!(
            "{}\0{}\0{}\0{}\0{}",
            t.state().url,
            msg.filter.as_deref().unwrap_or(""),
            r.unwrap_or(""),
            msg.frame.as_deref().unwrap_or(""),
            max
        );
        let hash: String = Sha1::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let seen = (asked, hash);
        let mut kept = self.kept.borrow_mut();
        if kept.reads.get(&id) == Some(&seen) {
            kept.reads.remove(&id);
            drop(kept);
            let mut reply = self.tab_reply(&id, &t);
            reply.page = Some(
                "Unchanged since your last read_page of this tab. (Read again if you no longer have it.)"
                    .into(),
            );
            return Ok(ControlReply::Tab(Box::new(reply)));
        }
        if t.alive() { kept.reads.insert(id.clone(), seen); }
        drop(kept);
        let mut reply = self.tab_reply(&id, &t);
        reply.page = Some(text);
        Ok(ControlReply::Tab(Box::new(reply)))
    }

    async fn javascript(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let frame = frame_parts(msg.ref_id.as_deref(), msg.frame.as_deref())?;
        let Some(text) = msg.text.as_deref() else {
            let code = msg.code.as_deref().unwrap_or("");
            // (what the code returned: any JS value, the page's own)
            let (value, _) = self.js::<Value>(&t, code, frame, true).await?;
            let mut reply = self.tab_reply(&id, &t);
            reply.result = Some(value);
            return Ok(ControlReply::Tab(Box::new(reply)));
        };
        let bodies = repl_bodies(text);
        let check = format!(
            "const bodies = {}, AF = (async () => {{}}).constructor; let why = null;for (let i = 0; i < bodies.length; \
             i++) {{  try {{ new AF(bodies[i]); return {{at: i}}; }} catch (e) {{    if (!(e instanceof SyntaxError)) \
             return {{unchecked: true}}; why = String(e); }} }}return {{why}}",
            js_lit(&bodies)
        );
        let (got, _) = self
            .js::<ReplCheckResult>(&t, &check, None, false)
            .await?;
        // (what a REPL body returned: any JS value, the page's own)
        let ran = |value: Value| -> Res {
            if let Ok(threw) = serde_json::from_value::<ReplThrew>(value.clone()) {
                return Err(threw.threw);
            }
            let mut reply = self.tab_reply(&id, &t);
            reply.result = Some(value);
            Ok(ControlReply::Tab(Box::new(reply)))
        };
        if let Some(at) = got.at {
            let (v, _) = self
                .js::<Value>(&t, &REPL_RUN.replace("BODY", &bodies[at]), frame, true)
                .await?;
            return ran(v);
        }
        if got.unchecked {
            for (i, body) in bodies.iter().enumerate() {
                match self
                    .js::<Value>(&t, &REPL_RUN.replace("BODY", body), frame.clone(), true)
                    .await
                {
                    Ok((v, _)) => return ran(v),
                    Err(why) if why.contains("SyntaxError") && i + 1 < bodies.len() => continue,
                    Err(why) => return Err(why),
                }
            }
        }
        Err(got.why.unwrap_or_else(|| "SyntaxError".into()))
    }

    async fn click(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let mods: Vec<String> = msg
            .modifiers
            .iter()
            .filter(|m| ["shift", "ctrl", "alt", "cmd"].contains(&m.as_str()))
            .cloned()
            .collect();
        let (x, y, covered) = self.point(&id, &t, msg).await?;
        let started = Instant::now();
        let count = msg.count.unwrap_or(1).max(1);
        let mut ev = PointerEvent::at("click", x, y);
        let presses = if msg.press.is_some() { 1 } else { count.min(3) };
        ev.count = (presses > 1).then_some(presses);
        self.pointed(msg, ev);
        if msg.button.as_deref() == Some("right") {
            t.move_to(x, y);
            let body = format!(
                "const x = {}, y = {}, mods = {};{RIGHT_CLICK_JS}",
                js_lit(&x),
                js_lit(&y),
                js_lit(&mods)
            );
            self.js::<Ignored>(&t, &body, None, false).await?;
        } else {
            let button = if msg.button.as_deref() == Some("middle") {
                "middle"
            } else {
                "left"
            };
            t.click(
                x,
                y,
                button,
                count,
                &mods,
                msg.press.map(|p| p as u64),
            );
        }
        if !t.keyed() {
            let body = format!(
                "const el = document.elementFromPoint({x}, {y});const f = el && el.closest('input, textarea, select, \
                 [contenteditable], button, a[href], [tabindex]'); if (f && f.focus) f.focus(); return true"
            );
            let _ = self.js::<Ignored>(&t, &body, None, false).await;
        }
        let k = if msg.css { 1.0 } else { self.scale(&id) };
        self.settle(
            &id,
            &t,
            msg,
            move |r| {
                r.clicked = Some([(x * k).round(), (y * k).round()]);
                r.covered_by = covered;
            },
            started,
        )
        .await
    }

    async fn type_text(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let text = msg.text.as_deref().unwrap_or("");
        let frame = frame_parts(msg.ref_id.as_deref(), msg.frame.as_deref())?;
        let aim = if msg.anywhere {
            "const el = document.activeElement; em.typed = em.editable(el) ? el : null; return true"
                .to_string()
        } else {
            format!(
                "em.typed = em.aim({}, {});return true",
                js_lit(&msg.ref_id),
                js_lit(&msg.query)
            )
        };
        self.js::<Ignored>(&t, &aim, frame.clone(), false).await?;
        for ch in text.chars() {
            if !t.type_char(ch) {
                let body = format!(
                    "const ch = {}, el = em.typed;if (!(el ? el.ownerDocument : document).execCommand('insertText', \
                     false, ch) && el) {{  if ('value' in el) em.setValue(el, el.value + ch); else el.textContent += ch; \
                     }}return true",
                    js_lit(&ch.to_string())
                );
                self.js::<Ignored>(&t, &body, frame.clone(), false).await?;
            }
            self.win.sleep(TYPE_GAP).await;
        }
        let back = "const el = em.typed;if (!el || !el.isConnected) return null;const v = 'value' in el ? \
                    String(el.value) : el.textContent;return v.length > 2000 ? v.slice(0, 2000) + '…' : v";
        let (value, _) = self.js::<Option<String>>(&t, back, frame, false).await?;
        let mut reply = self.tab_reply(&id, &t);
        match value {
            None => reply.note = Some("the field's gone (the page changed)".into()),
            Some(v) => reply.value = Some(FieldValue::Text(v)),
        }
        Ok(ControlReply::Tab(Box::new(reply)))
    }

    async fn key(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let keys = msg.keys.as_deref().unwrap_or("");
        let combos: Vec<&str> = keys.split_whitespace().collect();
        if combos.is_empty() {
            return Err("key needs keys: Enter, Tab, cmd+a, Escape, …".into());
        }
        let names: HashMap<&str, &str> = [
            ("return", "Enter"),
            ("enter", "Enter"),
            ("esc", "Escape"),
            ("escape", "Escape"),
            ("tab", "Tab"),
            ("backspace", "Backspace"),
            ("delete", "Delete"),
            ("del", "Delete"),
            ("space", "Space"),
            ("up", "Up"),
            ("down", "Down"),
            ("left", "Left"),
            ("right", "Right"),
            ("home", "Home"),
            ("end", "End"),
            ("pageup", "PageUp"),
            ("pagedown", "PageDown"),
        ]
        .into_iter()
        .collect();
        let mod_names: HashMap<&str, &str> = [
            ("shift", "shift"),
            ("ctrl", "ctrl"),
            ("control", "ctrl"),
            ("alt", "alt"),
            ("option", "alt"),
            ("cmd", "cmd"),
            ("command", "cmd"),
            ("meta", "cmd"),
            ("super", "cmd"),
        ]
        .into_iter()
        .collect();
        let started = Instant::now();
        for combo in combos {
            let parts: Vec<&str> = combo.split('+').collect();
            let mut mods: Vec<String> = parts[..parts.len() - 1]
                .iter()
                .filter_map(|p| {
                    mod_names
                        .get(p.to_lowercase().as_str())
                        .map(|m| m.to_string())
                })
                .collect();
            let last = parts[parts.len() - 1];
            let mut k = names
                .get(last.to_lowercase().as_str())
                .map(|n| n.to_string())
                .unwrap_or_else(|| last.to_string());
            if k.chars().count() == 1 && k.chars().all(char::is_uppercase) {
                k = k.to_lowercase();
                mods.push("shift".into());
            }
            mods.sort();
            mods.dedup();
            t.key(&k, &mods)?;
            self.win.sleep(KEY_GAP).await;
        }
        self.settle(&id, &t, msg, |_| {}, started).await
    }

    async fn scroll(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let dx = msg.dx.unwrap_or(0);
        let dy = msg.dy.unwrap_or(600);
        let under = |x: f64, y: f64| {
            format!(
                "let el = document.elementFromPoint({x}, {y});while (el && el !== document.body && el !== \
                 document.documentElement && !(el.scrollHeight > el.clientHeight + 2 && \
                 /(auto|scroll)/.test(getComputedStyle(el).overflowY)) && !(el.scrollWidth > el.clientWidth + 2 && \
                 /(auto|scroll)/.test(getComputedStyle(el).overflowX))) el = el.parentElement;const inner = !!el && el \
                 !== document.body && el !== document.documentElement;const s = inner ? el : document.scrollingElement;"
            )
        };
        if msg.from_pane && msg.x.is_some() {
            let (x, y, _) = self.point(&id, &t, msg).await?;
            if t.wheel(x, y, dx, dy).is_err() {
                let body = format!(
                    "{}s.scrollBy({{left: {dx}, top: {dy}, behavior: 'instant'}});return true",
                    under(x, y)
                );
                let _ = self.js::<Ignored>(&t, &body, None, true).await;
            }
            return Ok(ControlReply::ScrolledQuick(ScrolledQuickReply {
                scrolled: [dx, dy],
            }));
        }
        let frame = frame_parts(msg.ref_id.as_deref(), msg.frame.as_deref())?;
        let (c, mut off) = self
            .js::<ScrollSnap>(
                &t,
                "return {sid: em.snap(), x: innerWidth / 2, y: innerHeight / 2}",
                frame.clone(),
                false,
            )
            .await?;
        let (x, y) = if msg.ref_id.is_some() || msg.x.is_some() {
            let (x, y, _) = self.point(&id, &t, msg).await?;
            let (_, now) = self.js::<Ignored>(&t, "return null", frame.clone(), false).await?;
            off = now;
            (x, y)
        } else {
            (off.0 + off.2 * c.x, off.1 + off.3 * c.y)
        };
        let sid = c.sid;
        let (fx, fy) = (
            (x - off.0) / if off.2 == 0.0 { 1.0 } else { off.2 },
            (y - off.1) / if off.3 == 0.0 { 1.0 } else { off.3 },
        );
        self.js::<Ignored>(
            &t,
            &format!("{}return inner", under(fx, fy)),
            frame.clone(),
            false,
        )
        .await?;
        let mut ev = PointerEvent::at("scroll", x, y);
        ev.dx = (dx != 0).then_some(dx);
        ev.dy = (dy != 0).then_some(dy);
        self.pointed(msg, ev);
        let (how, extra) = match t.wheel(x, y, dx, dy) {
            Ok(()) => ("wheel", String::new()),
            Err(_) => (
                "script",
                format!("s.scrollBy({{left: {dx}, top: {dy}, behavior: 'instant'}});"),
            ),
        };
        self.win.sleep(Duration::from_millis(250)).await;
        let body = format!(
            "{}{extra}await em.sleep(120);const came = await em.changes({sid}, {CAME_LINES}, {CAME_CHARS}, true);return \
             {{where: {{x: s.scrollLeft, y: s.scrollTop, height: s.scrollHeight, inner}}, came}}",
            under(fx, fy),
            sid = js_lit(&sid)
        );
        let (got, _) = self.js::<ScrollDone>(&t, &body, frame, false).await?;
        let mut reply = self.tab_reply(&id, &t);
        reply.scrolled = Some(got.place);
        reply.by = Some(how.into());
        reply.in_view = Some(got.came);
        Ok(ControlReply::Tab(Box::new(reply)))
    }

    async fn wait(&self, msg: &ControlRequest) -> Res {
        let (id, t) = self.tab(msg)?;
        let want = msg
            .ref_id
            .as_deref()
            .map(WaitTarget::Ref)
            .or_else(|| msg.selector.as_deref().map(WaitTarget::Selector))
            .or_else(|| msg.text.as_deref().filter(|s| !s.is_empty()).map(WaitTarget::Text));
        let started = Instant::now();
        let waited = || (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        let Some(want) = want else {
            let secs = msg.seconds.unwrap_or(1.0).clamp(0.0, WAIT_MAX_S);
            self.win.sleep(Duration::from_secs_f64(secs)).await;
            let mut reply = self.tab_reply(&id, &t);
            reply.waited = Some(waited());
            return Ok(ControlReply::Tab(Box::new(reply)));
        };
        let timeout = msg
            .timeout
            .filter(|t| *t > 0.0)
            .unwrap_or(WAIT_S)
            .min(WAIT_MAX_S);
        let gone = msg.gone;
        let what = want.value().to_string();
        let want_js = js_lit(&want);
        let frame = frame_parts(msg.ref_id.as_deref(), msg.frame.as_deref())?;
        loop {
            if let Ok((met, _)) = self
                .js::<WaitMet>(&t, &format!("return em.met({want_js})"), frame.clone(), false)
                .await
            {
                let shown = match met {
                    WaitMet::Err(why) => return Err(why),
                    WaitMet::Bool(b) => b,
                    WaitMet::Null => false,
                    WaitMet::Other(_) => true,
                };
                if shown != gone {
                    let mut reply = self.tab_reply(&id, &t);
                    reply.waited = Some(waited());
                    return Ok(ControlReply::Tab(Box::new(reply)));
                }
            }
            if !t.alive() || !self.open_tab(&id) {
                return Err(format!(
                    "tab {id} has closed: tabs_context lists the open ones"
                ));
            }
            if waited() >= timeout {
                return Err(if gone {
                    format!("{what:?} was still there after {timeout} s")
                } else {
                    format!("{what:?} didn't show in {timeout} s")
                });
            }
            self.win.sleep(Duration::from_millis(200)).await;
        }
    }
}

/// The sites cookies are for, from their domains.
pub fn sites_of(cookies: &[Cookie]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in cookies {
        let d = c.domain.trim_start_matches('.').to_lowercase();
        if d.is_empty() {
            continue;
        }
        let parts: Vec<&str> = d.split('.').collect();
        let site = if d.parse::<std::net::IpAddr>().is_ok() {
            d.clone() // (a host by its number: all of it)
        } else if parts.len() > 2 && parts[parts.len() - 2].len() <= 3 {
            parts[parts.len() - 3..].join(".")
        } else {
            parts[parts.len().saturating_sub(2)..].join(".")
        };
        if !out.contains(&site) {
            out.push(site);
        }
    }
    out.sort();
    out
}

/// What a page gave, as T: its JSON (or, text that isn't JSON, that text as a JSON string).
fn decoded<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_str(text).or_else(|_| {
        let quoted = serde_json::to_string(text).map_err(|e| e.to_string())?;
        serde_json::from_str(&quoted).map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::InputQueue;

    #[test]
    fn picture_recovers_on_the_same_tab_after_a_missing_reply() {
        use futures_util::FutureExt;
        use std::future::{pending, ready};

        #[derive(Default)]
        struct Tab(std::cell::Cell<bool>);
        struct Window;

        impl Web for Tab {
            fn run_js(&self, code: String, _: bool) -> Fut<Result<String, String>> {
                assert!(code.contains("innerWidth"));
                Box::pin(ready(Ok(r#"{"w":320,"h":200}"#.into())))
            }
            fn snapshot(&self) -> Fut<Result<Picture, String>> {
                if !self.0.replace(true) {
                    return Box::pin(pending());
                }
                Box::pin(ready(Ok(Picture { width: 1, height: 1, rgba: vec![1, 2, 3, 255] })))
            }
            fn alive(&self) -> bool { true }
            fn state(&self) -> PageState { unreachable!() }
            fn load(&self, _: &str) { unreachable!() }
            fn back(&self) { unreachable!() }
            fn forward(&self) { unreachable!() }
            fn reload(&self) { unreachable!() }
            fn pdf(&self, _: PathBuf) -> Fut<Result<(), String>> { unreachable!() }
            fn move_to(&self, _: f64, _: f64) { unreachable!() }
            fn click(&self, _: f64, _: f64, _: &str, _: u32, _: &[String], _: Option<u64>) { unreachable!() }
            fn drag(&self, _: &[(f64, f64)]) { unreachable!() }
            fn key(&self, _: &str, _: &[String]) -> Result<(), String> { unreachable!() }
            fn type_char(&self, _: char) -> bool { unreachable!() }
            fn wheel(&self, _: f64, _: f64, _: i64, _: i64) -> Result<(), String> { unreachable!() }
        }
        impl Browser for Window {
            type Web = Tab;
            fn sleep(&self, d: Duration) -> Fut<()> {
                // Advance the settle timer and the capture deadline without sleeping.
                match d.as_millis() {
                    120 | 10_000 => Box::pin(ready(())),
                    120_000 => Box::pin(pending()),
                    _ => panic!("unexpected timer {d:?}"),
                }
            }
            fn tabs(&self) -> Vec<(String, Rc<Self::Web>)> { unreachable!() }
            fn selected(&self) -> Option<String> { unreachable!() }
            fn select(&self, _: &str) { unreachable!() }
            fn open(&self, _: &str) -> (String, Rc<Self::Web>) { unreachable!() }
            fn close(&self, _: &str) { unreachable!() }
            fn profile(&self) -> String { unreachable!() }
        }

        let control = Control::new(Rc::new(Window));
        let tab = Rc::new(Tab::default());
        let first = control.picture(&tab).now_or_never().expect("capture must time out");
        assert_eq!(first.err().as_deref(), Some("no screenshot after 10 s"));
        let (image, size) = control.picture(&tab).now_or_never().unwrap().unwrap();
        assert_eq!(size, (320., 200.));
        assert_eq!(image.rgba, [1, 2, 3, 255]);
    }

    #[test]
    fn missing_snapshot_callback_does_not_hold_up_the_next_capture() {
        use futures_util::FutureExt;
        use std::future::{pending, ready};

        let (reply, receive) = tokio::sync::oneshot::channel::<Picture>();
        let stalled = Box::pin(async move { receive.await.map_err(|err| err.to_string()) });
        let result = wait_for_snapshot(stalled, Box::pin(ready(()))).now_or_never().unwrap();
        assert_eq!(result.err().as_deref(), Some("no screenshot after 10 s"));
        assert!(reply.is_closed());

        let failed = Box::pin(ready(Err("tab closed".to_string())));
        let result = wait_for_snapshot(failed, Box::pin(pending())).now_or_never().unwrap();
        assert_eq!(result.err().as_deref(), Some("no screenshot: tab closed"));

        let shot = Box::pin(ready(Ok(Picture { width: 1, height: 1, rgba: vec![1, 2, 3, 255] })));
        let picture = wait_for_snapshot(shot, Box::pin(pending())).now_or_never().unwrap().unwrap();
        assert_eq!(picture.rgba, [1, 2, 3, 255]);
    }

    #[test]
    fn cancelled_input_releases_its_turn_and_closed_tabs_release_state() {
        let kept = RefCell::new(Kept::default());
        let first = InputTicket::new(&kept);
        let cancelled = InputTicket::new(&kept);
        let last = InputTicket::new(&kept);
        assert!(first.turn());
        assert!(!first.turn());
        assert!(!cancelled.turn());
        drop(cancelled);
        assert!(!last.turn());
        drop(first);
        assert!(last.turn());
        drop(last);
        let mut state = kept.borrow_mut();
        assert!(state.queue.waiting.is_empty() && state.queue.doing.is_none());
        for id in ["closed", "live"] {
            state.scales.insert(id.into(), 2.);
            state.reads.insert(id.into(), ("read".into(), "hash".into()));
        }
        state.acted = Some("closed".into());
        state.forget_tab("closed");
        assert!(state.acted.is_none());
        assert!(!state.scales.contains_key("closed") && !state.reads.contains_key("closed"));
        assert!(state.scales.contains_key("live") && state.reads.contains_key("live"));
    }

    #[test]
    fn input_goes_in_turn_and_a_page_loading_doesnt_hold_up_the_next() {
        let mut q = InputQueue::default();
        let (a, b, c) = (q.ticket(), q.ticket(), q.ticket());
        assert!(q.turn(a));
        assert!(!q.turn(b), "b waits behind a");
        // (a's done, its page still loading: let go of; b's turn at once)
        q.go_on();
        assert!(q.turn(b));
        assert!(!q.turn(c));
        q.done(a); // (a answered once its page has loaded: nothing more to let go of)
        assert!(!q.turn(c), "c still waits behind b");
        q.done(b);
        assert!(q.turn(c));
        q.go_on();
        q.go_on(); // (let go of twice: nothing more)
        q.done(c);
        assert!(q.waiting.is_empty() && q.doing.is_none());
        // (each runs once: a ticket done is never first in line again)
        let d = q.ticket();
        assert!(q.turn(d));
        q.done(d);
        assert!(!q.turn(d));
    }
    use super::*;

    fn cookie(domain: &str) -> Cookie {
        Cookie {
            name: String::new(),
            value: String::new(),
            domain: domain.into(),
            path: String::new(),
            expires: None,
            secure: false,
            http_only: false,
            same_site: None,
        }
    }

    #[test]
    fn sites_from_cookie_domains() {
        let got = sites_of(&[
            cookie(".accounts.google.com"),
            cookie("www.bbc.co.uk"),
            cookie("github.com"),
            cookie("192.168.0.12"),
        ]);
        assert_eq!(got, vec!["192.168.0.12", "bbc.co.uk", "github.com", "google.com"]);
    }
}
