//! A window's main area in panes: chats, terminals, browsers and subagents in rows and columns of any depth, and what a split, a
//! close, a swap, a snap, a dragged gap and Meta's set_layout each make of them. Which panes there are and where they
//! go is here; every head opens and draws them.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::wells::WellId;

/// The least a pane is made, where there's room for every pane to have it.
const LEAST: [i32; 2] = [240, 135];

/// A pane: what it shows and its number. A chat's is its well's, 0 the window's own, which always stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneId {
    Chat(WellId),
    Browser(u32),
    Terminal(u32),
    /// A subagent's transcript.
    Subagent(u32),
}

impl PaneId {
    pub const MAIN: PaneId = PaneId::Chat(0);

    pub fn kind(self) -> Kind {
        match self {
            PaneId::Chat(_) => Kind::Chat,
            PaneId::Browser(_) => Kind::Browser,
            PaneId::Terminal(_) => Kind::Terminal,
            PaneId::Subagent(_) => Kind::Subagent,
        }
    }
}

impl fmt::Display for PaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PaneId::Chat(0) => write!(f, "chat"),
            PaneId::Chat(n) => write!(f, "chat-{n}"),
            PaneId::Browser(n) => write!(f, "browser-{n}"),
            PaneId::Terminal(n) => write!(f, "terminal-{n}"),
            PaneId::Subagent(n) => write!(f, "subagent-{n}"),
        }
    }
}

impl FromStr for PaneId {
    type Err = String;
    /// As it's said; a browser or terminal with no number is the first.
    fn from_str(text: &str) -> Result<Self, String> {
        let bad = || format!("No pane {text:?}: they're named chat, chat-1, terminal-1, browser-1… (layout lists them)");
        let (kind, n) = match text.split_once('-') {
            Some((kind, n)) => (kind, n.parse().map_err(|_| bad())?),
            None if text == "chat" => return Ok(PaneId::MAIN),
            None => (text, 1),
        };
        match kind {
            "chat" => Ok(PaneId::Chat(n)),
            "browser" => Ok(PaneId::Browser(n)),
            "terminal" => Ok(PaneId::Terminal(n)),
            "subagent" => Ok(PaneId::Subagent(n)),
            _ => Err(bad()),
        }
    }
}

/// What a pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chat,
    Terminal,
    Browser,
    Subagent,
}

/// left, right, above or below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    pub fn parse(side: &str) -> Option<Self> {
        match side {
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            "above" | "top" => Some(Side::Above),
            "below" | "bottom" => Some(Side::Below),
            _ => None,
        }
    }

    fn axis(self) -> Axis {
        if matches!(self, Side::Left | Side::Right) { Axis::Row } else { Axis::Column }
    }

    fn before(self) -> bool {
        matches!(self, Side::Left | Side::Above)
    }
}

/// Side by side, or one over another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

/// How the panes are laid out.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Pane(PaneId),
    /// Two or more, each with its share of the room.
    Split(Axis, Vec<(Node, f64)>),
    /// Two by two (top left, top right, bottom left, bottom right): each half of a gap drags on its own (Cuts).
    Grid([PaneId; 4], Cuts),
}

/// A gap between panes that drags: the splits to go through to its own, then which of its gaps.
#[derive(Clone, Debug, PartialEq)]
pub struct Grip {
    pub path: Vec<usize>,
    pub at: usize,
    /// x, y, width, height.
    pub rect: [i32; 4],
    /// Between panes side by side (dragged left and right).
    pub axis: Axis,
    /// The room its split has along its axis, its gaps left out: what a drag's a share of.
    room: i32,
}

impl Grip {
    pub fn same(&self, other: &Grip) -> bool {
        self.path == other.path && self.at == other.at
    }
}

/// n px shared out by shares, each at least least where there's room for that.
fn shared(n: i32, shares: &[f64], least: i32) -> Vec<i32> {
    let n = n.max(0);
    let least = least.min(n / shares.len().max(1) as i32) as f64;
    let mut fixed = vec![false; shares.len()];
    let sizes = loop {
        let room = n as f64 - fixed.iter().filter(|f| **f).count() as f64 * least;
        let total: f64 = shares.iter().zip(&fixed).filter(|(_, f)| !**f).map(|(s, _)| s).sum();
        let sizes: Vec<f64> = shares.iter().zip(&fixed).map(|(s, f)| if *f { least } else { room * s / total }).collect();
        let small: Vec<usize> = (0..sizes.len()).filter(|&i| !fixed[i] && sizes[i] < least).collect();
        if small.is_empty() {
            break sizes;
        }
        small.into_iter().for_each(|i| fixed[i] = true);
    };
    // (whole px, their ends rounded so they add up to n)
    let (mut end, mut out) = (0., Vec::with_capacity(sizes.len()));
    let mut at = 0;
    for size in sizes {
        end += size;
        let next = (end + 1e-6).round() as i32;
        out.push(next - at);
        at = next;
    }
    out
}

