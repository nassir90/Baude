//! Settings → Subscriptions as both desktop frontends draw it (subscriptionpage.py, subscriptionparts.py): each
//! picked host's Claude, Codex and Antigravity subscriptions as its accounts op says them, a ledger row each (its
//! provider's logo, name, host tag, Disabled; its limits as bars, two to a line; ⋮), grouped by host or provider,
//! sorted by usage or time to reset, the exhausted last; each card's usage read as the page is shown and every
//! USAGE_S while it is, the host's last reading shown greyed till then; Add Subscription's kind chooser; the account
//! dialogs' requests; and a sign-in's card as the host says it goes (Claude's code paste, Codex's browser or device
//! code), on a connection of its own so closing it stops the sign-in there.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Mutex, OnceLock},
};

use serde_json::{Map, Value, json};

use crate::{copy::say, host_filter::HostChoice, prefs, state::Settings, when};

/// (provider, its title's copy key, its logo's model-family key), in the page's order.
pub const PROVIDERS: [(&str, &str, &str); 3] = [
    ("claude", "report.claude", "claude"),
    ("codex", "programs.codex", "openai"),
    ("antigravity", "programs.antigravity", "gemini"),
];
/// How often a shown page reads its subscriptions' usage again, in seconds.
pub const USAGE_S: u64 = 30;
/// How soon to list again while the host is still checking Antigravity's CLI default, in seconds.
pub const PENDING_S: u64 = 1;
/// Codex's and Antigravity's CLI defaults' usage keys, as their hosts say them.
pub const CODEX_CLI: &str = "codex";
pub const ANTIGRAVITY_CLI: &str = "antigravity";
/// A row's limits, two to a line: their width.
pub const LEDGER_W: f64 = 460.0;

/// A card's usage as the host last read it, till the page's own read answers.
pub fn stale_opacity() -> f64 {
    prefs::token_number("subscriptions.stale-opacity").max(0.3)
}

pub fn title_of(provider: &str) -> String {
    PROVIDERS
        .iter()
        .find(|(p, ..)| *p == provider)
        .map(|(_, title, _)| say(title, &[]))
        .unwrap_or_else(|| provider.to_owned())
}

pub fn logo_of(provider: &str) -> &'static str {
    PROVIDERS
        .iter()
        .find(|(p, ..)| *p == provider)
        .map_or("claude", |(.., logo)| logo)
}

/// One limit of a subscription's: its key ("five_hour"), name, how much is used (percent), when it resets.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub key: String,
    pub name: String,
    pub percent: f64,
    pub resets: Option<f64>,
}

