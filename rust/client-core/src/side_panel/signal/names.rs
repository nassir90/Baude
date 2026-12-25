//! What Signal's names are made of: the names in a reply
//! worth looking up, a name's kind by its shape, and what's never a link (a cloud provider's name).

use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, RwLock},
};

use fancy_regex::Regex;

pub const METHODS: &str = "GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS";
pub const EXT: &str = "py|pyi|ts|tsx|js|jsx|mjs|cjs|rs|go|java|kt|rb|sh|bash|ya?ml|toml|json|md|css|scss|html|sql|tf|tsl|tsp|mmd|svg|ini|cfg|conf";
pub const MORE_EXT: &str =
    "lock|txt|log|csv|png|jpe?g|gif|webp|pdf|xml|tpl|j2|mako|dockerfile|env|example|sample|bak";
pub const KUBE_NAME: &str = r"[a-z0-9](?:[a-z0-9.-]{0,251}[a-z0-9])?";

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a Signal pattern")
}

/// A pattern compiled once in this process and kept, whichever thread asks (the window's, each Signal's own): they're
/// a fixed few, compiling one each time a name was looked at took half the time a long chat took to draw, and a set
/// for each thread took 7 MB a thread.
fn re(pattern: &str) -> &'static Regex {
    static KEPT: LazyLock<RwLock<HashMap<String, &'static Regex>>> = LazyLock::new(RwLock::default);
    if let Some(kept) = KEPT.read().unwrap().get(pattern) {
        return kept;
    }
    #[cfg(test)]
    COMPILED.with_borrow_mut(|all| all.push(pattern.to_owned()));
    // (compiled before the lock's held: those already there are read meanwhile)
    let compiled = compile(pattern);
    KEPT.write()
        .unwrap()
        .entry(pattern.to_owned())
        .or_insert_with(|| Box::leak(Box::new(compiled)))
}

#[cfg(test)]
thread_local! {
    /// The patterns this thread has compiled (re).
    pub(crate) static COMPILED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

macro_rules! pattern {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| compile(&$pat));
    };
}

fn full(r: &Regex, t: &str) -> bool {
    r.find(t)
        .ok()
        .flatten()
        .is_some_and(|m| m.start() == 0 && m.end() == t.len())
}

fn full_re(pattern: &str, t: &str) -> bool {
    full(re(&format!("^(?:{pattern})$")), t)
}

pattern!(
    PLAIN,
    format!(
        r"(?<![\w/.@`$-])(?:(?P<symbol>[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*\(\))|(?P<route>(?:{METHODS})\s+(?:…|\.\.\.)?/[\w./{{}}<>:~*-]*[\w}}>*-])|(?P<pr>(?:PR|pull request) #\d+|[\w.-]+/[\w.-]+#\d+)|(?P<env>[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+)|(?P<commit>[0-9a-f]{{7,40}})|(?P<file>(?:[\w.@+-]+/)*[\w@+-][\w.@+-]*\.(?:{EXT})(?::\d+(?::\d+)?)?))(?![\w/-])"
    )
);
pattern!(
    BLOCK_ROUTE,
    format!(r"(?<![\w-])(?:{METHODS})\s+(?:…|\.\.\.)?/[\w./{{}}<>:~*-]*[\w}}>*-]")
);
pattern!(CATALOGUE_TOKEN, r"(?<![\w./@-])[\w@][\w.@/-]*\w");
pattern!(ELLIPSIS_HASH, r"(?<=[0-9a-f]{7})(?:…|\.\.\.)$");

/// The one spelling of a name as written: trimmed, its spaces one, an ellipsised hash without its dots (ref_key).
pub fn key(text: &str) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    ELLIPSIS_HASH.replace(&t, "").into_owned()
}

/// A commit hash as people write one: 7-12 hex digits, or all 40 (64), letters and digits both.
pub fn hashlike(t: &str) -> bool {
    let n = t.len();
    t.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && ((7..=12).contains(&n) || n == 40 || n == 64)
        && t.bytes().any(|b| b.is_ascii_alphabetic())
        && t.bytes().any(|b| b.is_ascii_digit())
}