impl Node {
    /// Four panes, two by two.
    pub fn quad(panes: [PaneId; 4]) -> Self {
        Node::Grid(panes, Cuts([0.5; 4]))
    }

    /// Every pane, left to right and top to bottom.
    pub fn panes(&self) -> Vec<PaneId> {
        match self {
            Node::Pane(p) => vec![*p],
            Node::Split(_, all) => all.iter().flat_map(|(n, _)| n.panes()).collect(),
            Node::Grid(cells, _) => cells.to_vec(),
        }
    }

    pub fn has(&self, pane: PaneId) -> bool {
        self.panes().contains(&pane)
    }

    /// Each pane's place (x, y, width, height) in w by h, gap px between them, and the gaps that drag.
    pub fn layout(&self, w: i32, h: i32, gap: i32) -> (Vec<(PaneId, [i32; 4])>, Vec<Grip>) {
        let (mut panes, mut grips) = (Vec::new(), Vec::new());
        self.place([0, 0, w, h], gap, &mut Vec::new(), &mut panes, &mut grips);
        (panes, grips)
    }

    fn place(&self, [x, y, w, h]: [i32; 4], g: i32, path: &mut Vec<usize>, panes: &mut Vec<(PaneId, [i32; 4])>, grips: &mut Vec<Grip>) {
        match self {
            Node::Pane(p) => panes.push((*p, [x, y, w.max(1), h.max(1)])),
            Node::Grid(cells, cuts) => {
                let put = |i| {
                    let [cx, cy, cw, ch] = cuts.rect(i, w, h, g);
                    [x + cx, y + cy, cw, ch]
                };
                panes.extend(cells.iter().enumerate().map(|(i, p)| (*p, put(i))));
                grips.extend((0..4).map(|i| {
                    let (axis, room) = if i < 2 { (Axis::Row, w - g) } else { (Axis::Column, h - g) };
                    Grip { path: path.clone(), at: i, rect: put(i + 4), axis, room }
                }));
            }
            Node::Split(axis, all) => {
                let along = if *axis == Axis::Row { w } else { h };
                let room = along - g * (all.len() as i32 - 1);
                let shares: Vec<f64> = all.iter().map(|(_, s)| *s).collect();
                let mut at = 0;
                for (i, ((node, _), size)) in all.iter().zip(shared(room, &shares, LEAST[*axis as usize])).enumerate() {
                    let part = |from: i32, size: i32| match axis {
                        Axis::Row => [x + from, y, size, h],
                        Axis::Column => [x, y + from, w, size],
                    };
                    if i > 0 {
                        grips.push(Grip { path: path.clone(), at: i - 1, rect: part(at - g, g), axis: *axis, room });
                    }
                    path.push(i);
                    node.place(part(at, size), g, path, panes, grips);
                    path.pop();
                    at += size + g;
                }
            }
        }
    }

    fn at(&mut self, path: &[usize]) -> Option<&mut Node> {
        match (path, self) {
            ([], node) => Some(node),
            ([i, rest @ ..], Node::Split(_, all)) => all.get_mut(*i)?.0.at(rest),
            _ => None,
        }
    }

    /// A gap dragged by px from where it was (self: the layout as the drag began): only the panes either side of it
    /// change. narrow (Shift, in a grid): the half held alone, the other gap joined back in one line.
    pub fn dragged(&self, grip: &Grip, px: f64, narrow: bool) -> Node {
        let mut out = self.clone();
        match out.at(&grip.path) {
            Some(Node::Grid(_, cuts)) => *cuts = cuts.moved(grip.at, px, grip.room, narrow),
            Some(Node::Split(axis, all)) if grip.at + 1 < all.len() && grip.room > 0 => {
                // (from the sizes they're drawn at: one held at its least isn't its share)
                let shares: Vec<f64> = all.iter().map(|(_, s)| *s).collect();
                for ((_, s), size) in all.iter_mut().zip(shared(grip.room, &shares, LEAST[*axis as usize])) {
                    *s = f64::from(size.max(1));
                }
                let total: f64 = all.iter().map(|(_, s)| s).sum();
                let pair = all[grip.at].1 + all[grip.at + 1].1;
                let least = (LEAST[*axis as usize] as f64 / grip.room as f64 * total).min(pair / 2.);
                let first = (all[grip.at].1 + px / grip.room as f64 * total).clamp(least, pair - least);
                (all[grip.at].1, all[grip.at + 1].1) = (first, pair - first);
            }
            _ => {}
        }
        out
    }

