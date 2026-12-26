//! What Baude shows of its operators outside a chat, for every window that has Settings (Baude's, Record's): who may do
//! what on each host (Access: a level each, tried before it's applied, its changes with Undo, the agents' profiles), a
//! chat's Share dialog, the operator's own page (name, colour, picture, machines, the others, invitations), and Usage.
//! What each shows and sends is client-core's (access, operators, usage); the window keeps the state (OperatorsUi).

use std::{collections::BTreeSet, rc::Rc};

use client_core::{
    access::{self, Contained, Level, Shared, State, Wanted, Who},
    chat::fmt_tokens,
    copy::say,
    host_filter::{HostChoice, HostsKey},
    operators::{self, Edit, Person, Roster},
    state::{AppState, HostItem},
    usage::{self, Period, Usage, Whose},
    when,
    wire::types::{
        AccessExplained, AccessReply, AccessSetReply, AgentPolicy, AgentPolicyReply, AgentPolicySandbox, AgentProfile,
        AgentProfilesReply, OperatorInvited, OperatorReply, TelemetryReadReply,
    },
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, prelude::FluentBuilder, px,
};
use gpui_kit::{Disableable, in_sight::stop, input::{Escape, Input, InputState}, press::OpensOnPress as _, tooltip::Tooltip};

use crate::{
    faces,
    host_pages::{HostPagesHost, HostPagesOps as _, input},
    pick_list::{Keys, Starts},
    prefs_kit::{self as kit, Look, Response},
    resources::ResourcesHost,
    settings_ui::{drop_closed, drop_pressed},
    steps::mark,
};

const FACE: f32 = 28.;
/// How many of a host's changes are shown before the rest are asked for.
const CHANGES: usize = 5;
const CHART_H: f32 = 150.;

/// Where a page of access is kept: a host's own, or a chat's.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Host(HostChoice),
    Chat { item: HostItem, title: String },
}

impl Place {
    /// The host asked.
    fn remote(&self) -> &str {
        match self {
            Self::Host(host) => &host.remote,
            Self::Chat { item, .. } => &item.host,
        }
    }

    fn session(&self) -> Option<&str> {
        match self {
            Self::Host(_) => None,
            Self::Chat { item, .. } => Some(&item.id),
        }
    }

    /// Its host's name.
    fn name(&self, app: &AppState) -> Option<String> {
        app.hosts.remotes.get(self.remote())?.label().map(str::to_owned)
    }

    /// What its pickers' ids begin with.
    fn id(&self) -> String {
        match self {
            Self::Host(host) => format!("access-{}", host.key),
            Self::Chat { item, .. } => format!("share-{}-{}", item.host, item.id),
        }
    }
}

/// A host's or a chat's access as last read.
pub struct Sheet {
    pub place: Place,
    pub state: Option<State>,
    pub error: Option<String>,
    pub profiles: Vec<AgentProfile>,
    /// Its reads and changes so far: an answer to one before the latest is let go of.
    asked: u64,
    /// Somebody picked to be given something, not yet given it.
    adding: Option<Who>,
    /// Every change listed, not the latest few.
    all_changes: bool,
}

impl Sheet {
    fn new(place: Place) -> Self {
        Self { place, state: None, error: None, profiles: vec![], asked: 0, adding: None, all_changes: false }
    }
}

/// A change picked and not made yet: what it would do is asked and shown, with Apply.
pub struct Trying {
    place: Place,
    pub wanted: Wanted,
    /// What the host says it would do.
    pub said: Option<Result<Vec<String>, String>>,
    applying: bool,
}

/// A dialog of these pages.
pub enum Dialog {
    /// A chat's or a Bot's Share.
    Share(Sheet),
    Invite { host: HostChoice, level: Level, made: Option<Result<OperatorInvited, String>>, asking: bool },
    Join { code: Entity<InputState>, failed: Option<String>, asking: bool },
    /// An agent profile made (old: None) or changed.
    Profile { host: HostChoice, old: Option<String>, name: Entity<InputState>, policy: AgentPolicy },
}

#[derive(Default)]
pub struct OperatorsUi {
    /// Every host whose access is drawn: Settings' page's, and those Meta showed.
    pub access: Vec<Sheet>,
    /// The hosts Settings' page lists.
    pub listed: Vec<HostChoice>,
    pub trying: Option<Trying>,
    pub dialog: Option<Dialog>,
    pub name: Option<Entity<InputState>>,
    /// Why the last change to my profile, or a machine's claim, wasn't made.
    pub problem: Option<String>,
    pub usage: Usage,
    /// The hosts that haven't answered yet, and those that couldn't, each with why.
    usage_waiting: BTreeSet<String>,
    usage_failed: Vec<(String, String)>,
    pub period: Period,
}

/// What a picker's option does.
type Pick<T> = Rc<dyn Fn(&mut T, &mut Window, &mut Context<T>)>;

pub struct Choice<T> {
    label: String,
    /// What it means, under it.
    note: Option<String>,
    face: Option<AnyElement>,
    on: bool,
    pick: Pick<T>,
}

fn tip(said: String) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |window, cx| Tooltip::new(said.clone()).build(window, cx)
}

/// Said while a host's answer is on its way.
fn asking(host: &str) -> String {
    say("access.asking", &[("host", host.into())])
}

fn note(said: impl Into<SharedString>, look: Look) -> Div {
    div().text_size(px(13.)).text_color(look.dim).whitespace_normal().child(said.into())
}

/// Somebody's face, or everyone's or a machine's icon in its place.
fn face(person: Option<&Person>, who: &Who, look: Look) -> AnyElement {
    match (person, who) {
        (Some(person), _) => faces::person(person, FACE),
        (None, who) => {
            let icon = if matches!(who, Who::Machine(_)) { "computer-symbolic" } else { "system-users-symbolic" };
            div()
                .size(px(FACE))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(kit::icon(kit::icon_path(icon), 16.).text_color(look.dim))
                .into_any_element()
        }
    }
}

/// A choice of a drop-down's list, as it's drawn.
struct ChoiceRow {
    label: String,
    note: Option<String>,
    face: Option<AnyElement>,
    on: bool,
}

/// A row's drop-down's list, open: a click picks, or the arrows and Enter, as in any list to pick from (pick_list::Keys).
#[derive(IntoElement)]
struct ChoiceList {
    id: SharedString,
    rows: Vec<ChoiceRow>,
    look: Look,
    on_pick: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl RenderOnce for ChoiceList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, rows, look, on_pick, on_close } = self;
        let at = rows.iter().position(|r| r.on).map(|i| i.to_string());
        let keys = (0..rows.len()).map(|i| (i.to_string(), true)).collect();
        let keys = Keys::of(&id, None, vec![], keys, Starts { ticked: at.as_deref(), ..Default::default() }, window, cx);
        let lit = keys.lit.as_ref().and_then(|k| k.parse::<usize>().ok());
        if let Some(lit) = lit.filter(|_| keys.moved) {
            keys.scroll.scroll_to_item(lit);
        }
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                let pick = on_pick.clone();
                kit::option_row_noted(SharedString::from(format!("opt-{id}-{i}")), r.label, r.note, r.face, r.on, look)
                    .when(lit == Some(i), |d| d.bg(look.fg.opacity(0.1)))
                    .on_click(move |_, window, cx| pick(i, window, cx))
                    .into_any_element()
            })
            .collect();
        let list = kit::drop_list(SharedString::from(format!("list-{id}")), rows, look, 340.)
            .track_scroll(&keys.scroll)
            .key_context("Input")
            .track_focus(&keys.handle)
            .occlude();
        keys.bind(list, move |key, _, window, cx| on_pick(key.parse().unwrap_or_default(), window, cx))
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                on_close(window, cx);
            })
    }
}

impl<T: HostPagesHost> OperatorsOps for T {}