/// A range of commits as git writes one (a..b, a...b): (from, to).
pub fn commit_range(t: &str) -> Option<(String, String)> {
    let (a, b) = t.split_once("...").or_else(|| t.split_once(".."))?;
    (hashlike(a) && hashlike(b)).then(|| (a.to_owned(), b.to_owned()))
}

/// Whether a name looks like code: a call, a dotted name, snake_case, camelCase or a PascalCase compound (ref_symbolish).
pub fn symbolish(t: &str) -> bool {
    static M: LazyLock<Regex> = LazyLock::new(|| {
        compile(r"^([A-Za-z_]\w*(?:\[\d*\*?\])?(?:\.[A-Za-z_]\w*(?:\[\d*\*?\])?)*)(\([^()]*\))?$")
    });
    let Ok(Some(caps)) = M.captures(t) else {
        return false;
    };
    let name = re(r"\[[^\]]*\]")
        .replace_all(caps.get(1).unwrap().as_str(), "")
        .into_owned();
    caps.get(2).is_some()
        || name.contains('.')
        || re(r"[a-z0-9]_\w|^_+[a-z]").is_match(&name).unwrap_or(false)
        || full_re(r"[a-z]+[A-Z]\w*", &name)
        || full_re(r"[A-Z][a-z0-9]+[A-Z]\w*", &name)
}

/// A backticked span that's more than one name (ref_span): its shape's word ("shape", "pair", "query", "excerpt").
pub fn span(t: &str) -> Option<&'static str> {
    let t = key(t);
    if symbolish(&t) {
        return None;
    }
    let id = r"[A-Za-z_]\w*";
    let dotted = format!(r"{id}(?:\.{id})*");
    if full_re(
        &format!(
            r"(?:({dotted})\s*[:=]\s*)?\[?\{{\s*({id}\??(?:\s*,\s*{id}\??)+)(?:\s*,\s*(?:\.\.\.|…))?\s*\}}\]?"
        ),
        &t,
    ) {
        return Some("shape");
    }
    if let Ok(Some(c)) = re(&format!(
        r#"^([a-z_]\w*(?:\.{id})*):\s+(["']?)([\w.-]+)\2$"#
    ))
    .captures(t.as_str())
    {
        let value = c.get(3).unwrap().as_str();
        let lower = value.to_lowercase();
        return ((re(r"[A-Za-z]{2}").is_match(value).unwrap_or(false)
            && !["true", "false", "null", "none", "yes", "no"].contains(&lower.as_str()))
            || full_re(r"\d{3,}", value))
        .then_some("pair");
    }
    if full_re(r"\?(\w+)=([^&\s]*)(?:&\w+=[^&\s]*)*", &t) {
        return Some("query");
    }
    let letters = re(r"\.\.\.|…|\W").replace_all(&t, "").len();
    if re(r"[A-Za-z_]\w").is_match(&t).unwrap_or(false)
        && re(r#"[=\["'(]|->"#).is_match(&t).unwrap_or(false)
        && !t.contains("://")
        && !re(&format!(r"^(?:-|\$|(?:{METHODS})\s)"))
            .is_match(&t)
            .unwrap_or(false)
        && letters >= 3
    {
        return Some("excerpt");
    }
    None
}

