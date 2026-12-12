//! This process's terminals as a Bot's terminal tools reach them (multiplexterm.Terminals, GTK's terminal::bots): its
//! socket (client_core::terminal::link), each request answered from the terminals here (every pane's, Multiplex's
//! window's or Baude's ☰ → Terminal's), a wait's once it has its answer. app: whose they are ("multiplex", "baude");
//! an opener: a new terminal in a window for open (Multiplex's window has one; Baude's view doesn't, so a Bot's open
//! there is refused).

use std::{path::PathBuf, rc::Rc, time::Duration};

use client_core::terminal::link::{self, Call, CloseReply, InfoReply, ListReply, Op, Pending, ReadReply, Screen};
use gpui::{App, AppContext, Context, Entity, Global};

use crate::term::Terminal;

/// A new terminal in a window (argv, cwd, title, show): Multiplex's.
pub type Opener = Rc<dyn Fn(Option<Vec<String>>, Option<PathBuf>, Option<String>, bool, &mut App) -> Entity<Terminal>>;

pub struct Bots {
    app: &'static str,
    opener: Option<Opener>,
    terms: Vec<Entity<Terminal>>,
    pending: Vec<(Pending, Entity<Terminal>, Call)>,
    checking: bool,
    server: Option<link::Server>,
}

struct BotsGlobal(Entity<Bots>);

impl Global for BotsGlobal {}

/// This process's (Baude's, till its app says otherwise).
pub fn bots(cx: &mut App) -> Entity<Bots> {
    if let Some(g) = cx.try_global::<BotsGlobal>() {
        return g.0.clone();
    }
    let made = cx.new(|_| Bots { app: "baude", opener: None, terms: Vec::new(), pending: Vec::new(), checking: false, server: None });
    cx.set_global(BotsGlobal(made.clone()));
    made
}

impl Bots {
    /// Whose they are, and how a Bot's open makes one (none: refused).
    pub fn set_app(&mut self, app: &'static str, opener: Option<Opener>) {
        self.app = app;
        self.opener = opener;
    }

    /// A terminal Bots can reach; the socket listened on with the first.
    pub fn add(&mut self, term: Entity<Terminal>, cx: &mut Context<Self>) {
        if !self.terms.contains(&term) {
            self.terms.push(term);
        }
        self.listen(cx);
    }

    pub fn remove(&mut self, term: &Entity<Terminal>) {
        self.terms.retain(|t| t != term);
    }

    /// The socket gone (the app's going).
    pub fn close(&mut self) {
        self.server.take();
    }

    /// The socket listened on now (once), terminals or not (Multiplex's, from its start).
    #[cfg(unix)]
    pub fn listen(&mut self, cx: &mut Context<Self>) {
        if self.server.is_some() {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        match link::Server::listen(tx) {
            Ok(server) => self.server = Some(server),
            Err(error) => {
                eprintln!("{}: Bots can't reach its terminals: {error}", self.app);
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            while let Some(call) = rx.recv().await {
                if this.update(cx, |this, cx| this.take(call, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    #[cfg(not(unix))]
    pub fn listen(&mut self, _: &mut Context<Self>) {}

    fn find(&self, id: &str, cx: &App) -> Result<Entity<Terminal>, String> {
        self.terms
            .iter()
            .find(|t| t.read(cx).id == id)
            .cloned()
            .ok_or_else(|| format!("no terminal {id} (list_terminals: the ones there are)"))
    }

    /// A Bot's request, answered from the terminals here.
    fn take(&mut self, call: Call, cx: &mut Context<Self>) {
        let request = match call.request.clone() {
            Ok(request) => request,
            Err(why) => return call.fail(why),
        };
        let bot = request.bot.clone();
        let found = |this: &Self, id: &str, cx: &mut Context<Self>| {
            let term = this.find(id, cx)?;
            term.update(cx, |t, cx| t.touched(bot.as_ref(), cx));
            Ok::<_, String>(term)
        };
        match request.op {
            Op::Info => call.answer(&InfoReply {
                pid: std::process::id(),
                app: self.app.into(),
                opens: self.opener.is_some(),
            }),
            Op::List { query } => {
                let terms: Vec<Entity<Terminal>> = self.terms.clone();
                let out = terms
                    .iter()
                    .filter_map(|t| link::listed(t.read(cx) as &dyn Screen, self.app, &query))
                    .collect();
                call.answer(&ListReply { terminals: out });
            }
            Op::Open { argv, cwd, title, show } => {
                // (Multiplex's window makes one; Baude's view doesn't take a Bot's: refused, as GTK's)
                let Some(opener) = self.opener.clone() else {
                    return call.fail("terminals are opened in Multiplex's window");
                };
                let term = opener(argv, cwd, title, show, cx);
                if !self.terms.contains(&term) {
                    self.terms.push(term.clone());
                }
                term.update(cx, |t, cx| {
                    t.touched(bot.as_ref(), cx);
                    t.output_from = Some(0);
                });
                self.wait(Pending::settle(true, true, self.app), term, call, cx);
            }
            Op::Read { terminal, above } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let t = term.read(cx);
                    call.answer(&ReadReply {
                        info: link::info(t, self.app),
                        screen: link::screen(t, above),
                    });
                }
                Err(why) => call.fail(why),
            },
            Op::Type { terminal, text, enter } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let typed = term.update(cx, |t, _| {
                        let row = (enter || text.ends_with(['\n', '\r'])).then(|| link::answer_row(t, &text)).flatten();
                        t.output_from = row;
                        t.type_bytes(&link::typed_bytes(&text, enter))
                    });
                    match typed {
                        Ok(()) => self.wait(Pending::settle(false, false, self.app), term, call, cx),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Key { terminal, bytes } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let typed = term.update(cx, |t, _| {
                        t.output_from = None;
                        t.type_bytes(bytes.as_bytes())
                    });
                    match typed {
                        Ok(()) => self.wait(Pending::settle(false, false, self.app), term, call, cx),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Wait { terminal, pattern, quiet, timeout } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let t = term.read(cx);
                    let pending = Pending::wait(t, pattern.as_deref(), quiet, timeout, t.output_from);
                    self.wait(pending, term, call, cx);
                }
                Err(why) => call.fail(why),
            },
            Op::Close { terminal } => match found(self, &terminal, cx) {
                Ok(term) => {
                    let id = term.read(cx).id.clone();
                    call.answer(&CloseReply { closed: id });
                    term.update(cx, |t, cx| t.close(cx));
                }
                Err(why) => call.fail(why),
            },
        }
    }

    fn wait(&mut self, pending: Pending, term: Entity<Terminal>, call: Call, cx: &mut Context<Self>) {
        self.pending.push((pending, term, call));
        if self.checking {
            return;
        }
        self.checking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let more = this
                    .update(cx, |this, cx| {
                        let all = std::mem::take(&mut this.pending);
                        for (pending, term, call) in all {
                            match pending.check(term.read(cx) as &dyn Screen) {
                                Some(reply) => call.answer(&reply),
                                None => {
                                    term.update(cx, |t, cx| {
                                        if t.bot.is_some() {
                                            t.glow_on(None, cx);
                                        }
                                    });
                                    this.pending.push((pending, term, call));
                                }
                            }
                        }
                        let more = !this.pending.is_empty();
                        this.checking = more;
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
