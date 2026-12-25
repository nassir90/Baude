//! Settings → Subscriptions as both desktop frontends draw it: each
//! picked host's Claude, Codex and Antigravity subscriptions as its accounts op says them, a ledger row each (its
//! provider's logo, name, host tag, Disabled; its limits as bars, two to a line; ⋮), grouped by host or provider,
//! sorted by usage or time to reset, the exhausted last; each card's usage read as the page is shown and every
//! USAGE_S while it is, the host's last reading shown greyed till then; Add Subscription's kind chooser; the account
//! dialogs' requests; and a sign-in's card as the host says it goes (Claude's code paste, Codex's browser or device
//! code), on a connection of its own so closing it stops the sign-in there.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicI64, Ordering}},
};

use baude_wire::types::{
    Account, AccountKind, AccountProvider, Accounts, AccountsMethod, AccountsOp, AccountsProvider,
    AccountsReply, AccountsReplyAntigravityUsageAdditional, AccountsReplyTracked, AccountsWhat,
    ChatLogin, ChatLoginMethod, ChatLoginState, Dep, Error as WireError, UsageLimit,
};

use crate::{codex_relay::{self, Relay}, copy::say, host_filter::HostChoice, prefs, state::Settings, when};

/// (provider, its title's copy key, its logo's model-family key), in the page's order.
pub const PROVIDERS: [(&str, &str, &str); 3] = [
    ("claude", "report.claude", "claude"),
    ("codex", "programs.codex", "openai"),
    ("antigravity", "programs.antigravity", "gemini"),
];
/// OpenRouter (BaudeInternal#655): an OpenAI-compatible endpoint, added with its key; its models are run by pi and
/// listed as openai/openrouter/<model>.
pub const OPENROUTER: &str = "openrouter";
pub const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1";

/// Whether a host has OpenRouter: it lists OpenRouter's models.
pub fn openrouter_on(info: &baude_wire::types::Info) -> bool {
    crate::models::host_models(info)
        .iter()
        .any(|m| m.value.starts_with(&format!("openai/{OPENROUTER}/")))
}

/// Whether a host takes Add OpenRouter (its hello lists endpoint_add; an older host's list without it doesn't).
pub fn takes_openrouter(info: &baude_wire::types::Info) -> bool {
    info.ops
        .as_ref()
        .is_none_or(|ops| ops.iter().any(|o| o == "endpoint_add"))
}

/// OpenRouter added with key (an API key, or $NAME for one in the host's environment), or its key replaced.
pub fn openrouter_add(key: &str) -> baude_wire::types::EndpointAdd {
    baude_wire::types::EndpointAdd {
        id: OPENROUTER.into(),
        url: OPENROUTER_URL.into(),
        name: Some(Some(say("subscriptions.openrouter", &[]))),
        key: Some(Some(key.trim().to_owned())),
        ..Default::default()
    }
}

/// OpenRouter taken off a host.
pub fn openrouter_remove() -> baude_wire::types::EndpointRemove {
    baude_wire::types::EndpointRemove {
        id: OPENROUTER.into(),
        ..Default::default()
    }
}

/// How often a shown page reads its subscriptions' usage again, in seconds.
pub const USAGE_S: u64 = 30;
/// How soon to list again while the host is still checking Antigravity's CLI default, in seconds.
pub const PENDING_S: u64 = 1;
/// Codex's and Antigravity's CLI defaults' usage keys, as their hosts say them.
pub const CODEX_CLI: &str = "codex";
pub const ANTIGRAVITY_CLI: &str = "antigravity";
/// A row's limits, two to a line: their width.
pub const LEDGER_W: f64 = 460.0;

pub fn provider_str(provider: AccountProvider) -> &'static str {
    match provider {
        AccountProvider::Claude => "claude",
        AccountProvider::Codex => "codex",
        AccountProvider::Antigravity => "antigravity",
    }
}

pub fn accounts_provider(provider: &str) -> AccountsProvider {
    match provider {
        "codex" => AccountsProvider::Codex,
        "antigravity" => AccountsProvider::Antigravity,
        _ => AccountsProvider::Claude,
    }
}

fn accounts_req(what: AccountsWhat) -> Accounts {
    Accounts {
        op: AccountsOp::Value,
        req: None,
        trace: None,
        what,
        provider: None,
        id: None,
        session: None,
        name: None,
        token: None,
        home: None,
        folder: None,
        on: None,
        code: None,
        method: None,
        url: None,
        cb: None,
    }
}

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
pub fn limits_of(usage: &[UsageLimit]) -> Vec<Limit> {
    usage
        .iter()
        .filter_map(|u| {
            Some(Limit {
                key: u.key.clone().unwrap_or_default(),
                name: u.name.clone(),
                percent: u.percent.as_f64()?,
                resets: u.resets.as_ref().and_then(serde_json::Number::as_f64),
            })
        })
        .collect()
}

/// Tracked Antigravity cost summary extracted from `AccountsReplyTracked` or `antigravity_usage`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackedCost {
    pub cost_usd: Option<f64>,
}

impl From<&AccountsReplyTracked> for TrackedCost {
    fn from(t: &AccountsReplyTracked) -> Self {
        Self {
            cost_usd: t
                .cost_usd
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(serde_json::Number::as_f64),
        }
    }
}

impl From<&AccountsReplyAntigravityUsageAdditional> for TrackedCost {
    fn from(t: &AccountsReplyAntigravityUsageAdditional) -> Self {
        Self {
            cost_usd: t
                .cost_usd
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(serde_json::Number::as_f64),
        }
    }
}

/// A card's usage as read: its limits (and an Antigravity subscription's tracked cost), or what to say instead.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Limits {
        limits: Vec<Limit>,
        tracked: Option<TrackedCost>,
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