/// The Kubernetes kinds by their names and kubectl's short names.
pub fn kube_kind(word: &str) -> Option<&'static str> {
    const KINDS: &[(&str, &str)] = &[
        ("Pod", "po pod pods"),
        ("Deployment", "deploy deployment deployments"),
        ("Service", "svc service services"),
        ("StatefulSet", "sts statefulset statefulsets"),
        ("DaemonSet", "ds daemonset daemonsets"),
        ("ReplicaSet", "rs replicaset replicasets"),
        ("Job", "job jobs"),
        ("CronJob", "cj cronjob cronjobs"),
        ("ConfigMap", "cm configmap configmaps"),
        ("Secret", "secret secrets"),
        ("Ingress", "ing ingress ingresses"),
        ("Namespace", "ns namespace namespaces"),
        ("ServiceAccount", "sa serviceaccount serviceaccounts"),
        (
            "PersistentVolumeClaim",
            "pvc persistentvolumeclaim persistentvolumeclaims",
        ),
        (
            "HorizontalPodAutoscaler",
            "hpa horizontalpodautoscaler horizontalpodautoscalers",
        ),
        ("NetworkPolicy", "netpol networkpolicy networkpolicies"),
        ("Role", "role roles"),
        ("RoleBinding", "rolebinding rolebindings"),
        ("ClusterRole", "clusterrole clusterroles"),
        ("StorageClass", "sc storageclass storageclasses"),
        ("Rollout", "rollout rollouts"),
        ("Certificate", "cert certificate certificates"),
        ("HTTPRoute", "httproute httproutes"),
        ("Gateway", "gateway gateways"),
        ("CustomResourceDefinition", "crd crds"),
    ];
    let w = word.to_lowercase();
    KINDS
        .iter()
        .find(|(_, aliases)| aliases.split(' ').any(|a| a == w))
        .map(|(k, _)| *k)
}

