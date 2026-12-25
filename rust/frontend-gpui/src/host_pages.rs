//! Settings' host pages, Baude's and Record's: Subscriptions (the ledger, Group By, Sort By, Add Subscription, the Hosts
//! filter, each card's ⋮), Dependencies (with Deciders), Telemetry (every group, its year grid, the processes' table)
//! and Access (each capability's email-To fields, Host Groups), drawn from client-core's
//! models; the page switcher over them. The window keeps their state (HostPages) and opens their dialogs.

use std::collections::{BTreeMap, BTreeSet};
use std::{sync::Arc, time::Instant};

use client_core::{
    access_rules as ar,
    copy::say,
    deps_page::{self, DepEnd},
    host_filter::{self, HostChoice, HostsKey, Picked},
    models,
    prefs::{GeneralSettings as _, Scale},
    subscriptions::{self as subs, AddWords, Card, CardAction, Heading, HostSubs, Lines, SignIn, SignInCard, SignInEvent, Source, View},
    telemetry_page::{self as tp, Row, Telemetry, TelemetryRequest},
    wire::types::{
        AccessReply, AccessSet, AccessSetReply, AccountKind, AccountsReply, Deciders,
        DecidersReply, Dep, DepsReply, Account,
    },
};
use gpui::{
    AnyElement, AppContext, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, deferred, div, prelude::FluentBuilder, px,
};
use gpui_kit::anchored;
use crate::link_menu::LinkMenu as _;
use gpui_kit::press::OpensOnPress as _;
use gpui_kit::{Disableable, button::Button, input::{Input, InputState}};

use crate::{
    prefs_kit::{self as kit, Look, Response},
    resources::{ResCore, ResourcesHost},
    settings_ui::SettingsHost,
};

/// Settings' dialog's width where the window has it, and its pages' sides.
const SETTINGS_W: f32 = 820.;
const PAGE_SIDE: f32 = 32.;
/// How wide an account's form is: a sign-in's box, its hint whole, with Continue and Cancel beside it.
const FORM_W: f32 = 500.;

/// Settings' pages, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Subscriptions,
    Dependencies,
    Telemetry,
    Access,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::General,
        Page::Subscriptions,
        Page::Dependencies,
        Page::Telemetry,
        Page::Access,
    ];

    pub fn of(name: &str) -> Page {
        match name {
            "subscriptions" => Page::Subscriptions,
            "dependencies" => Page::Dependencies,
            "telemetry" => Page::Telemetry,
            "access" => Page::Access,
            _ => Page::General,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::General => "emblem-system-symbolic",
            Page::Subscriptions => "system-users-symbolic",
            Page::Dependencies => "package-x-generic-symbolic",
            Page::Telemetry => "document-open-recent-symbolic",
            Page::Access => "dialog-password-symbolic",
        }
    }

    pub fn title(self) -> String {
        say(
            match self {
                Page::General => "subscriptions.general",
                Page::Subscriptions => "subscriptions.title",
                Page::Dependencies => "deps.title",
                Page::Telemetry => "telemetry.title",
                Page::Access => "access.title",
            },
            &[],
        )
    }
}

/// An account dialog's kind (Add Subscription's, or a card's Rename, Sign In Again, its token's).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FormKind {
    Add,
    Rename,
    Token,
    SignInAgain,
}

impl FormKind {
    /// An account signed in to again: by a new token for one with a token, else by its provider's sign-in.
    fn again(account: &Account) -> Self {
        if account.kind == AccountKind::Token { Self::Token } else { Self::SignInAgain }
    }
}

/// One host's access rows (Settings → Access).
pub struct AccessHost {
    pub host: HostChoice,
    pub state: Option<ar::State>,
    pub error: Option<String>,
    /// Each rule's pills as shown (a change of its own drawn at once).
    pub keys: BTreeMap<String, Vec<String>>,
    /// Its requests so far, and its changes not answered yet: a read asked before a later request is let go of, and
    /// the pills are as drawn till the last change is answered.
    pub asked: u64,
    pub setting: usize,
}

impl AccessHost {
    fn now(&mut self, state: ar::State) {
        self.state = Some(state);
        self.error = None;
        self.settle();
    }

    /// Its pills as its rules are, unless a change is on its way.
    fn settle(&mut self) {
        if let Some(state) = self.state.as_ref().filter(|_| self.setting == 0) {
            self.keys = field_keys(state);
        }
    }
}

pub struct DepsHost {
    pub host: HostChoice,
    pub reply: Option<Result<DepsReply, String>>,
}

/// What the window keeps for its host pages: the page shown, each page's hosts and answers, Deciders' boxes, the
/// Access field typed in.
pub struct HostPages {
    pub visit: client_core::host_ask::SettingsVisit,
    pub page: Page,
    /// Where the page shown is scrolled to, from its top again as another's picked (a scene's settings:PAGE:end scrolls
    /// it to its end, for a shot of its last rows).
    pub scroll: gpui::ScrollHandle,
    pub subs: Vec<HostSubs>,
    pub subs_listed: Option<Instant>,
    pub deps: Vec<DepsHost>,
    pub deps_asked: Option<Instant>,
    /// Dependencies opened for its Voice group: looked for as the page is drawn, and then where in it that is, to scroll to.
    pub show_voice: bool,
    pub voice_at: Option<usize>,
    pub deciders: Option<Result<DecidersReply, String>>,
    pub decider_name: Option<Entity<InputState>>,
    pub decider_url: Option<Entity<InputState>>,
    /// A decider added: its name's box emptied as the page's next drawn (GTK's).
    pub decider_added: bool,
    pub telemetry: Telemetry,
    /// A Telemetry switch's change asked, its answer not in yet: its row greyed meanwhile (GTK's).
    pub telemetry_pending: Option<&'static str>,
    pub telemetry_host: Option<HostChoice>,
    /// The file of freezes as it was when it was last read; None: not yet.
    freezes_seen: Option<client_core::freezes::Seen>,
    /// Telemetry's expanders opened or closed from how they start.
    pub expanded: BTreeSet<String>,
    /// Every host whose rules are drawn, on Settings' page or a row Meta showed.
    pub access: Vec<AccessHost>,
    /// The hosts Settings' page lists.
    pub access_listed: Vec<HostChoice>,
    /// The access field being typed in: (host key, rule), and its text.
    pub access_typing: Option<(String, String)>,
    /// Each Access field's fold as last measured (by its host and rule): the width it was measured at, and how many
    /// of its pills go on its one line before "<n> more", of how many it had.
    pub access_fold: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, (f32, usize, usize)>>>,
    pub access_text: Option<Entity<InputState>>,
    /// The offer picked by ↑ ↓ in an Access field's list (None: the first, once something's typed; GTK's).
    pub access_pick: Option<usize>,
    /// What was typed in the Access field when its pick was made (a change forgets the pick, as GTK's list redrawn).
    pub access_typed: String,
    /// A host group's editor (Access's), open over Settings.
    pub group_editor: Option<GroupEditor>,
    /// Subscriptions' dialog open over Settings: Add Subscription's, OpenRouter's, an account's form, Remove's ask.
    pub sub_dialog: Option<SubDialog>,
}

/// Subscriptions' dialogs.
pub enum SubDialog {
    /// Add Subscription: the kinds the at'th host takes.
    AddKind { host: usize },
    OpenRouter(OpenRouterForm),
    Account(AccountForm),
    /// A card's Remove, asked first: its heading, its host, the account.
    Remove { heading: String, host: HostChoice, id: String },
}

/// An Add account, Rename, Replace Token or Sign In Again form, and its sign-in as it goes.
pub struct AccountForm {
    pub host: HostChoice,
    pub kind: FormKind,
    pub provider: String,
    pub source: Source,
    pub name: Entity<InputState>,
    pub text: Entity<InputState>,
    pub folder: Entity<InputState>,
    pub status: Option<String>,
    pub busy: bool,
    pub card: Option<SignInCard>,
    pub sign_in: Option<Arc<tokio::sync::Mutex<SignIn>>>,
    /// What's pasted from the sign-in's page: a code (Claude's), the address it ended on (Codex's).
    pub code: Entity<InputState>,
    pub _code_typed: gpui::Subscription,
    pub account: Option<Account>,
    /// The chat it was opened for, from its sign-in card: told once it's signed in to.
    pub chat: Option<String>,
}

impl AccountForm {
    fn source_field(&self) -> &Entity<InputState> {
        match self.source {
            Source::Folder => &self.folder,
            Source::Token | Source::Login => &self.text,
        }
    }
}

/// OpenRouter added (or its key replaced or removed) on a host (BaudeInternal#655).
pub struct OpenRouterForm {
    pub host: HostChoice,
    pub key: Entity<InputState>,
    pub _change: gpui::Subscription,
    pub on: bool,
    pub status: Option<String>,
    pub busy: bool,
}

/// A host group's editor: its host, the group's name as it was (None: a new one), the name's box, the hosts ticked.
pub struct GroupEditor {
    pub host: HostChoice,
    pub old: Option<String>,
    pub name: Entity<InputState>,
    pub picked: Vec<String>,
}

impl Default for HostPages {
    fn default() -> Self {
        Self {
            visit: Default::default(),
            page: Page::General,
            scroll: Default::default(),
            subs: vec![],
            subs_listed: None,
            deps: vec![],
            deps_asked: None,
            show_voice: false,
            voice_at: None,
            deciders: None,
            decider_name: None,
            decider_url: None,
            decider_added: false,
            telemetry: Telemetry::new(),
            telemetry_pending: None,
            telemetry_host: None,
            freezes_seen: None,
            expanded: BTreeSet::new(),
            access: vec![],
            access_listed: vec![],
            access_typing: None,
            access_fold: Default::default(),
            access_text: None,
            access_pick: None,
            access_typed: String::new(),
            group_editor: None,
            sub_dialog: None,
        }
    }
}

/// Each rule's field's pills.
fn field_keys(state: &ar::State) -> std::collections::BTreeMap<String, Vec<String>> {
    ar::RULES.iter().map(|r| (r.to_string(), state.keys(r, false))).collect()
}

/// An input made for a page or dialog, with its placeholder and first text.
pub fn input<T: 'static>(placeholder: &str, text: &str, window: &mut Window, cx: &mut Context<T>) -> Entity<InputState> {
    let (placeholder, text) = (placeholder.to_owned(), text.to_owned());
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        state.set_value(text, window, cx);
        state
    })
}

/// A Rename box (BaudeInternal#692): its name in it all selected, and focused, so typing replaces it and Enter
/// renames; focused again as the next frame's drawn, the click that opened it (a menu's) and the dialog's own taking
/// of the focus done with by then.
pub fn rename_input<T: 'static>(placeholder: &str, text: &str, window: &mut Window, cx: &mut Context<T>) -> Entity<InputState> {
    let entry = input(placeholder, text, window, cx);
    entry.update(cx, |s, cx| {
        s.select_all_text(cx);
        s.focus(window, cx);
    });
    let again = entry.clone();
    window.on_next_frame(move |window, cx| again.update(cx, |s, cx| s.focus(window, cx)));
    entry
}

/// The window whose Settings has the host pages: their state, the host picked (beside New session, or Record's), the
/// pages it offers, and the dialogs they open (its own: Add Subscription's, an account's form, Remove's ask, a host
/// group's editor, a chat's Access).
pub trait HostPagesHost: ResourcesHost + SettingsHost {
    fn hp(&self) -> &HostPages;
    fn hp_open(&self) -> bool;
    fn hp_mut(&mut self) -> &mut HostPages;
    /// The host picked beside New session (Baude's), or Record's host: None, this machine's.
    fn hp_new_host(&self) -> Option<String>;
    /// The pages its Settings switches between.
    fn hp_offered(&self) -> &'static [Page] {
        &Page::ALL
    }
    /// A Subscriptions dialog opened or closed (Baude's dialogs' stack keeps its place).
    fn hp_sub_dialog(&mut self, _open: bool, _cx: &mut Context<Self>) {}
    /// The group editor opened or closed (Baude's dialogs' stack keeps its place).
    fn hp_group_editor(&mut self, _open: bool, _cx: &mut Context<Self>) {}
    /// A chat's Access field changed (the chat's own Access dialog's).
    fn hp_chat_access(&mut self, _rule: &str, _value: Option<client_core::wire::types::AccessRule>, _cx: &mut Context<Self>) {}
}

/// The host pages drawn and asked for, for every HostPagesHost.
pub trait HostPagesOps: HostPagesHost {
    fn begin_settings(&mut self) {
        let pages = self.hp_mut();
        pages.visit = Default::default();
        pages.deps_asked = None;
        pages.subs_listed = None;
        for section in &mut pages.subs {
            section.reading.clear();
        }
        pages.telemetry_host = None;
        pages.telemetry_pending = None;
        pages.sub_dialog = None;
        pages.group_editor = None;
    }

    fn accepts_settings(&self, visit: &client_core::host_ask::SettingsVisit) -> bool {
        self.hp().visit.accepts(visit, self.hp_open())
    }

