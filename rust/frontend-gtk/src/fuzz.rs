//! A deterministic scroll fuzzer (--fuzz SEED:STEPS): the window driven as a person would drive it, a seeded
//! pseudo-random step at a time (the chats' list and the conversation scrolled by jumps and by wheel-like runs, the
//! model menu opened and closed, another chat opened), each step followed by two shots for a driver outside
//! (tests/scroll_fuzz.py) to compare: one of the window as it was drawn bit by bit ("a"), one after the whole
//! window's drawn again ("b"). Where they differ, something was left drawn that shouldn't be (the leftover
//! rectangles under Christmas). The theme's scene is held still meanwhile (scene::FROZEN).

use std::{cell::RefCell, rc::Rc, sync::atomic::Ordering, time::Duration};

use gtk::glib;
use gtk4 as gtk;
use libadwaita::prelude::*;

use crate::app::Shell;

/// xorshift64*: the same steps for the same seed, everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    /// The chats' list jumped to a place (a fraction of how far it scrolls).
    ListJump(f64),
    /// The chats' list scrolled px a frame for frames frames, as a wheel or trackpad does.
    ListWheel { px: f64, frames: u32 },
    ChatJump(f64),
    ChatWheel { px: f64, frames: u32 },
    /// The model menu opened, then closed a moment later.
    ModelMenu,
    /// Another chat opened: the nth row of the list.
    OpenChat(u64),
}

fn pick(rng: &mut Rng) -> Step {
    let wheel = |rng: &mut Rng| (((rng.unit() * 2.0 - 1.0) * 40.0).round(), 4 + rng.below(40) as u32);
    match rng.below(10) {
        0 | 1 => Step::ListJump(rng.unit()),
        2..=4 => {
            let (px, frames) = wheel(rng);
            Step::ListWheel { px, frames }
        }
        5 => Step::ChatJump(rng.unit()),
        6 | 7 => {
            let (px, frames) = wheel(rng);
            Step::ChatWheel { px, frames }
        }
        8 => Step::ModelMenu,
        _ => Step::OpenChat(rng.below(30)),
    }
}

enum Phase {
    /// Doing the step; frames left of a wheel run.
    Doing(u32),
    /// Waiting for it to settle, then shot "a".
    Settling(u32),
    /// The whole window drawn again, then shot "b".
    Redrawn(u32),
}

struct State {
    rng: Rng,
    n: u32,
    steps: u32,
    step: Step,
    phase: Phase,
}

/// Run after the window's up and has settled (the shell's own wait): steps, then the app quits.
pub fn run(shell: &Rc<Shell>, seed: u64, steps: u32) {
    crate::scene::FROZEN.store(true, Ordering::Relaxed);
    let mut rng = Rng(seed.max(1));
    let step = pick(&mut rng);
    let state = Rc::new(RefCell::new(State { rng, n: 0, steps, step, phase: Phase::Doing(0) }));
    eprintln!("baude-fuzz start seed={seed} steps={steps}");
    let weak = Rc::downgrade(shell);
    // (a frame's worth at a time: a wheel run moves once a frame)
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
        let mut s = state.borrow_mut();
        // (ticks of 16 ms: settle 800 ms, then each shot given 500 ms to be taken)
        const SETTLE: u32 = 50;
        const SHOT: u32 = 31;
        match s.phase {
            Phase::Doing(done) => {
                let more = act(&shell, s.step, done);
                s.phase = if more { Phase::Doing(done + 1) } else { Phase::Settling(0) };
            }
            Phase::Settling(t) if t < SETTLE => s.phase = Phase::Settling(t + 1),
            Phase::Settling(_) => {
                eprintln!("baude-fuzz {} a {:?}", s.n, s.step);
                s.phase = Phase::Redrawn(0);
            }
            Phase::Redrawn(0) => {
                // (after shot "a" has had its time: the whole window drawn again)
                shell.window.queue_draw();
                redraw_all(shell.window.upcast_ref());
                s.phase = Phase::Redrawn(1);
            }
            Phase::Redrawn(t) if t < SHOT * 2 => {
                if t == SHOT {
                    eprintln!("baude-fuzz {} b", s.n);
                }
                s.phase = Phase::Redrawn(t + 1);
            }
            Phase::Redrawn(_) => {
                s.n += 1;
                if s.n >= s.steps {
                    eprintln!("baude-fuzz done");
                    crate::scene::FROZEN.store(false, Ordering::Relaxed);
                    shell.window.close();
                    return glib::ControlFlow::Break;
                }
                let next = pick(&mut s.rng);
                s.step = next;
                s.phase = Phase::Doing(0);
            }
        }
        glib::ControlFlow::Continue
    });
}

/// Every widget's drawing thrown away and done again.
fn redraw_all(widget: &gtk::Widget) {
    widget.queue_draw();
    let mut child = widget.first_child();
    while let Some(c) = child {
        redraw_all(&c);
        child = c.next_sibling();
    }
}

/// One frame of a step; true while it has more frames to go.
fn act(shell: &Rc<Shell>, step: Step, done: u32) -> bool {
    let jump = |adj: gtk::Adjustment, at: f64| adj.set_value(adj.lower() + (adj.upper() - adj.page_size() - adj.lower()) * at);
    let wheel = |adj: gtk::Adjustment, px: f64| adj.set_value((adj.value() + px).clamp(adj.lower(), adj.upper() - adj.page_size()));
    match step {
        Step::ListJump(at) => jump(shell.sidebar.scroller.vadjustment(), at),
        Step::ChatJump(at) => jump(shell.chat().scroller.vadjustment(), at),
        Step::ListWheel { px, frames } => {
            wheel(shell.sidebar.scroller.vadjustment(), px);
            return done + 1 < frames;
        }
        Step::ChatWheel { px, frames } => {
            wheel(shell.chat().scroller.vadjustment(), px);
            return done + 1 < frames;
        }
        Step::ModelMenu => {
            // (open for half a second, then closed)
            if done == 0 {
                shell.fuzz_model_menu(true);
            }
            if done == 30 {
                shell.fuzz_model_menu(false);
                return false;
            }
            return true;
        }
        Step::OpenChat(n) => shell.sidebar.activate_nth(n),
    }
    false
}