    /// Whether a drag of a grid's half gap takes the other half with it.
    pub fn joined(&mut self, grip: &Grip) -> bool {
        matches!(self.at(&grip.path), Some(Node::Grid(_, cuts)) if cuts.linked(grip.at))
    }

    /// new put beside of, on side: in its row or column if it's in one that way, else in half of its room.
    pub fn beside(self, of: PaneId, new: PaneId, side: Side) -> Node {
        fn put(node: Node, of: PaneId, new: PaneId, side: Side) -> Node {
            match node {
                Node::Pane(p) if p == of => {
                    let (a, b) = if side.before() { (new, of) } else { (of, new) };
                    Node::Split(side.axis(), vec![(Node::Pane(a), 1.), (Node::Pane(b), 1.)])
                }
                Node::Pane(_) => node,
                Node::Split(axis, mut all) => {
                    let here = all.iter().position(|(n, _)| *n == Node::Pane(of));
                    match here.filter(|_| axis == side.axis()) {
                        // (an equal share of the row, the others' kept to each other)
                        Some(i) => {
                            let share = all.iter().map(|(_, s)| s).sum::<f64>() / all.len() as f64;
                            all.insert(if side.before() { i } else { i + 1 }, (Node::Pane(new), share));
                            Node::Split(axis, all)
                        }
                        None => Node::Split(axis, all.into_iter().map(|(n, s)| (put(n, of, new, side), s)).collect()),
                    }
                }
                Node::Grid(cells, cuts) if cells.contains(&of) => put(unfolded(cells, cuts), of, new, side),
                Node::Grid(..) => node,
            }
        }
        put(self, of, new, side).tidy()
    }

    /// Without pane: those beside it take its room. None: it was the only one.
    pub fn without(self, pane: PaneId) -> Option<Node> {
        fn drop(node: Node, pane: PaneId) -> Option<Node> {
            match node {
                Node::Pane(p) => (p != pane).then_some(node),
                Node::Split(axis, all) => {
                    let all: Vec<_> = all.into_iter().filter_map(|(n, s)| Some((drop(n, pane)?, s))).collect();
                    (!all.is_empty()).then_some(Node::Split(axis, all))
                }
                Node::Grid(cells, cuts) if cells.contains(&pane) => drop(unfolded(cells, cuts), pane),
                Node::Grid(..) => Some(node),
            }
        }
        drop(self, pane).map(Node::tidy)
    }

    /// Panes a and b trade places.
    pub fn swap(&mut self, a: PaneId, b: PaneId) {
        let trade = |p: &mut PaneId| {
            if *p == a {
                *p = b
            } else if *p == b {
                *p = a
            }
        };
        match self {
            Node::Pane(p) => trade(p),
            Node::Split(_, all) => all.iter_mut().for_each(|(n, _)| n.swap(a, b)),
            Node::Grid(cells, _) => cells.iter_mut().for_each(trade),
        }
    }

    /// pane moved to side of another (a snap).
    pub fn moved(self, pane: PaneId, of: PaneId, side: Side) -> Node {
        if pane == of || !self.has(pane) || !self.has(of) {
            return self;
        }
        match self.clone().without(pane) {
            Some(rest) => rest.beside(of, pane, side),
            None => self,
        }
    }

    /// A row in a row one row; a split of one what's in it; two by two a grid; shares adding up to 1.
    fn tidy(self) -> Node {
        let Node::Split(axis, all) = self else { return self };
        let mut flat: Vec<(Node, f64)> = Vec::new();
        for (node, share) in all {
            match node.tidy() {
                Node::Split(inner, parts) if inner == axis => flat.extend(parts.into_iter().map(|(n, s)| (n, s * share))),
                node => flat.push((node, share)),
            }
        }
        let total: f64 = flat.iter().map(|(_, s)| s).sum();
        flat.iter_mut().for_each(|(_, s)| *s /= total);
        if flat.len() == 1 {
            return flat.remove(0).0;
        }
        let pair = |node: &Node| match node {
            Node::Split(_, parts) => match &parts[..] {
                [(Node::Pane(a), s), (Node::Pane(b), _)] => Some((*a, *b, *s)),
                _ => None,
            },
            _ => None,
        };
        if let [(first, share), (second, _)] = &flat[..]
            && let (Some((a, b, s)), Some((c, d, t))) = (pair(first), pair(second))
        {
            return match axis {
                Axis::Row => Node::Grid([a, c, b, d], Cuts([*share, *share, s, t])),
                Axis::Column => Node::Grid([a, b, c, d], Cuts([s, t, *share, *share])),
            };
        }
        Node::Split(axis, flat)
    }