    fn settings_call<Q: client_core::wire::Message + Send + Sync + 'static, R: client_core::wire::Message + Send + 'static>(
        &mut self,
        remote: &str,
        request: Q,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<R, String>, &mut Context<Self>) + 'static,
    ) {
        let visit = self.hp().visit.clone();
        self.res_call_host(remote, request, cx, move |this, reply, cx| {
            if this.accepts_settings(&visit) {
                then(this, reply, cx);
            }
        });
    }

    /// The hosts there are to pick (Hosts filter), this machine's first.
    fn hosts_here(&self) -> Vec<HostChoice> {
        self.res_network().read(host_filter::hosts_here)
    }

    /// The host picked beside New session, as the filter's key.
    fn picked_host_key(&self) -> String {
        let here = self.res_network().read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        host_filter::default_key(self.hp_new_host().as_deref(), here.as_deref())
    }

    fn picked_host(&self) -> HostChoice {
        let here = self.res_network().read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        host_filter::chosen(&self.hosts_here(), self.hp_new_host().as_deref(), here.as_deref())
    }

    /// A page shown: what it asks of its hosts, asked (again).
    fn page_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.hp().page {
            Page::General => {
                let settings = self.settings_now();
                if let Some(change) = self.res_network().read(|app| {
                    client_core::meta_settings::local_models_change(&settings, app)
                }) {
                    self.save_settings(change);
                }
            }
            Page::Subscriptions => self.subs_shown(cx),
            Page::Dependencies => self.deps_shown(window, cx),
            Page::Telemetry => self.telemetry_shown(cx),
            Page::Access => self.access_shown(window, cx),
        }
    }

    /// Settings' dialog round a page: its pages switched across its header, or, where the window's too narrow for them,
    /// along its foot.
    fn settings_frame(
        &mut self,
        id: &'static str,
        close: Button,
        page: Stateful<Div>,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let offered = self.hp_offered();
        // (at the text's size as it's set: this is measured before the window's own is on it)
        let size = f32::from(window.rem_size()) * self.settings_now().scale(Scale::Text) as f32;
        // (each its name, its icon, the gap between them and its sides: switcher_button)
        let icon = f32::from(gpui_kit::icon_pixels(16.));
        let tabs: f32 = offered.iter().map(|page| kit::text_width(&page.title(), size, gpui::FontWeight::BOLD, window) + icon + 32.).sum();
        // (centred, so as much room at its start as its close takes at its end)
        let across = tabs + 2. * 44. <= kit::dialog_width(SETTINGS_W, window);
        let switcher = kit::row().gap(px(2.)).children(offered.iter().map(|&page| {
            let (id, icon, on) = (SharedString::from(format!("page-{page:?}")), kit::icon_path(page.icon()), page == self.hp().page);
            if across { kit::switcher_button(id, icon, page.title(), on, look) } else { kit::foot_switcher_button(id, icon, page.title(), on, look) }
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                    this.hp_mut().page = page;
                    this.hp_mut().scroll = Default::default();
                    *this.settings_drop() = None;
                    this.page_shown(window, cx);
                    cx.notify();
                }))
        }));
        let page = page.flex_1().min_h_0().overflow_y_scroll().px(px(PAGE_SIDE)).py(px(24.)).gap(px(24.));
        let page = gpui_kit::in_sight::follows(page, &self.hp().scroll).flex_1().min_h_0();
        let (title, body) = if across {
            (switcher.into_any_element(), page.into_any_element())
        } else {
            let foot = switcher.w_full().flex_shrink_0().p(px(6.)).border_t_1().border_color(look.border);
            (kit::window_title(say("window.settings_title", &[]), None, look).into_any_element(), kit::column().size_full().child(page).child(foot).into_any_element())
        };
        // (as tall as the window lets it, as libadwaita's dialog is over a window this size)
        let height = f32::from(window.viewport_size().height) - 2. * kit::DIALOG_ROUND;
        kit::dialog(id, SETTINGS_W, Some(height.max(300.)), kit::header(vec![], title, vec![close.into_any_element()]), body, look)
            .into_any_element()
    }

    /// The page shown's body, a host page's (None: General, the window's own).
    fn page_body(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        Some(match self.hp().page {
            Page::General => return None,
            Page::Subscriptions => self.subs_page(look, window, cx),
            Page::Dependencies => self.deps_page(look, window, cx),
            Page::Telemetry => self.telemetry_page(look, cx),
            Page::Access => self.access_page(look, window, cx),
        })
    }

    /// Each second Settings is open on: Telemetry's reads and Subscriptions' usage again, as often as they're kept.
    fn pages_tick(&mut self, n: u64, cx: &mut Context<Self>) {
        match self.hp().page {
            Page::Telemetry if n % tp::REFRESH_S == 0 => self.telemetry_tick(cx),
            Page::Subscriptions if n % subs::USAGE_S == 0 => self.read_all_usage(cx),
            _ => {}
        }
    }


    // ---- Access's host groups

    /// A host group's editor opened (None: a new group): its name, the hosts it holds ticked.
    fn edit_group(&mut self, host: &HostChoice, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.hp().access.iter().find(|a| a.host.key == host.key).and_then(|a| a.state.clone()) else {
            return;
        };
        let picked = name.and_then(|n| state.groups.get(n)).cloned().unwrap_or_default();
        let entry = input(&say("access.group_name", &[]), name.unwrap_or_default(), window, cx);
        self.hp_mut().group_editor = Some(GroupEditor { host: host.clone(), old: name.map(str::to_owned), name: entry, picked });
        self.hp_group_editor(true, cx);
        cx.notify();
    }

    /// The group editor closed, unanswered.
    fn group_closed(&mut self, cx: &mut Context<Self>) {
        if self.hp_mut().group_editor.take().is_some() {
            self.hp_group_editor(false, cx);
        }
        cx.notify();
    }

    /// The group editor answered (saved, or the group removed): the groups sent.
    fn group_saved(&mut self, remove: bool, cx: &mut Context<Self>) {
        let Some(GroupEditor { host, old, name, picked }) = self.hp_mut().group_editor.take() else { return };
        self.hp_group_editor(false, cx);
        let Some(state) = self.hp().access.iter().find(|a| a.host.key == host.key).and_then(|a| a.state.clone()) else {
            return;
        };
        let text = name.read(cx).value().trim().to_owned();
        let save = (!remove).then(|| (text.as_str(), picked.clone()));
        let groups = ar::edited_groups(&state.groups, old.as_deref(), save);
        self.access_set(&host, ar::groups_msg(groups), cx);
        cx.notify();
    }

    /// The group editor's dialog, while it's open: its name, then each of the host's hosts to tick; Cancel, Remove
    /// (a group there was), Save.
    fn group_view(&mut self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.hp().group_editor.as_ref()?;
        let (host, old, name, picked) = (editor.host.clone(), editor.old.clone(), editor.name.clone(), editor.picked.clone());
        let state = self.hp().access.iter().find(|a| a.host.key == host.key).and_then(|a| a.state.clone());
        let mut rows: Vec<AnyElement> = vec![
            kit::action_row("", None, vec![], vec![div().flex_1().child(Input::new(&name)).into_any_element()], look)
                .into_any_element(),
        ];
        for (id, hname) in state.map(|s| s.hosts).unwrap_or_default() {
            let on = picked.contains(&id);
            let id2 = id.clone();
            let check = div()
                .size(px(16.))
                .rounded(px(4.))
                .border_1()
                .border_color(look.fg.opacity(0.4))
                .when(on, |d| d.bg(look.accent));
            rows.push(
                kit::action_row(hname, None, vec![check.into_any_element()], vec![], look)
                    .id(SharedString::from(format!("gcheck-{id}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(GroupEditor { picked, .. }) = this.hp_mut().group_editor.as_mut() {
                            if !picked.contains(&id2) {
                                picked.push(id2.clone());
                            } else {
                                picked.retain(|p| *p != id2);
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let mut responses = vec![
            kit::response("group-cancel", say("common.cancel", &[]), kit::Response::Plain)
                .on_click(cx.listener(|this, _, _, cx| this.group_closed(cx)))
                .into_any_element(),
        ];
        if old.is_some() {
            responses.push(
                kit::response("group-remove", say("common.remove", &[]), kit::Response::Destructive)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.group_saved(true, cx)))
                    .into_any_element(),
            );
        }
        responses.push(
            kit::response("group-save", say("common.save", &[]), kit::Response::Suggested)
                .on_click(cx.listener(|this, _, _, cx| this.group_saved(false, cx)))
                .into_any_element(),
        );
        Some(
            kit::alert("group-editor", say("access.groups", &[]), None, Some(kit::boxed(rows, look).into_any_element()), responses, 420., look)
                .into_any_element(),
        )
    }

    // ---- Subscriptions' dialogs

    /// A Subscriptions dialog opened over Settings (the one before it, if any, gone).
    fn sub_open(&mut self, dialog: SubDialog, cx: &mut Context<Self>) {
        let had = self.hp_mut().sub_dialog.replace(dialog).is_some();
        if !had {
            self.hp_sub_dialog(true, cx);
        }
        cx.notify();
    }

    /// The Subscriptions dialog closed.
    fn sub_closed(&mut self, cx: &mut Context<Self>) {
        if self.hp_mut().sub_dialog.take().is_some() {
            self.hp_sub_dialog(false, cx);
        }
        cx.notify();
    }

    /// The Subscriptions dialog open, drawn.
    fn sub_dialog_view(&mut self, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(match self.hp().sub_dialog.as_ref()? {
            SubDialog::AddKind { .. } => self.add_kind_view(look, cx),
            SubDialog::OpenRouter(_) => self.openrouter_view(look, cx),
            SubDialog::Account(_) => self.form_view(look, cx),
            SubDialog::Remove { .. } => self.remove_view(look, cx),
        })
    }

    /// ⌘↩ on a Subscriptions dialog: its main button (an account form's submit, OpenRouter's Add).
    /// While a sign-in goes on, that's its box's Continue where it has one, never another sign-in in its place.
    fn sub_press_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.hp().sub_dialog {
            Some(SubDialog::Account(f)) => match &f.card {
                Some(card) if card.code_box || card.address_box => self.sign_in_paste(window, cx),
                Some(card) if card.cancel => {}
                _ => self.form_submit(window, cx),
            },
            Some(SubDialog::OpenRouter(_)) => self.openrouter_submit(cx),
            _ => {}
        }
    }

    /// A card's Remove, asked: Cancel, or Remove (the account taken off its host).
    fn remove_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(SubDialog::Remove { heading, .. }) = &self.hp().sub_dialog else {
            return div().into_any_element();
        };
        let heading = heading.clone();
        let responses = vec![
            kit::response("remove-account-cancel", say("common.cancel", &[]), Response::Plain)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.sub_closed(cx)))
                .into_any_element(),
            kit::response("remove-account-remove", say("common.remove", &[]), Response::Destructive)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.remove_account(cx)))
                .into_any_element(),
        ];
        kit::alert("remove-account", heading, None, None, responses, 420., look).into_any_element()
    }

    /// Remove answered: the account taken off its host, the section's list as the host answers.
    fn remove_account(&mut self, cx: &mut Context<Self>) {
        let Some(SubDialog::Remove { host, id, .. }) = self.hp_mut().sub_dialog.take() else { return };
        self.hp_sub_dialog(false, cx);
        let hk = host.key.clone();
        self.settings_call::<_, AccountsReply>(&host.remote, subs::remove_msg(&id), cx, move |this, reply, cx| {
            if let Some(e) = reply
                .as_ref()
                .err()
                .map(String::as_str)
                .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()))
            {
                let e = e.to_owned();
                this.res_toast(e, cx);
            }
            this.subs_took(&hk, reply.as_ref().map_err(String::as_str));
        });
        cx.notify();
    }

    fn add_kind_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(SubDialog::AddKind { host }) = &self.hp().sub_dialog else {
            return div().into_any_element();
        };
        let at = *host;
        let hosts = self.hosts_here();
        let picked = hosts.get(at).cloned();
        let section = picked.as_ref().map(|h| {
            self.hp()
                .subs
                .iter()
                .find(|s| s.host.as_ref() == Some(h))
                .cloned()
                .unwrap_or_else(|| subs::HostSubs::new(h.clone()))
        });
        let host_name = picked.as_ref().map(|h| h.name.clone()).unwrap_or_default();
        let open = self.settings_drop().as_deref() == Some("add-host");
        let face = kit::drop_face("add-host-face", host_name, None, look).opens_on_press(open, cx.listener(
            |this, _, _, cx| {
                *this.settings_drop() = if this.settings_drop().as_deref() == Some("add-host") {
                    None
                } else {
                    Some("add-host".to_owned())
                };
                cx.notify();
            },
        ));
        let count = hosts.len();
        let face = face.on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
            let Some(to) = kit::arrows(&ev.keystroke.key, at, count) else { return };
            if let Some(SubDialog::AddKind { host }) = this.hp_mut().sub_dialog.as_mut() {
                *host = to;
            }
            cx.stop_propagation();
            cx.notify();
        }));
        let list = open.then(|| {
            let rows = hosts
                .iter()
                .enumerate()
                .map(|(n, h)| {
                    kit::option_row(
                        SharedString::from(format!("add-host-{n}")),
                        h.name.clone(),
                        None,
                        n == at,
                        look,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(SubDialog::AddKind { host }) = this.hp_mut().sub_dialog.as_mut() {
                            *host = n;
                        }
                        *this.settings_drop() = None;
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect();
            gpui::deferred(gpui_kit::anchored().child(kit::drop_list("list-add-host", rows, look, 220.)))
                .with_priority(3)
        });
        let mut rows = vec![
            kit::action_row(
                say("new_session.host", &[]),
                None,
                vec![],
                vec![
                    div()
                        .relative()
                        .child(face)
                        .children(list)
                        .into_any_element(),
                ],
                look,
            )
            .into_any_element(),
        ];
        if let Some(section) = section {
            for (provider, title, logo, missing) in subs::kinds(&section) {
                let off = missing.is_some();
                let h = picked.clone();
                let p = provider.clone();
                let row = kit::action_row(
                    title,
                    missing.map(Into::into),
                    vec![
                        kit::icon(kit::icon_path(&format!("baude-model-{logo}-symbolic")), 16.)
                            .text_color(look.fg)
                            .into_any_element(),
                    ],
                    if off {
                        vec![]
                    } else {
                        vec![
                            kit::icon("adwaita/go-next-symbolic.svg", 16.)
                                .text_color(look.fg)
                                .into_any_element(),
                        ]
                    },
                    look,
                )
                .id(SharedString::from(format!("kind-{provider}")))
                .when(!off, |r| {
                    r.cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.sub_closed(cx);
                            if let Some(h) = h.clone() {
                                this.account_form(&h, FormKind::Add, &p, None, window, cx);
                            }
                        }))
                });
                rows.push(row.when(off, |r| r.opacity(0.5)).into_any_element());
            }
        }
        // (OpenRouter, BaudeInternal#655: an OpenAI-compatible endpoint added with its key, its models pi's)
        if let Some(h) = picked.clone() {
            let (takes, on) = self.openrouter_state(&h);
            if takes {
                let sub = if on {
                    say("subscriptions.openrouter_added", &[("host", h.name.clone().into())])
                } else {
                    say("subscriptions.openrouter_tip", &[])
                };
                let row = kit::action_row(
                    say("subscriptions.openrouter", &[]),
                    Some(sub.into()),
                    vec![
                        kit::icon("adwaita/web-browser-symbolic.svg", 16.)
                            .text_color(look.fg)
                            .into_any_element(),
                    ],
                    vec![
                        kit::icon("adwaita/go-next-symbolic.svg", 16.)
                            .text_color(look.fg)
                            .into_any_element(),
                    ],
                    look,
                )
                .id("kind-openrouter")
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.sub_closed(cx);
                    this.openrouter_form(&h, on, window, cx);
                }));
                rows.push(row.into_any_element());
            }
        }
        let responses = vec![
            kit::response("add-cancel", say("common.cancel", &[]), Response::Plain)
                .on_click(cx.listener(|this, _, _, cx| this.sub_closed(cx)))
                .into_any_element(),
        ];
        kit::alert(
            "add-kind",
            say("subscriptions.add_heading", &[]),
            None,
            Some(kit::boxed(rows, look).into_any_element()),
            responses,
            400.,
            look,
        )
        .into_any_element()
    }

    /// Whether host supports endpoint_add and whether OpenRouter is already added there.
    fn openrouter_state(&self, host: &HostChoice) -> (bool, bool) {
        self.res_network()
            .read(|s| {
                s.hosts
                    .remotes
                    .get(&host.remote)
                    .and_then(|r| r.info.as_ref())
                    .map(|info| (subs::takes_openrouter(info), subs::openrouter_on(info)))
            })
            .unwrap_or((true, false))
    }

    /// Add OpenRouter (or replace/remove its key) on a host (BaudeInternal#655).
    fn openrouter_form(
        &mut self,
        host: &HostChoice,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = say("subscriptions.openrouter_key_hint", &[]);
        let key = cx.new(|cx| {
            gpui_kit::input::InputState::new(window, cx)
                .placeholder(placeholder)
                .masked(true)
        });
        let _change = cx.subscribe(&key, |_, _, ev, cx| {
            if matches!(ev, gpui_kit::input::InputEvent::Change) {
                cx.notify();
            }
        });
        key.update(cx, |s, cx| s.focus(window, cx));
        self.sub_open(SubDialog::OpenRouter(OpenRouterForm {
            host: host.clone(),
            key,
            _change,
            on,
            status: None,
            busy: false,
        }), cx);
    }

    fn openrouter_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(SubDialog::OpenRouter(form)) = &self.hp().sub_dialog else {
            return div().into_any_element();
        };
        let heading = say(
            "subscriptions.openrouter_heading",
            &[("host", form.host.name.clone().into())],
        );
        let button = if form.on {
            say("subscriptions.openrouter_replace", &[])
        } else {
            say("subscriptions.openrouter_add", &[])
        };
        let key_empty = form.key.read(cx).value().trim().is_empty();
        let (on, busy, status, key_input) = (form.on, form.busy, form.status.clone(), form.key.clone());
        let mut extra = kit::column().gap(px(8.)).w(px(360.)).child(
            div()
                .capture_action(cx.listener(move |this, _: &gpui_kit::input::Enter, _, cx| {
                    this.openrouter_submit(cx);
                    cx.stop_propagation();
                }))
                .child(Input::new(&key_input).mask_toggle().tab_index(1)),
        );
        if let Some(status) = status {
            extra = extra.child(div().text_color(look.warning).child(status));
        }
        if on {
            extra = extra.child(
                gpui_kit::button::ButtonVariants::danger(kit::dialog_button(
                    "openrouter-remove",
                    say("subscriptions.openrouter_remove", &[]),
                ))
                .tab_index(3)
                .disabled(busy)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.openrouter_send(None, cx))),
            );
        }
        // (Add OpenRouter at the dialog's foot beside Close, the size of every dialog's answers)
        let responses = vec![
            kit::response("openrouter-close", say("common.close", &[]), Response::Plain)
                .tab_index(4)
                .on_click(cx.listener(|this, _, _, cx| this.sub_closed(cx)))
                .into_any_element(),
            kit::response("openrouter-submit", button, Response::Suggested)
                .tab_index(2)
                .disabled(busy || key_empty)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.openrouter_submit(cx)))
                .into_any_element(),
        ];
        kit::alert(
            "openrouter-form",
            heading,
            None,
            Some(extra.into_any_element()),
            responses,
            420.,
            look,
        )
        .into_any_element()
    }

    fn openrouter_submit(&mut self, cx: &mut Context<Self>) {
        let Some(SubDialog::OpenRouter(form)) = &self.hp().sub_dialog else {
            return;
        };
        if form.busy {
            return;
        }
        let key = form.key.read(cx).value().trim().to_owned();
        if key.is_empty() {
            return;
        }
        self.openrouter_send(Some(key), cx);
    }

    fn openrouter_send(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        let remote = match self.hp_mut().sub_dialog.as_mut() {
            Some(SubDialog::OpenRouter(f)) if !f.busy => {
                f.busy = true;
                f.status = None;
                f.host.remote.clone()
            }
            _ => return,
        };
        let finish = |this: &mut Self, reply: Result<client_core::wire::types::EndpointsReply, String>, cx: &mut Context<Self>| match reply {
            Ok(_) => {
                if matches!(this.hp().sub_dialog, Some(SubDialog::OpenRouter(_))) {
                    this.sub_closed(cx);
                }
            }
            Err(e) => {
                if let Some(SubDialog::OpenRouter(f)) = this.hp_mut().sub_dialog.as_mut() {
                    f.busy = false;
                    f.status = Some(e);
                }
            }
        };
        match key {
            Some(k) => self.settings_call::<_, client_core::wire::types::EndpointsReply>(
                &remote,
                subs::openrouter_add(&k),
                cx,
                finish,
            ),
            None => self.settings_call::<_, client_core::wire::types::EndpointsReply>(
                &remote,
                subs::openrouter_remove(),
                cx,
                finish,
            ),
        }
    }

    /// A chat's account signed in to again, from the chat (chat, on the host at remote): its Sign In Again or Replace
    /// Token form, over the chat.
    fn chat_account_form(&mut self, remote: &str, chat: &str, account: Account, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.hosts_here().into_iter().find(|h| h.remote == remote) else { return };
        // (its own opening: nothing a dialog before it asked for is taken as its answer)
        self.hp_mut().visit = Default::default();
        // (one left as Settings was closed over it isn't up any more)
        self.hp_mut().sub_dialog = None;
        let kind = FormKind::again(&account);
        self.account_form_for(&host, kind, "claude", Some(account), Some(chat.to_owned()), window, cx);
    }

    fn account_form(
        &mut self,
        host: &HostChoice,
        kind: FormKind,
        provider: &str,
        account: Option<Account>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.account_form_for(host, kind, provider, account, None, window, cx);
    }

    /// An Add account, Rename, Replace Token or Sign In Again form (Sign In Again starts at once).
    #[allow(clippy::too_many_arguments)]
    fn account_form_for(
        &mut self,
        host: &HostChoice,
        kind: FormKind,
        provider: &str,
        account: Option<client_core::wire::types::Account>,
        chat: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let claude_cli = self
            .hp()
            .subs
            .iter()
            .find(|s| s.host.as_ref() == Some(host))
            .is_none_or(|s| s.claude_cli);
        let words = subs::add_words(provider, claude_cli);
        let name_text = account
            .as_ref()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let name = input(
            &say("subscriptions.name_hint", &[]),
            if kind == FormKind::Rename {
                &name_text
            } else {
                ""
            },
            window,
            cx,
        );
        let hint = match kind {
            FormKind::Token => say("subscriptions.token_hint", &[]),
            _ => words.token_hint.clone(),
        };
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(true));
        let folder = input(&words.folder_hint, "", window, cx);
        // (what the sign-in's page gives: Claude's a code, Codex's the address it ended on)
        let hint = if provider == "codex" { "subscriptions.address_hint" } else { "sign_in.code_hint" };
        let code = input(&say(hint, &[]), "", window, cx);
        let code_typed = cx.subscribe_in(&code, window, |this, _, event: &gpui_kit::input::InputEvent, window, cx| match event {
            gpui_kit::input::InputEvent::PressEnter { .. } => this.sign_in_paste(window, cx),
            gpui_kit::input::InputEvent::Change => cx.notify(),
            _ => {}
        });
        // (the first box focused as it opens: the name, or the token where there's no name)
        match kind {
            FormKind::Add => name.update(cx, |s, cx| s.focus(window, cx)),
            // (its name all selected, so typing replaces it: BaudeInternal#692)
            FormKind::Rename => name.update(cx, |s, cx| {
                s.select_all_text(cx);
                s.focus(window, cx);
            }),
            FormKind::Token => text.update(cx, |s, cx| s.focus(window, cx)),
            FormKind::SignInAgain => {}
        }
        self.sub_open(SubDialog::Account(AccountForm {
            host: host.clone(),
            kind,
            provider: provider.to_owned(),
            source: if kind == FormKind::Token {
                Source::Token
            } else {
                words.sources[0]
            },
            name,
            text,
            folder,
            status: None,
            busy: false,
            card: None,
            sign_in: None,
            code,
            _code_typed: code_typed,
            account: account.clone(),
            chat,
        }), cx);
        if kind == FormKind::SignInAgain
            && let Some(account) = account
        {
            self.start_sign_in(subs::sign_in_again_msg(&account), window, cx);
        }
        cx.notify();
    }

    fn form_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(SubDialog::Account(form)) = &self.hp().sub_dialog else {
            return div().into_any_element();
        };
        let claude_cli = self
            .hp()
            .subs
            .iter()
            .find(|s| s.host.as_ref() == Some(&form.host))
            .is_none_or(|s| s.claude_cli);
        let words = subs::add_words(&form.provider, claude_cli);
        let account_name = form
            .account
            .as_ref()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let (heading, button) = match form.kind {
            FormKind::Add => (words.heading.clone(), words.button(form.source).to_owned()),
            FormKind::Rename => (
                say(
                    "subscriptions.rename_heading",
                    &[("name", account_name.clone().into())],
                ),
                say("common.rename", &[]),
            ),
            FormKind::Token => (
                say(
                    "subscriptions.replace_heading",
                    &[("name", account_name.clone().into())],
                ),
                say("common.save", &[]),
            ),
            FormKind::SignInAgain => (
                say(
                    "subscriptions.sign_in_heading",
                    &[("name", account_name.clone().into())],
                ),
                say("sign_in.sign_in", &[]),
            ),
        };
        let mut extra = kit::column().gap(px(8.)).w(px(FORM_W - 50.)).max_w_full();
        if form.kind == FormKind::Rename {
            // (Enter renames, as a GTK entry activating its dialog's default: BaudeInternal#692)
            extra = extra.child(
                div()
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::Enter, window, cx| {
                        this.form_submit(window, cx);
                        cx.stop_propagation();
                    }))
                    .child(Input::new(&form.name).tab_index(1)),
            );
        } else if form.kind == FormKind::Add {
            extra = extra.child(Input::new(&form.name).tab_index(1));
        }
        if form.kind == FormKind::Add && words.sources.len() > 1 {
            let mut tabs = kit::row().gap(px(1.));
            for s in words.sources.clone() {
                let on = s == form.source;
                tabs = tabs.child(
                    div()
                        .id(SharedString::from(format!("src-{s:?}")))
                        .flex_1()
                        .flex()
                        .justify_center()
                        .py(px(5.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .bg(if on {
                            look.fg.opacity(0.15)
                        } else {
                            look.fg.opacity(0.07)
                        })
                        .tab_index(4)
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .focus(|st| st.border_color(look.ring))
                        .child(AddWords::tab(s))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_source(s, cx)))
                        .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                this.pick_source(s, cx);
                                cx.stop_propagation();
                            }
                        })),
                );
            }
            extra = extra.child(tabs);
        }
        if (form.kind == FormKind::Add && form.source != Source::Login)
            || form.kind == FormKind::Token
        {
            extra = extra.child(Input::new(form.source_field()).tab_index(2));
        }
        let (card, code, status, busy) = (
            form.card.clone(),
            form.code.clone(),
            form.status.clone(),
            form.busy,
        );
        if let Some(card) = &card {
            // (the sign-in card's own buttons where the dialog's button goes in the tab order)
            extra = extra.child(
                div()
                    .id("form-card")
                    .tab_index(3)
                    .tab_stop(false)
                    .tab_group()
                    .child(self.card_view(card, &code, look, cx)),
            );
        }
        if let Some(status) = &status {
            extra = extra.child(div().child(status.clone()));
        }
        let card_busy = card
            .as_ref()
            .is_some_and(|c| c.cancel || c.code_box || c.again);
        if !card_busy {
            extra = extra.child(
                kit::dialog_suggested("form-submit", button)
                    .tab_index(3)
                    .disabled(busy)
                    .cursor_pointer().on_click(cx.listener(move |this, _, window, cx| this.form_submit(window, cx))),
            );
        }
        let responses = vec![
            kit::response("form-close", say("common.close", &[]), Response::Plain)
                .tab_index(5)
                .on_click(cx.listener(|this, _, _, cx| this.sub_closed(cx)))
                .into_any_element(),
        ];
        kit::alert(
            "account-form",
            heading,
            None,
            Some(extra.into_any_element()),
            responses,
            FORM_W,
            look,
        )
        .into_any_element()
    }

    /// Add account's switcher picked (Login, Token, Folder): a card not mid sign-in let go.
    fn pick_source(&mut self, s: Source, cx: &mut Context<Self>) {
        if let Some(SubDialog::Account(f)) = self.hp_mut().sub_dialog.as_mut() {
            f.source = s;
            if f.sign_in.is_none() {
                f.card = None;
            }
        }
        cx.notify();
    }

    fn card_view(
        &mut self,
        card: &SignInCard,
        code: &gpui::Entity<gpui_kit::input::InputState>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut col = kit::column()
            .gap(px(6.))
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(look.warning)
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(card.title.clone()),
            );
        if let Some((before, link, after)) = &card.body {
            let mut line = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .when(card.dim, |d| d.opacity(0.6))
                .child(before.clone());
            if let Some((label, url)) = link {
                let u = url.clone();
                line = line.child(
                    div()
                        .id("signin-link")
                        .text_color(look.accent)
                        .cursor_pointer()
                        .child(label.clone())
                        .link_menu(u.as_str())
                        .on_click(move |_, _, cx| cx.open_url(&u)),
                );
            }
            col = col.child(line.child(after.clone()));
        }
        let paste = card.code_box || card.address_box;
        // (Cancel beside Continue while there's something to paste, else among the buttons under the card's words)
        let mut cancel = card.cancel.then(|| {
            kit::dialog_button("signin-cancel", say("common.cancel", &[])).on_click(cx.listener(|this, _, window, cx| {
                if let Some(SubDialog::Account(f)) = this.hp_mut().sub_dialog.as_mut() {
                    f.sign_in = None;
                    f.card = None;
                    // (nothing typed for this one left in the next one's box)
                    let code = f.code.clone();
                    code.update(cx, |s, cx| s.set_value("", window, cx));
                }
                cx.notify();
            }))
        });
        if paste {
            let ready = !code.read(cx).value().trim().is_empty() && !(card.address_box && card.checking);
            col = col.child(
                kit::row()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().child(Input::new(code)))
                    .child(
                        kit::dialog_suggested("code-go", say("common.continue", &[]))
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_paste(window, cx))),
                    )
                    .children(cancel.take()),
            );
        }
        if let Some(device) = &card.device_code {
            let d = device.clone();
            col = col.child(
                kit::row()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(22.))
                            .font_family("monospace")
                            .child(device.clone()),
                    )
                    .child(
                        kit::dialog_suggested("copy-code", say("common.copy", &[])).cursor_pointer().on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(d.clone()));
                                this.res_toast(say("subscriptions.code_copied", &[]), cx);
                            },
                        )),
                    ),
            );
        }
        if let Some(note) = &card.note {
            col = col.child(div().opacity(0.6).child(note.clone()));
        }
        let mut buttons = vec![];
        if card.again {
            buttons.push(
                kit::dialog_suggested("signin-again", say("common.try_again", &[])).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.form_submit(window, cx)
                    }),
                ),
            );
        }
        if card.codex && card.device {
            buttons.push(
                kit::dialog_button("signin-device", say("subscriptions.device_instead", &[]))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(SubDialog::Account(f)) = this.hp().sub_dialog.as_ref() {
                            let name = f.name.read(cx).value().to_string();
                            let mut msg = subs::add_msg(&f.provider, Source::Login, &name, "");
                            if let Some(a) = &f.account {
                                msg = subs::sign_in_again_msg(a);
                            }
                            this.start_sign_in(subs::as_device(msg), window, cx);
                        }
                    })),
            );
        }
        buttons.extend(cancel);
        // (no empty row under the box's, where it has every button)
        col.when(!buttons.is_empty(), |c| c.child(kit::row().gap(px(6.)).children(buttons))).into_any_element()
    }

    fn form_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SubDialog::Account(form)) = &self.hp().sub_dialog else {
            return;
        };
        let name = form.name.read(cx).value().trim().to_owned();
        let text = if form.source == Source::Login {
            String::new()
        } else {
            form.source_field().read(cx).value().trim().to_owned()
        };
        let (kind, provider, source, account, host) = (
            form.kind,
            form.provider.clone(),
            form.source,
            form.account.clone(),
            form.host.clone(),
        );
        let chat = form.chat.clone();
        let id = account
            .as_ref()
            .map(|a| a.id.clone())
            .unwrap_or_default();
        let msg = match kind {
            FormKind::Add if name.is_empty() => return,
            FormKind::Add if source == Source::Login => {
                self.start_sign_in(subs::add_msg(&provider, source, &name, ""), window, cx);
                return;
            }
            FormKind::Add if text.is_empty() => return,
            FormKind::Add => subs::add_msg(&provider, source, &name, &text),
            FormKind::Rename if name.is_empty() => return,
            FormKind::Rename => subs::rename_msg(&id, &name),
            FormKind::Token => client_core::wire::types::Accounts { session: chat, ..subs::token_msg(&id, &text) },
            FormKind::SignInAgain => {
                if let Some(a) = account {
                    self.start_sign_in(subs::sign_in_again_msg(&a), window, cx);
                }
                return;
            }
        };
        if let Some(SubDialog::Account(f)) = self.hp_mut().sub_dialog.as_mut() {
            f.busy = true;
            f.status = None;
        }
        let hk = host.key.clone();
        self.settings_call::<_, client_core::wire::types::AccountsReply>(
            &host.remote,
            msg,
            cx,
            move |this, reply, cx| {
                this.subs_took(&hk, reply.as_ref().map_err(String::as_str));
                let failed = reply
                    .as_ref()
                    .err()
                    .map(String::as_str)
                    .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()));
                match failed {
                    Some(e) => {
                        if let Some(SubDialog::Account(f)) = this.hp_mut().sub_dialog.as_mut() {
                            f.busy = false;
                            f.status = Some(e.to_owned());
                        }
                    }
                    None => {
                        this.sub_closed(cx);
                    }
                }
            },
        );
    }

    /// A sign-in started on its own connection to the form's host; its card drawn as the host says it goes.
    fn start_sign_in(&mut self, mut msg: client_core::wire::types::Accounts, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SubDialog::Account(form)) = self.hp_mut().sub_dialog.as_mut() else {
            return;
        };
        let codex = form.provider == "codex"
            || form
                .account
                .as_ref()
                .is_some_and(|a| a.provider == client_core::wire::types::AccountProvider::Codex);
        let signing = if form.provider == "antigravity" {
            "subscriptions.antigravity_signing_in"
        } else {
            "sign_in.signing_in"
        };
        let card = if codex {
            SignInCard::codex(
                form.host.local(),
                msg.method == Some(client_core::wire::types::AccountsMethod::Device),
            )
        } else {
            SignInCard::code(signing)
        };
        msg.session = form.chat.clone();
        let attempt = card.attempt();
        form.card = Some(card);
        form.sign_in = None;
        let (host, code, here) = (form.host.clone(), form.code.clone(), form.host.local());
        // (nothing of an earlier sign-in's left in this one's box)
        code.update(cx, |s, cx| s.set_value("", window, cx));
        let Some(address) = self.res_network().read(|app| {
            app.hosts
                .remotes
                .get(&host.remote)
                .map(|r| r.way())
        }) else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = self.res_runtime().spawn(SignIn::start(address, msg, here, tx));
        let visit = self.hp().visit.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let started = task.await;
            let ok = weak
                .update(cx, |this, cx| {
                    if !this.accepts_settings(&visit) { return false; }
                    let Some(SubDialog::Account(f)) = this.hp_mut().sub_dialog.as_mut() else {
                        return false;
                    };
                    if !f.card.as_ref().is_some_and(|card| card.belongs_to(&attempt)) {
                        return false;
                    }
                    match started {
                        Ok(Ok(s)) => {
                            f.sign_in = Some(Arc::new(tokio::sync::Mutex::new(s)));
                            true
                        }
                        Ok(Err(e)) => {
                            if let Some(card) = f.card.as_mut() {
                                card.ended(Err(&e));
                            }
                            cx.notify();
                            false
                        }
                        Err(e) => {
                            let e = e.to_string();
                            if let Some(card) = f.card.as_mut() {
                                card.ended(Err(&e));
                            }
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            while let Some(event) = rx.recv().await {
                let done = weak
                    .update_in(cx, |this, window, cx| {
                        if !this.accepts_settings(&visit) { return true; }
                        let hk = host.key.clone();
                        let Some(SubDialog::Account(f)) = this.hp_mut().sub_dialog.as_mut() else {
                            return true;
                        };
                        let Some(card) = f.card.as_mut().filter(|card| card.belongs_to(&attempt)) else {
                            return true;
                        };
                        let mut end = false;
                        let mut close = false;
                        let mut reply_taken = None;
                        match event {
                            SignInEvent::Line(line) => {
                                let asked = card.code_box;
                                card.heard(&line);
                                // (its box there now: typed into at once)
                                if card.code_box && !asked {
                                    code.update(cx, |s, cx| s.focus(window, cx));
                                }
                            }
                            SignInEvent::Login(login) => card.login(&login),
                            SignInEvent::PortTaken => card.port_taken(),
                            SignInEvent::Page(m) => {
                                // (Codex took it: not to be sent again)
                                if card.pasted(&m) {
                                    code.update(cx, |s, cx| s.set_value("", window, cx));
                                }
                            }
                            SignInEvent::End(reply) => {
                                close = card.ended(reply.as_ref().map_err(String::as_str));
                                f.sign_in = None;
                                end = true;
                                reply_taken = Some(reply);
                            }
                        }
                        if let Some(url) = card.open.take() {
                            cx.open_url(&url);
                        }
                        if let Some(reply) = reply_taken {
                            this.subs_took(&hk, reply.as_ref().map_err(String::as_str));
                        }
                        if close {
                            this.sub_closed(cx);
                        }
                        cx.notify();
                        end
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Continue (or Enter) at the sign-in's box: the code, or Codex's address, passed to the sign-in on the host.
    fn sign_in_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SubDialog::Account(f)) = self.hp_mut().sub_dialog.as_mut() else { return };
        let (Some(sign_in), Some(card), code) = (f.sign_in.clone(), f.card.as_mut(), f.code.clone()) else { return };
        let text = code.read(cx).value().trim().to_owned();
        if text.is_empty() || !(card.code_box || card.address_box) || card.address_box && card.checking {
            return;
        }
        if card.address_box {
            card.address_sent();
            self.res_runtime().spawn(async move { sign_in.lock().await.callback(&text).await });
        } else {
            card.code_sent();
            self.res_runtime().spawn(async move { sign_in.lock().await.code(&text).await });
            code.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    // ---- the Hosts filter

    fn filter_picked(&self, setting: HostsKey) -> Picked {
        host_filter::picked(&self.settings_now(), setting, &self.picked_host_key(), false)
    }

    fn filter_shown(&self, setting: HostsKey) -> Vec<HostChoice> {
        host_filter::shown(&self.hosts_here(), &self.filter_picked(setting))
    }

    /// The Hosts filter's button and, open, its list: a click picks one alone, Shift/Ctrl/⌘ adds or takes out.
    fn hosts_filter(
        &mut self,
        setting: HostsKey,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hosts = self.hosts_here();
        let picked = self.filter_picked(setting);
        let label = host_filter::label(&hosts, &picked);
        let id = format!("filter-{setting:?}");
        let open = self.settings_drop().as_deref() == Some(id.as_str());
        let open_id: String = id.clone();
        let face = kit::drop_face(SharedString::from(format!("face-{id}")), label, None, look)
            .min_h(px(34.))
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("subscriptions.hosts", &[])).build(window, cx))
            .opens_on_press(open, cx.listener(move |this, _, window, cx| {
                *this.settings_drop() = if this.settings_drop().as_ref() == Some(&open_id) {
                    // (closed: what's typed goes back where it was, not to the search no longer shown)
                    this.res_list_closed(window, cx);
                    None
                } else {
                    // (its search emptied and typed into, as the sidebar's Hosts filter's)
                    this.res_list_opened(&say("subscriptions.search_hosts", &[]), window, cx);
                    Some(open_id.clone())
                };
                cx.notify();
            }));
        // (the one host list, the sidebar's: its search, the hosts its words match, the picked lit)
        let list = open.then(|| {
            let (order, _) = host_filter::menu_order(&hosts, &picked);
            let items: Vec<crate::host_list::Item> = order
                .iter()
                .map(|h| crate::host_list::Item { faint: None, key: h.key.clone(), name: h.name.clone(), icon: Some(kit::icon_path(h.icon())) })
                .collect();
            let lit: Vec<String> = match &picked {
                Picked::Keys(keys) => keys.clone(),
                Picked::All => vec![],
            };
            let on_pick: crate::resources::OnPick<Self> = std::rc::Rc::new(move |this: &mut Self, key: String, additive: bool, window: &mut Window, cx: &mut Context<Self>| {
                let keep = host_filter::click(&this.hosts_here(), &this.filter_picked(setting), &key, additive);
                this.save_settings(|s| setting.set(s, keep));
                if !additive {
                    *this.settings_drop() = None;
                }
                this.page_shown(window, cx);
                cx.notify();
            });
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(8.))
                    .child(crate::host_list::dropdown(&id, self.res_host_list(&id, items, &lit, true, on_pick, cx), look, 240.)),
            )
            .with_priority(2)
        });
        div()
            .relative()
            .child(face)
            .children(list)
            .into_any_element()
    }

    // ---- Subscriptions

    fn subs_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.filter_shown(HostsKey::Subscriptions);
        let same: Vec<_> = self.hp_mut().subs
            .iter()
            .filter_map(|s| s.host.clone())
            .collect();
        if same != shown {
            self.hp_mut().subs = shown.iter().cloned().map(HostSubs::new).collect();
        }
        // A recent request for another host cannot supply this host's list.
        // Only a real request starts the two-second freshness interval.
        let recent = same == shown && self.hp_mut().subs_listed
            .is_some_and(|at| at.elapsed().as_secs() < 2);
        if !recent {
            self.hp_mut().subs_listed = Some(Instant::now());
            for host in shown {
                self.subs_list(&host, cx);
            }
        }
        self.read_all_usage(cx);
    }

    fn subs_list(&mut self, host: &HostChoice, cx: &mut Context<Self>) {
        let h = host.clone();
        self.settings_call::<_, AccountsReply>(
            &host.remote,
            subs::list_msg(),
            cx,
            move |this, reply, cx| {
                let unread = match this
                    .hp_mut()
                    .subs
                    .iter_mut()
                    .find(|s| s.host.as_ref() == Some(&h))
                {
                    Some(section) => section.took(reply.as_ref().map_err(String::as_str)),
                    None => return,
                };
                this.read_usage(&h, unread, cx);
            },
        );
    }

    fn read_all_usage(&mut self, cx: &mut Context<Self>) {
        let hosts: Vec<HostChoice> = self.hp_mut().subs
            .iter()
            .filter_map(|s| s.host.clone())
            .collect();
        for host in hosts {
            let ids = self.hp_mut().subs
                .iter()
                .find(|s| s.host.as_ref() == Some(&host))
                .map(HostSubs::usage_ids)
                .unwrap_or_default();
            self.read_usage(&host, ids, cx);
        }
    }

    fn read_usage(&mut self, host: &HostChoice, keys: Vec<String>, cx: &mut Context<Self>) {
        let keys = match self.hp_mut().subs
            .iter_mut()
            .find(|s| s.host.as_ref() == Some(host))
        {
            Some(section) => section.to_read(keys),
            None => return,
        };
        for key in keys {
            let h = host.clone();
            let k = key.clone();
            self.settings_call::<_, AccountsReply>(
                &host.remote,
                subs::usage_msg(&key),
                cx,
                move |this, reply, _| {
                    if let Some(section) = this
                        .hp_mut()
                        .subs
                        .iter_mut()
                        .find(|s| s.host.as_ref() == Some(&h))
                    {
                        section.read(&k, reply.as_ref().map_err(String::as_str));
                    }
                },
            );
        }
    }

    fn subs_page(
        &mut self,
        look: Look,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let settings = self.settings_now();
        let view = subs::view(&settings);
        let pill = |label: String, on: bool| {
            div()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(if on {
                    look.fg.opacity(0.15)
                } else {
                    look.fg.opacity(0.07)
                })
                .child(label)
        };
        let by_host = div()
            .id("by-host")
            .cursor_pointer()
            .child(pill(say("new_session.host", &[]), view == View::Host))
            .on_click(cx.listener(|this, _, _, cx| {
                let v = subs::set_view(&this.settings_now(), View::Host);
                this.save_settings(|s| s.subscription_view = Some(v));
                cx.notify();
            }));
        let by_provider = div()
            .id("by-provider")
            .cursor_pointer()
            .child(pill(
                say("meta_settings.provider", &[]),
                view == View::Provider,
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                let v = subs::set_view(&this.settings_now(), View::Provider);
                this.save_settings(|s| s.subscription_view = Some(v));
                cx.notify();
            }));
        let mut sorts = kit::row().gap(px(1.));
        for (key, _) in subs::SORTS {
            let (label, on) = subs::sort_label(&settings, key);
            sorts = sorts.child(
                div()
                    .id(SharedString::from(format!("sort-{key}")))
                    .cursor_pointer()
                    .child(pill(label, on))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let v = subs::set_sort(&this.settings_now(), key);
                        this.save_settings(|s| s.subscription_sort = v);
                        cx.notify();
                    })),
            );
        }
        let add = kit::suggested(
            "add-subscription",
            say("subscriptions.add_subscription", &[]),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            let hosts = this.hosts_here();
            let first = this.filter_shown(HostsKey::Subscriptions).first().cloned();
            let at = first
                .and_then(|f| hosts.iter().position(|h| *h == f))
                .unwrap_or(0);
            this.sub_open(SubDialog::AddKind { host: at }, cx);
        }));
        let filter = self.hosts_filter(HostsKey::Subscriptions, look, cx);
        let bar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(18.))
            .child(
                kit::row()
                    .gap(px(8.))
                    .child(kit::dim(say("subscriptions.group_by", &[]), look))
                    .child(kit::row().gap(px(1.)).child(by_host).child(by_provider)),
            )
            .child(
                kit::row()
                    .gap(px(8.))
                    .child(kit::dim(say("subscriptions.sort_by", &[]), look))
                    .child(sorts),
            )
            .child(kit::row().gap(px(8.)).child(add).child(filter));
        let mut out = vec![bar.into_any_element()];
        let groups = subs::arrange(&self.hp_mut().subs, view, subs::sort(&settings));
        let shown = self.hp_mut().subs.len();
        // (its limits under its name where there's no room for both beside each other)
        let narrow = kit::dialog_width(SETTINGS_W, window) - 2. * PAGE_SIDE < subs::LEDGER_W as f32 + 230. * settings.scale(Scale::Text) as f32;
        let mut body = kit::column().gap(px(24.));
        for group in groups {
            let mut col = kit::column().gap(px(8.));
            if subs::heading_shown(&group.heading, shown) {
                col = col.child(match &group.heading {
                    Heading::Exhausted => {
                        kit::heading(say("subscriptions.exhausted", &[])).into_any_element()
                    }
                    Heading::Host(n) | Heading::Error(n) => div()
                        .text_size(px(18.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(n.clone())
                        .into_any_element(),
                    Heading::Provider { title, logo, .. } => kit::row()
                        .gap(px(8.))
                        .child(
                            kit::icon(kit::icon_path(&format!("baude-model-{logo}-symbolic")), 16.)
                                .text_color(look.fg),
                        )
                        .child(kit::heading(title.clone()))
                        .into_any_element(),
                    Heading::All => div().into_any_element(),
                });
            }
            let mut rows: Vec<AnyElement> = vec![];
            if let Some(error) = &group.error {
                rows.push(
                    kit::greyed(
                        kit::action_row(error.clone(), None, vec![], vec![], look),
                        true,
                    )
                    .into_any_element(),
                );
            }
            for (card, tag) in &group.cards {
                rows.push(self.card_row(card, *tag, narrow, look, cx));
            }
            col = col.child(kit::boxed(rows, look));
            body = body.child(col);
        }
        for section in &self.hp().subs {
            let rows: Vec<_> = section.missing_tools()
                .map(|dep| dep_row(dep, None, look, cx))
                .collect();
            if !rows.is_empty() {
                let title = if shown > 1 { section.name() } else { say("deps.title", &[]) };
                let key = section.host.as_ref().map(|h| h.key.as_str()).unwrap_or_default();
                body = body.child(div().id(SharedString::from(format!("missing-tools-{key}")))
                    .child(kit::group(Some(title.into()), None, rows, look)));
            }
        }
        out.push(body.into_any_element());
        out
    }

    fn card_row(
        &mut self,
        card: &Card,
        tag: bool,
        narrow: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut who = kit::row().gap(px(8.)).items_start().pt(px(4.)).child(
            kit::icon(
                kit::icon_path(&format!(
                    "baude-model-{}-symbolic",
                    subs::logo_of(&card.provider)
                )),
                16.,
            )
            .text_color(look.fg),
        );
        who = who.child(div().truncate().child(card.name.clone()));
        if tag {
            who = who.child(kit::host_tag(card.host.clone(), look));
        }
        if card.disabled {
            who = who.child(kit::dim(say("subscriptions.disabled", &[]), look));
        }
        let bars = card.lines.as_ref().map(|lines| {
            div()
                .map(|d| if narrow { d.w_full() } else { d.w(px(subs::LEDGER_W as f32)).flex_shrink(1.) })
                .when(card.stale, |d| d.opacity(subs::stale_opacity() as f32))
                .child(limit_grid(lines, false, look))
        });
        let id = format!("card-{}-{}", card.host_key, card.key);
        let open = self.settings_drop().as_deref() == Some(id.as_str());
        let open_id: String = id.clone();
        let more = div()
            .id(SharedString::from(format!("more-{id}")))
            .p(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(look.fg.opacity(0.08)))
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("subscriptions.more_tip", &[])).build(window, cx))
            .child(kit::icon("adwaita/view-more-symbolic.svg", 16.).text_color(look.fg))
            .opens_on_press(open, cx.listener(move |this, _, _, cx| {
                *this.settings_drop() = if this.settings_drop().as_ref() == Some(&open_id) {
                    None
                } else {
                    Some(open_id.clone())
                };
                cx.notify();
            }));
        let menu = open.then(|| {
            let mut rows: Vec<AnyElement> = vec![];
            for (si, section) in card.menu().into_iter().enumerate() {
                if si > 0 {
                    rows.push(
                        div()
                            .h(px(1.))
                            .my(px(4.))
                            .bg(look.border)
                            .into_any_element(),
                    );
                }
                for item in section {
                    let (c, action) = (card.clone(), item.action);
                    rows.push(
                        kit::option_row(
                            SharedString::from(format!("{id}-{:?}", item.action)),
                            item.label.clone(),
                            None,
                            item.check == Some(true),
                            look,
                        )
                        .cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                            *this.settings_drop() = None;
                            this.card_action(&c, action, window, cx);
                        }))
                        .into_any_element(),
                    );
                }
            }
            // (under ⋮, its right edge at ⋮'s: within the card, as the card's the page's rightmost thing)
            div().absolute().top_full().right_0().child(
                deferred(
                    anchored()
                        .anchor(gpui::Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(kit::drop_list("list-card-actions", rows, look, 250.)),
                )
                .with_priority(2),
            )
        });
        let more = div().relative().child(more).children(menu);
        let line = kit::row().w_full().items_start().gap(px(12.)).child(who.flex_1().min_w_0());
        let card = kit::column().w_full().px(px(12.)).py(px(10.)).gap(px(8.));
        if narrow { card.child(line.child(more)).children(bars) } else { card.child(line.children(bars).child(more)) }.into_any_element()
    }

    fn card_action(
        &mut self,
        card: &Card,
        action: CardAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.hp_mut().subs
            .iter()
            .filter_map(|s| s.host.clone())
            .find(|h| h.key == card.host_key)
        else {
            return;
        };
        match action {
            CardAction::Disable | CardAction::AutoDisable | CardAction::AutoResume => {
                let Some(msg) = card.switch(action) else {
                    return;
                };
                let h = host.clone();
                self.settings_call::<_, AccountsReply>(&host.remote, msg, cx, move |this, reply, cx| {
                    if let Some(e) = reply
                        .as_ref()
                        .err()
                        .map(String::as_str)
                        .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()))
                    {
                        let e = e.to_owned();
                        this.res_toast(e, cx);
                    }
                    if let Some(section) = this
                        .hp_mut()
                        .subs
                        .iter_mut()
                        .find(|s| s.host.as_ref() == Some(&h))
                    {
                        section.took(reply.as_ref().map_err(String::as_str));
                    }
                });
            }
            CardAction::Rename => self.account_form(
                &host,
                FormKind::Rename,
                &card.provider,
                card.account.clone(),
                window,
                cx,
            ),
            CardAction::SignInAgain => {
                let kind = card.account.as_ref().map_or(FormKind::SignInAgain, FormKind::again);
                self.account_form(
                    &host,
                    kind,
                    &card.provider,
                    card.account.clone(),
                    window,
                    cx,
                );
            }
            CardAction::Remove => {
                let heading = say("subscriptions.remove_heading", &[("name", card.name.clone().into())]);
                self.sub_open(SubDialog::Remove { heading, host, id: card.account_id().to_owned() }, cx);
            }
        }
    }

    /// A subscriptions section's answer taken (from a dialog's request).
    fn subs_took(&mut self, host_key: &str, reply: Result<&AccountsReply, &str>) {
        if let Some(section) = self.hp_mut().subs
            .iter_mut()
            .find(|s| s.host.as_ref().is_some_and(|h| h.key == host_key))
        {
            section.took(reply);
        }
    }

    // ---- Dependencies

    fn deps_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.filter_shown(HostsKey::Deps);
        let same: Vec<_> = self.hp_mut().deps.iter().map(|d| d.host.clone()).collect();
        if same != shown {
            self.hp_mut().deps = shown
                .iter()
                .cloned()
                .map(|host| DepsHost { host, reply: None })
                .collect();
            self.hp_mut().deciders = None;
            self.hp_mut().deps_asked = None;
        }
        if self.hp_mut().decider_name.is_none() {
            self.hp_mut().decider_name = Some(input(&say("common.name", &[]), "", window, cx));
            let url = input(&say("deciders.url", &[]), deps_page::DECIDER_URL, window, cx);
            // (Enter in its URL adds it, as GTK's)
            cx.subscribe_in(&url, window, |this, _, ev: &gpui_kit::input::InputEvent, _, cx| {
                if matches!(ev, gpui_kit::input::InputEvent::PressEnter { .. }) {
                    this.decider_add(cx);
                }
            })
            .detach();
            self.hp_mut().decider_url = Some(url);
        }
        if self.hp_mut().deps_asked
            .is_some_and(|at| at.elapsed().as_secs() < deps_page::ASKED_S)
        {
            return;
        }
        self.hp_mut().deps_asked = Some(std::time::Instant::now());
        for host in shown.iter() {
            let key = host.key.clone();
            self.settings_call::<_, DepsReply>(
                &host.remote,
                deps_page::deps_msg(),
                cx,
                move |this, reply, _| {
                    if let Some(d) = this.hp_mut().deps.iter_mut().find(|d| d.host.key == key) {
                        d.reply = Some(reply.map(|mut reply| {
                            if d.host.local() {
                                baude_voice::dependencies::append(&mut reply);
                            }
                            reply
                        }));
                    }
                },
            );
        }
        self.decider_ask(deps_page::deciders_msg(), cx);
    }

    /// The decider in the Name and URL boxes added.
    fn decider_add(&mut self, cx: &mut Context<Self>) {
        let (Some(name), Some(url)) = (self.hp_mut().decider_name.clone(), self.hp_mut().decider_url.clone()) else { return };
        let n = name.read(cx).value().trim().to_owned();
        let u = url.read(cx).value().trim().to_owned();
        self.decider_ask(deps_page::decider_add(&n, &u), cx);
    }

    fn decider_ask(&mut self, msg: Deciders, cx: &mut Context<Self>) {
        let Some(first) = self.hp_mut().deps.first().map(|d| d.host.clone()) else {
            return;
        };
        let listing = msg.what.is_none();
        let destination = first.remote.clone();
        self.settings_call::<_, DecidersReply>(&destination, msg, cx, move |this, reply, cx| {
            // The first selected host owns Deciders. A delayed response from
            // the previous selection cannot replace its list or finish a form.
            if this.hp().deps.first().map(|d| &d.host) != Some(&first) {
                return;
            }
            if listing {
                this.hp_mut().deciders = Some(reply);
                return;
            }
            let loaded = this.hp_mut().deciders.as_ref().is_some_and(Result::is_ok);
            if let Err(e) = &reply
                && loaded
            {
                this.res_toast(e.clone(), cx);
                return;
            }
            if let Ok(r) = &reply
                && let Some(e) = &r.error
            {
                this.res_toast(e.clone(), cx);
            } else if reply.as_ref().is_ok_and(|r| r.what == Some(client_core::wire::types::DecidersReplyWhat::Add)) {
                this.hp_mut().decider_added = true;
            }
            this.hp_mut().deciders = Some(reply);
        });
    }

    fn deps_page(
        &mut self,
        look: Look,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let filter = self.hosts_filter(HostsKey::Deps, look, cx);
        let mut out = vec![
            kit::row()
                .w_full()
                .justify_end()
                .child(filter)
                .into_any_element(),
        ];
        let many = self.hp_mut().deps.len() > 1;
        let mut voice_at = None;
        for d in &self.hp_mut().deps {
            if many {
                out.push(kit::heading(d.host.name.clone()).into_any_element());
            }
            let Some(reply) = &d.reply else { continue };
            match reply {
                Err(e) => {
                    out.push(
                        kit::group(
                            None,
                            None,
                            vec![
                                kit::greyed(
                                    kit::action_row(e.clone(), None, vec![], vec![], look),
                                    true,
                                )
                                .into_any_element(),
                            ],
                            look,
                        )
                        .into_any_element(),
                    );
                }
                Ok(reply) => {
                    for (title, deps) in deps_page::grouped(reply, d.host.local()) {
                        if d.host.local() && title == say("deps.voice", &[]) {
                            voice_at = Some(out.len());
                        }
                        let rows = deps
                            .iter()
                            .map(|dep| dep_row(dep, None, look, cx))
                            .collect();
                        out.push(kit::group(Some(title.into()), None, rows, look).into_any_element());
                    }
                }
            }
        }
        if voice_at.is_some() && std::mem::take(&mut self.hp_mut().show_voice) {
            self.hp_mut().voice_at = voice_at;
        }
        // Deciders
        let mut rows: Vec<AnyElement> = vec![];
        if let Some(reply) = self.hp_mut().deciders.clone() {
            match &reply {
                Err(err) => {
                    rows.push(
                        kit::greyed(
                            kit::action_row(err.clone(), None, vec![], vec![], look),
                            true,
                        )
                        .into_any_element(),
                    );
                }
                Ok(reply) => {
                    for dec in deps_page::deciders(reply) {
                        let id = dec.id.clone();
                        let (t, r) = (id.clone(), id.clone());
                        let test = kit::icon_button(SharedString::from(format!("test-{id}")), "adwaita/view-refresh-symbolic.svg", say("deciders.test", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.decider_ask(deps_page::decider_test(&t), cx)
                            }));
                        let remove = kit::icon_button(SharedString::from(format!("rm-{id}")), "adwaita/user-trash-symbolic.svg", say("common.remove", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.decider_ask(deps_page::decider_remove(&r), cx)
                            }));
                        rows.push(
                            kit::action_row(
                                dec.name.clone().unwrap_or_else(|| id.clone()),
                                None,
                                vec![],
                                vec![
                                    kit::dim(deps_page::decider_status(&dec), look)
                                        .into_any_element(),
                                    test.into_any_element(),
                                    remove.into_any_element(),
                                ],
                                look,
                            )
                            .into_any_element(),
                        );
                    }
                }
            }
        }
        if let (Some(name), Some(url)) = (
            self.hp_mut().decider_name.clone(),
            self.hp_mut().decider_url.clone(),
        ) {
            if std::mem::take(&mut self.hp_mut().decider_added) {
                name.update(cx, |s, cx| s.set_value("", window, cx));
            }
            // (each box's row titled, as GTK's: what's typed in it never left without a name)
            rows.push(
                kit::action_row(
                    say("common.name", &[]),
                    None,
                    vec![],
                    vec![div().flex_1().child(Input::new(&name)).into_any_element()],
                    look,
                )
                .into_any_element(),
            );
            rows.push(
                kit::action_row(
                    say("deciders.url", &[]),
                    None,
                    vec![],
                    vec![div().flex_1().child(Input::new(&url)).into_any_element()],
                    look,
                )
                .into_any_element(),
            );
            let add = kit::row()
                .id("decider-add")
                .w_full()
                .min_h(px(kit::ROW_MIN_H))
                .justify_center()
                .gap(px(8.))
                .cursor_pointer()
                .child(kit::icon("adwaita/list-add-symbolic.svg", 16.).text_color(look.fg))
                .child(say("deciders.add", &[]))
                .on_click(cx.listener(move |this, _, _, cx| this.decider_add(cx)));
            rows.push(add.into_any_element());
        }
        let _ = window;
        out.push(
            kit::group(Some(say("deciders.title", &[]).into()), None, rows, look)
                .into_any_element(),
        );
        out
    }

    // ---- Telemetry

    fn telemetry_shown(&mut self, cx: &mut Context<Self>) {
        let host = self.picked_host();
        if self.hp_mut().telemetry_host.as_ref() != Some(&host) {
            self.hp_mut().telemetry_pending = None;
            self.hp_mut().telemetry = tp::Telemetry::new();
            self.hp_mut().telemetry.host_models = self.res_network().read(|app| {
                app.hosts
                    .remotes
                    .get(&host.remote)
                    .and_then(|r| r.info.as_ref())
                    .map(models::models_from_info)
                    .unwrap_or_default()
            });
            self.hp_mut().telemetry_host = Some(host);
            self.hp_mut().freezes_seen = None;
            for msg in tp::Telemetry::first_reads() {
                self.telemetry_read(msg, cx);
            }
        }
        self.freezes_read(cx);
    }

    /// Baude's freezes on this machine, on its page (no other's are known here), if there's been one since last read.
    fn freezes_read(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.hp().telemetry_host.clone() else { return };
        let here = self.res_network().read(|app| app.hosts.remotes.get(&host.remote).is_some_and(|r| r.mine()));
        let Some(path) = client_core::freezes::path("baude").filter(|_| here && cfg!(target_os = "macos")) else { return };
        let was = self.hp().freezes_seen;
        let task = self.res_runtime().spawn_blocking(move || {
            let seen = client_core::freezes::seen(&path);
            (Some(seen) != was).then(|| (seen, client_core::freezes::read(&path)))
        });
        cx.spawn(async move |weak, cx| {
            let Ok(Some((seen, freezes))) = task.await else { return };
            let _ = weak.update(cx, |this, cx| {
                if this.hp().telemetry_host.as_ref() == Some(&host) {
                    this.hp_mut().freezes_seen = Some(seen);
                    this.hp_mut().telemetry.took_freezes(&freezes);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn telemetry_tick(&mut self, cx: &mut Context<Self>) {
        let reads = self.hp_mut().telemetry.tick_reads();
        for msg in reads {
            self.telemetry_read(msg, cx);
        }
        self.freezes_read(cx);
    }

    /// A Telemetry switch turned: its row greyed till this change (not any other read) is answered, or fails.
    fn telemetry_set(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        let Some(host) = self.hp_mut().telemetry_host.clone() else { return };
        self.hp_mut().telemetry_pending = Some(key);
        let client = self.res_network().client(&host.remote);
        let msg = tp::set_msg(key, on);
        let m = msg.clone();
        let task = self.res_runtime().spawn(async move { msg.send(client).await });
        let visit = self.hp().visit.clone();
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |this, cx| {
                if !this.accepts_settings(&visit) || this.hp().telemetry_host.as_ref() != Some(&host) {
                    return;
                }
                if let Ok(reply) = &reply {
                    this.hp_mut().telemetry.took(&m, reply);
                }
                if this.hp_mut().telemetry_pending == Some(key) {
                    this.hp_mut().telemetry_pending = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn telemetry_read(&mut self, msg: TelemetryRequest, cx: &mut Context<Self>) {
        let Some(host) = self.hp_mut().telemetry_host.clone() else {
            return;
        };
        let client = self.res_network().client(&host.remote);
        let m = msg.clone();
        let task = self.res_runtime().spawn(async move { msg.send(client).await });
        let visit = self.hp().visit.clone();
        cx.spawn(async move |weak, cx| {
            let Ok(reply) = task.await else { return };
            let _ = weak.update(cx, |this, cx| {
                if !this.accepts_settings(&visit) || this.hp().telemetry_host.as_ref() != Some(&host) {
                    return;
                }
                this.hp_mut().telemetry.took(&m, &reply);
                cx.notify();
            });
        })
        .detach();
    }

    fn telemetry_page(&mut self, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let host = self.hp_mut().telemetry_host
            .clone()
            .unwrap_or_else(|| self.picked_host());
        let mut top = vec![
            kit::action_row(
                say("new_session.host", &[]),
                None,
                vec![],
                vec![kit::dim(host.name.clone(), look).into_any_element()],
                look,
            )
            .into_any_element(),
        ];
        for r in self.hp_mut().telemetry.switches() {
            if let Some(el) = self.tp_row(&r, look, cx) {
                top.push(el);
            }
        }
        let mut out = vec![kit::group(None, None, top, look).into_any_element()];
        for (key, title, rows) in self.hp_mut().telemetry.shown() {
            let boxed = rows.len() == 1 && matches!(rows[0], Row::Boxed(_) | Row::Procs(_));
            let els: Vec<AnyElement> = rows
                .iter()
                .filter_map(|r| self.tp_row(r, look, cx))
                .collect();
            let _ = key;
            if boxed {
                let mut g = kit::column().gap(px(12.));
                if let Some(t) = title {
                    g = g.child(kit::heading(t));
                }
                out.push(g.children(els).into_any_element());
            } else {
                out.push(kit::group(title.map(Into::into), None, els, look).into_any_element());
            }
        }
        out
    }

    fn tp_row(&mut self, row: &Row, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(match row {
            Row::Plain {
                title,
                values,
                sensitive,
                mono,
                logo,
                tip,
                fit,
                subtitle,
            } => {
                let prefix = logo
                    .iter()
                    .map(|l| {
                        kit::icon(kit::icon_path(l), tp::LOGO_PX as f32)
                            .text_color(look.fg)
                            .into_any_element()
                    })
                    .collect();
                // (a long value cut in its middle, the whole of it its tip, as GTK's (60 characters))
                let suffix = values
                    .iter()
                    .filter(|v| !v.is_empty())
                    .enumerate()
                    .map(|(i, v)| {
                        if *fit {
                            tipped(
                                kit::dim(client_core::meta_settings::middle(v, 60), look),
                                format!("tp-fit-{title}-{i}"),
                                Some(v.clone()),
                                false,
                            )
                        } else {
                            kit::dim(v.clone(), look).into_any_element()
                        }
                    })
                    .collect();
                let r = kit::action_row(
                    title.clone(),
                    subtitle.clone().map(Into::into),
                    prefix,
                    suffix,
                    look,
                )
                .when(*mono, |r| r.font_family("monospace"));
                tipped(kit::greyed(r, !sensitive), format!("tp-row-{title}"), tip.clone(), true)
            }
            Row::Expander {
                title,
                subtitle,
                logo,
                suffix,
                children,
                expanded,
                key,
                tip,
                ..
            } => {
                let id = format!("exp-{key}");
                let open = self.hp().expanded.contains(&id) != *expanded;
                let prefix = logo
                    .iter()
                    .map(|l| {
                        kit::icon(kit::icon_path(l), tp::LOGO_PX as f32)
                            .text_color(look.fg)
                            .into_any_element()
                    })
                    .collect();
                let mut sfx: Vec<AnyElement> = suffix
                    .iter()
                    .map(|s| kit::dim(s.clone(), look).into_any_element())
                    .collect();
                sfx.push(
                    kit::icon("adwaita/pan-down-symbolic.svg", 14.)
                        .text_color(look.fg)
                        .when(!open, |i| i.opacity(0.7))
                        .into_any_element(),
                );
                let id2 = id.clone();
                let head = kit::action_row(
                    title.clone(),
                    subtitle.clone().map(Into::into),
                    prefix,
                    sfx,
                    look,
                )
                .id(SharedString::from(id.clone()))
                .cursor_pointer()
                .when_some(tip.clone(), |el, tip| {
                    el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.hp_mut().expanded.remove(&id2) {
                        this.hp_mut().expanded.insert(id2.clone());
                    }
                    cx.notify();
                }));
                let mut col = kit::column().w_full().child(head);
                if open {
                    for c in children {
                        if let Some(el) = self.tp_row(c, look, cx) {
                            col = col
                                .child(div().h(px(1.)).bg(look.border.opacity(0.6)))
                                .child(div().pl(px(24.)).child(el));
                        }
                    }
                }
                col.into_any_element()
            }
            Row::Switch {
                title,
                key,
                on,
                sensitive,
                visible,
                tip,
            } => {
                if !visible {
                    return None;
                }
                let (k, now) = (*key, *on);
                // (its change asked, the answer not in: greyed meanwhile, as GTK's)
                let sensitive = &(*sensitive && self.hp_mut().telemetry_pending != Some(k));
                let sw = kit::switch(SharedString::from(format!("tsw-{key}")), now, look).tab_stop(*sensitive).when(
                    *sensitive,
                    |s| {
                        s.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            this.telemetry_set(k, !now, cx)
                        }))
                    },
                );
                tipped(
                    kit::greyed(
                        kit::action_row(
                            title.clone(),
                            None,
                            vec![],
                            vec![sw.into_any_element()],
                            look,
                        ),
                        !sensitive,
                    ),
                    format!("tp-sw-{key}"),
                    tip.clone(),
                    true,
                )
            }
            Row::Boxed(rows) => {
                let els = rows
                    .iter()
                    .filter_map(|r| self.tp_row(r, look, cx))
                    .collect();
                kit::boxed(els, look).into_any_element()
            }
            Row::Grid { days } => token_grid(days, look).into_any_element(),
            Row::Procs(table) => self.proc_table(table, look, cx),
        })
    }

    fn proc_table(
        &mut self,
        table: &tp::ProcTable,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let head = |key: &'static str, title: String, sort: &str| {
            kit::row()
                .id(SharedString::from(format!("proc-sort-{key}")))
                .gap(px(2.))
                .cursor_pointer()
                .text_color(look.dim)
                .child(title)
                .when(sort == key, |r| {
                    r.child(kit::icon("adwaita/pan-down-symbolic.svg", 12.).text_color(look.dim))
                })
        };
        let cpu = head("cpu", say("telemetry.cpu_history", &[]), &table.sort).on_click(
            cx.listener(|this, _, _, cx| {
                this.hp_mut().telemetry.resort("cpu");
                cx.notify();
            }),
        );
        let rss = head("rss", say("telemetry.memory_history", &[]), &table.sort).on_click(
            cx.listener(|this, _, _, cx| {
                this.hp_mut().telemetry.resort("rss");
                cx.notify();
            }),
        );
        let mut grid = kit::column().gap(px(4.)).px(px(12.)).py(px(8.)).child(
            kit::row()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .text_color(look.dim)
                        .child(say("telemetry.process", &[])),
                )
                .child(div().w(px(tp::SPARK_W as f32 + 70.)).child(cpu))
                .child(div().w(px(tp::SPARK_W as f32 + 70.)).child(rss)),
        );
        for line in &table.lines {
            grid = grid.child(
                kit::row()
                    .gap(px(12.))
                    .py(px(4.))
                    .child(
                        kit::row()
                            .flex_1()
                            .gap(px(10.))
                            .child(kit::icon(kit::icon_path(&line.logo), 16.).text_color(look.fg))
                            .child(div().truncate().child(line.name.clone())),
                    )
                    .child(
                        kit::row()
                            .w(px(tp::SPARK_W as f32 + 70.))
                            .gap(px(6.))
                            .child(spark(&line.cpu_points, look))
                            .child(div().flex_1().text_right().child(line.cpu.clone())),
                    )
                    .child(
                        kit::row()
                            .w(px(tp::SPARK_W as f32 + 70.))
                            .gap(px(6.))
                            .child(spark(&line.rss_points, look))
                            .child(div().flex_1().text_right().child(line.rss.clone())),
                    ),
            );
        }
        grid = grid
            .child(div().h(px(1.)).my(px(4.)).bg(look.border))
            .child(
                kit::row()
                    .gap(px(12.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(div().flex_1().child(say("telemetry.total", &[])))
                    .child(
                        div()
                            .w(px(tp::SPARK_W as f32 + 70.))
                            .text_right()
                            .child(table.total_cpu.clone()),
                    )
                    .child(
                        div()
                            .w(px(tp::SPARK_W as f32 + 70.))
                            .text_right()
                            .child(table.total_rss.clone()),
                    ),
            );
        kit::boxed(vec![grid.into_any_element()], look).into_any_element()
    }

    // ---- Access

    fn access_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.filter_shown(HostsKey::Access);
        self.hp_mut().access_listed = shown.clone();
        self.access_want(&shown, window, cx);
    }

    /// These hosts' rules asked for, to be drawn (access_row).
    fn access_want(&mut self, hosts: &[HostChoice], window: &mut Window, cx: &mut Context<Self>) {
        if self.hp().access_text.is_none() {
            self.hp_mut().access_text = Some(input("", "", window, cx));
        }
        for host in hosts {
            let known = &mut self.hp_mut().access;
            match known.iter_mut().find(|a| a.host.key == host.key) {
                Some(a) => a.host = host.clone(),
                None => known.push(AccessHost { host: host.clone(), state: None, error: None, keys: Default::default(), asked: 0, setting: 0 }),
            }
            self.access_load(host, cx);
        }
    }

    fn access_load(&mut self, host: &HostChoice, cx: &mut Context<Self>) {
        let key = host.key.clone();
        let Some(a) = self.access_of(&key) else { return };
        a.asked += 1;
        let n = a.asked;
        self.res_call_host::<_, AccessReply>(&host.remote, ar::access_msg(), cx, move |this, reply, cx| {
            let Some(a) = this.access_of(&key).filter(|a| a.asked == n) else { return };
            match reply {
                Ok(r) => a.now(ar::state_from_access(&r)),
                // (what's shown stays, as it was last read)
                Err(why) if a.state.is_some() => this.res_toast(why, cx),
                Err(why) => a.error = Some(why),
            }
        });
    }

    fn access_set(&mut self, host: &HostChoice, msg: AccessSet, cx: &mut Context<Self>) {
        let key = host.key.clone();
        let Some(a) = self.access_of(&key) else { return };
        a.asked += 1;
        a.setting += 1;
        self.res_call_host::<_, AccessSetReply>(&host.remote, msg, cx, move |this, reply, cx| {
            let Some(a) = this.access_of(&key) else { return };
            a.setting = a.setting.saturating_sub(1);
            match reply {
                Ok(r) => a.now(ar::state_from_set(&r)),
                // (refused: its pills as its rules still are)
                Err(why) => {
                    a.settle();
                    this.res_toast(ar::failed(&why), cx);
                }
            }
        });
    }

    fn access_of(&mut self, key: &str) -> Option<&mut AccessHost> {
        self.hp_mut().access.iter_mut().find(|a| a.host.key == key)
    }

    /// A host's rules as Meta's change left them.
    fn access_now(&mut self, host: &HostChoice, state: ar::State) {
        if let Some(a) = self.access_of(&host.key) {
            a.now(state);
        }
    }

    fn access_page(
        &mut self,
        look: Look,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let filter = self.hosts_filter(HostsKey::Access, look, cx);
        let mut out = vec![
            kit::row()
                .w_full()
                .justify_end()
                .child(filter)
                .into_any_element(),
        ];
        let listed = self.hp().access_listed.clone();
        let many = listed.len() > 1;
        for host in listed {
            let Some((state, error)) = self.hp().access.iter().find(|a| a.host.key == host.key).map(|a| (a.state.clone(), a.error.clone())) else {
                continue;
            };
            if many {
                out.push(kit::heading(host.name.clone()).into_any_element());
            }
            let mut rows: Vec<AnyElement> = vec![];
            if let Some(e) = error {
                rows.push(
                    kit::greyed(kit::action_row(e, None, vec![], vec![], look), true)
                        .into_any_element(),
                );
            }
            rows.extend(ar::capabilities().into_iter().filter_map(|cap| self.access_row(&host, cap, None, look, cx)));
            out.push(kit::group(None, None, rows, look).into_any_element());
            if let Some(state) = state {
                let mut grows: Vec<AnyElement> = vec![];
                for name in state.groups.keys() {
                    let (n, h) = (name.clone(), host.clone());
                    let row = kit::action_row(
                        name.clone(),
                        Some(state.group_line(name).into()),
                        vec![],
                        vec![
                            kit::icon("adwaita/go-next-symbolic.svg", 16.)
                                .text_color(look.fg)
                                .into_any_element(),
                        ],
                        look,
                    )
                    .id(SharedString::from(format!("group-{}-{name}", host.key)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_group(&h, Some(&n), window, cx)
                    }));
                    grows.push(row.into_any_element());
                }
                if state.editable {
                    let h = host.clone();
                    grows.push(
                        kit::row()
                            .id(SharedString::from(format!("new-group-{}", host.key)))
                            .w_full()
                            .min_h(px(kit::ROW_MIN_H))
                            .justify_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .child(say("access.new_group", &[]))
                            .child(
                                kit::icon("adwaita/list-add-symbolic.svg", 16.).text_color(look.fg),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_group(&h, None, window, cx)
                            }))
                            .into_any_element(),
                    );
                }
                out.push(
                    kit::group(Some(say("access.groups", &[]).into()), None, grows, look)
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// A capability's rules on a host, a field each, once it's answered: its name beside them, or `over` them.
    fn access_row(&mut self, host: &HostChoice, cap: &str, over: Option<String>, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let known = self.hp().access.iter().find(|a| a.host.key == host.key)?;
        let (state, keys) = (known.state.clone().filter(|s| s.has(cap))?, known.keys.clone());
        let mut lines = kit::column().flex_1().min_w_0().gap(px(4.));
        for rule in ar::rules_of(cap) {
            let pills = keys.get(&rule).cloned().unwrap_or_default();
            let field = self.access_field(host, &rule, &pills, &state, false, look, cx);
            let side = ar::side(&rule);
            // (over its fields, its name lines nothing up beside them: no room kept for a side it hasn't)
            let side = (over.is_none() || !side.is_empty()).then(|| div().w(px(48.)).flex_none().text_color(look.dim).child(side));
            lines = lines.child(kit::row().gap(px(8.)).children(side).child(field));
        }
        let row = match over {
            Some(title) => kit::column().gap(px(6.)).child(title),
            None => kit::row().items_start().gap(px(12.)).child(div().w(px(150.)).pt(px(8.)).truncate().child(ar::named(cap))),
        };
        Some(row.px(px(12.)).py(px(6.)).child(lines).into_any_element())
    }

    /// Rows Meta showed: a capability's rules on each of these hosts, or why a host's can't be read.
    fn access_rows(&mut self, hosts: &[HostChoice], cap: &str, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        hosts
            .iter()
            .filter_map(|host| {
                let title = say("access.setting", &[("host", host.name.as_str().into()), ("capability", ar::named(cap).as_str().into())]);
                let why = self.hp().access.iter().find(|a| a.host.key == host.key).and_then(|a| a.error.clone());
                match why {
                    Some(why) => Some(kit::greyed(kit::action_row(title, Some(why.into()), vec![], vec![], look), true).into_any_element()),
                    None => self.access_row(host, cap, Some(title), look, cx),
                }
            })
            .collect()
    }

    /// A rule's email-To field: its pills with ×, Everybody accent, none Nobody; clicked, typing lists who may be added.
    #[allow(clippy::too_many_arguments)]
    fn access_field(
        &mut self,
        host: &HostChoice,
        rule: &str,
        keys: &[String],
        state: &ar::State,
        chat: bool,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let typing = self.hp_mut().access_typing.as_ref() == Some(&(host.key.clone(), rule.to_owned()));
        // (not typed in: its pills on one line, as many as fit, then "<n> more" for the rest;
        // typed in, all of them, wrapped. How many fit is measured as it's laid out: one not measured at this width
        // drawn whole once, then folded)
        // (each place it's drawn its own: Settings', a chat's Access dialog over it, another window's, each its width)
        let fold_key = format!("{}\u{0}{rule}\u{0}{chat}\u{0}{:?}", host.key, cx.entity_id());
        let folding = !typing && keys.len() > 1;
        let shown = if folding {
            self.hp()
                .access_fold
                .borrow()
                .get(&fold_key)
                .filter(|(_, _, of)| *of == keys.len())
                .map_or(keys.len(), |(_, n, _)| (*n).min(keys.len()))
        } else {
            keys.len()
        };
        let hidden = keys.len() - shown;
        // (what this draw's pills came to: on the first line, of all drawn)
        let line_one = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let seen = std::rc::Rc::clone(&line_one);
        let mut field = div()
            .on_children_prepainted(move |bounds, _, _| {
                let first = bounds.first().map(|b| b.origin.y);
                seen.set(bounds.iter().take_while(|b| Some(b.origin.y) == first).count());
            })
            .id(SharedString::from(format!("field-{}-{rule}", host.key)))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .flex_1()
            // (an entry's fill, accent_color's ring while typed in, faded when locked)
            .min_h(px(28.))
            .px(px(4.))
            .py(px(3.))
            .rounded(px(6.))
            .bg(look.fg.opacity(0.1))
            .border_2()
            .border_color(if typing {
                look.ring.opacity(0.5)
            } else {
                look.border.opacity(0.0)
            })
            .when(!state.editable, |f| f.opacity(0.55));
        for key in keys.iter().take(shown) {
            let name = ar::pill_name(key, &state.members);
            let everybody = key == ar::EVERYBODY;
            // (.access-pill; Everybody and Same as Host .access-all: accent_bg_color's tint under accent_color's
            // words and icon, which a theme can set apart, as Christmas's red and gold)
            let all = everybody || key == ar::SAME;
            let mut pill = kit::row()
                .gap(px(4.))
                .pl(px(if all { 7. } else { 3. }))
                .pr(px(if state.editable { 1. } else { 10. }))
                .py(px(1.))
                .min_h(px(22.))
                .rounded_full()
                .bg(if all {
                    look.accent.opacity(0.22)
                } else {
                    look.fg.opacity(0.1)
                })
                .text_color(if all { look.ring } else { look.fg });
            pill = if all {
                pill.child(
                    kit::icon(
                        if everybody {
                            "adwaita/system-users-symbolic.svg"
                        } else {
                            "adwaita/network-server-symbolic.svg"
                        },
                        16.,
                    )
                    .text_color(look.ring),
                )
            } else {
                pill.child(crate::side_pages::git::avatar(&name, None, 18.))
            };
            pill = pill.child(name.clone());
            if state.editable {
                let (h, r, k, keys2, chat2) = (
                    host.clone(),
                    rule.to_owned(),
                    key.clone(),
                    keys.to_vec(),
                    chat,
                );
                pill = pill.child(
                    div()
                        .id(SharedString::from(format!("x-{}-{rule}-{key}", host.key)))
                        .cursor_pointer()
                        // (a flat round button in the window's ink, 20 px)
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .text_color(look.fg)
                        .hover(|st| st.bg(look.fg.opacity(0.1)))
                        .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("common.remove", &[])).build(window, cx))
                        .child(kit::icon("adwaita/window-close-symbolic.svg", 12.).text_color(look.fg))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.access_change(&h, &r, ar::remove(&keys2, &k), chat2, cx);
                        })),
                );
            }
            field = field.child(pill);
        }
        if hidden > 0 {
            field = field.child(
                kit::row()
                    .px(px(8.))
                    .py(px(1.))
                    .min_h(px(22.))
                    .rounded_full()
                    .bg(look.fg.opacity(0.06))
                    .text_color(look.fg.opacity(0.75))
                    .child(ar::n_more(hidden)),
            );
        }
        if keys.is_empty() && !typing {
            field = field.child(kit::dim(say("access.nobody", &[]), look));
        }
        if typing && let Some(input) = self.hp_mut().access_text.clone() {
            // (its keys, as GTK's: ↑ ↓ through what's offered, Return or Tab adds the one picked, Esc closes the list,
            // Backspace in an empty box takes the last pill off)
            let (members, keys_now, h, r) = (state.members.clone(), keys.to_vec(), host.clone(), rule.to_owned());
            let offered = move |this: &Self, cx: &gpui::App| {
                let typed = this.hp().access_text.as_ref().map(|i| i.read(cx).value().to_string()).unwrap_or_default();
                (ar::offered(&keys_now, &members, chat, &typed), typed)
            };
            let (o1, o2, o3) = (offered.clone(), offered.clone(), offered.clone());
            let (h1, r1, k1) = (h.clone(), r.clone(), keys.to_vec());
            let (h2, r2, k2) = (h.clone(), r.clone(), keys.to_vec());
            let (h3, r3, k3) = (h.clone(), r.clone(), keys.to_vec());
            field = field.child(
                div()
                    .min_w(px(80.))
                    .flex_1()
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::MoveDown, _, cx| {
                        let (found, typed) = o1(this, cx);
                        let n = found.len();
                        if n > 0 {
                            // (from the one lit: the first once something's typed, none before)
                            let lit = this.hp_mut().access_pick.filter(|i| *i < n).or((!typed.is_empty()).then_some(0));
                            this.hp_mut().access_pick = Some(lit.map_or(0, |i| (i + 1).min(n - 1)));
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::MoveUp, _, cx| {
                        this.hp_mut().access_pick = this.hp_mut().access_pick.and_then(|i| i.checked_sub(1));
                        cx.notify();
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::Enter, window, cx| {
                        this.access_take_pick(o2(this, cx), &h1, &r1, &k1, chat, window, cx);
                        cx.stop_propagation();
                    }))
                    // (Backspace in an empty box: the last pill off. The box's own Backspace runs before any key's
                    // listener, so it's caught as its action)
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::Backspace, _, cx| {
                        let empty = this.hp_mut().access_text.as_ref().is_none_or(|i| i.read(cx).value().is_empty());
                        if empty && let Some(last) = k3.last() {
                            this.access_change(&h3, &r3, ar::remove(&k3, last), chat, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                        match ev.keystroke.key.as_str() {
                            // (Tab takes the one picked; none picked, it moves on as Tab does)
                            "tab" if !ev.keystroke.modifiers.shift => {
                                if this.access_take_pick(o3(this, cx), &h2, &r2, &k2, chat, window, cx) {
                                    cx.stop_propagation();
                                }
                            }
                            "escape" => {
                                this.hp_mut().access_typing = None;
                                this.hp_mut().access_pick = None;
                                cx.notify();
                                cx.stop_propagation();
                            }
                            _ => {}
                        }
                    }))
                    .child(Input::new(&input).appearance(false).h_auto()),
            );
        }
        let (h, r) = (host.key.clone(), rule.to_owned());
        let editable = state.editable;
        field = field.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
            if editable {
                this.hp_mut().access_typing = Some((h.clone(), r.clone()));
                this.hp_mut().access_pick = None;
                cx.notify();
            }
        }));
        let list = typing.then(|| {
            let typed = self.hp_mut().access_text
                .as_ref()
                .map(|i| i.read(cx).value().to_string())
                .unwrap_or_default();
            let found = ar::offered(keys, &state.members, chat, &typed);
            // (what's typed changed: the pick forgotten, the first lit again, as GTK's list redrawn)
            if self.hp_mut().access_typed != typed {
                self.hp_mut().access_typed = typed.clone();
                self.hp_mut().access_pick = None;
            }
            let lit = self.hp_mut().access_pick.filter(|i| *i < found.len()).or((!typed.is_empty()).then_some(0));
            let mut rows: Vec<AnyElement> = vec![];
            for (n, (key, name)) in found.into_iter().enumerate() {
                let (h, r, keys2) = (host.clone(), rule.to_owned(), keys.to_vec());
                let k = key.clone();
                let prefix = if key == ar::EVERYBODY || key == ar::SAME {
                    kit::icon(
                        if key == ar::EVERYBODY {
                            "adwaita/system-users-symbolic.svg"
                        } else {
                            "adwaita/network-server-symbolic.svg"
                        },
                        16.,
                    )
                    .text_color(look.fg)
                    .into_any_element()
                } else {
                    crate::side_pages::git::avatar(&name, None, 24.)
                };
                rows.push(
                    kit::option_row(
                        SharedString::from(format!("offer-{}-{rule}-{key}", host.key)),
                        name,
                        Some(prefix),
                        lit == Some(n),
                        look,
                    )
                    .cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(input) = this.hp_mut().access_text.clone() {
                            input.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        this.hp_mut().access_typing = None;
                        this.hp_mut().access_pick = None;
                        this.access_change(&h, &r, ar::add(&keys2, &k), chat, cx);
                    }))
                    .into_any_element(),
                );
            }
            if rows.is_empty() && state.members.is_empty() {
                rows.push(
                    kit::dim(say("access.no_members", &[]), look)
                        .px(px(8.))
                        .py(px(4.))
                        .into_any_element(),
                );
            }
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(8.))
                    .child(kit::drop_list("list-access-keys", rows, look, 300.)),
            )
            .with_priority(2)
        });
        let (folds, total) = (std::rc::Rc::clone(&self.hp_mut().access_fold), keys.len());
        div()
            // (the field's width, and its first line, against what was kept: measured again as either changes)
            .on_children_prepainted(move |bounds, window, _| {
                if !folding {
                    return;
                }
                let Some(width) = bounds.first().map(|b| f32::from(b.size.width)) else { return };
                let on_line = line_one.get();
                let mut all = folds.borrow_mut();
                let kept = all.get(&fold_key).copied();
                let next = match kept {
                    // (wider, or pills added or taken off: drawn whole again, to be measured; narrower, what fitted as the
                    // start, fewer as "<n> more" wraps: not drawn whole on every frame of a resize)
                    Some((w, _, of)) if width > w + 1. || of != total => None,
                    Some((w, n, _)) if width < w - 1. => Some(n),
                    // (drawn whole: as many as the line held, less one for "<n> more" if they didn't all fit)
                    None => Some(if on_line >= total { total } else { on_line.saturating_sub(1).max(1) }),
                    // (folded: "<n> more" pushed to a line of its own, one fewer)
                    Some((_, n, _)) if n < total && on_line < n + 1 && n > 1 => Some(n - 1),
                    Some((_, n, _)) => Some(n),
                };
                let changed = match next {
                    None => all.remove(&fold_key).is_some(),
                    Some(n) => all.insert(fold_key.clone(), (width, n, total)) != Some((width, n, total)),
                };
                if changed {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .relative()
            .flex_1()
            .child(field)
            .children(list)
            .into_any_element()
    }

    /// Return or Tab in an Access field: the offer picked (the first, once something's typed) added, the box emptied.
    #[allow(clippy::too_many_arguments)]
    fn access_take_pick(
        &mut self,
        (found, typed): (Vec<(String, String)>, String),
        host: &HostChoice,
        rule: &str,
        keys: &[String],
        chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let at = self.hp_mut().access_pick.filter(|i| *i < found.len()).or((!typed.is_empty()).then_some(0));
        let Some((key, _)) = at.and_then(|i| found.get(i)) else { return false };
        let key = key.clone();
        if let Some(input) = self.hp_mut().access_text.clone() {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.hp_mut().access_pick = None;
        self.access_change(host, rule, ar::add(keys, &key), chat, cx);
        true
    }

    /// A field's pills changed: drawn at once, sent (access_set; a chat's own for a chat's dialog).
    fn access_change(
        &mut self,
        host: &HostChoice,
        rule: &str,
        keys: Vec<String>,
        chat: bool,
        cx: &mut Context<Self>,
    ) {
        let value = ar::rule_of(&keys);
        if chat {
            self.hp_chat_access(rule, value, cx);
            return;
        }
        if let Some(a) = self.hp_mut().access.iter_mut().find(|a| a.host.key == host.key) {
            a.keys.insert(rule.to_owned(), keys);
        }
        self.access_set(host, ar::set_msg(rule, value), cx);
        cx.notify();
    }

}

impl<T: HostPagesHost> HostPagesOps for T {}

/// A dependency's row: its name, then Installed / what's said, or its fix (Copy), or its install page.
pub fn dep_row<T: HostPagesHost>(
    dep: &Dep,
    title: Option<String>,
    look: Look,
    cx: &mut Context<T>,
) -> AnyElement {
    use gpui_kit::ActiveTheme as _;
    let name = title.unwrap_or_else(|| dep.name.clone());
    let suffix: Vec<AnyElement> = match deps_page::dep_end(dep) {
        DepEnd::Said(t) => vec![kit::dim(t, look).into_any_element()],
        DepEnd::Fix(fix) => {
            let copied = deps_page::copied(dep);
            let f2 = fix.clone();
            vec![
                div()
                    .max_w(px(320.))
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(fix)
                    .into_any_element(),
                kit::icon_button(SharedString::from(format!("copy-{}", dep.dep)), "adwaita/edit-copy-symbolic.svg", say("common.copy", &[]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(f2.clone()));
                    this.res_toast(copied.clone(), cx);
                }))
                .into_any_element(),
            ]
        }
        DepEnd::Link(link) => vec![
            div()
                .id(SharedString::from(format!("link-{name}")))
                .text_color(look.accent)
                .cursor_pointer()
                .child(say("deps.install_page", &[]))
                .link_menu(link.as_str())
                .on_click(move |_, _, cx| cx.open_url(&link))
                .into_any_element(),
        ],
        DepEnd::Nothing => vec![],
    };
    // (where it was found, under its name (BaudeInternal#633), selectable to copy: owner, 2026-12-13)
    let path = deps_page::dep_path(dep).map(|p| {
        div()
            .text_size(px(13.))
            .text_color(look.dim)
            // (kept by its path: the same name on two hosts, or in two groups, isn't one view)
            .child(crate::words::words(SharedString::from(format!("dep-path-{p}")), p))
            .into_any_element()
    });
    kit::action_row_el(name, path, vec![], suffix, look).into_any_element()
}