pub trait OperatorsOps: HostPagesHost {
    fn ops(&mut self) -> &mut OperatorsUi {
        &mut self.hp_mut().operators
    }

    fn roster(&self) -> Roster {
        self.res_network().read(Roster::read)
    }

    /// A row's drop-down: its value, and open, each choice with what it means.
    fn choice_menu(&mut self, id: String, value: String, choices: Vec<Choice<Self>>, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let open = self.settings_drop().as_deref() == Some(id.as_str());
        let toggled = id.clone();
        let face = kit::drop_face(SharedString::from(format!("face-{id}")), value, None, look).opens_on_press(
            open,
            cx.listener(move |this, _, window, cx| {
                drop_pressed(this, &toggled, window, cx);
            }),
        );
        let list = open.then(|| {
            let (mut rows, mut picks) = (vec![], vec![]);
            for c in choices {
                rows.push(ChoiceRow { label: c.label, note: c.note, face: c.face, on: c.on });
                picks.push(c.pick);
            }
            let (me, closes) = (cx.entity(), cx.entity());
            let list = ChoiceList {
                id: id.into(),
                rows,
                look,
                on_pick: Rc::new(move |i, window, cx| {
                    me.update(cx, |this, cx| {
                        drop_closed(this, window, cx);
                        picks[i](this, window, cx);
                        cx.notify();
                    });
                }),
                on_close: Rc::new(move |window, cx| closes.update(cx, |this, cx| _ = drop_closed(this, window, cx))),
            };
            deferred(anchored().snap_to_window_with_margin(px(8.)).child(list)).with_priority(2)
        });
        div().relative().flex_none().child(face).children(list).into_any_element()
    }

    // ---- Access: reading and changing

    fn sheet(&mut self, place: &Place) -> Option<&mut Sheet> {
        let ops = self.ops();
        match place {
            Place::Host(host) => ops.access.iter_mut().find(|a| matches!(&a.place, Place::Host(h) if h.key == host.key)),
            Place::Chat { item, .. } => match &mut ops.dialog {
                Some(Dialog::Share(sheet)) if matches!(&sheet.place, Place::Chat { item: i, .. } if i == item) => Some(sheet),
                _ => None,
            },
        }
    }

