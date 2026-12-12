//! This process's terminals as a Bot's terminal tools reach them (multiplexterm.Terminals): its socket
//! (client_core::terminal::link), each request answered from the terminals here, a wait's once it has its answer.
//! app: whose they are ("multiplex", "baude"); an opener: a new terminal in a window for open (Multiplex's window has
//! one; Baude's view doesn't, so a Bot's open there is refused).

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use client_core::terminal::link::{self, Call, CloseReply, InfoReply, ListReply, Op, Pending, ReadReply, Screen};
use gtk4::glib;

use super::Term;

/// A new terminal in a window (argv, cwd, title, show): Multiplex's.
pub type Opener = Rc<dyn Fn(Option<Vec<String>>, Option<PathBuf>, Option<String>, bool) -> Rc<Term>>;

pub struct Terminals {
    app: Cell<&'static str>,
    opener: RefCell<Option<Opener>>,
    terms: RefCell<Vec<Rc<Term>>>,
    pending: RefCell<Vec<(Pending, Rc<Term>, Call)>>,
    checking: Cell<bool>,
    server: RefCell<Option<link::Server>>,
}

thread_local! {
    static TERMINALS: Rc<Terminals> = Rc::new(Terminals {
        app: Cell::new("baude"),
        opener: RefCell::new(None),
        terms: RefCell::new(Vec::new()),
        pending: RefCell::new(Vec::new()),
        checking: Cell::new(false),
        server: RefCell::new(None),
    });
}

/// This process's.
pub fn terminals() -> Rc<Terminals> {
    TERMINALS.with(Rc::clone)
}

impl Terminals {
    /// Whose they are, and how a Bot's open makes one (none: refused).
    pub fn set_app(&self, app: &'static str, opener: Option<Opener>) {
        self.app.set(app);
        *self.opener.borrow_mut() = opener;
    }

    pub fn add(self: &Rc<Self>, term: &Rc<Term>) {
        self.terms.borrow_mut().push(Rc::clone(term));
        self.listen();
    }

    pub fn remove(&self, term: &Term) {
        self.terms.borrow_mut().retain(|t| t.id != term.id);
    }

    /// Every terminal here (their programs ended), and the socket gone.
    pub fn close(&self) {
        for term in self.terms.borrow().iter() {
            term.stop();
        }
        self.server.borrow_mut().take();
    }

    /// The socket listened on (once), its requests answered on this thread.
    #[cfg(unix)]
    pub fn listen(self: &Rc<Self>) {
        if self.server.borrow().is_some() {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        match link::Server::listen(tx) {
            Ok(server) => *self.server.borrow_mut() = Some(server),
            Err(error) => {
                eprintln!("{}: Bots can't reach its terminals: {error}", self.app.get());
                return;
            }
        }
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(call) = rx.recv().await {
                let Some(me) = me.upgrade() else { break };
                me.take(call);
            }
        });
    }

    #[cfg(not(unix))]
    pub fn listen(self: &Rc<Self>) {}

    fn find(&self, id: &str) -> Result<Rc<Term>, String> {
        self.terms
            .borrow()
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .ok_or_else(|| format!("no terminal {id} (list_terminals: the ones there are)"))
    }

    /// A Bot's request, answered from the terminals here.
    fn take(self: &Rc<Self>, call: Call) {
        let request = match call.request.clone() {
            Ok(request) => request,
            Err(why) => return call.fail(why),
        };
        let app = self.app.get();
        let bot = request.bot.as_ref();
        let found = |terminal: &str| self.find(terminal).inspect(|term| term.touched(bot));
        match request.op {
            Op::Info => call.answer(&InfoReply {
                pid: std::process::id(),
                app: app.into(),
                opens: self.opener.borrow().is_some(),
            }),
            Op::List { query } => {
                let terms = self.terms.borrow();
                let out = terms.iter().filter_map(|t| link::listed(t.as_ref(), app, &query)).collect();
                call.answer(&ListReply { terminals: out });
            }
            Op::Open { argv, cwd, title, show } => {
                let Some(opener) = self.opener.borrow().clone() else {
                    return call.fail("terminals are opened in Multiplex's window");
                };
                let term = opener(argv, cwd, title, show);
                term.touched(bot);
                term.output_from.set(Some(0));
                self.wait(Pending::settle(true, true, app), term, call);
            }
            Op::Read { terminal, above } => match found(&terminal) {
                Ok(term) => call.answer(&ReadReply {
                    info: link::info(term.as_ref(), app),
                    screen: link::screen(term.as_ref(), above),
                }),
                Err(why) => call.fail(why),
            },
            Op::Type { terminal, text, enter } => match found(&terminal) {
                Ok(term) => {
                    let row = (enter || text.ends_with(['\n', '\r'])).then(|| link::answer_row(term.as_ref(), &text)).flatten();
                    term.output_from.set(row);
                    match term.type_bytes(&link::typed_bytes(&text, enter)) {
                        Ok(()) => self.wait(Pending::settle(false, false, app), term, call),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Key { terminal, bytes } => match found(&terminal) {
                Ok(term) => {
                    term.output_from.set(None);
                    match term.type_bytes(bytes.as_bytes()) {
                        Ok(()) => self.wait(Pending::settle(false, false, app), term, call),
                        Err(why) => call.fail(why),
                    }
                }
                Err(why) => call.fail(why),
            },
            Op::Wait { terminal, pattern, quiet, timeout } => match found(&terminal) {
                Ok(term) => {
                    let pending = Pending::wait(term.as_ref(), pattern.as_deref(), quiet, timeout, term.output_from.get());
                    self.wait(pending, term, call);
                }
                Err(why) => call.fail(why),
            },
            Op::Close { terminal } => match found(&terminal) {
                Ok(term) => {
                    call.answer(&CloseReply { closed: term.id.clone() });
                    term.close();
                }
                Err(why) => call.fail(why),
            },
        }
    }

    /// call answered once pending has its answer from term, checked every 50 ms (the terminal glowing meanwhile).
    fn wait(self: &Rc<Self>, pending: Pending, term: Rc<Term>, call: Call) {
        self.pending.borrow_mut().push((pending, term, call));
        if self.checking.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(me) = me.upgrade() else { return glib::ControlFlow::Break };
            let all = std::mem::take(&mut *me.pending.borrow_mut());
            let mut still = Vec::new();
            for (pending, term, call) in all {
                match pending.check(term.as_ref() as &dyn Screen) {
                    Some(reply) => call.answer(&reply),
                    None => {
                        if term.bot.borrow().is_some() {
                            term.glow_on(None);
                        }
                        still.push((pending, term, call));
                    }
                }
            }
            me.pending.borrow_mut().extend(still);
            if me.pending.borrow().is_empty() {
                me.checking.set(false);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
}