/// A card's usage: cells two (or one) to a line, headings, notes; or one line said.
pub fn limit_grid(lines: &Lines, in_menu: bool, look: Look) -> AnyElement {
    match lines {
        Lines::Said(text) => kit::dim(text.clone(), look).truncate().into_any_element(),
        Lines::Bars { columns, groups, notes } => {
            let columns = *columns;
            let compact = in_menu && columns == 2;
            let mut col = kit::column().gap(px(8.)).w_full();
            for (heading, cells) in groups {
                if let Some(h) = heading {
                    col = col.child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(h.clone()),
                    );
                }
                for chunk in cells.chunks(columns) {
                    let mut line = kit::row().gap(px(if compact { 12. } else { 20. })).w_full();
                    for cell in chunk {
                        let mut top = kit::row().gap(px(if compact { 4. } else { 6. })).child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_size(px(12.))
                                .child(cell.name.clone()),
                        );
                        if let Some(r) = &cell.resets {
                            top = top.child(
                                div()
                                    .text_size(px(if compact { 11. } else { 12. }))
                                    .text_color(look.dim)
                                    .child(r.clone()),
                            );
                        }
                        line = line.child(
                            kit::column()
                                .flex_1()
                                .gap(px(4.))
                                .child(top)
                                .child(kit::meter(cell.fraction, cell.percent.clone(), look)),
                        );
                    }
                    if chunk.len() < columns && !chunk.last().is_some_and(|c| c.lone) {
                        line = line.child(div().flex_1());
                    }
                    col = col.child(line);
                }
            }
            for note in notes {
                col = col.child(
                    div()
                        .text_size(px(12.))
                        .text_color(look.dim)
                        .child(note.clone()),
                );
            }
            col.into_any_element()
        }
    }
}