/// A name written the way Kubernetes is talked about (ref_kube): ("object", kind, name), ("name", name), ("values",
/// key), ("field", path), ("context", arn).
pub fn kube(t: &str) -> Option<(&'static str, String, String)> {
    let t = key(t);
    if let Ok(Some(c)) =
        re(r"^(?:\{\{-?\s*)?\$?\.Values\.([A-Za-z_][\w-]*(?:\.[A-Za-z_][\w-]*)*)(?:\s*-?\}\})?$")
            .captures(t.as_str())
    {
        return Some(("values", c[1].to_owned(), String::new()));
    }
    if let Ok(Some(c)) =
        re(r"^\.?((?:spec|metadata)(?:\.[A-Za-z_][\w-]*(?:\[[^\]]*\])?)+)$").captures(t.as_str())
    {
        return Some((
            "field",
            re(r"\[[^\]]*\]").replace_all(&c[1], "").into_owned(),
            String::new(),
        ));
    }
    if full_re(r"arn:aws:eks:[\w-]+:\d+:cluster/[\w.-]+", &t) {
        return Some(("context", t, String::new()));
    }
    if let Ok(Some(c)) = re(&format!(
        r"^([A-Za-z][A-Za-z0-9]*)(?:\.[\w.]+)?/({KUBE_NAME})$"
    ))
    .captures(t.as_str())
        && !re(&format!(r"(?i)\.(?:{EXT}|{MORE_EXT})$"))
            .is_match(&c[2])
            .unwrap_or(false)
        && let Some(kind) = kube_kind(&c[1])
    {
        return Some(("object", kind.to_owned(), c[2].to_owned()));
    }
    if full_re(r"[a-z0-9]+(?:-[a-z0-9]+)+", &t)
        && (4..=63).contains(&t.len())
        && t.bytes().any(|b| b.is_ascii_lowercase())
        && !full_re(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", &t)
    {
        return Some(("name", t, String::new()));
    }
    None
}

/// A command as replies write one (ref_command): Some if Signal can place it (a module run, a file it runs, a flag).
pub fn command(t: &str) -> Option<(&'static str, String)> {
    let t = key(t);
    let mut words: Vec<&str> = t.split(' ').collect();
    while words
        .first()
        .is_some_and(|w| full_re(r"[A-Z_][A-Z0-9_]*=\S*", w))
    {
        words.remove(0);
    }
    if words.len() < 2 || t.len() > 160 || !full_re(r"[\w./~-]+", words[0]) {
        return None;
    }
    if full_re(r"--[A-Za-z][\w-]*", words[0]) && words.len() == 2 {
        return Some(("flag", words[0].to_owned()));
    }
    if let Some(i) = words[..words.len() - 1].iter().position(|w| *w == "-m")
        && i > 0
        && full_re(
            r"python[\d.]*",
            words[i - 1].rsplit('/').next().unwrap_or(""),
        )
        && full_re(r"[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*", words[i + 1])
    {
        return Some(("module", words[i + 1].to_owned()));
    }
    for w in &words {
        if w.starts_with('-')
            || w.contains('<')
            || w.contains('$')
            || w.contains('*')
            || w.contains("://")
        {
            continue;
        }
        let w = w
            .rsplit_once('=')
            .map_or(*w, |(_, v)| v)
            .trim_matches(|c| c == '\'' || c == '"');
        if full_re(&format!(r"(?i)[\w./~@+-]*[\w@+-]\.(?:{EXT})"), w) {
            return Some(("file", w.to_owned()));
        }
    }
    let flag = words[1..]
        .iter()
        .find(|w| full_re(r"--[A-Za-z][\w-]*(?:=\S*)?", w))
        .map(|w| w.split('=').next().unwrap_or(w).to_owned());
    if let Some(flag) = flag
        && full_re(r"[a-z][\w.-]*", words[0])
    {
        return Some(("flag", flag));
    }
    None
}

/// What a name may be by its shape (ref_kind): a guess the lookups settle, or None if it doesn't look like a name.
pub fn kind(text: &str) -> Option<&'static str> {
    let t = key(text);
    if t.is_empty() || t.len() > 200 || t.contains('\n') {
        return None;
    }
    if full_re(&format!(r"(?:{METHODS})\s+(?:…|\.\.\.)?/\S*"), &t)
        || full_re(r"(?:…|\.\.\.)/[\w.{}<>:~*-]+(?:/[\w.{}<>:~*-]*)*", &t)
        || full_re(
            r"/(?:v\d+|api|private|internal|auth|__[\w-]+)(?:/[\w.{}<>:~*-]*)*(?:…|\.\.\.)?",
            &t,
        )
    {
        return Some("route");
    }
    if hashlike(&t) || commit_range(&t).is_some() {
        return Some("commit");
    }
    if full_re(r"[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+", &t) {
        return Some("env");
    }
    if full_re(r"(?i)(?:(?:PR|pull request) )?#\d+|[\w.-]+/[\w.-]+#\d+", &t) {
        return Some("pr");
    }
    if full_re(r"--[A-Za-z][\w-]*", &t) {
        return Some("cli");
    }
    if let Some((what, _, _)) = kube(&t) {
        return Some(if what == "values" || what == "field" {
            "config"
        } else {
            "k8s"
        });
    }
    if t.contains(' ') {
        if re(r"^(?:[\w./~-]*/)?(?:kubectl|kubectx|oc|helm)\s")
            .is_match(&t)
            .unwrap_or(false)
        {
            return command(&t).map(|_| "cli");
        }
        return if (t.contains('(') && symbolish(&t)) || span(&t).is_some() {
            Some("symbol")
        } else if command(&t).is_some() {
            Some("cli")
        } else {
            None
        };
    }
    let path = re(r":\d+(?::\d+)?$").replace(&t, "").into_owned();
    if path.starts_with('@') {
        return None;
    }
    if path.contains('/') {
        if !full_re(r"[\w.@+~/-]+", &path) {
            return None;
        }
        let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if !path.ends_with('/')
            && !path.starts_with(['/', '~', '.'])
            && !re(r"\.[A-Za-z][A-Za-z0-9]{0,7}$")
                .is_match(last)
                .unwrap_or(false)
        {
            return Some("branch");
        }
        return Some("file");
    }
    if full_re(
        &format!(r"(?i)[\w@+-][\w.@+-]*\.(?:{EXT}|{MORE_EXT})"),
        &path,
    ) {
        return Some("file");
    }
    (symbolish(&t) || span(&t).is_some()).then_some("symbol")
}

/// Whether a backticked span is linked only once it's found (ref_quiet): a piece of code, a command or flag, or a bare
/// kebab-case name.
pub fn quiet(surface: &str) -> bool {
    span(surface) == Some("excerpt")
        || kind(surface) == Some("cli")
        || kube(surface).is_some_and(|(what, _, _)| what == "name")
}