    /// The layout as Meta and a restart read it: each pane as said says it.
    pub fn spec(&self, said: &impl Fn(PaneId) -> PaneSpec) -> LayoutSpec {
        match self {
            Node::Pane(p) => LayoutSpec::Pane(said(*p)),
            Node::Split(axis, all) => {
                let sizes = Some(all.iter().map(|(_, s)| (s * 1000.).round().max(1.)).collect());
                LayoutSpec::Split(*axis, all.iter().map(|(n, _)| n.spec(said)).collect(), sizes)
            }
            Node::Grid(cells, cuts) => unfolded(*cells, *cuts).spec(said),
        }
    }
}

/// A grid as the rows and columns it is: the gap in one line outermost.
fn unfolded([a, b, c, d]: [PaneId; 4], Cuts([top, bottom, left, right]): Cuts) -> Node {
    let two = |axis, a, b, s: f64| Node::Split(axis, vec![(Node::Pane(a), s), (Node::Pane(b), 1. - s)]);
    if left == right {
        Node::Split(Axis::Column, vec![(two(Axis::Row, a, b, top), left), (two(Axis::Row, c, d, bottom), 1. - left)])
    } else {
        Node::Split(Axis::Row, vec![(two(Axis::Column, a, c, left), top), (two(Axis::Column, b, d, right), 1. - top)])
    }
}

// ---- a layout as Meta gives it and a restart keeps it

/// A layout said: {"row": [node, …], "sizes": [weight, …]}, {"column": […]}, or a pane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Said", into = "Said")]
pub enum LayoutSpec {
    Split(Axis, Vec<LayoutSpec>, Option<Vec<f64>>),
    Pane(PaneSpec),
}

/// A pane said: one open (pane: its id), or what a new one shows (kind, its host or chat). Both: opened again by the
/// second if it's been closed since.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaneSpec {
    pub pane: Option<PaneId>,
    pub kind: Option<Kind>,
    /// A terminal's, browser's or subagent's host, by name (none: this machine).
    pub host: Option<String>,
    /// A chat's id (a subagent's: the chat it's in).
    pub chat: Option<String>,
    /// A subagent's id: its Agent call's.
    pub subagent: Option<String>,
    /// To read only.
    pub title: Option<String>,
    /// The one with the keys (a restart's).
    pub focused: bool,
}

/// A layout's node as it's written.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Said {
    #[serde(skip_serializing_if = "Option::is_none")]
    row: Option<Vec<LayoutSpec>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column: Option<Vec<LayoutSpec>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sizes: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<Kind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subagent: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    focused: bool,
}

impl TryFrom<Said> for LayoutSpec {
    type Error = String;
    fn try_from(said: Said) -> Result<Self, String> {
        let named = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let (axis, all) = match (said.row, said.column) {
            (Some(_), Some(_)) => return Err("A layout's node is a row or a column, not both.".into()),
            (Some(all), None) => (Axis::Row, all),
            (None, Some(all)) => (Axis::Column, all),
            (None, None) => {
                let pane = named(said.pane).map(|p| p.parse()).transpose()?;
                if pane.is_none() && said.kind.is_none() {
                    return Err(r#"A layout's node is {"row": […]}, {"column": […]}, {"pane": id} or {"kind": chat, terminal, browser or subagent}."#.into());
                }
                return Ok(LayoutSpec::Pane(PaneSpec {
                    pane,
                    kind: said.kind,
                    host: named(said.host),
                    chat: named(said.chat),
                    subagent: named(said.subagent),
                    title: said.title,
                    focused: said.focused,
                }));
            }
        };
        if all.is_empty() {
            return Err("A row or a column needs one pane or more.".into());
        }
        if said.sizes.as_ref().is_some_and(|s| s.len() != all.len() || s.iter().any(|n| !n.is_finite() || *n <= 0.)) {
            return Err(format!("sizes: one positive number for each of the {} panes in the row or column.", all.len()));
        }
        Ok(LayoutSpec::Split(axis, all, said.sizes))
    }
}

impl From<LayoutSpec> for Said {
    fn from(spec: LayoutSpec) -> Self {
        match spec {
            LayoutSpec::Split(Axis::Row, all, sizes) => Said { row: Some(all), sizes, ..Default::default() },
            LayoutSpec::Split(Axis::Column, all, sizes) => Said { column: Some(all), sizes, ..Default::default() },
            LayoutSpec::Pane(p) => Said {
                pane: p.pane.map(|p| p.to_string()),
                kind: p.kind,
                title: p.title,
                host: p.host,
                chat: p.chat,
                subagent: p.subagent,
                focused: p.focused,
                ..Default::default()
            },
        }
    }
}

/// The most panes a window's split into.
pub const MOST: usize = 12;

impl LayoutSpec {
    /// Every pane in it.
    pub fn panes(&self) -> Vec<&PaneSpec> {
        match self {
            LayoutSpec::Pane(p) => vec![p],
            LayoutSpec::Split(_, all, _) => all.iter().flat_map(LayoutSpec::panes).collect(),
        }
    }