    fn access_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.filter_shown(HostsKey::Access);
        self.ops().listed = shown.clone();
        self.access_want(&shown, cx);
    }

    /// These hosts' access asked for, to be drawn.
    fn access_want(&mut self, hosts: &[HostChoice], cx: &mut Context<Self>) {
        for host in hosts {
            let place = Place::Host(host.clone());
            match self.sheet(&place) {
                Some(sheet) => sheet.place = place.clone(),
                None => self.ops().access.push(Sheet::new(place.clone())),
            }
            self.sheet_load(&place, cx);
        }
    }

    fn sheet_load(&mut self, place: &Place, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet(place) else { return };
        sheet.asked += 1;
        let (n, at, remote) = (sheet.asked, place.clone(), place.remote().to_owned());
        self.res_call_host::<_, AccessReply>(&remote, access::read_msg(place.session(), true), cx, move |this, reply, cx| {
            let Some(sheet) = this.sheet(&at).filter(|s| s.asked == n) else { return };
            match reply {
                Ok(reply) => {
                    sheet.state = Some(reply.into());
                    sheet.error = None;
                }
                // (what's shown stays, as it was last read)
                Err(why) if sheet.state.is_some() => this.res_toast(why, cx),
                Err(why) => sheet.error = Some(why),
            }
            cx.notify();
        });
        let at = place.clone();
        self.res_call_host::<_, AgentProfilesReply>(&remote, access::profiles_msg(), cx, move |this, reply, cx| {
            // (a host that won't say has none to pick from)
            if let (Some(sheet), Ok(reply)) = (this.sheet(&at), reply) {
                sheet.profiles = reply.profiles;
                cx.notify();
            }
        });
    }

    /// A change picked: what it would do is asked of its host, and shown with Apply.
    fn access_try(&mut self, place: &Place, wanted: Wanted, cx: &mut Context<Self>) {
        let Some(msg) = wanted.try_msg() else { return self.access_apply(place, wanted, cx) };
        self.ops().trying = Some(Trying { place: place.clone(), wanted: wanted.clone(), said: None, applying: false });
        let remote = place.remote().to_owned();
        self.res_call_host::<_, AccessExplained>(&remote, msg, cx, move |this, reply, cx| {
            if let Some(trying) = this.ops().trying.as_mut().filter(|t| t.wanted == wanted) {
                trying.said = Some(reply.map(|r| access::tried(&r)));
                cx.notify();
            }
        });
        cx.notify();
    }

    fn access_apply(&mut self, place: &Place, wanted: Wanted, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet(place) else { return };
        sheet.asked += 1;
        if let Some(trying) = self.ops().trying.as_mut() {
            trying.applying = true;
        }
        let (at, remote) = (place.clone(), place.remote().to_owned());
        self.res_call_host::<_, AccessSetReply>(&remote, wanted.set_msg(), cx, move |this, reply, cx| {
            let tried = |t: &mut Trying| t.wanted == wanted;
            match reply {
                Ok(reply) => {
                    this.ops().trying.take_if(tried);
                    let undone = matches!(wanted, Wanted::Undo(_));
                    if let Some(sheet) = this.sheet(&at) {
                        sheet.adding = None;
                        match &mut sheet.state {
                            Some(state) => state.took(reply),
                            None => {}
                        }
                        // (an undone chat's share isn't in a host's answer)
                        if undone {
                            this.sheet_load(&at, cx);
                        }
                    }
                }
                Err(why) => match this.ops().trying.as_mut().filter(|t| t.wanted == wanted) {
                    Some(trying) => {
                        trying.applying = false;
                        trying.said = Some(Err(access::failed(&why)));
                    }
                    None => this.res_toast(access::failed(&why), cx),
                },
            }
            cx.notify();
        });
        cx.notify();
    }

    /// What the change picked would do, under its row, with Cancel and Apply. None where it's another row's.
    fn trying_row(&mut self, place: &Place, of: impl Fn(&Wanted) -> bool, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let trying = self.hp().operators.trying.as_ref().filter(|t| t.place == *place && of(&t.wanted))?;
        let (ready, lines) = match &trying.said {
            None => (false, vec![]),
            Some(Ok(lines)) => (true, lines.clone()),
            // (asked and refused: it can be asked for again, and the host says why)
            Some(Err(why)) => (true, vec![why.clone()]),
        };
        let (applying, wanted, at) = (trying.applying, trying.wanted.clone(), place.clone());
        Some(
            kit::row()
                .items_end()
                .gap(px(12.))
                .pl(px(12. + FACE + 12.))
                .pr(px(12.))
                .pb(px(10.))
                .child(kit::column().flex_1().gap(px(2.)).children(mark("try-said", lines.join("; "))).children(lines.into_iter().map(|l| note(l, look))))
                .child(kit::text_button("try-cancel", say("common.cancel", &[])).on_click(cx.listener(|this, _, _, cx| {
                    let place = this.ops().trying.take().map(|t| t.place);
                    if let Some(sheet) = place.and_then(|p| this.sheet(&p)) {
                        sheet.adding = None;
                    }
                    cx.notify();
                })))
                .child(
                    kit::suggested("try-apply", say("access.apply", &[]))
                        .disabled(!ready || applying)
                        .on_click(cx.listener(move |this, _, _, cx| this.access_apply(&at, wanted.clone(), cx))),
                )
                .into_any_element(),
        )
    }

    // ---- Access drawn

    fn access_page(&mut self, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let filter = self.hosts_filter(HostsKey::Access, look, cx);
        let mut out = vec![kit::row().w_full().justify_end().child(filter).into_any_element()];
        let listed = self.hp().operators.listed.clone();
        let many = listed.len() > 1;
        for host in listed {
            out.extend(self.host_access(&host, many, true, look, cx));
        }
        out
    }

    /// A host's access: its operators, each with a level to pick, then (whole) the machines nobody's claimed, its
    /// changes and its agents' profiles.
    fn host_access(&mut self, host: &HostChoice, named: bool, whole: bool, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let place = Place::Host(host.clone());
        let title = named.then(|| SharedString::from(host.name.clone()));
        let Some(sheet) = self.sheet(&place) else { return vec![] };
        let (state, error, profiles, adding, all) = (sheet.state.clone(), sheet.error.clone(), sheet.profiles.clone(), sheet.adding.clone(), sheet.all_changes);
        let Some(state) = state else {
            let said = error.unwrap_or_else(|| asking(&host.name));
            let row = kit::greyed(kit::action_row(said, None, vec![], vec![], look), true).into_any_element();
            return vec![kit::group(title, None, vec![row], look).into_any_element()];
        };
        let roster = self.roster();
        let editable = state.wire.editable;
        let mut rows = vec![];
        for row in state.operators(&roster) {
            rows.push(self.level_row(&place, &row, editable, look, cx));
        }
        if let Some(who @ Who::Operator(id)) = &adding {
            let person = state.roster(&roster).person(id);
            let row = access::Row { name: person.name.clone(), person: Some(person), who: who.clone(), level: Level::None, owner: false, set: false };
            // (over what every operator has, which is last)
            let at = rows.len().saturating_sub(1);
            let row = self.level_row(&place, &row, editable, look, cx);
            rows.insert(at, row);
        }
        if editable {
            rows.push(self.add_operator_row(&place, &state, look, cx));
        }
        let mut out = vec![kit::group(title, None, rows, look).into_any_element()];
        if !whole {
            return out;
        }
        let machines = state.machines();
        if !machines.is_empty() {
            let rows = machines.iter().map(|row| self.level_row(&place, row, editable, look, cx)).collect();
            out.push(kit::group(Some(say("access.unclaimed", &[]).into()), None, rows, look).into_any_element());
        }
        out.extend(self.profiles_group(host, &profiles, editable, look, cx));
        out.extend(self.changes_group(&place, &state, all, look, cx));
        out
    }

    /// Somebody's level on a host: a picker, or for its owner, and where I may not change it, the word.
    fn level_row(&mut self, place: &Place, row: &access::Row, editable: bool, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("{}-{}", place.id(), row.who.key());
        // (the one being tried shows what was picked)
        let picked = self.hp().operators.trying.as_ref().filter(|t| t.place == *place).and_then(|t| match &t.wanted {
            Wanted::Level { who, level } if *who == row.who => Some(level.unwrap_or_default()),
            _ => None,
        });
        let level = picked.unwrap_or(row.level);
        let name = row.person.as_ref().map_or_else(|| row.name.clone(), operators::named);
        let end = if row.owner {
            kit::dim(say("access.owner", &[]), look).px(px(8.)).into_any_element()
        } else if !editable {
            div().id(SharedString::from(id)).px(px(8.)).text_color(look.dim).tooltip(tip(level.means())).child(level.named()).into_any_element()
        } else {
            let mut choices: Vec<Choice<Self>> = Level::ALL
                .into_iter()
                .map(|to| {
                    let (place, who) = (place.clone(), row.who.clone());
                    Choice {
                        label: to.named(),
                        note: Some(to.means()),
                        face: None,
                        on: to == level && (row.set || picked.is_some()),
                        pick: Rc::new(move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                            this.access_try(&place, Wanted::Level { who: who.clone(), level: Some(to) }, cx);
                        }) as Pick<Self>,
                    }
                })
                .collect();
            // (theirs taken away: what every operator has is theirs again)
            if row.set && matches!(row.who, Who::Operator(_)) {
                let (place, who) = (place.clone(), row.who.clone());
                choices.push(Choice {
                    label: say("common.remove", &[]),
                    note: None,
                    face: None,
                    on: false,
                    pick: Rc::new(move |this, _, cx| this.access_try(&place, Wanted::Level { who: who.clone(), level: None }, cx)),
                });
            }
            self.choice_menu(id, level.named(), choices, look, cx)
        };
        let line = kit::action_row(name, None, vec![face(row.person.as_ref(), &row.who, look)], vec![end], look);
        let who = row.who.clone();
        let trying = self.trying_row(place, |w| matches!(w, Wanted::Level { who: w, .. } if *w == who), look, cx);
        kit::column().w_full().child(line).children(trying).into_any_element()
    }

    /// Add an Operator: those the host knows that have nothing set, and Invite an Operator….
    fn add_operator_row(&mut self, place: &Place, state: &State, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let roster = self.roster();
        let people: Vec<Person> = match place {
            Place::Host(_) => state.addable(&roster),
            Place::Chat { .. } => {
                let (all, shared) = (state.roster(&roster), state.shares(&roster));
                let mut people: Vec<_> = all
                    .ids()
                    .filter(|id| Some(*id) != state.owner() && !shared.iter().any(|(w, ..)| matches!(w, Who::Operator(i) if i == id)))
                    .map(|id| all.person(id))
                    .collect();
                people.sort_by_key(|p| p.name.to_lowercase());
                people
            }
        };
        let give = |who: Who| -> Pick<Self> {
            let place = place.clone();
            Rc::new(move |this, _, cx| {
                if let Some(sheet) = this.sheet(&place) {
                    sheet.adding = Some(who.clone());
                }
                let wanted = match place.session() {
                    None => Wanted::Level { who: who.clone(), level: Some(Level::BaudeRead) },
                    Some(session) => Wanted::Share { session: session.to_owned(), who: who.clone(), share: Some(Shared::Read) },
                };
                this.access_try(&place, wanted, cx);
            })
        };
        let mut choices: Vec<Choice<Self>> = people
            .into_iter()
            .filter_map(|p| {
                let who = Who::Operator(p.id.clone()?);
                Some(Choice { label: operators::named(&p), note: None, face: Some(faces::person(&p, 22.)), on: false, pick: give(who) })
            })
            .collect();
        match place {
            Place::Host(host) => {
                let host = host.clone();
                choices.push(Choice {
                    label: say("operators.invite", &[]),
                    note: None,
                    face: None,
                    on: false,
                    pick: Rc::new(move |this, _, cx| {
                        this.open_dialog(Dialog::Invite { host: host.clone(), level: Level::BaudeRead, made: None, asking: false }, cx);
                    }),
                });
            }
            Place::Chat { .. } if !state.shares(&roster).iter().any(|(w, ..)| *w == Who::Operators) => choices.push(Choice {
                label: say("access.every_operator", &[]),
                note: None,
                face: None,
                on: false,
                pick: give(Who::Operators),
            }),
            Place::Chat { .. } => {}
        }
        let menu = self.choice_menu(format!("{}-add", place.id()), say("access.add_operator", &[]), choices, look, cx);
        kit::row().w_full().min_h(px(kit::ROW_MIN_H)).px(px(12.)).justify_center().child(menu).into_any_element()
    }

    /// The host's latest changes, each with who made it, when, and Undo.
    fn changes_group(&mut self, place: &Place, state: &State, all: bool, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let changes = state.changes(&self.roster());
        if changes.is_empty() {
            return None;
        }
        let more = changes.len().saturating_sub(CHANGES);
        let mut rows: Vec<AnyElement> = changes
            .into_iter()
            .take(if all { usize::MAX } else { CHANGES })
            .map(|c| {
                let when = when::time_ago(c.at);
                let under = c.chat.iter().cloned().chain([when]).collect::<Vec<_>>().join(" · ");
                let end = if c.undone {
                    Some(kit::dim(say("access.undone", &[]), look).into_any_element())
                } else {
                    c.can_undo.then(|| {
                        let (at, undo) = (place.clone(), Wanted::Undo(c.id.clone()));
                        kit::text_button(SharedString::from(format!("undo-{}", c.id)), say("common.undo", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| this.access_apply(&at, undo.clone(), cx)))
                            .into_any_element()
                    })
                };
                kit::greyed(kit::action_row(c.said, Some(under.into()), vec![], end.into_iter().collect(), look), c.undone).into_any_element()
            })
            .collect();
        if more > 0 && !all {
            let at = place.clone();
            rows.push(
                kit::row_button(kit::row(), SharedString::from(format!("{}-more", place.id())), look)
                    .w_full()
                    .min_h(px(40.))
                    .justify_center()
                    .text_color(look.dim)
                    .child(say("git.more_branches", &[("n", (more as i64).into())]))
                    .children(mark(format!("{}-more", place.id()), ""))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(sheet) = this.sheet(&at) {
                            sheet.all_changes = true;
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        Some(kit::group(Some(say("meta.tool_changes", &[]).into()), None, rows, look).into_any_element())
    }

    // ---- agents' profiles

    fn profiles_group(&mut self, host: &HostChoice, profiles: &[AgentProfile], editable: bool, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        if profiles.is_empty() {
            return None;
        }
        let mut rows: Vec<AnyElement> = profiles
            .iter()
            .map(|p| {
                let line = kit::action_row(access::profile_name(p), Some(access::policy_said(&p.policy).into()), vec![], vec![], look);
                if p.built_in == Some(true) || !editable {
                    return line.into_any_element();
                }
                let (host, profile) = (host.clone(), p.clone());
                let line = line.child(kit::icon("adwaita/go-next-symbolic.svg", 16.).text_color(look.fg))
                    .children(mark(format!("profile-{}-{}", host.key, p.name), access::policy_said(&p.policy)));
                kit::row_button(line, SharedString::from(format!("profile-{}-{}", host.key, p.name)), look)
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_profile(&host, Some(&profile), window, cx)))
                    .into_any_element()
            })
            .collect();
        if editable {
            let host = host.clone();
            rows.push(
                kit::row_button(kit::row(), SharedString::from(format!("profile-new-{}", host.key)), look)
                    .w_full()
                    .min_h(px(kit::ROW_MIN_H))
                    .justify_center()
                    .child(kit::icon("adwaita/list-add-symbolic.svg", 16.).text_color(look.fg))
                    .children(mark(format!("profile-new-{}", host.key), ""))
                    .tooltip(tip(say("common.add", &[])))
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_profile(&host, None, window, cx)))
                    .into_any_element(),
            );
        }
        Some(kit::group(Some(say("access.profiles", &[]).into()), None, rows, look).into_any_element())
    }

    fn edit_profile(&mut self, host: &HostChoice, profile: Option<&AgentProfile>, window: &mut Window, cx: &mut Context<Self>) {
        let name = input(&say("common.name", &[]), profile.map(|p| p.name.as_str()).unwrap_or_default(), window, cx);
        let policy = profile.map_or(AgentPolicy { sandbox: AgentPolicySandbox::Workspace, level: Level::BaudeRead.into() }, |p| p.policy.clone());
        self.open_dialog(Dialog::Profile { host: host.clone(), old: profile.map(|p| p.name.clone()), name, policy }, cx);
    }

    /// The profile's dialog answered: saved, or removed.
    fn profile_saved(&mut self, remove: bool, cx: &mut Context<Self>) {
        let Some(Dialog::Profile { host, old, name, policy }) = &self.hp().operators.dialog else { return };
        let (host, old, name, policy) = (host.clone(), old.clone(), name.read(cx).value().trim().to_owned(), policy.clone());
        let msg = match (&old, remove) {
            (Some(old), true) => access::profile_remove_msg(old),
            _ => access::profile_set_msg(AgentProfile { name: name.clone(), policy, built_in: None }),
        };
        // (one renamed is made by its new name, then the old one's taken away)
        let gone = old.filter(|o| !remove && *o != name);
        let (at, remote) = (Place::Host(host.clone()), host.remote);
        self.res_call_host::<_, AgentProfilesReply>(&remote.clone(), msg, cx, move |this, reply, cx| {
            match reply {
                Ok(reply) => {
                    if let Some(sheet) = this.sheet(&at) {
                        sheet.profiles = reply.profiles;
                    }
                    this.close_dialog(cx);
                    if let Some(gone) = gone {
                        let at = at.clone();
                        this.res_call_host::<_, AgentProfilesReply>(&remote, access::profile_remove_msg(&gone), cx, move |this, reply, cx| match reply {
                            Ok(reply) => {
                                if let Some(sheet) = this.sheet(&at) {
                                    sheet.profiles = reply.profiles;
                                }
                                cx.notify();
                            }
                            Err(why) => this.res_toast(why, cx),
                        });
                    }
                }
                Err(why) => this.res_toast(why, cx),
            }
            cx.notify();
        });
    }

    // ---- the dialogs

    fn open_dialog(&mut self, dialog: Dialog, cx: &mut Context<Self>) {
        let had = self.ops().dialog.replace(dialog).is_some();
        if !had {
            self.hp_operators_dialog(true, cx);
        }
        cx.notify();
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.ops().dialog.take().is_some();
        if was {
            self.ops().trying = None;
            self.hp_operators_dialog(false, cx);
        }
        cx.notify();
        was
    }

    /// A chat's or a Bot's Share….
    fn open_share(&mut self, item: HostItem, title: &str, cx: &mut Context<Self>) {
        let place = Place::Chat { item, title: title.to_owned() };
        self.ops().trying = None;
        self.open_dialog(Dialog::Share(Sheet::new(place.clone())), cx);
        self.sheet_load(&place, cx);
    }

    /// The dialog open, drawn.
    fn operators_dialog(&mut self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let close = |id: &'static str, word: &str, cx: &mut Context<Self>| {
            kit::response(id, say(word, &[]), Response::Plain).on_click(cx.listener(|this, _, _, cx| { this.close_dialog(cx); })).into_any_element()
        };
        match self.hp().operators.dialog.as_ref()? {
            Dialog::Share(sheet) => {
                let place = sheet.place.clone();
                let Place::Chat { title, .. } = &place else { return None };
                let title = title.clone();
                let body = self.share_body(&place, look, cx);
                let close = close("share-close", "common.close", cx);
                Some(kit::alert("share", say("file_view.share", &[]), (!title.is_empty()).then(|| title.into()), Some(body), vec![close], 480., look).into_any_element())
            }
            Dialog::Invite { host, level, made, asking } => {
                let (host, level, asking) = (host.clone(), *level, *asking);
                let made = made.as_ref().map(|m| m.as_ref().map(|i| (i.code.clone(), i.until.as_ref().and_then(|u| u.as_f64()))).map_err(String::clone));
                Some(self.invite_view(&host, level, made, asking, look, cx))
            }
            Dialog::Join { code, failed, asking } => {
                let (code, failed, asking) = (code.clone(), failed.clone(), *asking);
                let extra = kit::column().gap(px(8.)).child(div().child(Input::new(&code)).children(mark("join-code", ""))).children(failed.map(|why| note(why.clone(), look).children(mark("join-failed", why))));
                let join = kit::response("join-do", say("operators.join_do", &[]), Response::Suggested)
                    .disabled(asking || code.read(cx).value().trim().is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.join(cx)))
                    .into_any_element();
                let cancel = close("join-cancel", "common.cancel", cx);
                let heading = say("operators.join", &[]).trim_end_matches('…').to_owned();
                Some(kit::alert("join", heading, None, Some(extra.into_any_element()), vec![cancel, join], 460., look).into_any_element())
            }
            Dialog::Profile { old, name, policy, .. } => {
                let (old, name, policy) = (old.clone(), name.clone(), policy.clone());
                Some(self.profile_view(old.is_some(), name, &policy, look, cx))
            }
        }
    }

    fn share_body(&mut self, place: &Place, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(sheet) = self.sheet(place) else { return div().into_any_element() };
        let (state, error, profiles, adding) = (sheet.state.clone(), sheet.error.clone(), sheet.profiles.clone(), sheet.adding.clone());
        let Some(state) = state else {
            return note(error.unwrap_or_else(|| self.res_network().read(|app| place.name(app)).map(|n| asking(&n)).unwrap_or_default()), look).text_center().into_any_element();
        };
        let Place::Chat { item, .. } = place else { return div().into_any_element() };
        let (item, roster) = (item.clone(), self.roster());
        let (chat, owns, host) = self.res_network().read(|app| (app.session(&item).cloned(), access::owns(app, &item), app.hosts.remotes.get(&item.host).and_then(|r| r.label()).unwrap_or(&state.wire.host).to_owned()));
        let editable = state.wire.editable || owns;
        let mut shares = state.shares(&roster);
        if let Some(who) = adding.filter(|a| !shares.iter().any(|(w, ..)| w == a)) {
            let person = match &who {
                Who::Operator(id) => Some(state.roster(&roster).person(id)),
                _ => None,
            };
            let name = person.as_ref().map_or_else(|| say("access.every_operator", &[]), |p| p.name.clone());
            shares.push((who, name, person, Shared::Read));
        }
        let mut writes = shares.iter().any(|(.., s)| *s == Shared::Write);
        let mut rows = vec![];
        for (who, name, person, shared) in &shares {
            let picked = self.hp().operators.trying.as_ref().filter(|t| t.place == *place).and_then(|t| match &t.wanted {
                Wanted::Share { who: w, share, .. } if w == who => Some(*share),
                _ => None,
            });
            let now = picked.flatten().unwrap_or(*shared);
            writes |= now == Shared::Write;
            let name = person.as_ref().map_or_else(|| name.clone(), operators::named);
            let end = if editable {
                let set = |share: Option<Shared>| -> Pick<Self> {
                    let (place, wanted) = (place.clone(), Wanted::Share { session: item.id.clone(), who: who.clone(), share });
                    Rc::new(move |this, _, cx| this.access_try(&place, wanted.clone(), cx))
                };
                let mut choices: Vec<Choice<Self>> =
                    Shared::ALL.into_iter().map(|s| Choice { label: s.named(), note: Some(s.means()), face: None, on: s == now, pick: set(Some(s)) }).collect();
                choices.push(Choice { label: say("common.remove", &[]), note: None, face: None, on: false, pick: set(None) });
                self.choice_menu(format!("{}-{}", place.id(), who.key()), now.named(), choices, look, cx)
            } else {
                kit::dim(now.named(), look).into_any_element()
            };
            let line = kit::action_row(name, None, vec![face(person.as_ref(), who, look)], vec![end], look);
            let trying = self.trying_row(place, |w| matches!(w, Wanted::Share { who: w, .. } if w == who), look, cx);
            rows.push(kit::column().w_full().child(line).children(trying).into_any_element());
        }
        if editable {
            rows.push(self.add_operator_row(place, &state, look, cx));
        } else if rows.is_empty() {
            rows.push(kit::greyed(kit::action_row(say("access.not_shared", &[]), None, vec![], vec![], look), true).into_any_element());
        }
        let mut body = kit::column().w_full().gap(px(12.)).child(kit::boxed(rows, look));
        if writes {
            body = body.child(note(access::lends(chat.as_ref(), &host), look).px(px(4.)));
        }
        let mut rows = vec![];
        let tried = self.hp().operators.trying.as_ref().filter(|t| t.place == *place).and_then(|t| match t.wanted {
            Wanted::Only { only, .. } => Some(only),
            _ => None,
        });
        let only = tried.unwrap_or(state.only());
        let (at, session) = (place.clone(), item.id.clone());
        let switch = kit::switch("share-only", only, look).when(editable, |s| {
            s.on_click(cx.listener(move |this, _, _, cx| this.access_try(&at, Wanted::Only { session: session.clone(), only: !only }, cx)))
        });
        let line = kit::action_row(say("access.only_shared", &[]), Some(say("access.only_shared_note", &[]).into()), vec![], vec![switch.into_any_element()], look);
        let trying = self.trying_row(place, |w| matches!(w, Wanted::Only { .. }), look, cx);
        rows.push(kit::column().w_full().child(line).children(trying).into_any_element());
        if let Some(chat) = &chat {
            rows.extend(self.agent_row(&item, chat, &profiles, state.wire.editable, &host, look, cx));
        }
        body.child(kit::boxed(rows, look)).into_any_element()
    }

    /// The chat's agent: its profile to pick, and under it how it's really contained.
    #[allow(clippy::too_many_arguments)]
    fn agent_row(
        &mut self,
        item: &HostItem,
        chat: &client_core::wire::types::Session,
        profiles: &[AgentProfile],
        editable: bool,
        host: &str,
        look: Look,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = access::profile_of(chat);
        let contained: Option<Contained> = access::contained(chat, host);
        if now.is_none() && contained.is_none() {
            return None;
        }
        let picked = chat.profile.clone().flatten();
        let value = now.unwrap_or_else(|| say("access.profile_unrestricted", &[]));
        let end = if editable && !profiles.is_empty() {
            let choices = profiles
                .iter()
                .map(|p| {
                    let (item, name) = (item.clone(), p.name.clone());
                    Choice {
                        label: access::profile_name(p),
                        note: Some(access::policy_said(&p.policy)),
                        face: None,
                        on: picked.as_deref().map_or_else(|| access::profile_name(p) == value, |name| name == p.name),
                        pick: Rc::new(move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                            this.res_call_host::<_, AgentPolicyReply>(&item.host, access::chat_profile_msg(&item.id, &name), cx, |this, reply, cx| {
                                if let Err(why) = reply {
                                    this.res_toast(access::failed(&why), cx);
                                }
                            });
                        }) as Pick<Self>,
                    }
                })
                .collect();
            self.choice_menu(format!("agent-{}-{}", item.host, item.id), value, choices, look, cx)
        } else {
            kit::dim(value, look).into_any_element()
        };
        let line = kit::action_row(say("access.profile", &[]), contained.as_ref().map(|c| c.said.clone().into()), vec![], vec![end], look);
        Some(match contained {
            Some(c) => div().id("agent-sandbox").children(mark("agent-sandbox", c.said.clone())).w_full().tooltip(tip(c.why)).child(line).into_any_element(),
            None => line.into_any_element(),
        })
    }

    fn profile_view(&mut self, had: bool, name: Entity<InputState>, policy: &AgentPolicy, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let pick = |change: fn(&mut AgentPolicy, usize), i: usize| -> Pick<Self> {
            Rc::new(move |this, _, _| {
                if let Some(Dialog::Profile { policy, .. }) = &mut this.ops().dialog {
                    change(policy, i);
                }
            })
        };
        const SANDBOXES: [AgentPolicySandbox; 3] = [AgentPolicySandbox::None, AgentPolicySandbox::Workspace, AgentPolicySandbox::ReadOnly];
        let sandboxes = SANDBOXES
            .into_iter()
            .enumerate()
            .map(|(i, s)| Choice { label: access::sandbox_named(s), note: None, face: None, on: s == policy.sandbox, pick: pick(|p, i| p.sandbox = SANDBOXES[i], i) })
            .collect();
        let sandbox = self.choice_menu("profile-sandbox".into(), access::sandbox_named(policy.sandbox), sandboxes, look, cx);
        let mut rows = vec![
            kit::row().w_full().p(px(8.)).child(Input::new(&name)).children(mark("profile-name", "")).into_any_element(),
            kit::action_row(say("access.sandbox", &[]), None, vec![], vec![sandbox], look).into_any_element(),
        ];
        // (with no sandbox its shell reaches everything: a level would say what isn't so)
        if policy.sandbox != AgentPolicySandbox::None {
            let now = Level::from(policy.level);
            let levels = Level::ALL
                .into_iter()
                .enumerate()
                .map(|(i, l)| Choice { label: l.named(), note: Some(l.means()), face: None, on: l == now, pick: pick(|p, i| p.level = Level::ALL[i].into(), i) })
                .collect();
            let level = self.choice_menu("profile-level".into(), now.named(), levels, look, cx);
            rows.push(kit::action_row(say("access.title", &[]), None, vec![], vec![level], look).into_any_element());
        }
        let mut foot = vec![
            kit::response("profile-cancel", say("common.cancel", &[]), Response::Plain).on_click(cx.listener(|this, _, _, cx| { this.close_dialog(cx); })).into_any_element(),
        ];
        if had {
            foot.push(kit::response("profile-remove", say("common.remove", &[]), Response::Destructive).on_click(cx.listener(|this, _, _, cx| this.profile_saved(true, cx))).into_any_element());
        }
        foot.push(kit::response("profile-save", say("common.save", &[]), Response::Suggested).on_click(cx.listener(|this, _, _, cx| this.profile_saved(false, cx))).into_any_element());
        kit::alert("profile", say("access.profile", &[]), None, Some(kit::boxed(rows, look).into_any_element()), foot, 460., look).into_any_element()
    }

    /// An invitation: the level it gives, then its code to copy.
    fn invite_view(&mut self, host: &HostChoice, level: Level, made: Option<Result<(String, Option<f64>), String>>, asking: bool, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let name = self.res_network().read(|app| app.hosts.remotes.get(&host.remote).and_then(|r| r.label()).unwrap_or(&host.name).to_owned());
        let heading = say("operators.invite", &[]).trim_end_matches('…').to_owned();
        let close = |word: &str, cx: &mut Context<Self>| {
            kit::response("invite-close", say(word, &[]), Response::Plain).on_click(cx.listener(|this, _, _, cx| { this.close_dialog(cx); })).into_any_element()
        };
        if let Some(Ok((code, until))) = made {
            let copied = code.clone();
            let body = kit::column()
                .gap(px(8.))
                .child(
                    div()
                        .id("invite-code-box")
                        .p(px(12.))
                        .rounded(px(kit::CARD_RADIUS))
                        .bg(look.card)
                        .border_1()
                        .border_color(look.border)
                        .font_family("monospace")
                        .text_size(px(12.))
                        // (all of it, however many addresses it names; one very long scrolls)
                        .max_h(px(280.))
                        .overflow_y_scroll()
                        .children(mark("invite-code", code.clone()))
                        .child(crate::words::words("invite-code", code)),
                )
                .children(until.map(|t| note(say("operators.invite_until", &[("time", when::clock_ahead(t, when::now()).into())]), look)));
            let copy = kit::response("invite-copy", say("common.copy", &[]), Response::Suggested)
                .on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()))))
                .into_any_element();
            let close = close("common.close", cx);
            return kit::alert("invite", say("operators.invite_code", &[]), None, Some(body.into_any_element()), vec![close, copy], 460., look).into_any_element();
        }
        let choices = Level::ALL
            .into_iter()
            .map(|to| Choice {
                label: to.named(),
                note: Some(to.means()),
                face: None,
                on: to == level,
                pick: Rc::new(move |this: &mut Self, _: &mut Window, _: &mut Context<Self>| {
                    if let Some(Dialog::Invite { level, .. }) = &mut this.ops().dialog {
                        *level = to;
                    }
                }) as Pick<Self>,
            })
            .collect();
        let menu = self.choice_menu("invite-level".into(), level.named(), choices, look, cx);
        let row = kit::action_row(say("operators.invite_level", &[("host", name.as_str().into())]), Some(level.means().into()), vec![], vec![menu], look);
        let body = kit::column().gap(px(8.)).child(kit::boxed(vec![row.into_any_element()], look)).children(made.and_then(Result::err).map(|why| note(why, look)));
        let make = kit::response("invite-make", say("common.create", &[]), Response::Suggested).disabled(asking).on_click(cx.listener(|this, _, _, cx| this.invite(cx))).into_any_element();
        let cancel = close("common.cancel", cx);
        kit::alert("invite", heading, None, Some(body.into_any_element()), vec![cancel, make], 460., look).into_any_element()
    }

    /// An invitation to the first host listed that's mine to invite to, made (the invite scene).
    fn invite_shown(&mut self, level: Level, cx: &mut Context<Self>) {
        let Some(host) = self.hp().operators.listed.first().cloned() else { return };
        self.open_dialog(Dialog::Invite { host, level, made: None, asking: false }, cx);
        self.invite(cx);
    }

    fn invite(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Invite { host, level, asking, .. }) = &mut self.ops().dialog else { return };
        *asking = true;
        let (remote, msg) = (host.remote.clone(), operators::invite_msg(*level));
        self.res_call_host::<_, OperatorInvited>(&remote, msg, cx, |this, reply, cx| {
            if let Some(Dialog::Invite { made, asking, .. }) = &mut this.ops().dialog {
                (*made, *asking) = (Some(reply), false);
            }
            cx.notify();
        });
        cx.notify();
    }

    fn join(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Join { code, asking, .. }) = &mut self.ops().dialog else { return };
        *asking = true;
        let msg = operators::join_msg(&code.read(cx).value());
        let Some(here) = self.res_local() else { return };
        self.res_call_host::<_, OperatorReply>(&here, msg, cx, |this, reply, cx| match reply {
            Ok(_) => { this.close_dialog(cx); }
            Err(why) => {
                if let Some(Dialog::Join { failed, asking, .. }) = &mut this.ops().dialog {
                    (*failed, *asking) = (Some(say("operators.join_failed", &[("why", why.as_str().into())])), false);
                }
                cx.notify();
            }
        });
        cx.notify();
    }

    // ---- Operator

    fn operator_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = self.my_person();
        self.ops().problem = None;
        self.ops().name = Some(input(&say("common.name", &[]), me.map(|p| p.name).unwrap_or_default().as_str(), window, cx));
        let runtime = self.res_runtime();
        let network = self.res_network().clone();
        faces::fetch_people(&network, &runtime, cx);
    }

    fn my_person(&self) -> Option<Person> {
        let roster = self.roster();
        roster.me().map(|id| roster.person(id))
    }

    /// My profile changed, where I'm set up: this machine's host.
    fn operator_edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let Some(here) = self.res_local() else { return };
        self.res_call_host::<_, OperatorReply>(&here, operators::set_msg(&edit), cx, |this, reply, cx| {
            this.ops().problem = reply.err();
            cx.notify();
        });
    }

    fn pick_picture(&mut self, cx: &mut Context<Self>) {
        // (a run used as it goes opens no panel: it's given the file)
        let asked = match crate::steps::file() {
            Some(file) => Err(file),
            None => Ok(cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: None })),
        };
        cx.spawn(async move |this, cx| {
            let picked = match asked {
                Err(file) => file,
                Ok(paths) => paths.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next()),
            };
            let Some(path) = picked else { return };
            let read = cx.background_spawn(async move { std::fs::read(&path) }).await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(bytes) => this.operator_edit(Edit::Picture(Some(bytes)), cx),
                Err(why) => {
                    this.ops().problem = Some(why.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn operator_page(&mut self, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let me = self.my_person();
        let Some(entry) = self.hp().operators.name.clone() else { return vec![] };
        let typed = entry.read(cx).value().trim().to_owned();
        let changed = !typed.is_empty() && me.as_ref().is_none_or(|p| p.name != typed);
        let save = kit::suggested("operator-save", say(if me.is_some() { "common.save" } else { "operators.set_up" }, &[]))
            .disabled(!changed)
            .on_click(cx.listener(move |this, _, _, cx| this.operator_edit(Edit::Name(typed.clone()), cx)));
        let shown = me.clone().unwrap_or_else(|| Person { id: None, name: entry.read(cx).value().to_string(), color: operators::COLORS[0].into(), picture: None, me: true });
        let mut rows = vec![
            kit::row()
                .w_full()
                .p(px(16.))
                .gap(px(16.))
                .child(faces::person(&shown, 64.))
                .child(div().flex_1().child(Input::new(&entry)).children(mark("operator-name", entry.read(cx).value().to_string())))
                .when(me.is_none() || changed, |r| r.child(save))
                .into_any_element(),
        ];
        if let Some(me) = &me {
            let swatches = operators::COLORS.into_iter().map(|c| {
                let on = me.color.eq_ignore_ascii_case(c);
                stop(div().id(SharedString::from(format!("colour-{c}"))), look.ring)
                    .size(px(26.))
                    .rounded_full()
                    .border_2()
                    .border_color(if on { look.fg } else { gpui::transparent_black() })
                    .p(px(2.))
                    .cursor_pointer()
                    .child(div().size_full().rounded_full().bg(faces::hex(c)))
                    .children(mark(format!("colour-{c}"), if on { "on" } else { "" }))
                    .on_click(cx.listener(move |this, _, _, cx| this.operator_edit(Edit::Color(Some(c.into())), cx)))
            });
            rows.push(kit::action_row(say("operators.color", &[]), None, vec![], vec![kit::row().gap(px(4.)).children(swatches.collect::<Vec<_>>()).into_any_element()], look).into_any_element());
            let mut ends = vec![];
            if me.picture.is_some() {
                ends.push(kit::text_button("picture-none", say("bot_settings.remove_picture", &[])).on_click(cx.listener(|this, _, _, cx| this.operator_edit(Edit::Picture(None), cx))).into_any_element());
            }
            ends.push(kit::text_button("picture-pick", say("operators.choose_picture", &[])).on_click(cx.listener(|this, _, _, cx| this.pick_picture(cx))).into_any_element());
            rows.push(kit::action_row(say("inbox.picture", &[]), None, vec![], ends, look).into_any_element());
        }
        let mut own = kit::column().w_full().gap(px(8.)).child(kit::boxed(rows, look));
        if let Some(why) = self.hp().operators.problem.clone() {
            own = own.child(note(why, look).px(px(4.)));
        }
        let mut out = vec![own.into_any_element()];
        out.extend(self.machines_groups(me.as_ref(), look, cx));
        let mut join = kit::row().w_full().justify_center().gap(px(8.));
        join = join.child(kit::dialog_button("operator-join", say("operators.join", &[])).on_click(cx.listener(|this, _, window, cx| {
            let code = input(&say("operators.invite_code", &[]), "", window, cx);
            this.open_dialog(Dialog::Join { code, failed: None, asking: false }, cx);
        })));
        if me.is_some()
            && let Some(host) = self.hosts_here().into_iter().find(HostChoice::local)
        {
            join = join.child(kit::dialog_button("operator-invite", say("operators.invite", &[])).on_click(cx.listener(move |this, _, _, cx| {
                this.open_dialog(Dialog::Invite { host: host.clone(), level: Level::BaudeRead, made: None, asking: false }, cx);
            })));
        }
        out.push(join.into_any_element());
        out
    }

    /// Whose each machine is: mine, the others' under their names, then those nobody's claimed, to be made mine.
    fn machines_groups(&mut self, me: Option<&Person>, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let grouped = self.res_network().read(|app| {
            let machines = client_core::mesh_versions::machines(app).map(|(_, m)| m).unwrap_or_default();
            client_core::mesh_versions::grouped(app, machines)
        });
        let (mut mine, mut others, mut free) = (vec![], vec![], vec![]);
        for (person, machines) in grouped {
            match person {
                Some(p) if p.me => {
                    for m in &machines {
                        let icon = kit::icon(kit::icon_path(if m.phone { "phone-symbolic" } else { "computer-symbolic" }), 16.).text_color(look.fg);
                        mine.push(kit::greyed(kit::action_row(m.name.clone(), None, vec![icon.into_any_element()], vec![], look), m.down.is_some()).into_any_element());
                    }
                }
                Some(p) => {
                    let names = machines.iter().map(|m| m.name.clone()).collect::<Vec<_>>().join(", ");
                    others.push(kit::action_row(p.name.clone(), Some(names.into()), vec![faces::person(&p, FACE)], vec![], look).into_any_element());
                }
                None => {
                    for m in machines {
                        let claim = (me.is_some() && m.claimable).then(|| {
                            let id = m.id.clone();
                            kit::text_button(SharedString::from(format!("claim-{id}")), say("operators.claim", &[]))
                                .on_click(cx.listener(move |this, _, _, cx| claim(this, id.clone(), cx)))
                                .into_any_element()
                        });
                        let icon = kit::icon(kit::icon_path(if m.phone { "phone-symbolic" } else { "computer-symbolic" }), 16.).text_color(look.fg);
                        free.push(kit::action_row(m.name.clone(), None, vec![icon.into_any_element()], claim.into_iter().collect(), look).into_any_element());
                    }
                }
            }
        }
        [("operators.your_machines", mine), ("operators.others", others), ("access.unclaimed", free)]
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(title, rows)| kit::group(Some(say(title, &[]).into()), None, rows, look).into_any_element())
            .collect()
    }

    // ---- Usage

    /// Every host whose usage may be read, asked for it.
    fn usage_shown(&mut self, cx: &mut Context<Self>) {
        let hosts: Vec<HostChoice> = self.res_network().read(|app| {
            client_core::host_filter::hosts_here(app).into_iter().filter(|h| h.alive && access::has(app, &h.remote, Level::BaudeRead)).collect()
        });
        let keys: Vec<String> = hosts.iter().map(|h| h.remote.clone()).collect();
        self.ops().usage.keep(&keys);
        self.ops().usage_failed.clear();
        for host in hosts {
            self.ops().usage_waiting.insert(host.remote.clone());
            let (key, name) = (host.remote.clone(), host.name);
            self.res_call_host::<_, TelemetryReadReply>(&host.remote, usage::read_msg(), cx, move |this, reply, cx| {
                let ops = this.ops();
                ops.usage_waiting.remove(&key);
                match reply {
                    Ok(reply) => ops.usage.took(&key, reply),
                    Err(why) => ops.usage_failed.push((name, why)),
                }
                cx.notify();
            });
        }
    }

    fn usage_page(&mut self, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let roster = self.roster();
        let (today, now) = (jiff::Zoned::now().date(), when::now());
        let ops = &self.hp().operators;
        if ops.usage.is_empty() {
            let said = match ops.usage_failed.first() {
                Some((_, why)) if ops.usage_waiting.is_empty() => why.clone(),
                _ => asking(&self.hosts_here().iter().find(|h| ops.usage_waiting.contains(&h.remote)).map(|h| h.name.clone()).unwrap_or_default()),
            };
            return vec![kit::dim(said, look).w_full().text_center().into_any_element()];
        }
        let (usage, period) = (&ops.usage, ops.period);
        let mut tiles = vec![tile(say("operators.burn_rate", &[]), usage.burn(now), look)];
        tiles.extend(Period::ALL.into_iter().map(|p| tile(p.named(), usage.total(p, today), look)));
        let chart = hour_chart(usage, &roster, now, look);
        let board = board(&usage.leaders(period, today), &roster, look);
        let failed = ops.usage_failed.iter().map(|(name, why)| note(format!("{name}: {why}"), look)).collect::<Vec<_>>();
        let periods = Period::ALL.into_iter().map(|p| {
            stop(kit::row().id(SharedString::from(format!("period-{p:?}"))), look.ring)
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(p == period, |d| d.bg(look.fg.opacity(0.1)))
                .hover(|s| s.bg(look.fg.opacity(0.07)))
                .child(p.named())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.ops().period = p;
                    cx.notify();
                }))
        });
        let periods = kit::row().gap(px(2.)).children(periods.collect::<Vec<_>>()).into_any_element();
        let mut out = vec![
            kit::row().w_full().gap(px(12.)).items_stretch().children(tiles).into_any_element(),
            kit::group(Some(say("operators.burn_rate", &[]).into()), Some(kit::dim(say("operators.last_hour", &[]), look).into_any_element()), vec![chart], look).into_any_element(),
            kit::group(Some(say("operators.leaderboard", &[]).into()), Some(periods), vec![board], look).into_any_element(),
        ];
        if !failed.is_empty() {
            out.push(kit::column().gap(px(2.)).children(failed).into_any_element());
        }
        out
    }
}

