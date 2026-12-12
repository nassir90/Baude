//! A terminal drawn by VTE (multiplexterm.Terminal): its program run in a pty here (client_core's, clears done as
//! iTerm2 does them) or on a host by its host process (multiplexterm.HostedTerminal: the wire's terminal op), fed to
//! VTE, what's typed sent back; the glow over it while a Bot is at its tools there.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use client_core::{
    copy::{Arg, say},
    glow::{Glow, GlowTokens, glow_frame},
    terminal::{
        hosted::{HostedOpen, HostedPty},
        link::{BotInfo, SCROLLBACK, Screen},
        pty::{LocalPty, Pty, PtyEvent},
    },
};
use gtk::{gdk, glib, pango, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;
use vte4::{Format, TerminalExt, TerminalExtManual};

/// (called with no borrow of the hooks held: a hook may take them away, as a tab's closing does)
type Hook = Rc<dyn Fn(&Rc<Term>)>;

#[derive(Default)]
pub struct Hooks {
    pub exited: Option<Hook>,
    pub titled: Option<Hook>,
    pub closed: Option<Hook>,
}

/// Where its program runs: here, or on a host (its host process runs it: a new one, or one there attached to).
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

pub struct Term {
    pub id: String,
    pub vte: vte4::Terminal,
    pub root: gtk::Overlay,
    glow_area: gtk::DrawingArea,
    pub glow: RefCell<Glow>,
    argv: Vec<String>,
    cwd: PathBuf,
    named: Option<String>,
    host: String,
    hosted: Option<Hosted>,
    /// Its id on its host, once it's said (a hosted one's: attach's).
    pub host_id: RefCell<Option<String>>,
    /// Closed here: what its host still sends isn't drawn, and it's never started now.
    stopped: Cell<bool>,
    /// It couldn't start, or its host was lost: kept in its tab to say why.
    failed: Cell<bool>,
    pty: RefCell<Option<Box<dyn Pty>>>,
    pub status: Cell<Option<i32>>,
    ready_at: Cell<Option<Instant>>,
    changed: Cell<Instant>,
    held: RefCell<Vec<u8>>,
    spawned: Cell<bool>,
    pub bot: RefCell<Option<BotInfo>>,
    bot_at: Cell<Option<Instant>>,
    typed_at: Cell<Option<Instant>>,
    pub closing: Cell<bool>,
    pub output_from: Cell<Option<i64>>,
    size: Cell<(u16, u16)>,
    pub hooks: RefCell<Hooks>,
    frame: RefCell<Option<((i32, i32, u32), gtk::cairo::ImageSurface)>>,
}

const MODIFIER_KEYS: [&str; 8] = ["Shift", "Control", "Alt", "Meta", "Super", "Hyper", "Caps_Lock", "ISO_"];

pub fn glow_tokens() -> GlowTokens {
    let number = |path: &str| {
        baude_theme::css_template(&format!("{{{path}}}"))
            .ok()
            .and_then(|v| v.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse::<f64>().ok())
    };
    let d = GlowTokens::default();
    GlowTokens {
        fade_in: number("pointer.glow-in").unwrap_or(d.fade_in),
        fade_out: number("pointer.glow-out").unwrap_or(d.fade_out),
        hold: number("pointer.glow-hold").unwrap_or(d.hold),
        reach: number("pointer.glow-reach").unwrap_or(d.reach),
        strength: number("pointer.glow-strength").unwrap_or(d.strength),
    }
}

/// Copy and paste (and, on the pane, a new tab and closing one) as iTerm2 and Terminal.app have them: ⌘ on a Mac,
/// Ctrl+Shift on Linux.
pub fn shortcuts(widget: &impl IsA<gtk::Widget>, actions: Vec<(&str, Box<dyn Fn()>)>) {
    let prefix = if cfg!(target_os = "macos") { "<Meta>" } else { "<Control><Shift>" };
    let keys = gtk::ShortcutController::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    for (key, action) in actions {
        let trigger = gtk::ShortcutTrigger::parse_string(&format!("{prefix}{key}"));
        let callback = gtk::CallbackAction::new(move |_, _| {
            action();
            glib::Propagation::Stop
        });
        keys.add_shortcut(gtk::Shortcut::new(trigger, Some(callback)));
    }
    widget.add_controller(keys);
}

impl Term {
    pub fn new(id: String, run: Run, title: Option<String>) -> Rc<Self> {
        let vte = vte4::Terminal::builder()
            .hexpand(true)
            .vexpand(true)
            .scrollback_lines(SCROLLBACK as u32)
            .scroll_on_output(false)
            .scroll_on_keystroke(true)
            .pointer_autohide(true)
            .allow_hyperlink(true)
            .build();
        vte.set_font(Some(&pango::FontDescription::from_string(client_core::fonts::terminal_font())));
        let scroll = gtk::ScrolledWindow::builder()
            .child(&vte)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .build();
        let root = gtk::Overlay::builder().hexpand(true).vexpand(true).child(&scroll).build();
        root.add_css_class("multiplex-terminal");
        let glow_area = gtk::DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
        root.add_overlay(&glow_area);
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
        let term = Rc::new(Self {
            id,
            vte,
            root,
            glow_area,
            glow: RefCell::new(Glow::new(glow_tokens())),
            argv,
            cwd,
            named: title,
            host,
            hosted,
            host_id: RefCell::new(None),
            stopped: Cell::new(false),
            failed: Cell::new(false),
            pty: RefCell::new(None),
            status: Cell::new(None),
            ready_at: Cell::new(None),
            changed: Cell::new(Instant::now()),
            held: RefCell::new(Vec::new()),
            spawned: Cell::new(false),
            bot: RefCell::new(None),
            bot_at: Cell::new(None),
            typed_at: Cell::new(None),
            closing: Cell::new(false),
            output_from: Cell::new(None),
            size: Cell::new((0, 0)),
            hooks: RefCell::new(Hooks::default()),
            frame: RefCell::new(None),
        });
        term.wire();
        term
    }

    fn wire(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let with = move |f: fn(&Rc<Term>)| {
            let weak = weak.clone();
            move || {
                if let Some(term) = weak.upgrade() {
                    f(&term)
                }
            }
        };
        let copy = with(|t| t.vte.copy_clipboard_format(Format::Text));
        let paste = with(|t| {
            t.typed_at.set(Some(Instant::now()));
            t.vte.paste_clipboard();
        });
        shortcuts(&self.root, vec![("c", Box::new(copy)), ("v", Box::new(paste))]);
        let weak = Rc::downgrade(self);
        self.vte.connect_commit(move |_, text, _| {
            if let Some(term) = weak.upgrade() {
                term.send_input(text.as_bytes());
            }
        });
        let weak = Rc::downgrade(self);
        self.vte.connect_contents_changed(move |_| {
            if let Some(term) = weak.upgrade() {
                term.changed.set(Instant::now());
            }
        });
        let weak = Rc::downgrade(self);
        #[allow(deprecated)]
        self.vte.connect_window_title_changed(move |_| {
            if let Some(term) = weak.upgrade() {
                let hook = term.hooks.borrow().titled.clone();
                if let Some(hook) = hook {
                    hook(&term);
                }
            }
        });
        // (its user's keys: not what VTE answers a program with, nor a Bot's typing)
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, keyval, _, state| {
            if let Some(term) = weak.upgrade() {
                let name = keyval.name().map(|n| n.to_string()).unwrap_or_default();
                if !MODIFIER_KEYS.iter().any(|m| name.starts_with(m))
                    && !state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK)
                {
                    term.typed_at.set(Some(Instant::now()));
                }
            }
            glib::Propagation::Proceed
        });
        self.vte.add_controller(keys);
        // (its program started once VTE's drawn at its size; one never shown is started a moment on anyway)
        let weak = Rc::downgrade(self);
        self.vte.connect_map(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(term) = weak.upgrade() {
                    term.spawn();
                }
            });
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            if let Some(term) = weak.upgrade() {
                term.spawn();
            }
        });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(300), move || {
            let Some(term) = weak.upgrade() else { return glib::ControlFlow::Break };
            if term.status.get().is_some() {
                return glib::ControlFlow::Break;
            }
            let now = (term.vte.column_count() as u16, term.vte.row_count() as u16);
            if term.spawned.get() && now != term.size.get() {
                term.size.set(now);
                if let Some(pty) = &*term.pty.borrow() {
                    pty.resize(now.0, now.1);
                }
            }
            glib::ControlFlow::Continue
        });
        let weak = Rc::downgrade(self);
        self.glow_area.set_draw_func(move |area, cr, w, h| {
            if let Some(term) = weak.upgrade() {
                term.draw_glow(area, cr, w, h);
            }
        });
        let weak = Rc::downgrade(self);
        self.root.connect_realize(move |_| {
            if let Some(term) = weak.upgrade() {
                term.colours();
            }
        });
        let weak = Rc::downgrade(self);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(term) = weak.upgrade() {
                term.colours();
            }
        });
    }

    /// The window's own colours: its text on its background, light or dark; under a theme its window colours, or
    /// the terminal's own if its CSS names them (terminal_bg_color, terminal_fg_color).
    pub fn colours(&self) {
        let dark = adw::StyleManager::default().is_dark();
        let mut fg = gdk::RGBA::parse(if dark { "#e8e6e3" } else { "#1f1f1f" }).expect("a colour");
        let mut bg = gdk::RGBA::parse(if dark { "#1e1e1e" } else { "#ffffff" }).expect("a colour");
        if super::themed() {
            #[allow(deprecated)]
            let style = self.root.style_context();
            #[allow(deprecated)]
            let found = style
                .lookup_color("terminal_bg_color")
                .zip(style.lookup_color("terminal_fg_color"))
                .or_else(|| style.lookup_color("window_bg_color").zip(style.lookup_color("window_fg_color")));
            if let Some((theme_bg, theme_fg)) = found {
                bg = gdk::RGBA::new(theme_bg.red(), theme_bg.green(), theme_bg.blue(), 1.0);
                let a = theme_fg.alpha();
                let mix = |f: f32, b: f32| f * a + b * (1.0 - a);
                fg = gdk::RGBA::new(mix(theme_fg.red(), bg.red()), mix(theme_fg.green(), bg.green()), mix(theme_fg.blue(), bg.blue()), 1.0);
            }
        }
        self.vte.set_colors(Some(&fg), Some(&bg), &[]);
    }

    fn spawn(self: &Rc<Self>) {
        if self.spawned.replace(true) {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let size = (self.vte.column_count().max(2) as u16, self.vte.row_count().max(2) as u16);
        self.size.set(size);
        let started = match &self.hosted {
            // (typed to once its host says it's open)
            Some(h) => {
                let open = HostedOpen {
                    argv: h.argv.clone(),
                    cwd: h.cwd.clone(),
                    title: self.named.clone(),
                    attach: h.attach.clone(),
                    columns: size.0,
                    rows: size.1,
                };
                Ok(Box::new(HostedPty::start(&h.runtime, h.endpoint.clone(), h.identity.clone(), open, tx)) as Box<dyn Pty>)
            }
            None => LocalPty::spawn(&self.argv, &self.cwd, size.0, size.1, &Default::default(), tx).map(|pty| {
                self.ready_at.set(Some(Instant::now()));
                Box::new(pty) as Box<dyn Pty>
            }),
        };
        match started {
            Ok(pty) => {
                *self.pty.borrow_mut() = Some(pty);
                if self.ready_at.get().is_some() {
                    self.started_typing();
                }
            }
            Err(error) => {
                self.say(&say("multiplex.not_started", &[("error", Arg::from(error.as_str()))]));
                self.failed.set(true);
                self.ended(-1);
                return;
            }
        }
        let weak: Weak<Self> = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(event) = rx.recv().await {
                let Some(term) = weak.upgrade() else { break };
                match event {
                    PtyEvent::Output(data) => {
                        if !term.stopped.get() {
                            term.vte.feed(&data)
                        }
                    }
                    PtyEvent::Opened(id) => {
                        if id.is_some() {
                            *term.host_id.borrow_mut() = id;
                        }
                        term.started_typing()
                    }
                    PtyEvent::Exited(status, said) => {
                        if let Some(said) = said.filter(|_| !term.stopped.get()) {
                            term.say(&said);
                        }
                        term.ended(status);
                        break;
                    }
                    PtyEvent::Failed(why) => {
                        if !term.stopped.get() {
                            term.say(&say("multiplex.not_started", &[("error", Arg::from(why.as_str()))]));
                            term.failed.set(true);
                        }
                        term.ended(-1);
                        break;
                    }
                }
            }
        });
    }

    fn say(&self, line: &str) {
        self.vte.feed(format!("\r\n{line}\r\n").as_bytes());
    }

    /// Its program can be typed to: what was typed before, sent.
    fn started_typing(&self) {
        self.ready_at.set(Some(Instant::now()));
        let held = std::mem::take(&mut *self.held.borrow_mut());
        if !held.is_empty() {
            self.send_input(&held);
        }
    }

    fn ended(self: &Rc<Self>, status: i32) {
        if self.status.get().is_some() {
            return;
        }
        self.status.set(Some(status));
        let hook = self.hooks.borrow().exited.clone();
        if let Some(hook) = hook {
            hook(self);
        }
    }

    fn send_input(&self, data: &[u8]) {
        if let Some(pty) = &*self.pty.borrow() {
            pty.write(data);
        }
    }

    /// A Bot's typing: held till its program can take it.
    pub fn type_bytes(&self, data: &[u8]) -> Result<(), String> {
        if let Some(status) = self.status.get() {
            return Err(format!("{}'s program has ended (exit status {status})", self.id));
        }
        if self.ready_at.get().is_none() {
            self.held.borrow_mut().extend_from_slice(data);
        } else {
            self.send_input(data);
        }
        Ok(())
    }

    /// Its program ended (SIGHUP, as a terminal closed sends it; a hosted one's host told to end it).
    pub fn stop(&self) {
        self.spawned.set(true);
        self.stopped.set(true);
        if let Some(pty) = &*self.pty.borrow() {
            pty.hang_up();
        }
    }

    /// Stopped here (its tab closed): not one to show again.
    pub fn stopped(&self) -> bool {
        self.stopped.get()
    }

    /// The host it runs on, by its key in the network: None for one run here by this app.
    pub fn host_key(&self) -> Option<&str> {
        self.hosted.as_ref().map(|h| h.key.as_str())
    }

    /// The id of the one on its host it was opened to attach to.
    pub fn attached_to(&self) -> Option<&str> {
        self.hosted.as_ref().and_then(|h| h.attach.as_deref())
    }

    /// Closed (by a Bot): its program stopped, and one that ended already is taken from its window.
    pub fn close(self: &Rc<Self>) {
        self.closing.set(true);
        if self.status.get().is_some() {
            let hook = self.hooks.borrow().closed.clone();
            if let Some(hook) = hook {
                hook(self);
            }
        } else {
            self.stop();
        }
    }

    /// Kept in its tab once its program has ended, to be read: a Bot's at it, and was since its user last typed.
    /// One that couldn't start is kept too, saying why.
    pub fn kept_to_read(&self) -> bool {
        if self.failed.get() && !self.closing.get() {
            return true;
        }
        self.bot.borrow().is_some()
            && !self.closing.get()
            && match (self.bot_at.get(), self.typed_at.get()) {
                (Some(bot), Some(typed)) => bot > typed,
                (Some(_), None) => true,
                _ => false,
            }
    }

    /// A Bot's at its tools here: it glows (held on while it waits).
    pub fn touched(self: &Rc<Self>, bot: Option<&BotInfo>) {
        if let Some(bot) = bot {
            *self.bot.borrow_mut() = Some(bot.clone());
            self.bot_at.set(Some(Instant::now()));
            self.glow_on(None);
        }
    }

    pub fn glow_on(self: &Rc<Self>, hold: Option<f64>) {
        let ticking = self.glow.borrow().level > 0.0 || self.glow.borrow().glowing();
        match hold {
            Some(hold) => self.glow.borrow_mut().on_for(hold),
            None => self.glow.borrow_mut().on(),
        }
        if !ticking {
            let weak = Rc::downgrade(self);
            self.glow_area.add_tick_callback(move |area, _| {
                let Some(term) = weak.upgrade() else { return glib::ControlFlow::Break };
                let more = term.glow.borrow_mut().tick();
                area.queue_draw();
                if more { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
    }

    fn draw_glow(&self, area: &gtk::DrawingArea, cr: &gtk::cairo::Context, w: i32, h: i32) {
        let level = self.glow.borrow().level;
        if level <= 0.0 || w <= 0 || h <= 0 {
            return;
        }
        let scale = area.scale_factor().max(1);
        let accent = adw::StyleManager::default().accent_color_rgba();
        let rgb = (accent.red() as f64, accent.green() as f64, accent.blue() as f64);
        let key = (w * scale, h * scale, u32::from_be_bytes([0, (rgb.0 * 255.0) as u8, (rgb.1 * 255.0) as u8, (rgb.2 * 255.0) as u8]));
        let mut frame = self.frame.borrow_mut();
        if frame.as_ref().is_none_or(|(k, _)| *k != key) {
            let tokens = self.glow.borrow().tokens;
            let rgba = glow_frame(&tokens, key.0 as usize, key.1 as usize, rgb, scale as f64);
            let Ok(mut surface) = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, key.0, key.1) else { return };
            let stride = surface.stride() as usize;
            if let Ok(mut data) = surface.data() {
                for y in 0..key.1 as usize {
                    for x in 0..key.0 as usize {
                        let s = &rgba[(y * key.0 as usize + x) * 4..][..4];
                        let px = u32::from(s[3]) << 24 | u32::from(s[0]) << 16 | u32::from(s[1]) << 8 | u32::from(s[2]);
                        data[y * stride + x * 4..][..4].copy_from_slice(&px.to_ne_bytes());
                    }
                }
            }
            *frame = Some((key, surface));
        }
        let Some((_, surface)) = &*frame else { return };
        cr.scale(1.0 / scale as f64, 1.0 / scale as f64);
        let _ = cr.set_source_surface(surface, 0.0, 0.0);
        let _ = cr.paint_with_alpha(level);
    }

    pub fn host_label(&self) -> String {
        self.host.clone()
    }

    pub fn running_title(&self) -> String {
        #[allow(deprecated)]
        let said = self.vte.window_title().map(|t| t.to_string()).filter(|t| !t.is_empty());
        said.or_else(|| self.named.clone()).unwrap_or_else(|| match (&self.hosted, self.argv.first()) {
            (Some(h), _) => h.name.clone(),
            (None, Some(program)) => {
                std::path::Path::new(program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            }
            (None, None) => String::new(),
        })
    }

    /// Its tab's title: its program's, "(ended)" after it once that's ended.
    pub fn label(&self) -> String {
        let title = self.running_title();
        if self.status.get().is_some() { format!("{title} ({})", say("multiplex.ended", &[])) } else { title }
    }
}

impl Screen for Term {
    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> String {
        self.running_title()
    }

    fn cwd(&self) -> String {
        #[allow(deprecated)]
        self.vte
            .current_directory_uri()
            .and_then(|uri| glib::filename_from_uri(&uri).ok())
            .map(|(path, _)| path.display().to_string())
            .unwrap_or_else(|| match &self.hosted {
                Some(h) => h.cwd.clone().unwrap_or_default(),
                None => self.cwd.display().to_string(),
            })
    }

    fn command(&self) -> Vec<String> {
        self.argv.clone()
    }

    fn size(&self) -> (i64, i64) {
        (self.vte.column_count(), self.vte.row_count())
    }

    fn status(&self) -> Option<i32> {
        self.status.get()
    }

    fn host(&self) -> Option<String> {
        self.hosted.as_ref().map(|h| h.name.clone())
    }

    fn rows(&self) -> (i64, i64, i64) {
        let adj = self.vte.vadjustment().expect("VTE scrolls");
        let (lower, end) = (adj.lower() as i64, adj.upper() as i64);
        (lower, lower.max(end - self.vte.row_count()), end)
    }

    fn lines(&self, start: i64, end: i64) -> Vec<String> {
        if end <= start {
            return Vec::new();
        }
        let (text, _) = self.vte.text_range_format(Format::Text, start, 0, end - 1, self.vte.column_count());
        let text = text.map(|t| t.to_string()).unwrap_or_default();
        text.split('\n').map(|l| l.trim_end().to_string()).take((end - start) as usize).collect()
    }

    fn cursor(&self) -> (i64, i64) {
        self.vte.cursor_position()
    }

    fn changed(&self) -> Instant {
        self.changed.get()
    }

    fn ready(&self) -> Option<Instant> {
        self.ready_at.get()
    }
}