/// A usage answer as a card draws it: (its limits or what to say, when its chats' turns last said them).
pub fn read_of(reply: Result<&AccountsReply, &str>) -> (Read, Option<f64>) {
    let reply = match reply {
        Ok(r) => r,
        Err(err) => return (Read::Said(err.to_owned()), None),
    };
    if let Some(error) = reply.error.as_deref() {
        return (Read::Said(error.to_owned()), None);
    }
    let as_of = reply.as_of.as_ref().and_then(serde_json::Number::as_f64);
    let usage = reply.usage.as_ref().and_then(Option::as_deref).unwrap_or(&[]);
    if let Some(tracked_opt) = &reply.tracked {
        let limits = limits_of(usage);
        let tracked = tracked_opt
            .as_ref()
            .map(TrackedCost::from)
            .unwrap_or_default();
        if !limits.is_empty() || tracked.cost_usd.is_some() {
            return (
                Read::Limits {
                    limits,
                    tracked: Some(tracked),
                },
                as_of,
            );
        }
        return (
            Read::Said(say("subscriptions.usage_unavailable", &[])),
            None,
        );
    }
    if !usage.is_empty() {
        return (
            Read::Limits {
                limits: limits_of(usage),
                tracked: None,
            },
            as_of,
        );
    }
    let key = if reply.api_key == Some(true) {
        "subscriptions.no_limits"
    } else if reply.after_turn == Some(true) {
        "subscriptions.after_turn"
    } else {
        "subscriptions.usage_unavailable"
    };
    (Read::Said(say(key, &[])), None)
}

/// A subscription's usage read, as its host is asked it.
pub fn usage_msg(key: &str) -> Accounts {
    let mut req = accounts_req(AccountsWhat::Usage);
    match key {
        ANTIGRAVITY_CLI => {
            req.provider = Some(AccountsProvider::Antigravity);
            req.id = Some(String::new());
        }
        CODEX_CLI => {
            req.provider = Some(AccountsProvider::Codex);
            req.id = Some(String::new());
        }
        _ => {
            req.id = Some(key.to_owned());
        }
    }
    req
}

/// The page's list request.
pub fn list_msg() -> Accounts {
    accounts_req(AccountsWhat::List)
}

/// A card's switch said to its host (what: disable, auto_disable, auto_resume).
pub fn switch_msg(what: AccountsWhat, provider: &str, key: &str, on: bool) -> Accounts {
    let id = if key == CODEX_CLI || key == ANTIGRAVITY_CLI {
        ""
    } else {
        key
    };
    let mut req = accounts_req(what);
    req.provider = Some(accounts_provider(provider));
    req.id = Some(id.to_owned());
    req.on = Some(on);
    req
}

/// The whole subscription's windows and Antigravity's model families.
/// How long a sign-in's end waits for the browser's last page.
const PAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
const WHOLE_WINDOWS: [&str; 2] = ["five_hour", "seven_day"];
const ANTIGRAVITY_FAMILIES: [&str; 2] = ["gemini", "claude_gpt"];

/// Whether a limit that stops a subscription is used up (subscription-wide).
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

/// Week before 5h, then the rest.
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
        /// Used for both the last cell's span and the renderer's row breaks.
        columns: usize,
        groups: Vec<(Option<String>, Vec<Cell>)>,
        notes: Vec<String>,
    },
}

/// A read drawn: None read is Checking….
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
    if let Some(cost) = tracked.as_ref().and_then(|t| t.cost_usd) {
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
    Lines::Bars { columns, groups, notes }
}

/// A number with no trailing zeros: 25, 12.5.
pub fn fmt_g(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        let s = format!("{n:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// A host's subscriptions on the page: its accounts as the host last said them,
/// and each card's usage (`usage`: read by the page; `last`: the host's last reading, greyed till then).
#[derive(Clone, Debug, Default)]
pub struct HostSubs {
    pub host: Option<HostChoice>,
    pub accounts: Vec<Account>,
    pub claude_cli: bool,
    pub antigravity_cli: bool,
    pub ag_pending: bool,
    pub missing: BTreeMap<String, Dep>,
    pub codex_usage: bool,
    pub tracked: BTreeMap<String, TrackedCost>,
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
    pub fn took(&mut self, reply: Result<&AccountsReply, &str>) -> Vec<String> {
        let reply = match reply {
            Ok(r) => r,
            Err(err) => {
                self.error = Some(err.to_owned());
                return vec![];
            }
        };
        let Some(accounts) = &reply.accounts else {
            if reply.what.as_deref() == Some("list") {
                self.error = reply.error.clone();
            }
            return vec![];
        };
        self.error = None;
        self.accounts = accounts.clone();
        self.last = reply
            .last_usage
            .as_ref()
            .map(|last| {
                last.iter()
                    .map(|(k, r)| (k.clone(), limits_of(&r.usage)))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(cli) = reply.claude_cli {
            self.claude_cli = cli;
        }
        self.antigravity_cli = reply.antigravity_cli == Some(true);
        self.ag_pending = reply.antigravity_cli_pending == Some(true);
        self.missing = reply.missing.clone().unwrap_or_default();
        self.codex_usage = reply.codex_usage == Some(true);
        self.tracked = reply
            .antigravity_usage
            .as_ref()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), TrackedCost::from(v))).collect())
            .unwrap_or_default();
        self.disabled = reply.disabled.iter().flatten().cloned().collect();
        self.auto = reply.auto_disable.iter().flatten().cloned().collect();
        self.resumes = reply.auto_resume.iter().flatten().cloned().collect();
        self.keep();
        self.usage_ids()
            .into_iter()
            .filter(|k| !self.usage.contains_key(k))
            .collect()
    }

    /// A usage answer taken for key.
    pub fn read(&mut self, key: &str, reply: Result<&AccountsReply, &str>) {
        self.reading.remove(key);
        self.usage.insert(key.to_owned(), read_of(reply));
        self.keep();
    }

    /// Installation guidance belongs only to a successful listing from this host.
    pub fn missing_tools(&self) -> impl Iterator<Item = &Dep> {
        PROVIDERS.iter().filter_map(|(id, ..)| self.missing.get(*id))
            .filter(|dep| self.error.is_none() && !dep.present)
    }

    /// Whether a provider's CLI default has a card.
    pub fn cli_card(&self, provider: &str) -> bool {
        match provider {
            "claude" => self.claude_cli,
            "antigravity" => !self.missing.contains_key(provider) && self.antigravity_cli,
            _ => !self.missing.contains_key(provider) && self.codex_usage,
        }
    }

    fn accounts_of<'a>(&'a self, provider: &'a str) -> impl Iterator<Item = &'a Account> + 'a {
        self.accounts
            .iter()
            .filter(move |a| provider_str(a.provider) == provider)
    }

    /// The subscriptions whose usage is read, by usage key.
    pub fn usage_ids(&self) -> Vec<String> {
        let mut out = vec![];
        if self.claude_cli {
            out.push(String::new());
        }
        out.extend(self.accounts_of("claude").map(|a| a.id.clone()));
        if self.cli_card("codex") {
            out.push(CODEX_CLI.into());
        }
        if self.codex_usage {
            out.extend(self.accounts_of("codex").map(|a| a.id.clone()));
        }
        if self.cli_card("antigravity") {
            out.push(ANTIGRAVITY_CLI.into());
        }
        out.extend(self.accounts_of("antigravity").map(|a| a.id.clone()));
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

    fn card(&self, provider: &str, account: Option<&Account>) -> Card {
        let key = match (account, provider) {
            (Some(a), _) => a.id.clone(),
            (None, "claude") => String::new(),
            (None, "antigravity") => ANTIGRAVITY_CLI.into(),
            (None, _) => CODEX_CLI.into(),
        };
        let name = account
            .map(|a| a.name.clone())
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
            && let Some(tracked) = self.tracked.get(key).filter(|t| t.cost_usd.is_some())
        {
            read = Some(Read::Limits {
                limits: vec![],
                tracked: Some(tracked.clone()),
            });
        }
        // While refreshing a previously displayed card, keep the newer local
        // reading, even when the host still carries an older cached value.
        let refreshing = read.is_some() && self.reading.contains(key);
        (read, stale || refreshing, as_of)
    }
}