fn token_grid(days: &[tp::Day], look: Look) -> impl IntoElement {
    let most = days.iter().map(|d| d.tokens).fold(0.0, f64::max);
    let mut weeks = kit::row().gap(px(3.)).items_start();
    for week in days.chunks(7) {
        let mut col = kit::column().gap(px(3.));
        for d in week {
            let level = tp::level(d.tokens, most);
            let colour = if level > 0 {
                look.accent.opacity(tp::level_alpha(level) as f32)
            } else {
                look.fg.opacity(0.08)
            };
            // (each day's tokens its tip, as GTK's)
            let tip = d.tip.clone();
            col = col.child(
                div()
                    .id(SharedString::from(format!("tp-day-{}", d.day)))
                    .size(px(11.))
                    .bg(colour)
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)),
            );
        }
        weeks = weeks.child(col);
    }
    kit::row().w_full().justify_center().p(px(12.)).child(weeks)
}

fn spark(points: &[Option<(f64, f64)>], look: Look) -> impl IntoElement {
    let w = tp::SPARK_W as f32;
    let h = tp::SPARK_H as f32;
    let mut d = div().relative().w(px(w)).h(px(h));
    for p in points.iter().flatten() {
        let (x, y) = (1. + (w - 2.) * p.0 as f32, h - 2. - (h - 4.) * p.1 as f32);
        d = d.child(
            div()
                .absolute()
                .left(px(x - 1.))
                .top(px(y - 1.))
                .size(px(2.))
                .rounded_full()
                .bg(look.fg.opacity(0.9)),
        );
    }
    d
}

/// el with its tip, if it has one (shown as the pointer stays over it).
/// whole: a whole row's (its width the row's); else a part of one, as wide as it is.
fn tipped(el: impl IntoElement, id: String, tip: Option<String>, whole: bool) -> AnyElement {
    match tip.filter(|t| !t.is_empty()) {
        Some(tip) => div()
            .id(SharedString::from(id))
            .when(whole, |d| d.w_full())
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .child(el)
            .into_any_element(),
        None => el.into_any_element(),
    }
}