/// This Is Mine: a machine with no operator made mine.
pub fn claim<T: ResourcesHost>(this: &mut T, member: String, cx: &mut Context<T>) {
    let network = this.res_network().clone();
    let claimed = this.res_runtime().spawn(async move { operators::claim(&network, &member).await });
    cx.spawn(async move |this, cx| {
        let said = match claimed.await {
            Ok(Ok(())) => return,
            Ok(Err(why)) => why,
            Err(why) => why.to_string(),
        };
        let _ = this.update(cx, |this, cx| this.res_toast(say("operators.claim_failed", &[("why", said.as_str().into())]), cx));
    })
    .detach();
}

/// A figure and what it's of.
fn tile(name: String, n: f64, look: Look) -> Div {
    kit::column()
        .flex_1()
        .p(px(14.))
        .gap(px(4.))
        .rounded(px(kit::CARD_RADIUS))
        .bg(look.card)
        .border_1()
        .border_color(look.border.opacity(if look.dark { 0.5 } else { 0.7 }))
        .child(div().text_size(px(13.)).text_color(look.dim).truncate().child(name))
        .child(div().text_size(px(24.)).font_weight(gpui::FontWeight::SEMIBOLD).child(fmt_tokens(n.max(0.) as u64)))
}

/// Whose a mark is, by its colour: grey for what wasn't recorded.
fn colour(roster: &Roster, whose: &Whose, look: Look) -> gpui::Hsla {
    usage::person(roster, whose).map_or(look.fg.opacity(0.28), |p| faces::hex(operators::mark_color(&p.color, look.dark)))
}