/// A subscription as the page draws and arranges it.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub provider: String,
    /// Its usage key: an account's id, "" for Claude's CLI default, CODEX_CLI, ANTIGRAVITY_CLI.
    pub key: String,
    pub name: String,
    pub account: Option<Account>,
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
            let again = if account.kind == AccountKind::Token {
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
    pub fn switch(&self, action: CardAction) -> Option<Accounts> {
        let (what, on) = match action {
            CardAction::Disable => (AccountsWhat::Disable, !self.disabled),
            CardAction::AutoDisable => (AccountsWhat::AutoDisable, !self.auto),
            CardAction::AutoResume => (AccountsWhat::AutoResume, !self.resume),
            _ => return None,
        };
        Some(switch_msg(what, &self.provider, &self.key, on))
    }

    pub fn account_id(&self) -> &str {
        self.account
            .as_ref()
            .map(|a| a.id.as_str())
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    Host,
    Provider,
    None,
}

pub fn view(settings: &Settings) -> View {
    settings.subscription_view.unwrap_or(View::Host)
}

/// Group By's Host or Provider pressed: grouped so; pressed again while on, not grouped (what to keep).
pub fn set_view(settings: &Settings, pressed: View) -> View {
    match (view(settings) == pressed, pressed) {
        (true, _) => View::None,
        (false, View::Provider) => View::Provider,
        _ => View::Host,
    }
}

/// Sort By's keys and their copy.
pub const SORTS: [(&str, &str); 2] = [
    ("usage", "subscriptions.sort_usage"),
    ("reset", "subscriptions.sort_reset"),
];

/// How the rows are sorted: (key, descending), None by name.
pub fn sort(settings: &Settings) -> Option<(String, bool)> {
    let got = settings.subscription_sort.as_deref()?;
    let key = got.trim_start_matches('-');
    SORTS
        .iter()
        .any(|(k, _)| *k == key)
        .then(|| (key.to_owned(), got.starts_with('-')))
}

/// A sort pressed: ascending, descending if it was, then off; another's ascending (what to keep).
pub fn set_sort(settings: &Settings, key: &str) -> Option<String> {
    match sort(settings) {
        Some((now, false)) if now == key => Some(format!("-{key}")),
        Some((now, true)) if now == key => None,
        _ => Some(key.to_owned()),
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
pub fn add_msg(provider: &str, source: Source, name: &str, text: &str) -> Accounts {
    match (source, provider) {
        (Source::Login, "claude") => {
            let mut req = accounts_req(AccountsWhat::SignIn);
            req.provider = Some(AccountsProvider::Claude);
            req.name = Some(name.to_owned());
            req
        }
        (Source::Login, "antigravity") => {
            let mut req = accounts_req(AccountsWhat::SignIn);
            req.provider = Some(AccountsProvider::Antigravity);
            req.name = Some(name.to_owned());
            req
        }
        (Source::Login, _) => {
            let mut req = accounts_req(AccountsWhat::SignIn);
            req.name = Some(name.to_owned());
            req
        }
        (Source::Token, _) => {
            let mut req = accounts_req(AccountsWhat::Add);
            req.provider = Some(accounts_provider(provider));
            req.name = Some(name.to_owned());
            req.token = Some(text.to_owned());
            req
        }
        (Source::Folder, "claude") => {
            let mut req = accounts_req(AccountsWhat::Add);
            req.provider = Some(AccountsProvider::Claude);
            req.name = Some(name.to_owned());
            req.folder = Some(text.to_owned());
            req
        }
        (Source::Folder, _) => {
            let mut req = accounts_req(AccountsWhat::Add);
            req.provider = Some(accounts_provider(provider));
            req.name = Some(name.to_owned());
            req.home = Some(text.to_owned());
            req
        }
    }
}

pub fn rename_msg(id: &str, name: &str) -> Accounts {
    let mut req = accounts_req(AccountsWhat::Rename);
    req.id = Some(id.to_owned());
    req.name = Some(name.to_owned());
    req
}

pub fn token_msg(id: &str, token: &str) -> Accounts {
    let mut req = accounts_req(AccountsWhat::Token);
    req.id = Some(id.to_owned());
    req.token = Some(token.to_owned());
    req
}

pub fn remove_msg(id: &str) -> Accounts {
    let mut req = accounts_req(AccountsWhat::Remove);
    req.id = Some(id.to_owned());
    req
}

/// Sign In Again's sign-in for an account (no fields: it starts at once, BaudeInternal#389).
pub fn sign_in_again_msg(account: &Account) -> Accounts {
    let mut req = accounts_req(AccountsWhat::SignIn);
    req.id = Some(account.id.clone());
    if account.provider == AccountProvider::Antigravity {
        req.provider = Some(AccountsProvider::Antigravity);
    }
    req
}

/// A sign-in's card as both frontends draw it (CodexLogin): a bold title, a line
/// (with the page's link), then what can be done now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignInCard {
    /// A clone used for rendering still belongs to this attempt. A retry gets a new identity.
    attempt: std::sync::Arc<()>,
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
    pub fn attempt(&self) -> std::sync::Weak<()> {
        std::sync::Arc::downgrade(&self.attempt)
    }

    pub fn belongs_to(&self, attempt: &std::sync::Weak<()>) -> bool {
        self.attempt().ptr_eq(attempt)
    }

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
        card.login(&ChatLogin {
            state: ChatLoginState::SigningIn,
            method: Some(if device {
                ChatLoginMethod::Device
            } else {
                ChatLoginMethod::Browser
            }),
            url: None,
            code: None,
            port: None,
            opened: None,
            expired: None,
            reason: None,
            who: None,
            turn: None,
        });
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
    pub fn login(&mut self, login: &ChatLogin) {
        let url = login.url.as_deref().filter(|u| !u.is_empty());
        let browser = login.method != Some(ChatLoginMethod::Device);
        self.method_device = !browser;
        self.device_code = None;
        self.address_box =
            login.state == ChatLoginState::SigningIn && browser && url.is_some() && !self.here;
        if !self.address_box {
            self.note = None;
        }
        self.cancel = login.state == ChatLoginState::SigningIn;
        self.again = login.state == ChatLoginState::Failed;
        self.device = browser
            && matches!(
                login.state,
                ChatLoginState::SigningIn | ChatLoginState::Failed
            );
        match (login.state, url) {
            (ChatLoginState::SigningIn, None) => {
                self.title = say("subscriptions.codex_signing_in", &[]);
                let key = if browser {
                    "sign_in.starting"
                } else {
                    "subscriptions.requesting_code"
                };
                self.body = Some((say(key, &[]), None, String::new()));
                self.dim = true;
            }
            (ChatLoginState::SigningIn, Some(url)) => {
                if self.here && self.opened.as_deref() != Some(url) {
                    self.opened = Some(url.to_owned());
                    if login.opened != Some(true) {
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
                self.title = say("subscriptions.codex_signing_in", &[]);
                self.dim = false;
                self.device_code = (!browser)
                    .then(|| login.code.clone())
                    .flatten()
                    .filter(|c| !c.is_empty());
            }
            (ChatLoginState::SignedIn, _) => {
                self.title = say("subscriptions.codex_signed_in", &[]);
                let who = login
                    .who
                    .as_ref()
                    .and_then(Option::as_deref)
                    .map(|who| say("sign_in.as_who", &[("who", who.into())]));
                self.body = Some((who.unwrap_or_default(), None, String::new()));
                self.dim = false;
                self.done = true;
            }
            _ => {
                self.title = say("sign_in.failed", &[]);
                let why = login
                    .reason
                    .as_ref()
                    .and_then(Option::as_deref)
                    .map(str::to_owned)
                    .unwrap_or_else(|| say("subscriptions.codex_failed", &[]));
                self.body = Some((why, None, String::new()));
                self.dim = true;
            }
        }
    }

    /// Its end: signed in (true: the dialog closes, for Claude's), or why not, with Try Again.
    pub fn ended(&mut self, reply: Result<&AccountsReply, &str>) -> bool {
        if self.codex {
            let method = Some(if self.method_device {
                ChatLoginMethod::Device
            } else {
                ChatLoginMethod::Browser
            });
            let login = match reply {
                Ok(r) if r.login.is_some() => r.login.clone().unwrap(),
                Ok(r) if r.signed_in == Some(true) => ChatLogin {
                    state: ChatLoginState::SignedIn,
                    method,
                    url: None,
                    code: None,
                    port: None,
                    opened: None,
                    expired: None,
                    reason: None,
                    who: r.who.clone(),
                    turn: None,
                },
                Ok(r) => ChatLogin {
                    state: ChatLoginState::Failed,
                    method,
                    url: None,
                    code: None,
                    port: None,
                    opened: None,
                    expired: None,
                    reason: Some(r.error.clone()),
                    who: None,
                    turn: None,
                },
                Err(err) => ChatLogin {
                    state: ChatLoginState::Failed,
                    method,
                    url: None,
                    code: None,
                    port: None,
                    opened: None,
                    expired: None,
                    reason: Some(Some(err.to_owned())),
                    who: None,
                    turn: None,
                },
            };
            self.login(&login);
            return false;
        }
        let error = match reply {
            Ok(r) => r.error.as_deref(),
            Err(err) => Some(err),
        };
        let Some(error) = error else {
            self.done = true;
            return true;
        };
        self.code_box = false;
        self.note = None;
        self.cancel = false;
        self.again = true;
        self.title = say("sign_in.failed", &[]);
        self.body = Some((error.to_owned(), None, String::new()));
        self.dim = true;
        false
    }

    /// The answer to a pasted address: nothing where codex took it, else why not.
    pub fn pasted(&mut self, reply: &AccountsReply) -> bool {
        self.checking = false;
        if let Some(error) = &reply.error {
            self.note = Some(error.clone());
            false
        } else if let Some(page) = &reply.page
            && page.status.as_i64().unwrap_or(200) >= 400
            && page
                .r#type
                .as_deref()
                .unwrap_or_default()
                .starts_with("text/plain")
        {
            self.note = Some(page.body.clone());
            false
        } else {
            self.note = None;
            true
        }
    }

    /// Its page's way back can't be listened for here: the box is the way, and that's said.
    pub fn port_taken(&mut self) {
        if self.address_box && !self.checking {
            self.note = Some(say("subscriptions.relay_busy", &[]));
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
    Login(ChatLogin),
    /// The port Codex's page sends the browser back to is taken on this machine.
    PortTaken,
    /// The answer to a pasted address (Codex's browser sign-in's).
    Page(AccountsReply),
    /// Its end (the accounts answer, or an error string).
    End(Result<AccountsReply, String>),
}

/// A sign-in running on its own connection to the host: dropping it closes that connection, which stops the
/// sign-in there.
pub struct SignIn {
    client: crate::connection::Client,
    req: i64,
    _connection: crate::connection::Connection,
    /// (stopped as it's dropped)
    _task: crate::rt::Task,
    seq: Arc<AtomicI64>,
}

impl SignIn {
    /// msg sent on a new connection to the host at address; what it hears given to events. here: it's this machine's.
    /// Another's Codex has its page send the browser back to that machine's 127.0.0.1, which is this one's here: that
    /// port's listened on while it waits (codex_relay), and what the browser asks of it passed on.
    pub async fn start(
        address: baude_wire::types::Where,
        msg: Accounts,
        here: bool,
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
        let mut replies = client.stream(&msg).await.map_err(|e| e.to_string())?;
        let req = replies.id();
        let seq = Arc::new(AtomicI64::new(0));
        let (asks, asked) = (client.clone(), seq.clone());
        let task = crate::rt::spawn(async move {
            let mut ended = false;
            let (mut relay, mut port) = (None::<Relay>, None);
            // (how it ended, told once the browser has its page too: the host says the two in either order, and the
            // sign-in's let go of as its end is told)
            let mut end = None;
            loop {
                if end.is_some() && !relay.as_ref().is_some_and(Relay::owes) {
                    let _ = events.send(SignInEvent::End(Ok(end.take().unwrap())));
                }
                let frame = tokio::select! {
                    frame = replies.recv() => frame,
                    () = crate::rt::sleep(PAGE_WAIT), if end.is_some() => {
                        let _ = events.send(SignInEvent::End(Ok(end.take().unwrap())));
                        continue;
                    }
                    (url, page) = Relay::next(&mut relay) => {
                        if let Some(relay) = relay.as_mut()
                            && let Some(cb) = call_back(&asks, req, &asked, &url).await
                        {
                            relay.wait(cb, page);
                        }
                        continue;
                    }
                };
                let Ok(frame) = frame else {
                    if let Some(reply) = end {
                        let _ = events.send(SignInEvent::End(Ok(reply)));
                    } else if !ended {
                        let _ = events.send(SignInEvent::End(Err(say(
                            "host_status.connection_dropped",
                            &[],
                        ))));
                    }
                    return;
                };
                if frame.op != "accounts" {
                    let msg = if frame.op == "error" {
                        frame
                            .decode::<WireError>()
                            .map(|e| e.error)
                            .unwrap_or_else(|_| say("host_status.no_answer", &[]))
                    } else {
                        say("host_status.no_answer", &[])
                    };
                    let _ = events.send(SignInEvent::End(Err(msg)));
                    return;
                }
                let Ok(reply) = frame.decode::<AccountsReply>() else {
                    let _ = events.send(SignInEvent::End(Err(say("host_status.no_answer", &[]))));
                    return;
                };
                if reply.what.as_deref() == Some("callback") {
                    if relay.as_mut().is_some_and(|r| r.answer(&reply)) {
                        continue;
                    }
                    let _ = events.send(SignInEvent::Page(reply));
                } else if reply.line.is_some() && reply.accounts.is_none() {
                    let _ = events.send(SignInEvent::Line(reply.line.unwrap_or_default()));
                } else if let Some(login) = reply.login.as_ref()
                    && reply.accounts.is_none()
                {
                    let _ = events.send(SignInEvent::Login(login.clone()));
                    let wanted = codex_relay::port(login).filter(|_| !here);
                    if wanted != port {
                        port = wanted;
                        // (the last one's let go of first)
                        drop(relay.take());
                        relay = port.and_then(Relay::start);
                        if port.is_some() && relay.is_none() && cfg!(not(target_arch = "wasm32")) {
                            let _ = events.send(SignInEvent::PortTaken);
                        }
                    }
                } else {
                    ended = true;
                    end = Some(reply);
                }
            }
        });
        Ok(SignIn {
            client,
            req,
            _connection: connection,
            _task: task,
            seq,
        })
    }

    /// Another accounts message on the sign-in's request (a code, a callback).
    pub async fn send(&self, mut msg: Accounts) -> bool {
        msg.req = Some(Some(self.req.into()));
        self.client.send(&msg).await.is_ok()
    }

    /// The code the page showed, sent to Claude's sign-in.
    pub async fn code(&self, code: &str) -> bool {
        let mut msg = accounts_req(AccountsWhat::Code);
        msg.code = Some(code.to_owned());
        self.send(msg).await
    }

    /// An address the browser ended on, passed to Codex's sign-in: its cb, to match the page that comes back.
    pub async fn callback(&self, url: &str) -> Option<i64> {
        call_back(&self.client, self.req, &self.seq, url).await
    }
}

/// An address the browser ended on sent on a sign-in's request: its cb.
async fn call_back(client: &crate::connection::Client, req: i64, seq: &AtomicI64, url: &str) -> Option<i64> {
    let cb = seq.fetch_add(1, Ordering::Relaxed) + 1;
    let mut msg = accounts_req(AccountsWhat::Callback);
    msg.url = Some(url.to_owned());
    msg.cb = Some(cb.into());
    msg.req = Some(Some(req.into()));
    client.send(&msg).await.is_ok().then_some(cb)
}

/// Set Codex sign-in method to device code on an existing sign-in request.
pub fn as_device(mut msg: Accounts) -> Accounts {
    msg.method = Some(AccountsMethod::Device);
    msg
}

#[cfg(test)]
mod tests {
    use super::*;
    use baude_wire::types::{AccountsReplyOp, UsageReading};

    fn empty_reply() -> AccountsReply {
        AccountsReply {
            op: AccountsReplyOp::Value,
            req: None,
            what: None,
            error: None,
            accounts: None,
            defaults: None,
            usage: None,
            as_of: None,
            after_turn: None,
            api_key: None,
            line: None,
            login: None,
            page: None,
            cb: None,
            signed_in: None,
            claude_cli: None,
            antigravity_cli: None,
            antigravity_cli_pending: None,
            codex_usage: None,
            tracked: None,
            antigravity_usage: None,
            missing: None,
            disabled: None,
            auto_disable: None,
            auto_resume: None,
            last_usage: None,
            who: None,
        }
    }

    fn section() -> HostSubs {
        let mut s = HostSubs::new(HostChoice {
            key: "local".into(),
            remote: "here".into(),
            name: "local".into(),
            alive: true,
        });
        let mut missing = BTreeMap::new();
        missing.insert(
            "codex".into(),
            Dep {
                dep: "codex".into(),
                name: "Codex".into(),
                r#where: None,
                present: false,
                fix: None,
                link: None,
                group: None,
                check: None,
                ready: None,
                path: None,
            },
        );
        let mut last_usage = BTreeMap::new();
        last_usage.insert(
            "w".into(),
            UsageReading {
                read: serde_json::Number::from(1),
                usage: vec![UsageLimit {
                    key: Some("five_hour".into()),
                    name: "5h".into(),
                    percent: serde_json::Number::from(40),
                    resets: None,
                }],
            },
        );
        let mut reply = empty_reply();
        reply.what = Some("list".into());
        reply.accounts = Some(vec![
            Account {
                id: "w".into(),
                provider: AccountProvider::Claude,
                name: "Work".into(),
                kind: AccountKind::Folder,
            },
            Account {
                id: "t".into(),
                provider: AccountProvider::Claude,
                name: "Token".into(),
                kind: AccountKind::Token,
            },
        ]);
        reply.claude_cli = Some(true);
        reply.codex_usage = Some(true);
        reply.missing = Some(missing);
        reply.disabled = Some(vec!["t".into()]);
        reply.auto_disable = Some(vec![]);
        reply.auto_resume = Some(vec!["w".into()]);
        reply.last_usage = Some(last_usage);
        s.took(Ok(&reply));
        s
    }

    #[test]
    fn account_sources_send_only_their_own_fields() {
        for provider in ["claude", "codex"] {
            let words = add_words(provider, true);
            assert_eq!(words.sources, [Source::Login, Source::Token, Source::Folder]);
            assert_ne!(words.folder_hint, words.token_hint);
            let login = add_msg(provider, Source::Login, "Test", "ignored");
            assert!(login.token.is_none() && login.folder.is_none() && login.home.is_none());
            let token = add_msg(provider, Source::Token, "Test", "sample");
            assert_eq!(token.token.as_deref(), Some("sample"));
            assert!(token.folder.is_none() && token.home.is_none());
            let folder = add_msg(provider, Source::Folder, "Test", "/sample");
            assert!(folder.token.is_none());
            assert_eq!(folder.folder.as_deref(), (provider == "claude").then_some("/sample"));
            assert_eq!(folder.home.as_deref(), (provider == "codex").then_some("/sample"));
        }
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
    fn cached_card_refresh_keeps_the_latest_limits_until_the_reply() {
        let host = HostChoice {
            key: "cache-refresh-test".into(),
            remote: "sample".into(),
            name: "Sample".into(),
            alive: true,
        };
        let mut section = HostSubs::new(host.clone());
        let mut reply = empty_reply();
        reply.usage = Some(Some(vec![UsageLimit {
            key: Some("five_hour".into()),
            name: "5h".into(),
            percent: 37.into(),
            resets: None,
        }]));
        section.read("", Ok(&reply));
        let mut reopened = HostSubs::new(host);
        assert_eq!(reopened.to_read(reopened.usage_ids()), vec![""]);
        assert!(reopened.to_read(reopened.usage_ids()).is_empty());
        let cached = &reopened.cards()[0];
        assert!(cached.stale);
        assert_eq!(cached.limits[0].percent, 37.0);
        reply.usage.as_mut().unwrap().as_mut().unwrap()[0].percent = 54.into();
        reopened.read("", Ok(&reply));
        let fresh = &reopened.cards()[0];
        assert!(!fresh.stale);
        assert_eq!(fresh.limits[0].percent, 54.0);
    }

    #[test]
    fn menu_and_cards_hide_absent_providers_and_follow_the_chat_account() {
        use crate::main_menu::{UsageRow, UsageTarget, listed};
        let target = UsageTarget {
            host: "sample".into(),
            provider: "claude".into(),
            account: Some("token".into()),
        };
        let mut reply = empty_reply();
        reply.accounts = Some(vec![]);
        reply.claude_cli = Some(false);
        let mut section = HostSubs::default();
        section.took(Ok(&reply));
        assert!(section.cards().is_empty());
        assert_eq!(listed(&target, Ok(&reply)), UsageRow::None);
        reply.accounts = Some(vec![Account {
            id: "token".into(),
            name: "Sample".into(),
            kind: AccountKind::Token,
            provider: AccountProvider::Claude,
        }]);
        section.took(Ok(&reply));
        let UsageRow::Shown { name, read: Some(request), .. } = listed(&target, Ok(&reply)) else {
            panic!("expected the chat's subscription");
        };
        assert_eq!(name, "Sample");
        assert_eq!(request.id.as_deref(), Some("token"));
        let mut pending = empty_reply();
        pending.usage = Some(None);
        pending.after_turn = Some(true);
        section.read("token", Ok(&pending));
        let cards = section.cards();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].lines, Some(Lines::Said(say("subscriptions.after_turn", &[]))));
    }

    #[test]
    fn menu_and_settings_show_week_before_five_hours_then_other_limits() {
        let read = Read::Limits {
            limits: ["other", "five_hour", "seven_day"].into_iter().map(|key| Limit {
                key: key.into(), name: key.into(), percent: 40.0, resets: None,
            }).collect(),
            tracked: None,
        };
        let mut host = section();
        host.usage.insert("w".into(), (read.clone(), None));
        let settings = host.cards()[1].lines.clone().unwrap();
        for (expected, lines) in [(1, crate::main_menu::usage_lines(&read, None)), (2, settings)] {
            let Lines::Bars { columns, groups, .. } = lines else { panic!() };
            assert_eq!(columns, expected);
            let labels: Vec<_> = groups.into_iter().flat_map(|(_, cells)| cells)
                .map(|cell| cell.name).collect();
            assert_eq!(labels, [say("subscriptions.week", &[]), say("subscriptions.five_hour", &[]), "other".into()]);
        }
    }

    #[test]
    fn pooled_accounts_keep_their_host_and_sort_by_week_or_next_reset() {
        let make = |name: &str, week: f64, short: f64, seconds: f64| {
            let mut s = section();
            let host = s.host.as_mut().unwrap();
            host.key = name.into();
            host.remote = name.into();
            host.name = name.into();
            let limits = [("five_hour", short), ("seven_day", week)].into_iter().map(|(key, percent)| Limit {
                key: key.into(), name: key.into(), percent, resets: Some(when::now() + seconds),
            }).collect();
            s.usage.insert("w".into(), (Read::Limits { limits, tracked: None }, None));
            s
        };
        let hosts = [make("alpha", 20.0, 90.0, 3600.0), make("beta", 60.0, 5.0, 600.0)];
        let by_host = arrange(&hosts, View::Host, None);
        assert_eq!(by_host.len(), 2);
        assert!(by_host.iter().flat_map(|g| &g.cards).all(|(_, tag)| !tag));
        for (key, first) in [("usage", "alpha"), ("reset", "beta")] {
            let groups = arrange(&hosts, View::Provider, Some((key.into(), false)));
            assert_eq!(groups[0].cards.len(), 6);
            assert_eq!(groups[0].cards[0].0.host_key, first);
            assert!(groups[0].cards.iter().all(|(_, tag)| *tag));
        }
        let mut settings = Settings::default();
        settings.subscription_view = Some(View::Provider);
        assert_eq!(set_view(&settings, View::Provider), View::None);
    }

    /// A sign-in of Codex's at a host that says its page sends the browser back to port, then answers each callback
    /// with a page naming its address, in the order they came; as a browser elsewhere sees it. A code of "last" ends the
    /// sign-in, its end told before its page.
    #[cfg(unix)]
    #[tokio::test]
    async fn codexs_way_back_reaches_another_machines_sign_in() {
        use futures_util::{SinkExt, StreamExt};
        use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpStream};
        use tokio_util::codec::{Framed, LinesCodec};
        let host = |port: u16| {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("host.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let task = tokio::spawn(async move {
                let _dir = dir;
                let mut channel = Framed::new(listener.accept().await.unwrap().0, LinesCodec::new());
                while let Some(Ok(line)) = channel.next().await {
                    let asked: serde_json::Value = serde_json::from_str(&line).unwrap();
                    // (read as the host reads it: a whole address, or it isn't one)
                    let url = asked["url"].as_str().and_then(|u| url::Url::parse(u).ok())
                        .filter(|u| u.path().ends_with("/auth/callback")).and_then(|u| u.query().map(str::to_owned));
                    if url.as_deref().is_some_and(|q| q.contains("code=last")) {
                        let end = serde_json::json!({"op": "accounts", "req": asked["req"], "accounts": []});
                        channel.send(end.to_string()).await.unwrap();
                    }
                    let answer = match (asked["op"].as_str(), asked["what"].as_str()) {
                        (Some("hello"), _) => serde_json::json!({"op": "hello", "server": {"id": "studio"}}),
                        (Some("accounts"), Some("callback")) => match url {
                            Some(query) => serde_json::json!({"op": "accounts", "what": "callback", "req": asked["req"], "cb": asked["cb"],
                                "page": {"status": 200, "type": "text/html", "body": format!("Signed in by {query}")}}),
                            None => serde_json::json!({"op": "accounts", "what": "callback", "req": asked["req"], "cb": asked["cb"],
                                "error": "not an address"}),
                        },
                        (Some("accounts"), _) => serde_json::json!({"op": "accounts", "req": asked["req"], "login":
                            {"state": "signing_in", "method": "browser", "url": "https://example.invalid/login", "port": port}}),
                        _ => continue,
                    };
                    channel.send(answer.to_string()).await.unwrap();
                }
            });
            (socket, task)
        };
        let to = |socket: &std::path::Path| baude_wire::types::Where { via: baude_wire::types::WhereVia::Unix, path: Some(socket.to_str().unwrap().into()), ..Default::default() };
        let get = async |port: u16, path: &str, host: String| {
            let mut browser = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
            browser.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes()).await.unwrap();
            let mut page = String::new();
            browser.read_to_string(&mut page).await.unwrap();
            Some(page)
        };
        let ask = || accounts_req(AccountsWhat::SignIn);
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        let (socket, _host) = host(port);

        // taken here: said, and the pasted address answered as it was
        let (tx, mut heard) = tokio::sync::mpsc::unbounded_channel();
        let sign_in = SignIn::start(to(&socket), ask(), false, tx).await.unwrap();
        assert!(matches!(heard.recv().await, Some(SignInEvent::Login(_))));
        assert!(matches!(heard.recv().await, Some(SignInEvent::PortTaken)));
        assert_eq!(sign_in.callback("http://localhost/auth/callback?code=typed").await, Some(1));
        assert!(matches!(heard.recv().await, Some(SignInEvent::Page(_))));
        drop(sign_in);
        drop(free);

        // this machine's own: Codex listens there itself
        let (socket, _host) = host(port);
        let (tx, mut heard) = tokio::sync::mpsc::unbounded_channel();
        let own = SignIn::start(to(&socket), ask(), true, tx).await.unwrap();
        assert!(matches!(heard.recv().await, Some(SignInEvent::Login(_))));
        assert_eq!(get(port, "/auth/callback?code=x", format!("localhost:{port}")).await, None);
        drop(own);

        let (socket, _host) = host(port);
        let (tx, mut heard) = tokio::sync::mpsc::unbounded_channel();
        let sign_in = SignIn::start(to(&socket), ask(), false, tx).await.unwrap();
        assert!(matches!(heard.recv().await, Some(SignInEvent::Login(_))));
        // (listened on just after it's told)
        let mut page = None;
        for _ in 0..100 {
            page = get(port, "/auth/callback?code=x&state=y", format!("localhost:{port}")).await;
            if page.is_some() { break }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let page = page.unwrap();
        assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.ends_with("Signed in by code=x&state=y"), "{page}");
        // nothing else is passed on, nor what another site's page asks of it by a name of its own
        assert!(get(port, "/other", format!("localhost:{port}")).await.unwrap().starts_with("HTTP/1.1 404"));
        assert!(get(port, "/auth/callback?code=z", "evil.example".into()).await.unwrap().starts_with("HTTP/1.1 400"));
        assert!(heard.try_recv().is_err(), "none of it's the box's");
        // the last page reaches the browser though the host said the end first, and the end's told once it has
        let page = get(port, "/auth/callback?code=last", format!("localhost:{port}")).await.unwrap();
        assert!(page.ends_with("Signed in by code=last"), "{page}");
        assert!(matches!(heard.recv().await, Some(SignInEvent::End(Ok(_)))));
        // cancelled: let go of
        drop(sign_in);
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).await.is_err() { return }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("still listening");
    }

    #[test]
    fn signin_retries_isolate_browser_device_and_pasted_code_events() {
        let mut card = SignInCard::codex(false, false);
        let first = card.attempt();
        assert!(card.clone().belongs_to(&first));
        card.login(&serde_json::from_str(r#"{"state":"signing_in","method":"browser","url":"https://example.invalid/login","port":1455}"#).unwrap());
        card.port_taken();
        assert!(card.note.is_some());
        assert!(card.address_box && card.cancel && !card.again);
        assert!(card.body.as_ref().unwrap().1.is_some());
        card.ended(Err("cancelled"));
        assert!(card.again && !card.cancel && !card.address_box);
        assert!(card.note.is_none());
        card.port_taken();
        assert!(card.note.is_none(), "nothing to paste it in");
        drop(card);
        let mut retry = SignInCard::codex(false, true);
        assert!(!retry.belongs_to(&first));
        retry.login(&serde_json::from_str(r#"{"state":"signing_in","method":"device","url":"https://example.invalid/device","code":"SAMPLE"}"#).unwrap());
        assert_eq!(retry.device_code.as_deref(), Some("SAMPLE"));
        assert!(!retry.address_box);
        retry.login(&serde_json::from_str(r#"{"state":"signed_in","method":"device"}"#).unwrap());
        assert!(retry.done && retry.device_code.is_none());
        let mut claude = SignInCard::code("sign_in.signing_in");
        claude.heard("Open https://example.invalid/login");
        assert!(claude.code_box && claude.cancel);
        claude.code_sent();
        assert!(claude.checking);
        claude.ended(Err("cancelled"));
        assert!(claude.again && !claude.code_box && !claude.cancel);
    }

    #[test]
    fn missing_provider_uses_the_hosts_install_guidance_until_refreshed() {
        let mut host = section();
        host.missing.get_mut("codex").unwrap().fix = Some(Some("install sample".into()));
        let dep = host.missing_tools().next().unwrap();
        assert_eq!(dep.dep, "codex");
        assert!(matches!(crate::deps_page::dep_end(dep), crate::deps_page::DepEnd::Fix(cmd) if cmd == "install sample"));
        assert!(!host.cli_card("codex"));
        host.took(Err("offline"));
        assert_eq!(host.missing_tools().count(), 0);
        let mut reply = empty_reply();
        reply.accounts = Some(vec![]);
        host.took(Ok(&reply));
        assert_eq!(host.missing_tools().count(), 0);
    }

    #[test]
    fn spent_cards_go_last() {
        let mut s = section();
        let mut reply = empty_reply();
        reply.usage = Some(Some(vec![UsageLimit {
            key: Some("seven_day".into()),
            name: "Week".into(),
            percent: serde_json::Number::from(100),
            resets: None,
        }]));
        s.read("w", Ok(&reply));
        let groups = arrange(&[s], View::Host, None);
        assert_eq!(groups.last().unwrap().heading, Heading::Exhausted);
    }

    #[test]
    fn reads_say_why_not() {
        let mut reply = empty_reply();
        reply.usage = Some(None);
        reply.after_turn = Some(true);
        assert_eq!(
            read_of(Ok(&reply)).0,
            Read::Said(say("subscriptions.after_turn", &[]))
        );
        assert_eq!(fmt_g(25.0), "25");
        assert_eq!(fmt_g(12.5), "12.5");
    }
}
