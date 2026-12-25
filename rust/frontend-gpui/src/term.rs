//! A terminal in GPUI (Multiplex's, Baude's ☰ → Terminal): its program in a pty here (client_core's, clears done as
//! iTerm2 does them) or run on a host by its host process (client_core's HostedPty), what it writes parsed by
//! alacritty_terminal into its grid, the grid painted cell by cell; keys, paste and selection as VTE has them; the glow
//! over it while a Bot is at its tools there.

use std::{
    cell::Cell as StdCell,
    sync::atomic::{AtomicBool, Ordering},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alacritty_terminal::{
    event::{Event as TermEvent, EventListener},
    grid::{Dimensions, Indexed, Scroll},
    index::{Column, Line, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    term::{Config, Term, TermMode, cell::Flags, test::TermSize},
    vte::ansi::{Color, NamedColor, Processor, Rgb},
};
use client_core::{
    copy::{Arg, say},
    glow::{Glow, GlowTokens, glow_at},
    terminal::{
        link::{BotInfo, SCROLLBACK, Screen},
        hosted::{HostedOpen, HostedPty},
        pty::{LocalPty, Pty, PtyEvent},
    },
};
use gpui::{
    App, Bounds, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Font, FontFallbacks, FontStyle,
    FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render,
    ScrollEvent, SharedString, TextRun, Window, canvas, div, fill, point, prelude::*, px, rgb,
    size,
};
use gpui_kit::ActiveTheme;

use crate::wheel_glide::Glide;

static THEMED: AtomicBool = AtomicBool::new(false);

/// A theme other than Default is drawn (its window colours are the terminals' then).
pub fn themed() -> bool {
    THEMED.load(Ordering::Relaxed)
}

pub fn set_themed(themed: bool) {
    THEMED.store(themed, Ordering::Relaxed);
}

/// Where a terminal's program runs: here, or on a host (its host process runs it: a new one, or one there attached
/// to), as GTK's terminal::Run.
pub enum Run {
    Local { argv: Vec<String>, cwd: PathBuf },
    Hosted(Hosted),
}

pub struct Hosted {
    /// The host's key in the network (what ☰ → Terminal's host is), its name as the window says it.
    pub key: String,
    pub name: String,
    pub endpoint: client_core::connection::Endpoint,
    pub identity: client_core::connection::Identity,
    pub runtime: tokio::runtime::Handle,
    pub argv: Option<Vec<String>>,
    pub cwd: Option<String>,
    /// The id of the one running there to attach to.
    pub attach: Option<String>,
}

#[derive(Clone)]
struct Listener(Arc<Mutex<Vec<TermEvent>>>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        if let Ok(mut events) = self.0.lock() {
            events.push(event);
        }
    }
}

pub enum Emitted {
    Exited,
    Titled,
    NewTab,
    CloseTab,
    /// The tab so many along (Ctrl+Page Up/Down, Ctrl+Tab), as the gtk-rs window's tabs do.
    Step(isize),
    /// The tab at (Alt+1…9).
    Pick(usize),
}

/// Where the grid was painted last: its origin and a cell's size (for the mouse).
#[derive(Clone, Copy, Default)]
struct Layout {
    origin: gpui::Point<Pixels>,
    cell: gpui::Size<Pixels>,
}

const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 6.0;

pub struct Terminal {
    pub id: String,
    term: Term<Listener>,
    events: Arc<Mutex<Vec<TermEvent>>>,
    parser: Processor,
    focus: FocusHandle,
    argv: Vec<String>,
    cwd: PathBuf,
    named: Option<String>,
    title: Option<String>,
    host: String,
    /// Run on a host: where, and the id its host gave it (to attach to again).
    hosted: Option<Hosted>,
    pub host_id: Option<String>,
    pty: Option<Box<dyn Pty>>,
    pub status: Option<i32>,
    ready_at: Option<Instant>,
    changed: Instant,
    held: Vec<u8>,
    spawned: bool,
    pub bot: Option<BotInfo>,
    bot_at: Option<Instant>,
    typed_at: Option<Instant>,
    pub closing: bool,
    pub output_from: Option<i64>,
    size: (u16, u16),
    pub glow: Glow,
    layout: std::rc::Rc<StdCell<Layout>>,
    selecting: bool,
    /// Focused as last drawn: a change told the program, if it asked (focus reporting, CSI ?1004h: vim, tmux).
    was_focused: bool,
    /// A press given to the program (its mouse mode on): which button (0 left, 1 middle, 2 right), and the cell it's
    /// last been reported at, a move reported only as it reaches another.
    reporting: Option<(u8, (usize, usize))>,
    /// The cell the pointer was last reported over, no button held (motion mode).
    hover_cell: std::cell::Cell<Option<(usize, usize)>>,
    /// How much of its top row is scrolled out of sight, in lines (0 to under 1): the grid scrolls by whole lines, this
    /// is the rest (hidden_part).
    part: f32,
    /// A wheel's click under way, in lines from where it began, and how many of them are scrolled already.
    glide: (Glide, f32),
    /// Whether that click ends at the terminal's end, wherever that is by then.
    glide_to_end: bool,
    /// What's left over, under a line, of what's scrolled over a program that's told of it line by line.
    left_over: f32,
}

impl EventEmitter<Emitted> for Terminal {}

impl Focusable for Terminal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn glow_tokens() -> GlowTokens {
    GlowTokens::default()
}

pub fn font() -> Font {
    Font {
        family: if cfg!(target_os = "macos") { "Menlo".into() } else { "DejaVu Sans Mono".into() },
        features: Default::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec!["Symbols Nerd Font Mono".into()])),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

/// 12pt Menlo on a Mac, 11pt monospace elsewhere, in pixels.
pub fn font_size() -> Pixels {
    if cfg!(target_os = "macos") { px(16.0) } else { px(11.0 * 96.0 / 72.0) }
}

impl Terminal {
    pub fn new(id: String, run: Run, title: Option<String>, cx: &mut Context<Self>) -> Self {
        let (argv, cwd, host, hosted) = match run {
            Run::Local { argv, cwd } => {
                let argv = if argv.is_empty() { client_core::terminal::pty::login_shell() } else { argv };
                (argv, cwd, client_core::terminal::this_name(), None)
            }
            Run::Hosted(hosted) => (
                hosted.argv.clone().unwrap_or_default(),
                hosted.cwd.clone().map(PathBuf::from).unwrap_or_default(),
                hosted.name.clone(),
                Some(hosted),
            ),
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let config = Config { scrolling_history: SCROLLBACK as usize, ..Config::default() };
        let term = Term::new(config, &TermSize::new(80, 24), Listener(Arc::clone(&events)));
        let this = Self {
            id,
            term,
            events,
            parser: Processor::new(),
            focus: cx.focus_handle(),
            argv,
            cwd,
            named: title,
            title: None,
            host,
            hosted,
            host_id: None,
            pty: None,
            status: None,
            ready_at: None,
            changed: Instant::now(),
            held: Vec::new(),
            spawned: false,
            bot: None,
            bot_at: None,
            typed_at: None,
            closing: false,
            output_from: None,
            size: (80, 24),
            glow: Glow::new(glow_tokens()),
            layout: Default::default(),
            selecting: false,
            was_focused: false,
            reporting: None,
            hover_cell: std::cell::Cell::new(None),
            part: 0.,
            glide: Default::default(),
            glide_to_end: false,
            left_over: 0.,
        };
        // (a terminal never laid out is started a moment on anyway)
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let _ = this.update(cx, |this, cx| this.spawn(cx));
        })
        .detach();
        this
    }

    fn spawn(&mut self, cx: &mut Context<Self>) {
        if self.spawned {
            return;
        }
        self.spawned = true;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        // (on a host: its host process runs it, a new one or the one there by its id; typing's held till it's opened)
        let started = match &self.hosted {
            Some(h) => Ok(Box::new(HostedPty::start(
                &h.runtime,
                h.endpoint.clone(),
                h.identity.clone(),
                HostedOpen {
                    argv: h.argv.clone(),
                    cwd: h.cwd.clone(),
                    title: self.named.clone(),
                    attach: h.attach.clone(),
                    columns: self.size.0,
                    rows: self.size.1,
                },
                tx,
            )) as Box<dyn Pty>),
            None => LocalPty::spawn(&self.argv, &self.cwd, self.size.0, self.size.1, &Default::default(), tx)
                .map(|p| Box::new(p) as Box<dyn Pty>),
        };
        match started {
            Ok(pty) => {
                let hosted = self.hosted.is_some();
                self.pty = Some(pty);
                if !hosted {
                    self.started_typing();
                }
            }
            Err(error) => {
                self.say(&say("multiplex.not_started", &[("error", Arg::from(error.as_str()))]));
                self.ended(-1, cx);
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.recv().await {
                let done = matches!(event, PtyEvent::Exited(..) | PtyEvent::Failed(_));
                let alive = this
                    .update(cx, |this, cx| {
                        match event {
                            PtyEvent::Output(data) => this.feed(&data, cx),
                            PtyEvent::Opened(id) => {
                                if id.is_some() {
                                    this.host_id = id;
                                }
                                this.started_typing();
                            }
                            PtyEvent::Exited(status, said) => {
                                if let Some(said) = said {
                                    this.say(&said);
                                }
                                this.ended(status, cx);
                            }
                            PtyEvent::Failed(why) => {
                                this.say(&say("multiplex.not_started", &[("error", Arg::from(why.as_str()))]));
                                this.ended(-1, cx);
                            }
                        }
                        cx.notify();
                    })
                    .is_ok();
                if done || !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn feed(&mut self, data: &[u8], cx: &mut Context<Self>) {
        self.parser.advance(&mut self.term, data);
        self.changed = Instant::now();
        let events = std::mem::take(&mut *self.events.lock().expect("events"));
        for event in events {
            match event {
                TermEvent::PtyWrite(text) => self.send_input(text.as_bytes()),
                TermEvent::Title(title) => {
                    self.title = Some(title);
                    cx.emit(Emitted::Titled);
                }
                TermEvent::ResetTitle => {
                    self.title = None;
                    cx.emit(Emitted::Titled);
                }
                TermEvent::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                TermEvent::TextAreaSizeRequest(answer) => {
                    let layout = self.layout.get();
                    let size = alacritty_terminal::event::WindowSize {
                        num_lines: self.size.1,
                        num_cols: self.size.0,
                        cell_width: f32::from(layout.cell.width) as u16,
                        cell_height: f32::from(layout.cell.height) as u16,
                    };
                    self.send_input(answer(size).as_bytes());
                }
                _ => {}
            }
        }
    }

    fn say(&mut self, line: &str) {
        let text = format!("\r\n{line}\r\n");
        self.parser.advance(&mut self.term, text.as_bytes());
    }

    fn started_typing(&mut self) {
        self.ready_at = Some(Instant::now());
        let held = std::mem::take(&mut self.held);
        if !held.is_empty() {
            self.send_input(&held);
        }
    }

    fn ended(&mut self, status: i32, cx: &mut Context<Self>) {
        if self.status.is_some() {
            return;
        }
        self.status = Some(status);
        cx.emit(Emitted::Exited);
    }

    /// Out of sight (its pane's tab left for another): focus-out told now, as its draw no longer will (focus
    /// reporting: the program, vim or tmux, not left thinking it's focused).
    pub fn hidden(&mut self) {
        if std::mem::take(&mut self.was_focused) && self.term.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.send_input(b"\x1b[O");
        }
    }

    fn send_input(&self, data: &[u8]) {
        if let Some(pty) = &self.pty {
            pty.write(data);
        }
    }

    pub fn type_bytes(&mut self, data: &[u8]) -> Result<(), String> {
        if let Some(status) = self.status {
            return Err(format!("{}'s program has ended (exit status {status})", self.id));
        }
        if self.ready_at.is_none() {
            self.held.extend_from_slice(data);
        } else {
            self.send_input(data);
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        self.spawned = true;
        if let Some(pty) = &self.pty {
            pty.hang_up();
        }
    }

    /// Closed by a Bot: its program stopped; one that ended already is taken from its window.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        if self.status.is_some() {
            cx.emit(Emitted::CloseTab);
        } else {
            self.stop();
        }
    }

    pub fn kept_to_read(&self) -> bool {
        self.bot.is_some()
            && !self.closing
            && match (self.bot_at, self.typed_at) {
                (Some(bot), Some(typed)) => bot > typed,
                (Some(_), None) => true,
                _ => false,
            }
    }

    pub fn touched(&mut self, bot: Option<&BotInfo>, cx: &mut Context<Self>) {
        if let Some(bot) = bot {
            self.bot = Some(bot.clone());
            self.bot_at = Some(Instant::now());
        }
        // Tool calls may omit bot identity. Typing in the terminal never calls touched.
        self.glow_on(None, cx);
    }

    pub fn glow_on(&mut self, hold: Option<f64>, cx: &mut Context<Self>) {
        let ticking = self.glow.level > 0.0 || self.glow.glowing();
        match hold {
            Some(hold) => self.glow.on_for(hold),
            None => self.glow.on(),
        }
        if !ticking {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(16)).await;
                    let more = this
                        .update(cx, |this, cx| {
                            let more = this.glow.tick();
                            cx.notify();
                            more
                        })
                        .unwrap_or(false);
                    if !more {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    pub fn host_label(&self) -> String {
        self.host.clone()
    }

    pub fn running_title(&self) -> String {
        // (as GTK's: a host's login shell, its host's name till it says a title)
        self.title.clone().filter(|t| !t.is_empty()).or_else(|| self.named.clone()).unwrap_or_else(|| {
            match (&self.hosted, self.argv.first()) {
                (Some(h), _) => h.name.clone(),
                (None, Some(program)) => {
                    std::path::Path::new(program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                }
                (None, None) => String::new(),
            }
        })
    }

    pub fn label(&self) -> String {
        let title = self.running_title();
        if self.status.is_some() { format!("{title} ({})", say("multiplex.ended", &[])) } else { title }
    }

    /// What takes the keys: focused, the terminal's typed into.
    pub fn focus_handle(&self) -> gpui::FocusHandle {
        self.focus.clone()
    }

    fn resize(&mut self, columns: u16, rows: u16, cx: &mut Context<Self>) {
        if (columns, rows) == self.size || columns < 2 || rows < 1 {
            return;
        }
        self.size = (columns, rows);
        self.term.resize(TermSize::new(columns as usize, rows as usize));
        if let Some(pty) = &self.pty {
            pty.resize(columns, rows);
        }
        if !self.spawned {
            self.spawn(cx);
        }
        cx.notify();
    }

    fn row_text(&self, line: i32) -> String {
        let grid = self.term.grid();
        let row = &grid[Line(line)];
        let mut text = String::new();
        for col in 0..grid.columns() {
            let cell = &row[Column(col)];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            text.push(if cell.c == '\0' { ' ' } else { cell.c });
            for c in cell.zerowidth().into_iter().flatten() {
                text.push(*c);
            }
        }
        text.trim_end().to_string()
    }

    // ---- keys and the mouse

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let app_key = if cfg!(target_os = "macos") { m.platform && !m.control && !m.alt } else { m.control && m.shift };
        if app_key {
            match ks.key.as_str() {
                "c" => {
                    if let Some(text) = self.term.selection_to_string() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                "v" => self.paste(cx),
                "t" => cx.emit(Emitted::NewTab),
                "w" => cx.emit(Emitted::CloseTab),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        // (the tabs' own keys, as libadwaita's: Ctrl+Page Up/Down, Ctrl+(Shift+)Tab, Alt+1…9)
        let step = match ks.key.as_str() {
            "pageup" if m.control && !m.alt => Some(-1),
            "pagedown" if m.control && !m.alt => Some(1),
            "tab" if m.control && !m.alt => Some(if m.shift { -1 } else { 1 }),
            _ => None,
        };
        if let Some(step) = step {
            cx.emit(Emitted::Step(step));
            cx.stop_propagation();
            return;
        }
        if m.alt && !m.control && !m.platform && let Some(d @ 1..=9) = ks.key.parse::<usize>().ok() {
            cx.emit(Emitted::Pick(d - 1));
            cx.stop_propagation();
            return;
        }
        if m.platform || m.function && ks.key.len() == 1 {
            return;
        }
        let Some(bytes) = key_bytes(ks, self.term.mode().contains(TermMode::APP_CURSOR)) else { return };
        self.typed_at = Some(Instant::now());
        if self.term.selection.is_some() {
            self.term.selection = None;
        }
        self.glide.0.stop();
        self.scroll_to(0.);
        self.send_input(&bytes);
        cx.stop_propagation();
        let _ = window;
        cx.notify();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        self.typed_at = Some(Instant::now());
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            self.send_input(format!("\x1b[200~{text}\x1b[201~").as_bytes());
        } else {
            self.send_input(text.as_bytes());
        }
    }

    fn grid_point(&self, at: gpui::Point<Pixels>) -> (GridPoint, Side) {
        let layout = self.layout.get();
        let cw = f32::from(layout.cell.width).max(1.0);
        let ch = f32::from(layout.cell.height).max(1.0);
        let x = (f32::from(at.x - layout.origin.x)).max(0.0);
        let y = (f32::from(at.y - layout.origin.y)).max(0.0);
        let col = ((x / cw) as usize).min(self.term.columns().saturating_sub(1));
        let side = if (x / cw).fract() < 0.5 { Side::Left } else { Side::Right };
        // (partly scrolled past its top row, a part of one more shows at the bottom)
        let hidden = self.hidden_part();
        let line = ((y / ch + hidden) as i32).min(self.term.screen_lines() as i32 - i32::from(hidden == 0.))
            - self.term.grid().display_offset() as i32;
        (GridPoint::new(Line(line), Column(col)), side)
    }

    // ---- the mouse given to the program (its mouse mode on, Shift not held: xterm's reports, as VTE sends)

    /// Whether the program asks for the mouse and Shift isn't held (Shift: the terminal's own selection, as VTE's).
    fn reports(&self, mods: gpui::Modifiers) -> bool {
        self.term.mode().intersects(TermMode::MOUSE_MODE) && !mods.shift
    }

    /// The cell under at on the screen, 1-based (column, row).
    fn screen_cell(&self, at: gpui::Point<Pixels>) -> (usize, usize) {
        let layout = self.layout.get();
        let cw = f32::from(layout.cell.width).max(1.0);
        let ch = f32::from(layout.cell.height).max(1.0);
        let x = (f32::from(at.x - layout.origin.x)).max(0.0);
        let y = (f32::from(at.y - layout.origin.y)).max(0.0);
        let col = ((x / cw) as usize).min(self.term.columns().saturating_sub(1));
        let row = ((y / ch) as usize).min(self.term.screen_lines().saturating_sub(1));
        (col + 1, row + 1)
    }

    /// A report sent: button (0-2, +32 a move, 64/65 the wheel) with the keys held, at cell; released: its letting go.
    fn report(&mut self, button: u8, (x, y): (usize, usize), mods: gpui::Modifiers, released: bool) {
        let held = u8::from(mods.shift) * 4 + u8::from(mods.alt) * 8 + u8::from(mods.control) * 16;
        if self.term.mode().contains(TermMode::SGR_MOUSE) {
            let end = if released { 'm' } else { 'M' };
            self.send_input(format!("\x1b[<{};{x};{y}{end}", button + held).as_bytes());
        } else if x <= 223 && y <= 223 {
            // (X10's: one byte each, 32 on; a release is button 3)
            let b = if released { 3 } else { button } + held;
            self.send_input(&[0x1b, b'[', b'M', 32 + b, 32 + x as u8, 32 + y as u8]);
        }
    }

    fn mouse_press(&mut self, event: &MouseDownEvent, button: u8, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if !self.reports(event.modifiers) {
            return;
        }
        let cell = self.screen_cell(event.position);
        self.reporting = Some((button, cell));
        self.report(button, cell, event.modifiers, false);
        cx.stop_propagation();
    }

    /// button let go: its press's release told the program (another button's release lets this one's be).
    fn mouse_release(&mut self, button: u8, at: gpui::Point<Pixels>, mods: gpui::Modifiers, cx: &mut Context<Self>) {
        if self.reporting.is_some_and(|(held, _)| held == button) {
            self.reporting = None;
            // (the program's mouse mode since turned off (it quit): nothing told, no stray report into a shell)
            if self.term.mode().intersects(TermMode::MOUSE_MODE) {
                let cell = self.screen_cell(at);
                self.report(button, cell, mods, true);
            }
            cx.stop_propagation();
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // (a press still held from before (its release missed): let go of)
        self.reporting = None;
        if self.reports(event.modifiers) {
            return self.mouse_press(event, 0, window, cx);
        }
        let (at, side) = self.grid_point(event.position);
        let kind = match event.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.term.selection = Some(Selection::new(kind, at, side));
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // (to the program: a held button's drag (its drag or motion mode), or the pointer's moves (motion mode))
        let mode = self.term.mode();
        // (no button held now: a press whose release was missed let go of)
        if self.reporting.is_some() && event.pressed_button.is_none() {
            self.reporting = None;
        }
        if let Some((button, last)) = self.reporting {
            let cell = self.screen_cell(event.position);
            if cell != last && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                self.reporting = Some((button, cell));
                self.report(button + 32, cell, event.modifiers, false);
            }
            return;
        }
        if mode.contains(TermMode::MOUSE_MOTION) && event.pressed_button.is_none() && !event.modifiers.shift {
            let cell = self.screen_cell(event.position);
            if self.hover_cell.replace(Some(cell)) != Some(cell) {
                self.report(35, cell, event.modifiers, false);
            }
            return;
        }
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (at, side) = self.grid_point(event.position);
        if let Some(selection) = &mut self.term.selection {
            selection.update(at, side);
        }
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.reporting.is_some() {
            return self.mouse_release(0, event.position, event.modifiers, cx);
        }
        self.selecting = false;
        if self.term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            self.term.selection = None;
        }
        // (selected text goes to the primary selection on Linux, as VTE's does)
        #[cfg(target_os = "linux")]
        if let Some(text) = self.term.selection_to_string() {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ch = f32::from(self.layout.get().cell.height).max(1.0);
        let lines = match event.delta {
            gpui::ScrollDelta::Lines(d) => d.y * 3.0,
            gpui::ScrollDelta::Pixels(d) => f32::from(d.y) / ch,
        };
        if event.touch_phase == gpui::TouchPhase::Started {
            self.left_over = 0.;
        }
        if lines == 0. {
            return;
        }
        let mode = self.term.mode();
        // (the program asks for the mouse: the wheel's turns to it, a report a line; full-screen with alternate scroll
        // (less, a pager): arrows; else the scrollback, as VTE)
        if self.reports(event.modifiers) {
            let cell = self.screen_cell(event.position);
            let lines = self.whole_lines(lines);
            for _ in 0..lines.unsigned_abs() {
                self.report(if lines > 0 { 64 } else { 65 }, cell, event.modifiers, false);
            }
            return;
        }
        if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            let app_cursor = mode.contains(TermMode::APP_CURSOR);
            let lines = self.whole_lines(lines);
            let key = if app_cursor {
                if lines > 0 { "\x1bOA" } else { "\x1bOB" }
            } else if lines > 0 {
                "\x1b[A"
            } else {
                "\x1b[B"
            };
            for _ in 0..lines.unsigned_abs() {
                self.send_input(key.as_bytes());
            }
            return;
        }
        // (a touchpad's pixels followed as they come; a wheel's clicks eased, one on from where the last was going)
        match event.delta {
            gpui::ScrollDelta::Pixels(_) => {
                self.glide.0.stop();
                self.scroll_to(self.scrolled() + lines);
            }
            gpui::ScrollDelta::Lines(_) => {
                let to_come = self.glide.0.end().map_or(0., |end| end - self.glide.1);
                let (at, most) = (self.scrolled(), self.term.history_size() as f32);
                let to = (at + to_come + lines).clamp(0., most);
                self.glide_to_end = to <= 0.;
                self.glide.0.go(0., to - at, Instant::now(), cx.reduce_motion());
                self.glide.1 = 0.;
            }
        }
        cx.notify();
    }

    /// How far it's scrolled up from its end, in lines.
    fn scrolled(&self) -> f32 {
        self.term.grid().display_offset() as f32 - self.hidden_part()
    }

    /// How much of its top row is scrolled out of sight, in lines; at its end none, whatever it was before.
    fn hidden_part(&self) -> f32 {
        if self.term.grid().display_offset() == 0 { 0. } else { self.part }
    }

    /// Scrolled to lines up from its end. The grid's put at the whole line above, so what's in view stays as more is
    /// written, and what's over is the part of the top row out of sight.
    fn scroll_to(&mut self, lines: f32) {
        let at = lines.clamp(0., self.term.history_size() as f32);
        // (as good as on a line: on it, so that small moves up and as many back end at its end, not a hair off it)
        let at = if (at - at.round()).abs() < 0.001 { at.round() } else { at };
        let whole = at.ceil();
        self.part = whole - at;
        self.term.scroll_display(Scroll::Delta(whole as i32 - self.term.grid().display_offset() as i32));
    }

    /// A wheel's click under way taken on; whether there's more to come.
    fn glide_on(&mut self, now: Instant) -> bool {
        let Some(to) = self.glide.0.step(now) else { return false };
        let (at, more) = (self.scrolled() + to - self.glide.1, self.glide.0.under_way());
        // (there: on the whole line it was to end at, whatever its steps' fractions came to)
        self.scroll_to(match more {
            // (its end, though more was written meanwhile)
            false if self.glide_to_end => 0.,
            false if (at - at.round()).abs() < 0.02 => at.round(),
            _ => at,
        });
        self.glide.1 = to;
        more
    }

    /// Lines scrolled over a program that takes them whole: what's under one kept for the next.
    fn whole_lines(&mut self, lines: f32) -> i32 {
        if lines * self.left_over < 0. {
            self.left_over = 0.;
        }
        let all = self.left_over + lines;
        self.left_over = all.fract();
        all.trunc() as i32
    }

}

/// A key as the terminal's program gets it.
fn key_bytes(ks: &gpui::Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = ks.modifiers;
    // (an arrow, Home, End, Page Up/Down, Insert, Delete or an F key with Shift, Alt or Ctrl: xterm's parameter in its
    // escape, as VTE sends (client_core's: what a Bot's key tool sends too))
    let escaped = matches!(ks.key.as_str(), "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" | "insert" | "delete")
        || (ks.key.len() >= 2 && ks.key.starts_with('f') && ks.key[1..].parse::<u8>().is_ok());
    if escaped && (m.shift || m.alt || m.control) {
        let held = [(m.control, "ctrl+"), (m.alt, "alt+"), (m.shift, "shift+")]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, s)| s)
            .collect::<String>();
        return client_core::terminal::keys::key_bytes(&format!("{held}{}", ks.key)).ok().map(String::into_bytes);
    }
    let arrow = |c: char| if app_cursor { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
    let named: Option<String> = match ks.key.as_str() {
        "enter" => Some("\r".into()),
        "backspace" => Some(if m.control { "\x08".into() } else { "\x7f".into() }),
        "tab" => Some(if m.shift { "\x1b[Z".into() } else { "\t".into() }),
        "escape" => Some("\x1b".into()),
        "up" => Some(arrow('A')),
        "down" => Some(arrow('B')),
        "right" => Some(arrow('C')),
        "left" => Some(arrow('D')),
        "home" => Some("\x1b[H".into()),
        "end" => Some("\x1b[F".into()),
        "pageup" => Some("\x1b[5~".into()),
        "pagedown" => Some("\x1b[6~".into()),
        "delete" => Some("\x1b[3~".into()),
        "insert" => Some("\x1b[2~".into()),
        "space" => Some(if m.control { "\0".into() } else { " ".into() }),
        key if key.len() >= 2 && key.starts_with('f') && key[1..].parse::<u8>().is_ok() => {
            client_core::terminal::keys::key_bytes(key).ok()
        }
        _ => None,
    };
    let mut out = match named {
        Some(out) => out,
        None if m.control && ks.key.chars().count() == 1 => {
            client_core::terminal::keys::key_bytes(&format!("ctrl+{}", ks.key)).ok()?
        }
        None => ks.key_char.clone().or_else(|| (ks.key.chars().count() == 1).then(|| ks.key.clone()))?,
    };
    if m.alt && !out.starts_with('\x1b') {
        out.insert(0, '\x1b');
    }
    Some(out.into_bytes())
}

/// The 256 colours of xterm, the first 16 as VTE draws them.
fn indexed(i: u8) -> Rgb {
    const BASE: [(u8, u8, u8); 16] = [
        (0x17, 0x14, 0x21),
        (0xc0, 0x1c, 0x28),
        (0x26, 0xa2, 0x69),
        (0xa2, 0x73, 0x4c),
        (0x12, 0x48, 0x8b),
        (0xa3, 0x47, 0xba),
        (0x2a, 0xa1, 0xb3),
        (0xd0, 0xcf, 0xcc),
        (0x5e, 0x5c, 0x64),
        (0xf6, 0x61, 0x51),
        (0x33, 0xd1, 0x7a),
        (0xe9, 0xad, 0x0c),
        (0x2a, 0x7b, 0xde),
        (0xc0, 0x61, 0xcb),
        (0x33, 0xc7, 0xde),
        (0xff, 0xff, 0xff),
    ];
    match i {
        0..16 => {
            let (r, g, b) = BASE[i as usize];
            Rgb { r, g, b }
        }
        16..232 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Rgb { r: level(i / 36), g: level((i / 6) % 6), b: level(i % 6) }
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Rgb { r: v, g: v, b: v }
        }
    }
}

fn hsla_of(c: Rgb) -> Hsla {
    rgb(u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)).into()
}

struct Palette {
    fg: Hsla,
    bg: Hsla,
}

impl Palette {
    fn color(&self, color: Color, colors: &alacritty_terminal::term::color::Colors, bold: bool) -> Hsla {
        match color {
            Color::Spec(c) => hsla_of(c),
            Color::Indexed(i) => {
                let i = if bold && i < 8 { i + 8 } else { i };
                colors[i as usize].map(hsla_of).unwrap_or_else(|| hsla_of(indexed(i)))
            }
            Color::Named(NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground) => self.fg,
            Color::Named(NamedColor::Background) => self.bg,
            Color::Named(NamedColor::Cursor) => self.fg,
            Color::Named(n) => {
                let i = n as usize;
                let i = if bold && i < 8 { i + 8 } else { i };
                colors[i].map(hsla_of).unwrap_or_else(|| if i < 256 { hsla_of(indexed(i as u8)) } else { self.fg })
            }
        }
    }
}

/// One stretch of a row painted at once: its column, text and runs.
struct Piece {
    line: usize,
    col: usize,
    text: String,
    runs: Vec<TextRun>,
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.glide_on(Instant::now()) {
            window.request_animation_frame();
        }
        let theme = cx.theme();
        let dark = theme.mode.is_dark();
        let themed = themed();
        let palette = if themed {
            Palette { fg: theme.foreground, bg: theme.background }
        } else if dark {
            Palette { fg: rgb(0xe8e6e3).into(), bg: rgb(0x1e1e1e).into() }
        } else {
            Palette { fg: rgb(0x1f1f1f).into(), bg: rgb(0xffffff).into() }
        };
        let accent = theme.primary;
        let base = font();
        let bold = Font { weight: FontWeight::BOLD, ..base.clone() };
        let italic = Font { style: FontStyle::Italic, ..base.clone() };
        // (the screen as it's shown: each row's text in pieces of one font, colour and background)
        let hidden = self.hidden_part();
        let rows = self.term.screen_lines();
        let content = self.term.renderable_content();
        let colors = content.colors;
        let selection = content.selection;
        let cursor = content.cursor;
        let offset = content.display_offset as i32;
        let mut pieces: Vec<Piece> = Vec::new();
        let mut backgrounds: Vec<(usize, usize, usize, Hsla)> = Vec::new();
        let mut cursor_char = ' ';
        // (partly past the top row: one more at the bottom, a part of it in view)
        let more = (hidden > 0.).then(|| {
            let line = Line(rows as i32 - offset);
            let row = &self.term.grid()[line];
            (0..self.term.columns()).map(move |col| Indexed { point: GridPoint::new(line, Column(col)), cell: &row[Column(col)] })
        });
        for indexed in content.display_iter.chain(more.into_iter().flatten()) {
            let cell = indexed.cell;
            let line = (indexed.point.line.0 + offset) as usize;
            let col = indexed.point.column.0;
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let is_bold = cell.flags.contains(Flags::BOLD);
            let mut fg = palette.color(cell.fg, colors, is_bold);
            let mut bg = palette.color(cell.bg, colors, false);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = fg.opacity(0.66);
            }
            let selected = selection.is_some_and(|s| s.contains(indexed.point));
            if selected {
                bg = fg.opacity(0.3);
            }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            if bg != palette.bg {
                backgrounds.push((line, col, width, bg));
            }
            if indexed.point == cursor.point {
                cursor_char = cell.c;
            }
            let font = if is_bold { bold.clone() } else if cell.flags.contains(Flags::ITALIC) { italic.clone() } else { base.clone() };
            let mut text = String::new();
            text.push(if cell.c == '\0' || cell.c == '\t' { ' ' } else { cell.c });
            for c in cell.zerowidth().into_iter().flatten() {
                text.push(*c);
            }
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES).then(|| gpui::UnderlineStyle {
                thickness: px(1.0),
                color: Some(fg),
                wavy: cell.flags.contains(Flags::UNDERCURL),
            });
            let run = TextRun { len: text.len(), font, color: fg, background_color: None, underline, strikethrough: None };
            let joins = pieces.last().is_some_and(|p| {
                p.line == line && p.col + p.text.chars().count() == col && width == 1 && !p.text.chars().any(is_wide_marker)
            });
            if joins {
                let piece = pieces.last_mut().expect("a piece");
                piece.text.push_str(&text);
                piece.runs.push(run);
            } else {
                let mut text = text;
                if width == 2 {
                    text.push('\u{200b}');
                }
                let len = text.len();
                pieces.push(Piece { line, col, text, runs: vec![TextRun { len, ..run }] });
            }
        }
        let show_cursor = self.status.is_none()
            && content.mode.contains(TermMode::SHOW_CURSOR)
            && (0..rows as i32 + i32::from(hidden > 0.)).contains(&(cursor.point.line.0 + offset));
        let cursor_at = (cursor.point.line.0 + offset, cursor.point.column.0);
        let focused = self.focus.is_focused(window);
        // (the window's focus moved to or from it: ESC [ I or ESC [ O, as a terminal tells a program that asked)
        // (the window gone to the back (another app in front) counted as out, as xterm's)
        let reported = focused && window.is_window_active();
        if reported != self.was_focused {
            self.was_focused = reported;
            if self.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                self.send_input(if reported { b"\x1b[I" } else { b"\x1b[O" });
            }
        }
        let entity: Entity<Self> = cx.entity();
        let layout = std::rc::Rc::clone(&self.layout);
        let font_size = font_size();
        let glow_level = self.glow.level;
        let glow = self.glow.tokens;
        let fg_for_cursor = palette.fg;
        let bg_for_cursor = palette.bg;
        let bg = palette.bg;
        let grid = canvas(
            move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                let text = window.text_system();
                let font_id = text.resolve_font(&font());
                let cell_w = text.advance(font_id, font_size, 'm').map(|a| a.width).unwrap_or(px(8.0));
                let ascent = text.ascent(font_id, font_size);
                let descent = text.descent(font_id, font_size);
                let cell_h = (ascent + descent.abs()).ceil();
                let origin = point(bounds.origin.x + px(PAD_X), bounds.origin.y + px(PAD_Y));
                layout.set(Layout { origin, cell: size(cell_w, cell_h) });
                let columns = ((f32::from(bounds.size.width) - 2.0 * PAD_X) / f32::from(cell_w)).floor().max(2.0) as u16;
                let rows = ((f32::from(bounds.size.height) - 2.0 * PAD_Y) / f32::from(cell_h)).floor().max(1.0) as u16;
                entity.update(cx, |this, cx| this.resize(columns, rows, cx));
                (origin, cell_w, cell_h)
            },
            move |bounds, (origin, cell_w, cell_h), window, cx| {
                window.paint_quad(fill(bounds, bg));
                // (moved up by what's hidden of the top row, on a whole pixel, and cut off at the first and last rows' edges)
                let up = (cell_h * hidden * window.scale_factor()).round() / window.scale_factor();
                let at = |line: usize, col: usize| point(origin.x + cell_w * col as f32, origin.y - up + cell_h * line as f32);
                let shown = Bounds::new(point(bounds.origin.x, origin.y), size(bounds.size.width, cell_h * rows as f32));
                let mask = (hidden > 0.).then_some(gpui::ContentMask { bounds: shown });
                window.with_content_mask(mask, |window| {
                    for (line, col, width, color) in backgrounds {
                        window.paint_quad(fill(Bounds::new(at(line, col), size(cell_w * width as f32, cell_h)), color));
                    }
                    if show_cursor {
                        let (line, col) = (cursor_at.0 as usize, cursor_at.1);
                        let block = Bounds::new(at(line, col), size(cell_w, cell_h));
                        if focused {
                            window.paint_quad(fill(block, fg_for_cursor));
                        } else {
                            window.paint_quad(gpui::outline(block, fg_for_cursor, gpui::BorderStyle::Solid));
                        }
                    }
                    for piece in pieces {
                        let shaped =
                            window.text_system().shape_line(SharedString::from(piece.text), font_size, &piece.runs, Some(cell_w));
                        let _ = shaped.paint(at(piece.line, piece.col), cell_h, gpui::TextAlign::Left, None, window, cx);
                    }
                    if show_cursor && focused && cursor_char != ' ' && cursor_char != '\0' {
                        let (line, col) = (cursor_at.0 as usize, cursor_at.1);
                        let text: SharedString = cursor_char.to_string().into();
                        let run = TextRun {
                            len: text.len(),
                            font: font(),
                            color: bg_for_cursor,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped = window.text_system().shape_line(text, font_size, &[run], Some(cell_w));
                        let _ = shaped.paint(at(line, col), cell_h, gpui::TextAlign::Left, None, window, cx);
                    }
                });
                // Draw in pane coordinates. No window-sized texture to scale or rebuild on resize.
                if glow_level > 0.0 {
                    let (x, y) = (bounds.origin.x, bounds.origin.y);
                    let (w, h) = (bounds.size.width, bounds.size.height);
                    for i in 0..glow.reach.ceil() as usize {
                        let d = px(i as f32);
                        let mut color = accent;
                        color.a *= (glow_level * glow_at(&glow, i as f64)) as f32;
                        for left in [x + d, x + w - d - px(1.)] {
                            window.paint_quad(fill(Bounds::new(point(left, y), size(px(1.), h)), color));
                        }
                        for top in [y + d, y + h - d - px(1.)] {
                            window.paint_quad(fill(Bounds::new(point(x, top), size(w, px(1.))), color));
                        }
                    }
                }
            },
        )
        .size_full();
        div()
            .id(SharedString::from(self.id.clone()))
            .track_focus(&self.focus)
            .key_context("Terminal")
            .relative()
            .size_full()
            .bg(palette.bg)
            .cursor(gpui::CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key_down))
            // (⌘C bound to the window's Copy where the terminal's in Baude: its selection copied, as key_down does
            // where nothing's bound; none, the window's own Copy. Elsewhere that binding's Ctrl+C, the program's
            // interrupt: let through to key_down, which copies on Ctrl+Shift+C)
            .on_action(cx.listener(|this, _: &gpui_kit::input::Copy, _, cx| {
                match this.term.selection_to_string().filter(|_| cfg!(target_os = "macos")) {
                    Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                    None => cx.propagate(),
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            // (the middle and right buttons given to a program that asks for the mouse (vim, htop), as VTE does)
            .on_mouse_down(MouseButton::Middle, cx.listener(|this, ev: &MouseDownEvent, window, cx| this.mouse_press(ev, 1, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, window, cx| this.mouse_press(ev, 2, window, cx)))
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.mouse_release(1, ev.position, ev.modifiers, cx)))
            .on_mouse_up(MouseButton::Right, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.mouse_release(2, ev.position, ev.modifiers, cx)))
            // (let go of outside it (over another pane, a popup): the program told so too, the press not left held)
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.mouse_release(0, ev.position, ev.modifiers, cx)))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.mouse_release(1, ev.position, ev.modifiers, cx)))
            .on_mouse_up_out(MouseButton::Right, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.mouse_release(2, ev.position, ev.modifiers, cx)))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .child(grid)
    }
}