/// A round figure at or over `most`: 1, 2 or 5 of a power of ten.
fn round_over(most: f64) -> f64 {
    let ten = 10f64.powf(most.max(1.).log10().floor());
    [1., 2., 5., 10.].into_iter().map(|n| n * ten).find(|n| *n >= most).unwrap_or(most)
}

/// The last hour, a bar a minute, each operator's part of it on the last's; under the pointer, its minute's figures.
fn hour_chart(usage: &Usage, roster: &Roster, now: f64, look: Look) -> AnyElement {
    let minutes = usage.minutes(now);
    let top = round_over(minutes.iter().map(usage::Minute::total).fold(0., f64::max));
    let line = |at: f32| div().absolute().left_0().right_0().top(px(CHART_H * at)).h(px(1.)).bg(look.border.opacity(0.5));
    let label = |at: f32, n: f64| {
        div().absolute().right(px(8.)).top(px(CHART_H * at - 8.)).text_size(px(11.)).text_color(look.dim).child(fmt_tokens(n as u64))
    };
    let bars = minutes.iter().map(|m| {
        let parts: Vec<_> = m.parts.iter().filter(|(_, n)| *n > 0.).collect();
        let last = parts.len().saturating_sub(1);
        let mut column = kit::column().w_full().justify_end().h_full();
        for (i, (whose, n)) in parts.iter().enumerate().rev() {
            let h = (n / top) as f32 * CHART_H;
            column = column.child(
                div()
                    .w_full()
                    .h(px((h - if i > 0 { 1. } else { 0. }).max(1.)))
                    .when(i > 0, |d| d.mb(px(1.)))
                    .when(i == last, |d| d.rounded_t(px(3.)))
                    .bg(colour(roster, whose, look)),
            );
        }
        let mut said = vec![when::clock_time(m.at)];
        said.extend(parts.iter().map(|(w, n)| format!("{}: {}", usage::name(roster, w), fmt_tokens(*n as u64))));
        // (the pointer finds its minute anywhere over it, not only on its bar)
        div()
            .id(SharedString::from(format!("minute-{}", m.at as i64)))
            .flex_1()
            .h_full()
            .px(px(1.))
            .hover(|s| s.bg(look.fg.opacity(0.06)))
            .when(!parts.is_empty(), |d| d.tooltip(tip(said.join("\n"))))
            .child(column)
    });
    let plot = div()
        .relative()
        .h(px(CHART_H))
        .flex_1()
        .children([line(0.), line(0.5)])
        .child(kit::row().absolute().inset_0().items_end().children(bars.collect::<Vec<_>>()))
        .child(line(1.));
    let axis = div().relative().h(px(CHART_H)).w(px(52.)).flex_none().children([label(0., top), label(0.5, top / 2.), label(1., 0.)]);
    let times = kit::row()
        .pl(px(52.))
        .w_full()
        .justify_between()
        .text_size(px(11.))
        .text_color(look.dim)
        .children([0, minutes.len() / 2, minutes.len().saturating_sub(1)].into_iter().filter_map(|i| minutes.get(i)).map(|m| div().child(when::clock_time(m.at))));
    let people = usage.people();
    let legend = (people.len() > 1).then(|| {
        kit::row().flex_wrap().gap(px(16.)).pl(px(52.)).children(people.iter().map(|w| {
            kit::row().gap(px(6.)).text_size(px(12.)).child(div().size(px(10.)).rounded(px(3.)).bg(colour(roster, w, look))).child(usage::name(roster, w))
        }))
    });
    kit::column()
        .w_full()
        .p(px(16.))
        .pt(px(20.))
        .gap(px(8.))
        .child(kit::row().w_full().child(axis).child(plot))
        .child(times)
        .children(legend)
        .into_any_element()
}