/// Well-known cloud, hosting and platform providers: never a link, nor their products (CLOUD_PROVIDERS).
const CLOUD_PROVIDERS: &[&str] = &[
    "cloudflare",
    "vercel",
    "netlify",
    "supabase",
    "firebase",
    "shopify",
    "aws",
    "amazon web services",
    "gcp",
    "google cloud",
    "google cloud platform",
    "azure",
    "microsoft azure",
    "heroku",
    "digitalocean",
    "digital ocean",
    "fly.io",
    "linode",
    "akamai",
    "fastly",
    "hetzner",
    "ovh",
    "ovhcloud",
    "render.com",
    "railway.app",
    "planetscale",
    "upstash",
    "appwrite",
    "auth0",
    "okta",
    "stripe",
    "twilio",
    "sendgrid",
    "mailgun",
    "sentry",
    "datadog",
    "new relic",
    "github pages",
    "oracle cloud",
    "ibm cloud",
    "alibaba cloud",
    "backblaze",
];

/// Whether a name is a cloud provider's, or one and a word after it (AWS Lambda): never a link (P272). Written all in
/// lower case it's as likely this code's own.
pub fn cloud_provider(surface: &str) -> bool {
    let name = surface.trim();
    if name == name.to_lowercase() {
        return false;
    }
    let name = name.to_lowercase();
    if CLOUD_PROVIDERS.contains(&name.as_str()) {
        return true;
    }
    let mut head = name.rsplit_once(' ').map(|(h, _)| h.to_owned());
    while let Some(h) = head {
        if CLOUD_PROVIDERS.contains(&h.as_str()) {
            return true;
        }
        head = h.rsplit_once(' ').map(|(h, _)| h.to_owned());
    }
    false
}

/// Claude Code's built-in tools (signalrefs' TOOL_NAMES' start: what the CLI lists).
pub const TOOL_NAMES: &[&str] = &[
    "Agent",
    "Task",
    "Bash",
    "BashOutput",
    "Edit",
    "MultiEdit",
    "Write",
    "Read",
    "Glob",
    "Grep",
    "LS",
    "NotebookEdit",
    "NotebookRead",
    "WebFetch",
    "WebSearch",
    "TodoWrite",
    "ExitPlanMode",
    "KillShell",
    "KillBash",
    "Skill",
    "SlashCommand",
    "AskUserQuestion",
    "ListMcpResourcesTool",
    "ReadMcpResourceTool",
    "TaskOutput",
    "TaskStop",
];

/// Claude Code's built-in subagent types.
pub const SUBAGENTS_BUILT_IN: &[(&str, &str)] = &[
    (
        "general-purpose",
        "researches, searches and runs multi-step tasks (all tools)",
    ),
    ("Explore", "searches a codebase fast, read-only"),
    ("Plan", "designs an implementation plan, read-only"),
    ("statusline-setup", "configures the status line"),
    ("output-style-setup", "creates an output style"),
];

/// Whether a backticked name is a tool, subagent type or skill (ref_tool_kind): a tool name that's a plain word
/// counts only with "tool" beside it.
pub fn tool_kind(
    name: &str,
    before: &str,
    after: &str,
    agents: &[String],
    skills: &[String],
) -> Option<&'static str> {
    if TOOL_NAMES.contains(&name) || name.starts_with("mcp__") {
        if full_re(r"[A-Z][a-z]+", name) {
            let near = format!(
                "{} {}",
                before
                    .chars()
                    .rev()
                    .take(40)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>(),
                after.chars().take(40).collect::<String>()
            )
            .to_lowercase();
            return re(r"\btools?\b")
                .is_match(&near)
                .unwrap_or(false)
                .then_some("tool");
        }
        return Some("tool");
    }
    let built_in = SUBAGENTS_BUILT_IN.iter().any(|(n, _)| *n == name);
    if agents.iter().any(|a| a == name) && (!built_in || name.contains('-')) {
        return Some("subagent");
    }
    if built_in && name.contains('-') {
        return Some("subagent");
    }
    if skills.iter().any(|s| s == name) && (name.contains('-') || name.contains(':')) {
        return Some("skill");
    }
    None
}