fn is_wide_marker(c: char) -> bool {
    c == '\u{200b}'
}

impl Screen for Terminal {
    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> String {
        self.running_title()
    }

    fn cwd(&self) -> String {
        self.cwd.display().to_string()
    }

    fn command(&self) -> Vec<String> {
        self.argv.clone()
    }

    fn size(&self) -> (i64, i64) {
        (i64::from(self.size.0), i64::from(self.size.1))
    }

    fn status(&self) -> Option<i32> {
        self.status
    }

    /// Row 0 is the oldest still kept.
    fn rows(&self) -> (i64, i64, i64) {
        let history = self.term.grid().history_size() as i64;
        (0, history, history + self.term.screen_lines() as i64)
    }

    fn lines(&self, start: i64, end: i64) -> Vec<String> {
        let history = self.term.grid().history_size() as i64;
        let (first, _, last) = self.rows();
        (start.max(first)..end.min(last)).map(|row| self.row_text((row - history) as i32)).collect()
    }

    fn cursor(&self) -> (i64, i64) {
        let point = self.term.grid().cursor.point;
        (point.column.0 as i64, point.line.0 as i64 + self.term.grid().history_size() as i64)
    }

    fn changed(&self) -> Instant {
        self.changed
    }

    fn ready(&self) -> Option<Instant> {
        self.ready_at
    }
}