/// The wire's UsageLimits as a card draws them.
pub fn limits_of(usage: &Value) -> Vec<Limit> {
    usage
        .as_array()
        .map(|limits| {
            limits
                .iter()
                .filter_map(|u| {
                    Some(Limit {
                        key: u["key"].as_str().unwrap_or_default().to_owned(),
                        name: u["name"].as_str()?.to_owned(),
                        percent: u["percent"].as_f64()?,
                        resets: u["resets"].as_f64(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A card's usage as read: its limits (and an Antigravity subscription's tracked cost), or what to say instead.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Limits {
        limits: Vec<Limit>,
        tracked: Option<Value>,
    },
    Said(String),
}

impl Read {
    pub fn limits(&self) -> &[Limit] {
        match self {
            Read::Limits { limits, .. } => limits,
            Read::Said(_) => &[],
        }
    }
}

fn has_cost(tracked: &Value) -> bool {
    tracked["cost_usd"].is_number()
}

/// A usage answer as a card draws it: (its limits or what to say, when its chats' turns last said them).
pub fn read_of(reply: &Value) -> (Read, Option<f64>) {
    if let Some(error) = reply["error"].as_str() {
        return (Read::Said(error.to_owned()), None);
    }
    if reply.get("tracked").is_some() {
        let limits = limits_of(&reply["usage"]);
        let tracked = reply["tracked"].clone();
        if !limits.is_empty() || has_cost(&tracked) {
            return (
                Read::Limits {
                    limits,
                    tracked: Some(tracked),
                },
                reply["as_of"].as_f64(),
            );
        }
        return (
            Read::Said(say("subscriptions.usage_unavailable", &[])),
            None,
        );
    }
    if reply["usage"].as_array().is_some_and(|u| !u.is_empty()) {
        return (
            Read::Limits {
                limits: limits_of(&reply["usage"]),
                tracked: None,
            },
            reply["as_of"].as_f64(),
        );
    }
    let key = if reply["api_key"].as_bool() == Some(true) {
        "subscriptions.no_limits"
    } else if reply["after_turn"].as_bool() == Some(true) {
        "subscriptions.after_turn"
    } else {
        "subscriptions.usage_unavailable"
    };
    (Read::Said(say(key, &[])), None)
}

/// A subscription's usage read, as its host is asked it.
pub fn usage_msg(key: &str) -> Value {
    match key {
        ANTIGRAVITY_CLI => {
            json!({"op": "accounts", "what": "usage", "provider": "antigravity", "id": ""})
        }
        CODEX_CLI => json!({"op": "accounts", "what": "usage", "provider": "codex", "id": ""}),
        _ => json!({"op": "accounts", "what": "usage", "id": key}),
    }
}

/// The page's list request.
pub fn list_msg() -> Value {
    json!({"op": "accounts", "what": "list"})
}

/// A card's switch said to its host (what: disable, auto_disable, auto_resume).
pub fn switch_msg(what: &str, provider: &str, key: &str, on: bool) -> Value {
    let id = if key == CODEX_CLI || key == ANTIGRAVITY_CLI {
        ""
    } else {
        key
    };
    json!({"op": "accounts", "what": what, "provider": provider, "id": id, "on": on})
}

/// The whole subscription's windows (accounts.WHOLE_WINDOWS) and Antigravity's model families.
const WHOLE_WINDOWS: [&str; 2] = ["five_hour", "seven_day"];
const ANTIGRAVITY_FAMILIES: [&str; 2] = ["gemini", "claude_gpt"];

/// Whether a limit that stops a subscription is used up (accounts.limits_exhausted, subscription-wide).
pub fn exhausted(limits: &[Limit], provider: &str) -> bool {
    let rows: Vec<&Limit> = limits
        .iter()
        .filter(|l| !l.key.contains("overage"))
        .collect();
    match provider {
        "claude" => rows
            .iter()
            .any(|l| l.percent >= 100.0 && WHOLE_WINDOWS.contains(&l.key.as_str())),
        "antigravity" => {
            let present: Vec<Vec<&&Limit>> = ANTIGRAVITY_FAMILIES
                .iter()
                .map(|f| {
                    rows.iter()
                        .filter(|l| l.key.starts_with(&format!("{f}_")))
                        .collect::<Vec<_>>()
                })
                .filter(|rs| !rs.is_empty())
                .collect();
            if present.is_empty() {
                rows.iter().any(|l| l.percent >= 100.0)
            } else {
                present
                    .iter()
                    .all(|rs| rs.iter().any(|l| l.percent >= 100.0))
            }
        }
        _ => rows.iter().any(|l| l.percent >= 100.0),
    }
}

/// A limit's place among its subscription's (order, heading): the whole subscription's unheaded; a Claude model's own
/// under its name; Antigravity's kinds of model; extra usage last.
fn family(key: &str) -> (u8, Option<String>) {
    if key.contains("overage") {
        return (9, Some(say("subscriptions.extra_usage", &[])));
    }
    for (i, (prefix, said)) in [
        ("gemini_", "subscriptions.neon"),
        ("claude_gpt_", "report.claude"),
    ]
    .iter()
    .enumerate()
    {
        if key.starts_with(prefix) {
            return (5 + i as u8, Some(say(said, &[])));
        }
    }
    for window in WHOLE_WINDOWS {
        if let Some(rest) = key.strip_prefix(&format!("{window}_")) {
            let title = rest
                .split('_')
                .map(prefs::accent_label)
                .collect::<Vec<_>>()
                .join(" ");
            return (2, Some(title));
        }
    }
    (0, None)
}

/// 5h's slot 0, Week's 1, another's None.
fn slot(key: &str) -> Option<u8> {
    if key.contains("five_hour") || key.contains("5_hour") {
        Some(0)
    } else if key.contains("seven_day") || key.contains("7_day") {
        Some(1)
    } else {
        None
    }
}

/// Week before 5h, then the rest (subscriptionparts.ORDER).
fn order(key: &str) -> u8 {
    match slot(key) {
        Some(1) => 0,
        Some(0) => 1,
        _ => 2,
    }
}

/// A limit's name in a ledger row: 5h, Week, else its own.
pub fn short_name(limit: &Limit) -> String {
    match slot(&limit.key) {
        Some(0) => say("subscriptions.five_hour", &[]),
        Some(1) => say("subscriptions.week", &[]),
        _ => limit.name.clone(),
    }
}

/// A limit's full name with when it resets (its tooltip): Five Hour Limit (Resets 3:00 PM), Weekly Limit (Resets
/// Friday 3:00 PM), or just the time where it resets today.
pub fn limit_label(limit: &Limit) -> String {
    let Some(resets) = limit.resets else {
        return limit.name.clone();
    };
    let time = when::clock_time(resets);
    let today = when::is_today(resets);
    let day = when::day_name(resets);
    match limit.key.as_str() {
        "five_hour" => say("subscriptions.five_hour_limit", &[("time", time.into())]),
        "seven_day" if today => say("subscriptions.weekly_limit_today", &[("time", time.into())]),
        "seven_day" => say(
            "subscriptions.weekly_limit",
            &[("day", day.into()), ("time", time.into())],
        ),
        _ if today => say(
            "subscriptions.other_limit_today",
            &[("name", limit.name.clone().into()), ("time", time.into())],
        ),
        _ => say(
            "subscriptions.other_limit",
            &[
                ("name", limit.name.clone().into()),
                ("day", day.into()),
                ("time", time.into()),
            ],
        ),
    }
}

/// A limit's cell in a row: its short name, when it resets (with its full label as the tip), its bar.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub name: String,
    pub resets: Option<String>,
    pub tip: String,
    pub fraction: f64,
    pub percent: String,
    /// Alone on its line: as wide as the row.
    pub lone: bool,
}

/// What a card's usage draws: groups of cells under headings, then dim notes; or one line said instead.
#[derive(Clone, Debug, PartialEq)]
pub enum Lines {
    Said(String),
    Bars {
        groups: Vec<(Option<String>, Vec<Cell>)>,
        notes: Vec<String>,
    },
}

/// A read drawn (subscriptionparts.limit_lines): None read is Checking….
pub fn limit_lines(read: Option<&Read>, as_of: Option<f64>, columns: usize) -> Lines {
    let (limits, tracked) = match read {
        None => return Lines::Said(say("subscriptions.checking", &[])),
        Some(Read::Said(text)) => return Lines::Said(text.clone()),
        Some(Read::Limits { limits, tracked }) => (limits, tracked),
    };
    let mut families: BTreeMap<(u8, String), Vec<&Limit>> = BTreeMap::new();
    let mut headings: HashMap<(u8, String), Option<String>> = HashMap::new();
    for limit in limits {
        let (n, said) = family(&limit.key);
        let key = (n, said.clone().unwrap_or_default());
        headings.insert(key.clone(), said);
        families.entry(key).or_default().push(limit);
    }
    let groups = families
        .into_iter()
        .map(|(key, mut limits)| {
            limits.sort_by_key(|l| order(&l.key));
            let n = limits.len();
            let cells = limits
                .iter()
                .enumerate()
                .map(|(i, l)| Cell {
                    name: short_name(l),
                    resets: when::resets_in(l.resets),
                    tip: limit_label(l),
                    fraction: (l.percent / 100.0).clamp(0.0, 1.0),
                    percent: say(
                        "subscriptions.usage_percent",
                        &[("percent", fmt_g(l.percent).into())],
                    ),
                    lone: i == n - 1 && i % columns == 0,
                })
                .collect();
            (headings.remove(&key).flatten(), cells)
        })
        .collect();
    let mut notes = vec![];
    if let Some(cost) = tracked.as_ref().and_then(|t| t["cost_usd"].as_f64()) {
        notes.push(say(
            "subscriptions.antigravity_cost",
            &[("cost", format!("{cost:.4}").into())],
        ));
    }
    if !limits.is_empty()
        && let Some(at) = as_of
    {
        notes.push(say(
            "subscriptions.last_update",
            &[("ago", when::time_ago(at).into())],
        ));
    }
    Lines::Bars { groups, notes }
}

/// A number as Python's {:g} says it: 25, 12.5.
pub fn fmt_g(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        let s = format!("{n:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// A host's subscriptions on the page (subscriptionpage.HostSubscriptions): its accounts as the host last said them,
/// and each card's usage (`usage`: read by the page; `last`: the host's last reading, greyed till then).
#[derive(Clone, Debug, Default)]
pub struct HostSubs {
    pub host: Option<HostChoice>,
    pub accounts: Vec<Value>,
    pub claude_cli: bool,
    pub antigravity_cli: bool,
    pub ag_pending: bool,
    pub missing: Map<String, Value>,
    pub codex_usage: bool,
    pub tracked: Map<String, Value>,
    pub disabled: BTreeSet<String>,
    pub auto: BTreeSet<String>,
    pub resumes: BTreeSet<String>,
    pub usage: HashMap<String, (Read, Option<f64>)>,
    pub last: HashMap<String, Vec<Limit>>,
    pub error: Option<String>,
    /// Usage reads asked and not yet answered.
    pub reading: BTreeSet<String>,
}

/// What's known of each host, kept for the next section made of it (a view switched, a host picked): drawn at
/// once, read again after (_KEPT, BaudeInternal#380).
fn kept() -> &'static Mutex<HashMap<String, HostSubs>> {
    static KEPT: OnceLock<Mutex<HashMap<String, HostSubs>>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
}

impl HostSubs {
    /// A host's section: what's kept of it already, else empty (claude_cli assumed till it says).
    pub fn new(host: HostChoice) -> Self {
        let mut out = kept()
            .lock()
            .unwrap()
            .get(&host.key)
            .cloned()
            .unwrap_or(HostSubs {
                claude_cli: true,
                ..Default::default()
            });
        out.host = Some(host);
        out.reading.clear();
        out
    }

    pub fn here(&self) -> bool {
        self.host.as_ref().is_some_and(HostChoice::local)
    }

    pub fn name(&self) -> String {
        self.host
            .as_ref()
            .map(|h| h.name.clone())
            .unwrap_or_default()
    }

    fn keep(&self) {
        if let Some(host) = &self.host {
            kept()
                .lock()
                .unwrap()
                .insert(host.key.clone(), self.clone());
        }
    }

    /// An accounts answer taken: its accounts and what the host has (an error's: the error, unless it carries
    /// accounts). Returns the usage keys not read yet.
    pub fn took(&mut self, reply: &Value) -> Vec<String> {
        if reply.get("accounts").is_none() {
            if reply["what"] == "list" || reply["op"] != "accounts" {
                self.error = reply["error"].as_str().map(str::to_owned);
            }
            return vec![];
        }
        self.error = None;
        self.accounts = reply["accounts"].as_array().cloned().unwrap_or_default();
        self.last = reply["last_usage"]
            .as_object()
            .map(|last| {
                last.iter()
                    .map(|(k, r)| (k.clone(), limits_of(&r["usage"])))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(cli) = reply["claude_cli"].as_bool() {
            self.claude_cli = cli;
        }
        self.antigravity_cli = reply["antigravity_cli"].as_bool() == Some(true);
        self.ag_pending = reply["antigravity_cli_pending"].as_bool() == Some(true);
        self.missing = reply["missing"].as_object().cloned().unwrap_or_default();
        self.codex_usage = reply["codex_usage"].as_bool() == Some(true);
        self.tracked = reply["antigravity_usage"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let set = |key: &str| -> BTreeSet<String> {
            reply[key]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        self.disabled = set("disabled");
        self.auto = set("auto_disable");
        self.resumes = set("auto_resume");
        self.keep();
        self.usage_ids()
            .into_iter()
            .filter(|k| !self.usage.contains_key(k))
            .collect()
    }

    /// A usage answer taken for key.
    pub fn read(&mut self, key: &str, reply: &Value) {
        self.reading.remove(key);
        self.usage.insert(key.to_owned(), read_of(reply));
        self.keep();
    }

    /// Whether a provider's CLI default has a card.
    pub fn cli_card(&self, provider: &str) -> bool {
        match provider {
            "claude" => self.claude_cli,
            "antigravity" => !self.missing.contains_key(provider) && self.antigravity_cli,
            _ => !self.missing.contains_key(provider) && self.codex_usage,
        }
    }

    fn accounts_of<'a>(&'a self, provider: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
        self.accounts
            .iter()
            .filter(move |a| a["provider"] == provider)
    }

    /// The subscriptions whose usage is read, by usage key.
    pub fn usage_ids(&self) -> Vec<String> {
        let mut out = vec![];
        if self.claude_cli {
            out.push(String::new());
        }
        out.extend(
            self.accounts_of("claude")
                .filter_map(|a| a["id"].as_str().map(str::to_owned)),
        );
        if self.cli_card("codex") {
            out.push(CODEX_CLI.into());
        }
        if self.codex_usage {
            out.extend(
                self.accounts_of("codex")
                    .filter_map(|a| a["id"].as_str().map(str::to_owned)),
            );
        }
        if self.cli_card("antigravity") {
            out.push(ANTIGRAVITY_CLI.into());
        }
        out.extend(
            self.accounts_of("antigravity")
                .filter_map(|a| a["id"].as_str().map(str::to_owned)),
        );
        out
    }

    /// The usage reads to send now: those not being read (each marked as reading).
    pub fn to_read(&mut self, keys: Vec<String>) -> Vec<String> {
        keys.into_iter()
            .filter(|k| self.reading.insert(k.clone()))
            .collect()
    }

    /// Its cards, each provider's CLI default first.
    pub fn cards(&self) -> Vec<Card> {
        let mut out = vec![];
        for (provider, ..) in PROVIDERS {
            if self.cli_card(provider) {
                out.push(self.card(provider, None));
            }
            for account in self.accounts_of(provider) {
                out.push(self.card(provider, Some(account)));
            }
        }
        out
    }

    fn card(&self, provider: &str, account: Option<&Value>) -> Card {
        let key = match (account, provider) {
            (Some(a), _) => a["id"].as_str().unwrap_or_default().to_owned(),
            (None, "claude") => String::new(),
            (None, "antigravity") => ANTIGRAVITY_CLI.into(),
            (None, _) => CODEX_CLI.into(),
        };
        let name = account
            .and_then(|a| a["name"].as_str().map(str::to_owned))
            .unwrap_or_else(|| say("subscriptions.cli_default", &[]));
        let has_bars = provider != "codex" || self.codex_usage;
        let (read, stale, as_of) = self.shown(provider, &key);
        let lines = has_bars.then(|| limit_lines(read.as_ref(), as_of, 2));
        let limits = read
            .as_ref()
            .map(|r| r.limits().to_vec())
            .unwrap_or_default();
        Card {
            provider: provider.to_owned(),
            disabled: self.disabled.contains(&key),
            auto: self.auto.contains(&key),
            resume: self.resumes.contains(&key),
            account: account.cloned(),
            host: self.name(),
            here: self.here(),
            host_key: self
                .host
                .as_ref()
                .map(|h| h.key.clone())
                .unwrap_or_default(),
            key,
            name,
            lines,
            stale,
            limits,
        }
    }

    /// A card's usage as it's drawn: (read, greyed, as_of).
    fn shown(&self, provider: &str, key: &str) -> (Option<Read>, bool, Option<f64>) {
        let (mut read, mut as_of) = match self.usage.get(key) {
            Some((read, as_of)) => (Some(read.clone()), *as_of),
            None => (None, None),
        };
        let stale = read.is_none() && self.last.contains_key(key);
        if stale {
            read = Some(Read::Limits {
                limits: self.last[key].clone(),
                tracked: None,
            });
            as_of = None;
        }
        if provider == "antigravity"
            && read.is_none()
            && let Some(tracked) = self.tracked.get(key).filter(|t| has_cost(t))
        {
            read = Some(Read::Limits {
                limits: vec![],
                tracked: Some(tracked.clone()),
            });
        }
        (read, stale, as_of)
    }
}

/// A subscription as the page draws and arranges it.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub provider: String,
    /// Its usage key: an account's id, "" for Claude's CLI default, CODEX_CLI, ANTIGRAVITY_CLI.
    pub key: String,
    pub name: String,
    pub account: Option<Value>,
    pub disabled: bool,
    pub auto: bool,
    pub resume: bool,
    pub host: String,
    pub host_key: String,
    pub here: bool,
    /// Its usage drawn, where it has bars at all (an older host's Codex cards don't).
    pub lines: Option<Lines>,
    /// Its usage the host's last reading, greyed.
    pub stale: bool,
    pub limits: Vec<Limit>,
}

impl Card {
    fn weekly_used(&self) -> f64 {
        let weekly: Vec<f64> = self
            .limits
            .iter()
            .filter(|l| l.key.contains("seven_day") || l.key.contains("week"))
            .map(|l| l.percent)
            .collect();
        let pick = if weekly.is_empty() {
            self.limits.iter().map(|l| l.percent).collect()
        } else {
            weekly
        };
        pick.into_iter().fold(0.0, f64::max)
    }

    fn next_reset(&self) -> Option<f64> {
        let now = when::now();
        self.limits
            .iter()
            .filter_map(|l| l.resets.filter(|r| *r > now))
            .reduce(f64::min)
    }

    pub fn exhausted(&self) -> bool {
        exhausted(&self.limits, &self.provider)
    }

    /// Its ⋮: an account's Rename… and Sign In Again… (Replace Token…); every card's Disable (Enable), Auto Disable
    /// on Exhaustion and Auto Resume on Reset (checks); an account's Remove….
    pub fn menu(&self) -> Vec<Vec<MenuItem>> {
        let mut out = vec![];
        if let Some(account) = &self.account {
            let again = if account["kind"] == "token" {
                "subscriptions.replace_token"
            } else {
                "subscriptions.sign_in_again"
            };
            out.push(vec![
                MenuItem::new(
                    CardAction::Rename,
                    &format!("{}…", say("common.rename", &[])),
                    None,
                ),
                MenuItem::new(
                    CardAction::SignInAgain,
                    &format!("{}…", say(again, &[])),
                    None,
                ),
            ]);
        }
        out.push(vec![
            MenuItem::new(
                CardAction::Disable,
                &say(
                    if self.disabled {
                        "subscriptions.enable"
                    } else {
                        "subscriptions.disable"
                    },
                    &[],
                ),
                None,
            ),
            MenuItem::new(
                CardAction::AutoDisable,
                &say("subscriptions.auto_disable", &[]),
                Some(self.auto),
            ),
            MenuItem::new(
                CardAction::AutoResume,
                &say("subscriptions.auto_resume", &[]),
                Some(self.resume),
            ),
        ]);
        if self.account.is_some() {
            out.push(vec![MenuItem::new(
                CardAction::Remove,
                &format!("{}…", say("common.remove", &[])),
                None,
            )]);
        }
        out
    }

    /// A switch's request (Disable, Auto Disable, Auto Resume), flipping what the card shows.
    pub fn switch(&self, action: CardAction) -> Option<Value> {
        let (what, on) = match action {
            CardAction::Disable => ("disable", !self.disabled),
            CardAction::AutoDisable => ("auto_disable", !self.auto),
            CardAction::AutoResume => ("auto_resume", !self.resume),
            _ => return None,
        };
        Some(switch_msg(what, &self.provider, &self.key, on))
    }

    pub fn account_id(&self) -> &str {
        self.account
            .as_ref()
            .and_then(|a| a["id"].as_str())
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CardAction {
    Rename,
    SignInAgain,
    Disable,
    AutoDisable,
    AutoResume,
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub action: CardAction,
    pub label: String,
    /// A check item's state.
    pub check: Option<bool>,
}

impl MenuItem {
    fn new(action: CardAction, label: &str, check: Option<bool>) -> Self {
        Self {
            action,
            label: label.to_owned(),
            check,
        }
    }
}

/// How the rows are grouped (settings.json's subscription_view).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Host,
    Provider,
    None,
}

pub fn view(settings: &Settings) -> View {
    match settings.0.get("subscription_view").and_then(Value::as_str) {
        Some("provider") => View::Provider,
        Some("none") => View::None,
        _ => View::Host,
    }
}

/// Group By's Host or Provider pressed: grouped so; pressed again while on, not grouped (what to keep).
pub fn set_view(settings: &Settings, pressed: View) -> Value {
    let now = view(settings);
    Value::String(
        match (now == pressed, pressed) {
            (true, _) => "none",
            (false, View::Provider) => "provider",
            _ => "host",
        }
        .into(),
    )
}

/// Sort By's keys and their copy.
pub const SORTS: [(&str, &str); 2] = [
    ("usage", "subscriptions.sort_usage"),
    ("reset", "subscriptions.sort_reset"),
];

/// How the rows are sorted: (key, descending), None by name.
pub fn sort(settings: &Settings) -> Option<(String, bool)> {
    let got = settings.0.get("subscription_sort")?.as_str()?;
    let key = got.trim_start_matches('-');
    SORTS
        .iter()
        .any(|(k, _)| *k == key)
        .then(|| (key.to_owned(), got.starts_with('-')))
}

/// A sort pressed: ascending, descending if it was, then off; another's ascending (what to keep).
pub fn set_sort(settings: &Settings, key: &str) -> Value {
    match sort(settings) {
        Some((now, false)) if now == key => Value::String(format!("-{key}")),
        Some((now, true)) if now == key => Value::Null,
        _ => Value::String(key.to_owned()),
    }
}

/// A sort button's label: its name with ↑ or ↓ while on; whether it's on.
pub fn sort_label(settings: &Settings, key: &str) -> (String, bool) {
    let name = SORTS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, c)| say(c, &[]))
        .unwrap_or_default();
    match sort(settings) {
        Some((now, down)) if now == key => (
            say(
                if down {
                    "subscriptions.sorted_down"
                } else {
                    "subscriptions.sorted_up"
                },
                &[("name", name.into())],
            ),
            true,
        ),
        _ => (name, false),
    }
}

/// A group's heading on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Heading {
    /// A host's name (shown only with more than one host).
    Host(String),
    /// A host's error (its section said only that).
    Error(String),
    Provider {
        provider: String,
        title: String,
        logo: &'static str,
    },
    /// Not grouped: none.
    All,
    Exhausted,
}

/// A group laid out: its heading, its cards, and whether each card's host tag shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub heading: Heading,
    pub cards: Vec<(Card, bool)>,
    /// A host error's text, drawn as its one greyed row.
    pub error: Option<String>,
}

/// The rows as they're laid out (Page.groups): each host's or provider's, the exhausted last.
pub fn arrange(sections: &[HostSubs], view: View, sort: Option<(String, bool)>) -> Vec<Group> {
    let many = sections.len() > 1;
    let order = |c: &Card| -> (u8, i64, String, String) {
        let name = c.name.to_lowercase();
        match &sort {
            None => (0, 0, name, c.host.clone()),
            Some((key, down)) => {
                let value = if key == "usage" {
                    (!c.limits.is_empty()).then(|| c.weekly_used())
                } else {
                    c.next_reset()
                };
                match value {
                    None => (1, 0, name, c.host.clone()),
                    Some(v) => {
                        let v = (v * 1000.0) as i64;
                        (0, if *down { -v } else { v }, name, c.host.clone())
                    }
                }
            }
        }
    };
    let tag = |c: &Card, heading: &Heading| many && !c.here && !matches!(heading, Heading::Host(_));
    let mut cards: Vec<(usize, Card)> = sections
        .iter()
        .enumerate()
        .flat_map(|(i, s)| s.cards().into_iter().map(move |c| (i, c)))
        .collect();
    cards.sort_by(|a, b| order(&a.1).cmp(&order(&b.1)));
    let (spent, live): (Vec<_>, Vec<_>) = cards.into_iter().partition(|(_, c)| c.exhausted());
    let mut out = vec![];
    let errors = || {
        sections
            .iter()
            .filter_map(|s| {
                s.error.as_ref().map(|e| Group {
                    heading: Heading::Error(s.name()),
                    cards: vec![],
                    error: Some(e.clone()),
                })
            })
            .collect::<Vec<_>>()
    };
    let push = |out: &mut Vec<Group>, heading: Heading, mine: Vec<Card>| {
        if !mine.is_empty() {
            let cards = mine
                .into_iter()
                .map(|c| {
                    let t = tag(&c, &heading);
                    (c, t)
                })
                .collect();
            out.push(Group {
                heading,
                cards,
                error: None,
            });
        }
    };
    match view {
        View::None => {
            let errs = errors();
            push(
                &mut out,
                Heading::All,
                live.into_iter().map(|(_, c)| c).collect(),
            );
            out.splice(0..0, errs);
        }
        View::Provider => {
            let errs = errors();
            for (provider, title, logo) in PROVIDERS {
                push(
                    &mut out,
                    Heading::Provider {
                        provider: provider.into(),
                        title: say(title, &[]),
                        logo,
                    },
                    live.iter()
                        .filter(|(_, c)| c.provider == provider)
                        .map(|(_, c)| c.clone())
                        .collect(),
                );
            }
            out.splice(0..0, errs);
        }
        View::Host => {
            for (i, section) in sections.iter().enumerate() {
                if let Some(error) = &section.error {
                    out.push(Group {
                        heading: Heading::Error(section.name()),
                        cards: vec![],
                        error: Some(error.clone()),
                    });
                    continue;
                }
                push(
                    &mut out,
                    Heading::Host(section.name()),
                    live.iter()
                        .filter(|(s, _)| *s == i)
                        .map(|(_, c)| c.clone())
                        .collect(),
                );
            }
        }
    }
    push(
        &mut out,
        Heading::Exhausted,
        spent.into_iter().map(|(_, c)| c).collect(),
    );
    out
}

/// Whether a heading draws: a host's only with several shown, an error's likewise.
pub fn heading_shown(heading: &Heading, hosts_shown: usize) -> bool {
    match heading {
        Heading::Host(_) | Heading::Error(_) => hosts_shown > 1,
        Heading::All => false,
        _ => true,
    }
}

/// Add Subscription's kinds for a host: (provider, title, logo, greyed "Not installed on <host>").
pub fn kinds(section: &HostSubs) -> Vec<(String, String, &'static str, Option<String>)> {
    PROVIDERS
        .iter()
        .map(|(provider, title, logo)| {
            let missing = section.missing.contains_key(*provider).then(|| {
                say(
                    "subscriptions.not_installed",
                    &[("host", section.name().into())],
                )
            });
            ((*provider).to_owned(), say(title, &[]), *logo, missing)
        })
        .collect()
}

/// How an Add account dialog signs the account in: Login (a sign-in on the host), Token (a pasted token or API
/// key), Folder (an existing signed-in folder or home there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Login,
    Token,
    Folder,
}

/// An Add account dialog's words for a provider: (heading, folder hint, token hint, the button's per source).
pub struct AddWords {
    pub heading: String,
    pub sources: Vec<Source>,
    pub folder_hint: String,
    pub token_hint: String,
    pub sign_in: String,
    pub use_folder: String,
    pub add: String,
}

pub fn add_words(provider: &str, claude_cli: bool) -> AddWords {
    let (heading, folder, token, use_folder, sources) = match provider {
        "codex" => (
            "subscriptions.add_codex",
            "subscriptions.codex_home_hint",
            "subscriptions.openai_key_hint",
            "subscriptions.use_profile",
            vec![Source::Login, Source::Token, Source::Folder],
        ),
        "antigravity" => (
            "subscriptions.add_antigravity",
            "subscriptions.antigravity_folder_hint",
            "subscriptions.token_hint",
            "subscriptions.use_folder",
            vec![Source::Login, Source::Folder],
        ),
        _ => (
            "subscriptions.add_claude",
            "subscriptions.claude_folder_hint",
            "subscriptions.token_hint",
            "subscriptions.use_folder",
            if claude_cli {
                vec![Source::Login, Source::Token, Source::Folder]
            } else {
                vec![Source::Token]
            },
        ),
    };
    AddWords {
        heading: say(heading, &[]),
        sources,
        folder_hint: say(folder, &[]),
        token_hint: say(token, &[]),
        sign_in: say("sign_in.sign_in", &[]),
        use_folder: say(use_folder, &[]),
        add: say("subscriptions.add_account", &[]),
    }
}

impl AddWords {
    pub fn button(&self, source: Source) -> &str {
        match source {
            Source::Login => &self.sign_in,
            Source::Token => &self.add,
            Source::Folder => &self.use_folder,
        }
    }

    pub fn tab(source: Source) -> String {
        match source {
            Source::Login => say("subscriptions.new_login", &[]),
            Source::Token => say("subscriptions.token_tab", &[]),
            Source::Folder => say("common.folder", &[]),
        }
    }
}

/// What an Add account dialog sends: an add (Token, Folder) or a sign-in (Login).
pub fn add_msg(provider: &str, source: Source, name: &str, text: &str) -> Value {
    match (source, provider) {
        (Source::Login, "claude") => {
            json!({"op": "accounts", "what": "sign_in", "provider": "claude", "name": name})
        }
        (Source::Login, "antigravity") => {
            json!({"op": "accounts", "what": "sign_in", "provider": "antigravity", "name": name})
        }
        (Source::Login, _) => json!({"op": "accounts", "what": "sign_in", "name": name}),
        (Source::Token, _) => {
            json!({"op": "accounts", "what": "add", "provider": provider, "name": name, "token": text})
        }
        (Source::Folder, "claude") => {
            json!({"op": "accounts", "what": "add", "provider": "claude", "name": name, "folder": text})
        }
        (Source::Folder, _) => {
            json!({"op": "accounts", "what": "add", "provider": provider, "name": name, "home": text})
        }
    }
}

pub fn rename_msg(id: &str, name: &str) -> Value {
    json!({"op": "accounts", "what": "rename", "id": id, "name": name})
}

pub fn token_msg(id: &str, token: &str) -> Value {
    json!({"op": "accounts", "what": "token", "id": id, "token": token})
}

pub fn remove_msg(id: &str) -> Value {
    json!({"op": "accounts", "what": "remove", "id": id})
}

/// Sign In Again's sign-in for an account (no fields: it starts at once, BaudeInternal#389).
pub fn sign_in_again_msg(account: &Value) -> Value {
    let id = account["id"].as_str().unwrap_or_default();
    match account["provider"].as_str() {
        Some("antigravity") => {
            json!({"op": "accounts", "what": "sign_in", "provider": "antigravity", "id": id})
        }
        _ => json!({"op": "accounts", "what": "sign_in", "id": id}),
    }
}

/// A sign-in's card as both frontends draw it (subscriptionpage._ClaudeLogin, CodexLogin): a bold title, a line
/// (with the page's link), then what can be done now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignInCard {
    pub codex: bool,
    pub signing_in_key: &'static str,
    pub title: String,
    /// The line under it: (text before the link, the link (label, url), text after), dim.
    pub body: Option<(String, Option<(String, String)>, String)>,
    pub dim: bool,
    /// Claude's: the box for the code the page shows, with Continue (Cancel beside it).
    pub code_box: bool,
    /// Codex's device code, large, with Copy.
    pub device_code: Option<String>,
    /// Codex's browser sign-in on another machine: the box for the address the browser ended on.
    pub address_box: bool,
    /// What became of a pasted code or address, dim.
    pub note: Option<String>,
    pub cancel: bool,
    pub again: bool,
    pub device: bool,
    /// Signed in: the dialog closes (Claude's), or says who (Codex's).
    pub done: bool,
    pub checking: bool,
    /// The page to open in this machine's browser, once (Codex on this machine's host).
    pub open: Option<String>,
    /// Codex's browser sign-in on another machine: the port to relay this machine's 127.0.0.1 from.
    pub relay_port: Option<u16>,
    pub here: bool,
    opened: Option<String>,
    method_device: bool,
}

fn split_link(
    template_key: &str,
    link_label: &str,
    url: &str,
) -> (String, Option<(String, String)>, String) {
    let text = say(template_key, &[("link", "\u{0}".into())]);
    let (before, after) = text.split_once('\u{0}').unwrap_or((&text, ""));
    (
        before.to_owned(),
        Some((link_label.to_owned(), url.to_owned())),
        after.to_owned(),
    )
}

impl SignInCard {
    /// Claude's (or Antigravity's: signing_in "subscriptions.antigravity_signing_in") code-paste sign-in, starting.
    pub fn code(signing_in_key: &'static str) -> Self {
        let mut card = SignInCard {
            signing_in_key,
            ..Default::default()
        };
        card.started();
        card
    }

    /// Codex's sign-in, starting (device: the device code's).
    pub fn codex(here: bool, device: bool) -> Self {
        let mut card = SignInCard {
            codex: true,
            here,
            method_device: device,
            signing_in_key: "subscriptions.codex_signing_in",
            ..Default::default()
        };
        card.login(
            &json!({"state": "signing_in", "method": if device {"device"} else {"browser"}}),
        );
        card
    }

    fn started(&mut self) {
        self.title = say(self.signing_in_key, &[]);
        self.body = Some((say("sign_in.starting", &[]), None, String::new()));
        self.dim = true;
        self.code_box = false;
        self.cancel = true;
        self.again = false;
        self.note = None;
        self.checking = false;
    }

    /// A line Claude's sign-in wrote: the page to open, or what it said of a pasted code.
    pub fn heard(&mut self, line: &str) {
        if let Some(found) = regex::Regex::new(r"https://\S+")
            .ok()
            .and_then(|re| re.find(line))
        {
            let url = found.as_str().trim_end_matches(['.', ',', ')']);
            self.title = say(self.signing_in_key, &[]);
            self.body = Some(split_link(
                "sign_in.page_there",
                &say("sign_in.open_page_there", &[]),
                url,
            ));
            self.dim = false;
            self.code_box = true;
        } else if !line.starts_with("Opening browser") && self.checking {
            self.checking = false;
            self.note = Some(line.to_owned());
        }
    }

    /// A code pasted and sent.
    pub fn code_sent(&mut self) {
        self.checking = true;
        self.note = Some(say("sign_in.checking_code", &[]));
    }

    /// Codex's state as the host says it now (ChatLogin).
    pub fn login(&mut self, login: &Value) {
        let state = login["state"].as_str().unwrap_or_default();
        let url = login["url"].as_str().filter(|u| !u.is_empty());
        let browser = login["method"] != "device";
        self.method_device = !browser;
        self.device_code = None;
        self.address_box = state == "signing_in" && browser && url.is_some() && !self.here;
        if !self.address_box {
            self.note = None;
        }
        self.cancel = state == "signing_in";
        self.again = state == "failed";
        self.device = browser && (state == "signing_in" || state == "failed");
        self.relay_port = None;
        match (state, url) {
            ("signing_in", None) => {
                self.title = say("subscriptions.codex_signing_in", &[]);
                let key = if browser {
                    "sign_in.starting"
                } else {
                    "subscriptions.requesting_code"
                };
                self.body = Some((say(key, &[]), None, String::new()));
                self.dim = true;
            }
            ("signing_in", Some(url)) => {
                if self.here && self.opened.as_deref() != Some(url) {
                    self.opened = Some(url.to_owned());
                    if login["opened"].as_bool() != Some(true) {
                        self.open = Some(url.to_owned());
                    }
                }
                self.body = Some(if self.here {
                    split_link(
                        "sign_in.browser_opened",
                        &say("sign_in.open_page", &[]),
                        url,
                    )
                } else {
                    split_link(
                        "sign_in.page_there",
                        &say("sign_in.open_page_there", &[]),
                        url,
                    )
                });
                if !self.here && browser {
                    self.relay_port = login["port"].as_u64().and_then(|p| u16::try_from(p).ok());
                }
                self.title = say("subscriptions.codex_signing_in", &[]);
                self.dim = false;
                self.device_code = (!browser)
                    .then(|| login["code"].as_str().map(str::to_owned))
                    .flatten()
                    .filter(|c| !c.is_empty());
            }
            ("signed_in", _) => {
                self.title = say("subscriptions.codex_signed_in", &[]);
                let who = login["who"]
                    .as_str()
                    .map(|who| say("sign_in.as_who", &[("who", who.into())]));
                self.body = Some((who.unwrap_or_default(), None, String::new()));
                self.dim = false;
                self.done = true;
            }
            _ => {
                self.title = say("sign_in.failed", &[]);
                let why = login["reason"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| say("subscriptions.codex_failed", &[]));
                self.body = Some((why, None, String::new()));
                self.dim = true;
            }
        }
    }

    /// Its end: signed in (true: the dialog closes, for Claude's), or why not, with Try Again.
    pub fn ended(&mut self, reply: &Value) -> bool {
        if self.codex {
            let login = if reply.get("login").is_some() {
                reply["login"].clone()
            } else if reply["signed_in"].as_bool() == Some(true) {
                json!({"state": "signed_in", "who": reply["who"]})
            } else {
                json!({"state": "failed", "reason": reply["error"], "method": if self.method_device {"device"} else {"browser"}})
            };
            self.login(&login);
            return false;
        }
        if reply.get("error").is_none() {
            self.done = true;
            return true;
        }
        self.code_box = false;
        self.note = None;
        self.cancel = false;
        self.again = true;
        self.title = say("sign_in.failed", &[]);
        self.body = Some((
            reply["error"].as_str().unwrap_or_default().to_owned(),
            None,
            String::new(),
        ));
        self.dim = true;
        false
    }

    /// The answer to a pasted address: nothing where codex took it, else why not.
    pub fn pasted(&mut self, m: &Value) -> bool {
        self.checking = false;
        let page = &m["page"];
        if let Some(error) = m["error"].as_str() {
            self.note = Some(error.to_owned());
            false
        } else if page["status"].as_u64().unwrap_or(200) >= 400
            && page["type"]
                .as_str()
                .unwrap_or_default()
                .starts_with("text/plain")
        {
            self.note = page["body"].as_str().map(str::to_owned);
            false
        } else {
            self.note = None;
            true
        }
    }

    pub fn address_sent(&mut self) {
        self.checking = true;
        self.note = Some(say("subscriptions.checking_address", &[]));
    }
}

/// What a sign-in's connection hears, in order.
#[derive(Clone, Debug)]
pub enum SignInEvent {
    /// A line Claude's (or Antigravity's) sign-in wrote.
    Line(String),
    /// Codex's state.
    Login(Value),
    /// A callback's page (Codex's browser sign-in passed back), by its cb.
    Page(Value),
    /// Its end (the accounts answer, an error's too).
    End(Value),
}

/// A sign-in running on its own connection to the host: dropping it closes that connection, which stops the
/// sign-in there.
pub struct SignIn {
    client: crate::connection::Client,
    req: i64,
    _connection: crate::connection::Connection,
    task: tokio::task::JoinHandle<()>,
    seq: i64,
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SignIn {
    /// msg sent on a new connection to the host at address; what it hears given to events.
    pub async fn start(
        address: baude_wire::types::Where,
        msg: Value,
        events: tokio::sync::mpsc::UnboundedSender<SignInEvent>,
    ) -> Result<Self, String> {
        let endpoint = crate::connection::Endpoint::try_from(address).map_err(|e| e.to_string())?;
        let connection = crate::connection::Connection::connect(
            &endpoint,
            &crate::connection::Identity::default(),
        )
        .await
        .map_err(|e| e.to_string())?;
        let client = connection.client.clone();
        let mut replies = client.request(msg).await.map_err(|e| e.to_string())?;
        let req = replies.id();
        let task = tokio::spawn(async move {
            let mut ended = false;
            loop {
                let Ok(m) = replies.recv().await else {
                    if !ended {
                        let _ = events.send(SignInEvent::End(json!({
                            "error": say("host_status.connection_dropped", &[])
                        })));
                    }
                    return;
                };
                if m["op"] != "accounts" {
                    let _ = events.send(SignInEvent::End(
                        json!({"error": crate::host_ask::said(&m)}),
                    ));
                    return;
                }
                if m["what"] == "callback" {
                    let _ = events.send(SignInEvent::Page(m));
                } else if m.get("line").is_some() && m.get("accounts").is_none() {
                    let _ = events.send(SignInEvent::Line(
                        m["line"].as_str().unwrap_or_default().to_owned(),
                    ));
                } else if m.get("login").is_some() && m.get("accounts").is_none() {
                    let _ = events.send(SignInEvent::Login(m["login"].clone()));
                } else {
                    ended = true;
                    let _ = events.send(SignInEvent::End(m));
                }
            }
        });
        Ok(SignIn {
            client,
            req,
            _connection: connection,
            task,
            seq: 0,
        })
    }

    /// Another accounts message on the sign-in's request (a code, a callback).
    pub async fn send(&self, mut msg: Value) -> bool {
        msg["op"] = json!("accounts");
        msg["req"] = json!(self.req);
        self.client.notify(msg).await.is_ok()
    }

    /// The code the page showed, sent to Claude's sign-in.
    pub async fn code(&self, code: &str) -> bool {
        self.send(json!({"what": "code", "code": code})).await
    }

    /// An address the browser ended on, passed to Codex's sign-in: its cb, to match the page that comes back.
    pub async fn callback(&mut self, url: &str) -> Option<i64> {
        self.seq += 1;
        let cb = self.seq;
        self.send(json!({"what": "callback", "url": url, "cb": cb}))
            .await
            .then_some(cb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section() -> HostSubs {
        let mut s = HostSubs::new(HostChoice {
            key: "local".into(),
            remote: "here".into(),
            name: "local".into(),
        });
        s.took(&json!({
            "op": "accounts", "what": "list",
            "accounts": [{"id": "w", "provider": "claude", "name": "Work", "kind": "folder"},
                         {"id": "t", "provider": "claude", "name": "Token", "kind": "token"}],
            "claude_cli": true, "codex_usage": true, "missing": {"codex": {}},
            "disabled": ["t"], "auto_disable": [], "auto_resume": ["w"],
            "last_usage": {"w": {"read": 1, "usage": [{"key": "five_hour", "name": "5h", "percent": 40}]}}
        }));
        s
    }

    #[test]
    fn cards_follow_the_host() {
        let s = section();
        let cards = s.cards();
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].key, "");
        assert!(cards[1].stale && cards[1].resume);
        assert!(cards[2].disabled);
        assert_eq!(
            cards[2].menu()[0][1].label,
            format!("{}…", say("subscriptions.replace_token", &[]))
        );
        assert_eq!(s.usage_ids(), vec!["", "w", "t"]);
    }

    #[test]
    fn spent_cards_go_last() {
        let mut s = section();
        s.read(
            "w",
            &json!({"usage": [{"key": "seven_day", "name": "Week", "percent": 100}]}),
        );
        let groups = arrange(&[s], View::Host, None);
        assert_eq!(groups.last().unwrap().heading, Heading::Exhausted);
    }

    #[test]
    fn reads_say_why_not() {
        assert_eq!(
            read_of(&json!({"usage": null, "after_turn": true})).0,
            Read::Said(say("subscriptions.after_turn", &[]))
        );
        assert_eq!(fmt_g(25.0), "25");
        assert_eq!(fmt_g(12.5), "12.5");
    }
}