    /// f run on every pane in it, till one fails.
    pub fn each<E>(&mut self, f: &mut impl FnMut(&mut PaneSpec) -> Result<(), E>) -> Result<(), E> {
        match self {
            LayoutSpec::Pane(p) => f(p),
            LayoutSpec::Split(_, all, _) => all.iter_mut().try_for_each(|n| n.each(f)),
        }
    }

    /// As it's kept, to lay out again: without its panes' titles.
    pub fn untitled(mut self) -> LayoutSpec {
        let _ = self.each(&mut |p| {
            p.title = None;
            Ok::<_, ()>(())
        });
        self
    }

    /// Without the panes keep turns down (None: none left).
    pub fn keeping(&self, keep: &impl Fn(&PaneSpec) -> bool) -> Option<LayoutSpec> {
        match self {
            LayoutSpec::Pane(p) => keep(p).then(|| self.clone()),
            LayoutSpec::Split(axis, all, sizes) => {
                let (all, kept): (Vec<_>, Vec<_>) = all
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| Some((n.keeping(keep)?, sizes.as_ref().map_or(1., |s| s[i]))))
                    .unzip();
                (!all.is_empty()).then_some(LayoutSpec::Split(*axis, all, Some(kept)))
            }
        }
    }

    /// It with inner in the place of the window's own chat: the panes there now, and it around them.
    pub fn around(self, inner: &LayoutSpec) -> LayoutSpec {
        match self {
            LayoutSpec::Pane(p) if p.pane == Some(PaneId::MAIN) => inner.clone(),
            LayoutSpec::Pane(_) => self,
            LayoutSpec::Split(axis, all, sizes) => LayoutSpec::Split(axis, all.into_iter().map(|n| n.around(inner)).collect(), sizes),
        }
    }

    /// Its first most panes to open, besides every one that's open already.
    pub fn at_most(self, most: usize) -> LayoutSpec {
        let open = self.panes().iter().filter(|p| p.pane.is_some()).count();
        let left = std::cell::Cell::new(most.saturating_sub(open));
        let fits = |p: &PaneSpec| p.pane.is_some() || left.replace(left.get().saturating_sub(1)) > 0;
        self.keeping(&fits).unwrap_or(self)
    }

    /// What's wrong with it for a window with these panes open, if anything: checked before anything's opened or
    /// closed.
    pub fn check(&self, open: &[PaneId]) -> Result<(), String> {
        let panes = self.panes();
        let named: Vec<PaneId> = panes.iter().filter_map(|p| p.pane).collect();
        let list = |all: &[PaneId]| all.iter().map(PaneId::to_string).collect::<Vec<_>>().join(", ");
        let gone: Vec<PaneId> = panes.iter().filter(|p| p.kind.is_none()).filter_map(|p| p.pane).filter(|p| !open.contains(p)).collect();
        if !gone.is_empty() {
            return Err(format!("No pane {}: the panes are {}.", list(&gone), list(open)));
        }
        if !named.contains(&PaneId::MAIN) {
            return Err("The window's own chat (pane chat) stays in the layout.".into());
        }
        if named.iter().enumerate().any(|(i, p)| named[..i].contains(p)) {
            return Err("A pane can be in the layout only once.".into());
        }
        if panes.iter().any(|p| p.kind == Some(Kind::Subagent) && p.pane.is_none_or(|id| !open.contains(&id)) && (p.chat.is_none() || p.subagent.is_none())) {
            return Err("Say which subagent the pane shows: {\"kind\": \"subagent\", \"subagent\": its id}.".into());
        }
        if panes.len() > MOST {
            return Err(format!("A window holds {MOST} panes at most."));
        }
        Ok(())
    }