/// What a terminal on the host by key runs on (its address, its name, this machine's as the terminals say it), argv
/// its command (None: the host's shell). None: it can't be reached.
pub fn hosted_run(network: &client_core::network::Network, runtime: &tokio::runtime::Handle, key: &str, argv: Option<Vec<String>>) -> Option<Run> {
    let (address, name) = network.read(|app| {
        let remote = app.hosts.remotes.get(key)?;
        let name = if remote.mine() { client_core::terminal::this_name() } else { remote.label().unwrap_or(&remote.key).to_owned() };
        Some((remote.way(), name))
    })?;
    Some(Run::Hosted(Hosted {
        key: key.to_owned(),
        name,
        endpoint: client_core::connection::Endpoint::try_from(address).ok()?,
        identity: client_core::connection::Identity::default(),
        runtime: runtime.clone(),
        argv,
        cwd: None,
        attach: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wheel_glide::EASE;
    use gpui::{AppContext as _, ScrollDelta, TestAppContext, VisualTestContext};

    /// A terminal with 200 lines written, drawn; its program never started.
    fn written(cx: &mut TestAppContext) -> (Entity<Terminal>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        cx.add_window_view(|_, cx| {
            let mut term = Terminal::new("t".into(), Run::Local { argv: vec!["true".into()], cwd: "/".into() }, None, cx);
            term.spawned = true;
            for n in 1..=200 {
                term.feed(format!("line {n}\r\n").as_bytes(), cx);
            }
            term
        })
    }

    fn scroll(cx: &mut VisualTestContext, delta: ScrollDelta) {
        cx.simulate_event(ScrollEvent { position: point(px(100.), px(100.)), delta, ..Default::default() });
        cx.run_until_parked();
    }

    fn row(term: &Entity<Terminal>, cx: &mut VisualTestContext) -> f32 {
        term.read_with(cx, |t, _| f32::from(t.layout.get().cell.height))
    }

    #[gpui::test]
    fn a_touchpads_every_pixel_scrolls_it(cx: &mut TestAppContext) {
        let (term, cx) = written(cx);
        let ch = row(&term, cx);
        for _ in 0..10 {
            scroll(cx, ScrollDelta::Pixels(point(px(0.), px(1.))));
        }
        term.read_with(cx, |t, _| {
            assert!((t.scrolled() * ch - 10.).abs() < 0.1, "{}", t.scrolled() * ch);
            assert!(t.hidden_part() > 0.);
        });
        // (more written: what's in view stays, to the pixel)
        let before = term.read_with(cx, |t, _| t.row_text(-(t.term.grid().display_offset() as i32)));
        term.update(cx, |t, cx| t.feed(b"more\r\nand more\r\n", cx));
        term.read_with(cx, |t, _| {
            assert_eq!(t.row_text(-(t.term.grid().display_offset() as i32)), before);
            assert!(((t.scrolled() - 2.) * ch - 10.).abs() < 0.1);
        });
        // (as many back: at its end, and following it)
        term.update(cx, |t, cx| {
            t.scroll_to(0.);
            cx.notify();
        });
        for n in 1..60 {
            for by in [1., -1.] {
                for _ in 0..n {
                    term.update(cx, |t, _| t.scroll_to(t.scrolled() + by / 18.));
                }
            }
            assert_eq!(term.read_with(cx, |t, _| t.term.grid().display_offset()), 0, "{n} up and back");
        }
        // (back past its end, and up past its start: at each, whole rows)
        scroll(cx, ScrollDelta::Pixels(point(px(0.), px(-500.))));
        assert_eq!(term.read_with(cx, |t, _| (t.scrolled(), t.hidden_part())), (0., 0.));
        scroll(cx, ScrollDelta::Pixels(point(px(0.), px(1e6))));
        term.read_with(cx, |t, _| assert_eq!((t.scrolled(), t.hidden_part()), (t.term.history_size() as f32, 0.)));
    }

    #[gpui::test]
    fn a_wheels_clicks_are_eased_and_add_up(cx: &mut TestAppContext) {
        let (term, cx) = written(cx);
        let click = |cx: &mut VisualTestContext| scroll(cx, ScrollDelta::Lines(point(0., 1.)));
        let settle = |cx: &mut VisualTestContext| {
            std::thread::sleep(EASE + Duration::from_millis(20));
            term.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            term.read_with(cx, |t, _| (t.scrolled(), t.glide.0.under_way()))
        };
        click(cx);
        click(cx);
        assert_eq!(settle(cx), (6., false));
        // (halfway through one, between two rows)
        term.update(cx, |t, _| {
            let start = Instant::now();
            t.glide = (Glide::default(), 0.);
            t.glide.0.go(0., 3., start, false);
            assert!(t.glide_on(start + EASE / 4));
            assert!(t.scrolled() > 6. && t.scrolled() < 9. && t.hidden_part() > 0., "{}", t.scrolled());
            assert!(!t.glide_on(start + EASE));
            assert_eq!(t.scrolled(), 9.);
        });
        // (to its end while more's written: there all the same)
        term.update(cx, |t, _| t.scroll_to(3.));
        scroll(cx, ScrollDelta::Lines(point(0., -1.)));
        term.update(cx, |t, cx| {
            t.glide_on(Instant::now());
            t.feed(b"more\r\nand more\r\n", cx);
        });
        assert_eq!(settle(cx), (0., false));
        click(cx);
        settle(cx);
        // (nothing past its end to come back from)
        for _ in 0..5 {
            scroll(cx, ScrollDelta::Lines(point(0., -3.)));
        }
        assert_eq!(settle(cx).0, 0.);
        click(cx);
        assert_eq!(settle(cx).0, 3.);
    }

    #[gpui::test]
    fn a_press_between_rows_lands_on_the_row_under_it(cx: &mut TestAppContext) {
        let (term, cx) = written(cx);
        let ch = row(&term, cx);
        term.update(cx, |t, _| {
            t.scroll_to(10.5);
            let layout = t.layout.get();
            let at = |rows: f32| t.grid_point(layout.origin + point(px(20.), px(ch * rows))).0.line.0;
            // (the top row's lower half, then the next; the last in view the one partly shown)
            assert_eq!((at(0.25), at(0.75)), (-11, -10));
            assert_eq!(at(1000.), t.term.screen_lines() as i32 - 11);
        });
    }

    #[gpui::test]
    fn a_program_that_scrolls_itself_misses_no_part_of_a_line(cx: &mut TestAppContext) {
        let (term, cx) = written(cx);
        term.update(cx, |t, _| {
            let told: Vec<i32> = [0.4, 0.4, 0.4, 0.4, -0.4, -0.7].map(|by| t.whole_lines(by)).into();
            assert_eq!(told, [0, 0, 1, 0, 0, -1]);
        });
    }
}