/// The kind a reply gives a backticked name ("the `x` Deployment", "Service `x`", "the `staging` context").
pub fn kube_hint(before: &str, after: &str) -> Option<String> {
    let hint = r"Deployment|StatefulSet|DaemonSet|CronJob|Job|Service|Ingress|ConfigMap|Secret|Pod|Namespace|HelmRelease|Rollout|pod|deployment|service|namespace|context|kube context";
    let caught = re(&format!(r"^\s+({hint})s?\b"))
        .captures(after)
        .ok()
        .flatten()
        .or_else(|| {
            re(&format!(r"\b({hint})\s+$"))
                .captures(before)
                .ok()
                .flatten()
        })?;
    let word = caught[1].split(' ').next_back().unwrap_or("").to_owned();
    Some(if word == "context" {
        "context".into()
    } else {
        kube_kind(&word).map_or(word, str::to_owned)
    })
}

/// A name found in a reply: its kind guess, and whether it's shown (as pending) before it's found.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub kind: &'static str,
    pub strong: bool,
}

/// What's said in fenced code blocks taken out (and returned, for their routes).
fn without_blocks(text: &str) -> (String, Vec<String>) {
    static BLOCKS: LazyLock<Regex> =
        LazyLock::new(|| compile(r"(?ms)^\s*```.*?(?:^\s*```[^\n]*$|\z)"));
    let blocks = BLOCKS
        .find_iter(text)
        .flatten()
        .map(|m| m.as_str().to_owned())
        .collect();
    (BLOCKS.replace_all(text, "").into_owned(), blocks)
}

/// A reply's text split at its code spans: (text, whether it's a `span`), in order.
pub fn code_split(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        match after.find(['`', '\n']) {
            Some(end) if after.as_bytes()[end] == b'`' && end > 0 => {
                out.push((rest[..start].to_owned(), false));
                out.push((after[..end].to_owned(), true));
                rest = &after[end + 1..];
            }
            _ => {
                out.push((rest[..start + 1].to_owned(), false));
                rest = after;
            }
        }
    }
    out.push((rest.to_owned(), false));
    out
}

/// The names in a reply worth looking up (ref_candidates): {surface: candidate}, with the kinds the reply gives names
/// (hints). Backticked spans can be anything name-shaped; plain text only the shapes that are rarely ordinary words.
pub fn candidates(
    text: &str,
    agents: &[String],
    skills: &[String],
    hints: &mut BTreeMap<String, String>,
) -> BTreeMap<String, Candidate> {
    let mut found = BTreeMap::new();
    let (text, blocks) = without_blocks(text);
    for block in blocks {
        for m in BLOCK_ROUTE.find_iter(block.as_str()).flatten() {
            found.entry(key(m.as_str())).or_insert(Candidate {
                kind: "route",
                strong: false,
            });
        }
    }
    let parts = code_split(&text);
    for (i, (part, code)) in parts.iter().enumerate() {
        if *code {
            let before = if i > 0 { parts[i - 1].0.as_str() } else { "" };
            let after = parts.get(i + 1).map_or("", |p| p.0.as_str());
            if let Some(tool) = tool_kind(part, before, after, agents, skills) {
                found.insert(
                    part.clone(),
                    Candidate {
                        kind: tool,
                        strong: true,
                    },
                );
            } else if let Some(hint) = kube_hint(before, after).filter(|_| full_re(KUBE_NAME, part))
            {
                found.insert(
                    part.clone(),
                    Candidate {
                        kind: "k8s",
                        strong: hint != "context",
                    },
                );
                hints.insert(part.clone(), hint);
            } else if let Some(k) = kind(part) {
                found.insert(
                    key(part),
                    Candidate {
                        kind: k,
                        strong: !quiet(part),
                    },
                );
            } else if full_re(r"\d{7,12}", part) {
                found.insert(
                    part.clone(),
                    Candidate {
                        kind: "commit",
                        strong: false,
                    },
                );
            }
            continue;
        }
        let plain = re(r"\[[^\]]*\]\([^)\s]*\)|https?://\S+").replace_all(part, " ");
        for c in re(r"\b([A-Z][A-Za-z]+|mcp__[\w-]+) tool\b")
            .captures_iter(&*plain)
            .flatten()
        {
            if TOOL_NAMES.contains(&&c[1]) {
                found.entry(c[0].to_owned()).or_insert(Candidate {
                    kind: "tool",
                    strong: true,
                });
            }
        }
        for c in PLAIN.captures_iter(&*plain).flatten() {
            let s = c.get(0).unwrap().as_str();
            let k = ["symbol", "route", "pr", "env", "commit", "file"]
                .into_iter()
                .find(|g| c.name(g).is_some())
                .unwrap_or("symbol");
            if k == "commit" && !hashlike(s) {
                continue;
            }
            found.entry(key(s)).or_insert(Candidate {
                kind: k,
                strong: false,
            });
        }
    }
    found
}