    /// The layout with each pane the head opened for it: open says a pane's id, opening it if it's new.
    pub fn built<E>(&self, open: &mut impl FnMut(&PaneSpec) -> Result<PaneId, E>) -> Result<Node, E> {
        fn go<E>(spec: &LayoutSpec, open: &mut impl FnMut(&PaneSpec) -> Result<PaneId, E>) -> Result<Node, E> {
            Ok(match spec {
                LayoutSpec::Pane(p) => Node::Pane(open(p)?),
                LayoutSpec::Split(axis, all, sizes) => {
                    let mut parts = Vec::with_capacity(all.len());
                    for (i, n) in all.iter().enumerate() {
                        parts.push((go(n, open)?, sizes.as_ref().map_or(1., |s| s[i])));
                    }
                    Node::Split(*axis, parts)
                }
            })
        }
        Ok(go(self, open)?.tidy())
    }
}

/// The lowest number from 1 not taken: a new pane's.
pub fn free(taken: impl IntoIterator<Item = u32>) -> u32 {
    let taken: std::collections::BTreeSet<u32> = taken.into_iter().collect();
    (1..).find(|n| !taken.contains(n)).unwrap_or(1)
}

/// A grid's gaps: where the top and bottom halves of the upright one are, and the left and right halves of the level one,
/// as shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cuts(pub [f64; 4]);
impl Cuts {
    pub fn pixels(self, w: i32, h: i32, g: i32) -> [i32; 4] {
        std::array::from_fn(|i| {
            let (n, min) = if i < 2 { (w - g, 240) } else { (h - g, 135) };
            let n = n.max(0);
            let min = min.min(n / 2);
            (self.0[i] * n as f64)
                .round()
                .clamp(min as f64, (n - min) as f64) as i32
        })
    }
    pub fn linked(self, i: usize) -> bool {
        let cross = (i ^ 2) & !1;
        self.0[cross] != self.0[cross + 1]
    }
    pub fn moved(mut self, i: usize, delta: f64, n: i32, narrow: bool) -> Self {
        if n <= 0 {
            return self;
        }
        let other = i ^ 1;
        let cross = (i ^ 2) & !1;
        let limit = ((if i < 2 { 240.0_f64 } else { 135.0_f64 }) / n as f64).min(0.5);
        let mut next = (self.0[i] + delta / n as f64).clamp(limit, 1. - limit);
        if (next - self.0[other]).abs() * n as f64 <= 5. {
            next = self.0[other];
        }
        if self.linked(i) {
            if narrow && next != self.0[i] {
                // Shift re-joins the perpendicular seam at the nearest endpoint
                // so the indicated segment can slide without overlapping a tile.
                self.0[cross + 1 - (i % 2)] = self.0[cross + i % 2];
            } else {
                self.0[other] = next;
            }
        }
        self.0[i] = next;
        self
    }
    pub fn rect(self, i: usize, w: i32, h: i32, g: i32) -> [i32; 4] {
        let [a, b, c, d] = self.pixels(w, h, g);
        let (x, y, width, height) = match i {
            0 => (0, 0, a, c),
            1 => (a + g, 0, w - a - g, d),
            2 => (0, c + g, b, h - c - g),
            3 => (b + g, d + g, w - b - g, h - d - g),
            4 => (a, 0, g, c.min(d) + g / 2),
            5 => (b, c.max(d) + g / 2, g, h - c.max(d) - g / 2),
            6 => (0, c, a.min(b) + g / 2, g),
            _ => (a.max(b) + g / 2, d, w - a.max(b) - g / 2, g),
        };
        // At a T junction the continuous edge owns the strip between the two stems.
        let (x, y, width, height) = match i {
            4 if c != d => (a, 0, g, (c + d + g) / 2),
            5 if c != d => (b, (c + d + g) / 2, g, h - (c + d + g) / 2),
            6 if a != b => (0, c, (a + b + g) / 2, g),
            7 if a != b => ((a + b + g) / 2, d, w - (a + b + g) / 2, g),
            _ => (x, y, width, height),
        };
        [x, y, width.max(1), height.max(1)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PaneId::{Browser, Chat, Terminal};

    const G: i32 = 8;

    fn spec(json: &str) -> Result<LayoutSpec, String> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    fn built(json: &str) -> Node {
        spec(json).unwrap().built(&mut |p| Ok::<_, String>(p.pane.unwrap())).unwrap()
    }

    fn rects(node: &Node) -> Vec<(PaneId, [i32; 4])> {
        node.layout(1216, 808, G).0
    }

    #[test]
    fn local_then_joined_then_shift() {
        let initial = Cuts([0.5; 4]);
        for i in 0..4 {
            let local = initial.moved(i, 100., 1000, false);
            assert_eq!(local.0[i ^ 1], 0.5);
            let cross = i ^ 2;
            let joined = local.moved(cross, 70., 1000, false);
            assert_eq!(joined.0[cross], joined.0[cross ^ 1]);
            let narrow = local.moved(cross, 70., 1000, true);
            assert_eq!(narrow.0[cross ^ 1], 0.5);
            assert_eq!(narrow.0[i], narrow.0[i ^ 1]);
            assert_eq!(local.moved(i, -98., 1000, false), initial);
        }
    }

    #[test]
    fn three_across_then_one_split_under() {
        let row = built(r#"{"row": [{"pane": "chat"}, {"pane": "browser"}, {"pane": "chat-1"}]}"#);
        assert_eq!(rects(&row), [(Chat(0), [0, 0, 400, 808]), (Browser(1), [408, 0, 400, 808]), (Chat(1), [816, 0, 400, 808])]);
        let more = row.clone().beside(Browser(1), Terminal(1), Side::Below);
        assert_eq!(rects(&more)[1..3], [(Browser(1), [408, 0, 400, 400]), (Terminal(1), [408, 408, 400, 400])]);
        assert_eq!(more.without(Terminal(1)), Some(row));
    }

    #[test]
    fn beside_in_the_same_row_shares_it() {
        let two = Node::Pane(Chat(0)).beside(Chat(0), Terminal(1), Side::Right);
        let three = two.beside(Terminal(1), Terminal(2), Side::Left);
        assert_eq!(three.panes(), [Chat(0), Terminal(2), Terminal(1)]);
        assert!(rects(&three).iter().all(|(_, r)| r[2] == 400));
    }

    #[test]
    fn two_by_two_is_a_grid_either_way_and_loses_a_pane() {
        let grid = built(r#"{"row": [{"column": [{"pane": "chat"}, {"pane": "terminal-1"}]}, {"column": [{"pane": "browser-1"}, {"pane": "terminal-2"}]}]}"#);
        assert_eq!(grid, Node::quad([Chat(0), Browser(1), Terminal(1), Terminal(2)]));
        let left = grid.clone().without(Terminal(2)).unwrap();
        assert_eq!(left.panes(), [Chat(0), Browser(1), Terminal(1)]);
        // (a fifth beside one of the four: in half of its room)
        assert_eq!(grid.beside(Terminal(2), Terminal(3), Side::Right).panes().len(), 5);
    }

    #[test]
    fn a_dragged_gap_moves_only_the_panes_beside_it() {
        let row = built(r#"{"row": [{"pane": "chat"}, {"pane": "browser"}, {"pane": "chat-1"}]}"#);
        let grip = row.layout(1216, 808, G).1.remove(0);
        let wider = row.dragged(&grip, 100., false);
        assert_eq!(rects(&wider).iter().map(|(_, r)| r[2]).collect::<Vec<_>>(), [500, 300, 400]);
        // (never under its least)
        let most = row.dragged(&grip, 9000., false);
        assert_eq!(rects(&most).iter().map(|(_, r)| r[2]).collect::<Vec<_>>(), [560, 240, 400]);
    }

    #[test]
    fn a_gap_follows_the_pointer_where_a_pane_is_held_at_its_least() {
        let row = built(r#"{"row": [{"pane": "chat"}, {"pane": "browser"}, {"pane": "chat-1"}], "sizes": [70, 15, 15]}"#);
        let (_, mut grips) = row.layout(1016, 808, G);
        let widths = |n: &Node| n.layout(1016, 808, G).0.iter().map(|(_, r)| r[2]).collect::<Vec<_>>();
        assert_eq!(widths(&row), [520, 240, 240]);
        assert_eq!(widths(&row.dragged(&grips.remove(0), -100., false)), [420, 340, 240]);
    }

    #[test]
    fn a_kept_layout_goes_around_whats_open() {
        let kept = spec(r#"{"row": [{"pane": "chat"}, {"kind": "terminal"}, {"kind": "browser"}], "sizes": [2, 1, 1]}"#).unwrap();
        let now = spec(r#"{"column": [{"pane": "chat"}, {"pane": "terminal-7"}]}"#).unwrap();
        let all = kept.around(&now);
        let ids: Vec<_> = all.panes().iter().map(|p| p.pane).collect();
        assert_eq!(ids, [Some(Chat(0)), Some(Terminal(7)), None, None]);
        assert_eq!(all.check(&[Chat(0), Terminal(7)]), Ok(()));
        assert_eq!(all.at_most(3).panes().len(), 3);
    }

    #[test]
    fn no_pane_under_its_least_while_theres_room() {
        assert_eq!(shared(1000, &[100., 1., 1.], 240), [520, 240, 240]);
        assert_eq!(shared(300, &[1., 1., 1.], 240), [100, 100, 100]);
    }

    #[test]
    fn panes_swap_and_snap() {
        let mut row = built(r#"{"row": [{"pane": "chat"}, {"pane": "terminal-1"}]}"#);
        row.swap(Chat(0), Terminal(1));
        assert_eq!(row.panes(), [Terminal(1), Chat(0)]);
        let under = row.clone().moved(Terminal(1), Chat(0), Side::Below);
        assert_eq!(rects(&under), [(Chat(0), [0, 0, 1216, 400]), (Terminal(1), [0, 408, 1216, 400])]);
        assert_eq!(row.clone().moved(Chat(0), Chat(0), Side::Left), row);
    }

    #[test]
    fn a_layout_reads_back_as_it_was_said() {
        let node = built(r#"{"row": [{"pane": "chat"}, {"column": [{"pane": "terminal-1"}, {"pane": "terminal-2"}], "sizes": [3, 1]}], "sizes": [2, 1]}"#);
        let said = node.spec(&|p| PaneSpec { pane: Some(p), kind: Some(p.kind()), ..Default::default() });
        let again: LayoutSpec = serde_json::from_str(&serde_json::to_string(&said).unwrap()).unwrap();
        assert_eq!(again, said);
        assert_eq!(serde_json::to_value(&said).unwrap()["row"][1]["sizes"], serde_json::json!([750.0, 250.0]));
        assert_eq!(again.panes().len(), 3);
        let less = said.keeping(&|p| p.pane != Some(Terminal(1))).unwrap();
        assert_eq!(less.built(&mut |p| Ok::<_, String>(p.pane.unwrap())).unwrap().panes(), [Chat(0), Terminal(2)]);
    }

    #[test]
    fn whats_wrong_with_a_layout_is_said() {
        assert!(spec(r#"{"row": []}"#).unwrap_err().contains("one pane or more"));
        assert!(spec(r#"{"row": [{"pane": "chat"}], "sizes": [1, 2]}"#).unwrap_err().contains("sizes"));
        assert!(spec(r#"{"pane": "window-3"}"#).unwrap_err().contains("No pane"));
        assert!(spec("{}").unwrap_err().contains("node is"));
        let open = [Chat(0), Terminal(1)];
        let check = |json| spec(json).unwrap().check(&open);
        assert!(check(r#"{"row": [{"pane": "terminal-1"}, {"kind": "browser"}]}"#).unwrap_err().contains("own chat"));
        assert!(check(r#"{"row": [{"pane": "chat"}, {"pane": "browser-1"}]}"#).unwrap_err().contains("No pane browser-1"));
        assert!(check(r#"{"row": [{"pane": "chat"}, {"pane": "chat"}]}"#).unwrap_err().contains("only once"));
        assert_eq!(check(r#"{"row": [{"pane": "chat"}, {"pane": "browser-1", "kind": "browser"}, {"kind": "terminal"}]}"#), Ok(()));
        assert_eq!(free([1, 3]), 2);
    }

    /// BaudeInternal#760: a subagent's pane is said by its chat and its own id, and kept so over a restart.
    #[test]
    fn a_subagents_pane_says_whose_it_is() {
        let said = r#"{"row": [{"pane": "chat"}, {"kind": "subagent", "chat": "c1", "subagent": "toolu_1"}]}"#;
        let layout = spec(said).unwrap();
        assert_eq!(layout.check(&[Chat(0)]), Ok(()));
        let pane = layout.panes()[1].clone();
        assert_eq!((pane.kind, pane.chat.as_deref(), pane.subagent.as_deref()), (Some(Kind::Subagent), Some("c1"), Some("toolu_1")));
        assert_eq!(spec(&serde_json::to_string(&layout).unwrap()), Ok(layout));
        assert_eq!("subagent-2".parse(), Ok(PaneId::Subagent(2)));
        assert_eq!(PaneId::Subagent(2).to_string(), "subagent-2");
        let none = spec(r#"{"row": [{"pane": "chat"}, {"kind": "subagent", "chat": "c1"}]}"#).unwrap();
        assert!(none.check(&[Chat(0)]).unwrap_err().contains("which subagent"));
    }
}