/// Who spent the most: their face, name, a bar against the first's, and the figure.
fn board(places: &[usage::Place], roster: &Roster, look: Look) -> AnyElement {
    let rows = places.iter().enumerate().map(|(i, p)| {
        let person = usage::person(roster, &p.whose);
        let face = match &person {
            Some(person) => faces::person(person, FACE),
            None => face(None, &Who::Machine(String::new()), look),
        };
        let place = if p.whose.is_some() { (i + 1).to_string() } else { String::new() };
        kit::row()
            .w_full()
            .min_h(px(kit::ROW_MIN_H))
            .px(px(12.))
            .gap(px(12.))
            .child(div().w(px(18.)).text_right().text_color(look.dim).child(place))
            .child(face)
            .child(div().w(px(150.)).truncate().child(usage::name(roster, &p.whose)))
            .child(
                div().flex_1().child(
                    div().h(px(12.)).w(gpui::relative((p.share as f32).max(0.004))).rounded_r(px(4.)).bg(colour(roster, &p.whose, look)),
                ),
            )
            .child(div().w(px(72.)).text_right().child(fmt_tokens(p.tokens.max(0.) as u64)))
            .into_any_element()
    });
    let mut out = kit::column().w_full().py(px(4.));
    if places.is_empty() {
        out = out.child(kit::dim(say("health.nothing_yet", &[]), look).p(px(12.)).text_center());
    }
    out.children(rows).into_any_element()
}