/// Where in a text the plain names are (outside code and links): (byte start, end, the name, its kind group).
pub fn plain_spans(text: &str) -> Vec<(usize, usize, String)> {
    PLAIN
        .find_iter(text)
        .flatten()
        .map(|m| (m.start(), m.end(), m.as_str().to_owned()))
        .collect()
}

/// The catalogue's tokens in prose: (start, end, token).
pub fn catalogue_tokens(text: &str) -> Vec<(usize, usize, String)> {
    CATALOGUE_TOKEN
        .find_iter(text)
        .flatten()
        .map(|m| (m.start(), m.end(), m.as_str().to_owned()))
        .collect()
}

const CATALOGUE_STOP: &str = "main master develop development dev staging stage production prod test tests testing default public private local remote origin upstream head data user users job jobs app apps api web www db docs doc src lib libs build dist bin config configs settings index vendor node_modules kube-system kube-public kube-node-lease read-only follow-up built-in real-time end-to-end e-mail re-run set-up sign-in sign-up log-in opt-in opt-out up-to-date top-level one-off well-known long-running self-hosted open-source third-party back-end front-end server-side client-side e.g i.e";

/// Whether a name is distinctive enough to link wherever it's written (catalogue_shaped).
pub fn catalogue_shaped(name: &str) -> bool {
    name.chars().count() >= 4
        && name
            .chars()
            .any(|c| "-_./".contains(c) || c.is_ascii_digit())
        && !CATALOGUE_STOP.split(' ').any(|w| w == name.to_lowercase())
        && !name.starts_with('_')
        && !full_re(r"v?[\d.:/-]+\w?", name)
}

/// The names in a reply the catalogue has (catalogue_hits): in prose the distinctive ones, in backticks any.
pub fn catalogue_hits(
    text: &str,
    has: &dyn Fn(&str) -> Option<&'static str>,
) -> BTreeMap<String, Candidate> {
    let mut found = BTreeMap::new();
    let (text, _) = without_blocks(text);
    for (part, code) in code_split(&text) {
        if code {
            let k = key(&part);
            if let Some(kind) = has(&k) {
                found.entry(k).or_insert(Candidate { kind, strong: true });
            }
        } else {
            for (_, _, token) in catalogue_tokens(&part) {
                if catalogue_shaped(&token)
                    && let Some(kind) = has(&token)
                {
                    found
                        .entry(token)
                        .or_insert(Candidate { kind, strong: true });
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_shape() {
        assert_eq!(kind("loop.py:11"), Some("file"));
        assert_eq!(kind("tick()"), Some("symbol"));
        assert_eq!(kind("STALE_AFTER"), Some("env"));
        assert_eq!(kind("POST /v1/private/jobs/claim"), Some("route"));
        assert_eq!(kind("a1b2c3d"), Some("commit"));
        assert_eq!(kind("feature/x"), Some("branch"));
        assert_eq!(kind("services/runner/"), Some("file"));
        assert_eq!(kind("PR #482"), Some("pr"));
        assert_eq!(kind("orders-api"), Some("k8s"));
        assert_eq!(kind("npm run build"), None);
        assert_eq!(kind("done"), None);
        assert_eq!(kind("JobQueue.claim()"), Some("symbol"));
    }

    #[test]
    fn a_replys_names() {
        let mut hints = BTreeMap::new();
        let found = candidates(
            "The loop is in `loop.py:11`: `tick()` waits `STALE_AFTER`, then SVC_RUNNER_KEY.\n\n```\nx = 1\n```\nIn `a1b2c3d`.",
            &[],
            &[],
            &mut hints,
        );
        for name in [
            "loop.py:11",
            "tick()",
            "STALE_AFTER",
            "SVC_RUNNER_KEY",
            "a1b2c3d",
        ] {
            assert!(found.contains_key(name), "{name}: {found:?}");
        }
        assert!(!found["SVC_RUNNER_KEY"].strong && found["STALE_AFTER"].strong);
    }

    #[test]
    fn providers_are_never_links() {
        assert!(cloud_provider("Cloudflare") && cloud_provider("AWS Lambda"));
        assert!(!cloud_provider("sentry") && !cloud_provider("orders-api"));
    }

    #[test]
    fn hashes() {
        assert!(hashlike("a1b2c3d") && !hashlike("abcdefa") && !hashlike("1234567"));
        assert_eq!(key("a1b2c3d…"), "a1b2c3d");
    }

    #[test]
    fn spans_split() {
        let parts = code_split("a `b` c `d");
        assert_eq!(
            parts,
            vec![
                ("a ".into(), false),
                ("b".into(), true),
                (" c `".into(), false),
                ("d".into(), false)
            ]
        );
    }

    #[test]
    fn a_pattern_is_compiled_once_for_every_thread() {
        let here = std::ptr::from_ref(re(r"^shared \d+$")) as usize;
        let there = std::thread::spawn(|| std::ptr::from_ref(re(r"^shared \d+$")) as usize).join().unwrap();
        assert_eq!(here, there);
        assert!(re(r"^shared \d+$").is_match("shared 1").unwrap());
    }

    /// Bytes this process has allocated and not freed (macOS's own count, every zone).
    #[cfg(target_os = "macos")]
    fn held() -> usize {
        #[repr(C)]
        #[derive(Default)]
        struct Stats {
            blocks: u32,
            in_use: usize,
            max_in_use: usize,
            allocated: usize,
        }
        unsafe extern "C" {
            fn malloc_zone_statistics(zone: *mut std::ffi::c_void, stats: *mut Stats);
        }
        let mut stats = Stats::default();
        unsafe { malloc_zone_statistics(std::ptr::null_mut(), &mut stats) };
        stats.in_use
    }

    /// What the compiled patterns take with several threads looking at names, as the window's and each Signal's do:
    /// `cargo test -p client-core --lib -- --ignored --nocapture what_the_patterns_take`, by itself. BAUDE_TEXTS: a
    /// folder of Markdown to read the names of.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "a measurement"]
    fn what_the_patterns_take() {
        let folder = std::env::var("BAUDE_TEXTS").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs").into());
        let texts: std::sync::Arc<Vec<String>> = std::sync::Arc::new(
            std::fs::read_dir(folder)
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .collect(),
        );
        let look = |texts: &[String]| -> usize {
            texts.iter().map(|t| candidates(t, &[], &[], &mut BTreeMap::new()).len()).sum()
        };
        let start = held();
        let go = std::sync::Arc::new(std::sync::Barrier::new(2));
        for n in 1..=4 {
            let (texts, done) = (texts.clone(), go.clone());
            let begun = std::time::Instant::now();
            std::thread::spawn(move || {
                let names = look(&texts);
                let first = begun.elapsed();
                let again = std::time::Instant::now();
                look(&texts);
                println!("thread {n}: {names} names, first read {first:.0?}, again {:.0?}", again.elapsed());
                done.wait();
                // (the thread lives on, as Signal's do)
                std::thread::park();
            });
            go.wait();
            println!("  {n} threads: {:.1} MB held", (held() - start) as f64 / 1048576.);
        }
    }
}
