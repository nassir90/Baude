//! An Antigravity account's quota: read from the local Connect RPC of a language server
//! agy runs for that account, a running one's, else a disposable `agy acp`'s.

use std::{
    collections::{BTreeSet, HashMap},
    sync::LazyLock,
    time::{Duration, Instant},
};

use regex::Regex;
use serde::{Deserialize, Serialize, de::IgnoredAny};
use serde_json::Value;

use crate::given::{self, Each, Lenient};

const SERVICE: &str = "/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary";
const BUCKETS: [(&str, &str); 4] = [
    ("gemini-5h", "gemini_5_hour"),
    ("gemini-weekly", "gemini_7_day"),
    ("3p-5h", "claude_gpt_5_hour"),
    ("3p-weekly", "claude_gpt_7_day"),
];

static PORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:127\.0\.0\.1|\[::1\]|\*|localhost):(\d+)\s*\(LISTEN\)").unwrap()
});
static SS_PORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:127\.0\.0\.1|\[::1\]|\*):(\d+)\b").unwrap());
static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d+)\s+(\d+)\s+(.*)").unwrap());
static AGY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|/)agy(?:\s|$)").unwrap());
static ACP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\sacp(?:\s|$)").unwrap());
static ANTIGRAVITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)antigravity|\bagy\b").unwrap());
static CSRF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)--csrf_token(?:=|\s+)([^\s]+)").unwrap());
static EXPLICIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:--extension_server_port|--hub-port)(?:=|\s+)(\d+)").unwrap());
static GEMINI_DIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"--gemini[-_]dir(?:=|\s+)("[^"]+"|\S+)"#).unwrap());

fn realpath(path: &str) -> String {
    let expanded = match path.strip_prefix("~/") {
        Some(rest) => crate::state::home().join(rest),
        None => std::path::PathBuf::from(path),
    };
    std::fs::canonicalize(&expanded)
        .unwrap_or(expanded)
        .to_string_lossy()
        .into_owned()
}

/// The canonical --gemini-dir of a launcher's command line, or None.
fn gemini_dir(command: &str) -> Option<String> {
    if !command.contains("--gemini-dir") && !command.contains("--gemini_dir") {
        return None;
    }
    let mut found = None;
    if let Some(tokens) = shlex::split(command) {
        for (i, tok) in tokens.iter().enumerate() {
            if (tok == "--gemini-dir" || tok == "--gemini_dir") && i + 1 < tokens.len() {
                found = Some(tokens[i + 1].clone());
            } else if let Some(v) = tok
                .strip_prefix("--gemini-dir=")
                .or_else(|| tok.strip_prefix("--gemini_dir="))
            {
                found = Some(v.to_owned());
            }
        }
    }
    if found.is_none() {
        found = GEMINI_DIR
            .captures(command)
            .map(|m| m[1].trim_matches('"').to_owned());
    }
    found.filter(|f| !f.is_empty()).map(|f| realpath(&f))
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut out = String::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
        s
    });
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    out.push_str(&reader.join().ok()?);
    Some(out)
}

/// Local TCP ports pid listens on.
fn pid_ports(pid: u32) -> BTreeSet<u16> {
    let mut ports = BTreeSet::new();
    if crate::deps::which("lsof").is_some() {
        if let Some(listening) = output(
            "lsof",
            &["-nP", "-a", "-p", &pid.to_string(), "-iTCP", "-sTCP:LISTEN"],
        ) {
            ports.extend(
                PORT.captures_iter(&listening)
                    .filter_map(|m| m[1].parse::<u16>().ok()),
            );
        }
        return ports;
    }
    if let Some(listening) = output("ss", &["-ltnp"]) {
        let marker = format!("pid={pid},");
        for line in listening.lines().filter(|l| l.contains(&marker)) {
            ports.extend(
                SS_PORT
                    .captures_iter(line)
                    .filter_map(|m| m[1].parse::<u16>().ok()),
            );
        }
    }
    ports
}

/// The local RPC ports, and CSRF tokens, of Antigravity's language servers for an account (home: its isolated
/// directory; "": the CLI's own sign-in's).
fn servers(home: &str) -> Vec<(u16, Option<String>)> {
    let Some(processes) = output("ps", &["-axww", "-o", "pid=,ppid=,command="]) else {
        return vec![];
    };
    let mut rows: HashMap<String, (String, String)> = HashMap::new();
    let mut order = vec![];
    for line in processes.lines() {
        if let Some(m) = ROW.captures(line) {
            order.push(m[1].to_owned());
            rows.insert(m[1].to_owned(), (m[2].to_owned(), m[3].to_owned()));
        }
    }
    let home = if home.is_empty() {
        std::env::var("BAUDE_ANTIGRAVITY_HOME").unwrap_or_default()
    } else {
        home.to_owned()
    };
    let target = (!home.is_empty()).then(|| realpath(&home));
    let mut out = vec![];
    for pid in &order {
        let (parent, command) = &rows[pid];
        let hub = AGY.is_match(command) && (command.contains("--hub") || ACP.is_match(command));
        if hub
            && !command.contains("--hub")
            && rows.values().any(|(ppid, child)| {
                ppid == pid && child.to_lowercase().contains("language_server")
            })
        {
            continue;
        }
        if !hub
            && (!command.to_lowercase().contains("language_server")
                || !ANTIGRAVITY.is_match(command))
        {
            continue;
        }
        let (mut ancestors, mut seen, mut parent) =
            (vec![], BTreeSet::from([pid.clone()]), parent.clone());
        while let Some((up, ancestor)) = rows.get(&parent).filter(|_| !seen.contains(&parent)) {
            seen.insert(parent.clone());
            ancestors.push(ancestor.clone());
            parent = up.clone();
        }
        let launcher = if hub {
            Some(command.clone())
        } else {
            ancestors.into_iter().find(|a| AGY.is_match(a))
        };
        let Some(launcher) = launcher else { continue }; // (an IDE's language server may be another Google account's)
        let chosen = gemini_dir(&launcher);
        if target.is_some() && chosen != target || target.is_none() && chosen.is_some() {
            continue;
        }
        let csrf = CSRF.captures(command).map(|m| m[1].to_owned());
        if csrf.is_none() && !hub {
            continue;
        }
        let mut ports = BTreeSet::new();
        if let Some(m) = EXPLICIT.captures(command) {
            ports.extend(m[1].parse::<u16>());
        }
        ports.extend(pid.parse().map(pid_ports).unwrap_or_default());
        out.extend(ports.into_iter().map(|p| (p, csrf.clone())));
    }
    out
}

enum Summary {
    Tls,
    Failed,
    Body(Option<Quota>),
}

/// What the language server answers: the summary, or one within response, summary or both.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Answer {
    response: Lenient<Option<Box<Answer>>>,
    summary: Lenient<Option<Box<Answer>>>,
    #[serde(flatten)]
    quota: Quota,
}

impl Answer {
    /// Its summary: what's in response, and in that (or in it) summary, where they're there.
    fn quota(self) -> Quota {
        let inner = match self.response.0 {
            Some(response) => *response,
            None => self,
        };
        match inner.summary.0 {
            Some(summary) => summary.quota,
            None => inner.quota,
        }
    }
}

/// An account's quota, as Google's own answer has it.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Quota {
    groups: Lenient<Option<Each<Group>>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Group {
    buckets: Each<Bucket>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Bucket {
    #[serde(deserialize_with = "given::string")]
    bucket_id: Option<String>,
    remaining_fraction: Share,
    remaining: Lenient<Remaining>,
    // (a time in any of the ways one's said: read by reset_time)
    reset_time: Value,
    #[serde(deserialize_with = "given::truthy")]
    disabled: bool,
}

/// What's left, said the other way: a field of its own, or a named case and its value.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Remaining {
    remaining_fraction: Share,
    #[serde(deserialize_with = "given::string")]
    case: Option<String>,
    value: Share,
}

/// A share as it's said.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Share {
    #[default]
    LeftOut,
    Null,
    Number(f64),
    /// Not a number: the bucket's left out.
    Odd,
}

impl<'de> Deserialize<'de> for Share {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(d)? {
            Value::Null => Self::Null,
            Value::Number(n) => n.as_f64().map_or(Self::Odd, Self::Number),
            _ => Self::Odd,
        })
    }
}

impl Bucket {
    /// The share of it that's left.
    fn left(&self) -> Option<f64> {
        let within = &self.remaining.0;
        let named = if within.case.as_deref() == Some("remainingFraction") { within.value } else { Share::LeftOut };
        let said = [self.remaining_fraction, within.remaining_fraction, named]
            .into_iter()
            .find(|share| !matches!(share, Share::LeftOut | Share::Null));
        match said {
            Some(Share::Number(share)) => Some(share),
            Some(_) => None,
            // (proto3 JSON leaves out a numeric zero, an exhausted bucket's included)
            None => (self.remaining_fraction == Share::LeftOut && crate::state::truthy(&self.reset_time)).then_some(0.0),
        }
    }
}

fn summary(port: u16, csrf: Option<&str>, secure: bool, force: bool, timeout: Duration) -> Summary {
    let tls = ureq::tls::TlsConfig::builder()
        .disable_verification(true)
        .build();
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .proxy(None)
        .tls_config(tls)
        .build()
        .new_agent();
    let url = format!(
        "{}://127.0.0.1:{port}{SERVICE}",
        if secure { "https" } else { "http" }
    );
    let mut req = ureq::http::Request::builder()
        .method("POST")
        .uri(url)
        .header("Content-Type", "application/json")
        .header("Connect-Protocol-Version", "1");
    if let Some(csrf) = csrf.filter(|c| !c.is_empty()) {
        req = req.header("x-codeium-csrf-token", csrf);
    }
    let body = if force {
        r#"{"forceRefresh":true}"#
    } else {
        r#"{"forceRefresh":false}"#
    };
    let Ok(req) = req.body(body.as_bytes().to_vec()) else {
        return Summary::Failed;
    };
    let mut resp = match agent.run(req) {
        Ok(r) => r,
        Err(ureq::Error::Tls(_)) | Err(ureq::Error::Rustls(_)) => return Summary::Tls,
        Err(_) => return Summary::Failed,
    };
    if resp.status().as_u16() != 200 {
        return Summary::Body(None);
    }
    let Ok(bytes) = resp.body_mut().with_config().limit(4 << 20).read_to_vec() else {
        return Summary::Failed;
    };
    let Some(answer) = given::parse::<Answer>(&bytes) else {
        return Summary::Failed;
    };
    Summary::Body(Some(answer.quota()).filter(|q| q.groups.0.is_some()))
}

/// The quota buckets a summary says, as [(key, percent used, resets)], in BUCKETS' order; None for none.
fn parse_buckets(body: &Quota) -> Option<Vec<baude_accounts::Limit>> {
    let mut found: HashMap<&str, baude_accounts::Limit> = HashMap::new();
    for bucket in body.groups.0.iter().flat_map(|g| &g.0).flat_map(|g| &g.buckets.0).filter(|b| !b.disabled) {
        let id = bucket.bucket_id.as_deref();
        let key = BUCKETS.iter().find(|(name, _)| id == Some(name)).map(|(_, k)| *k);
        if let (Some(key), Some(left)) = (key, bucket.left().filter(|f| (0.0..=1.0).contains(f))) {
            let used: f64 = format!("{:.1}", (1.0 - left) * 100.0).parse().unwrap_or(0.0);
            found.insert(key, (key.to_owned(), used, baude_accounts::reset_time(&bucket.reset_time)));
        }
    }
    if found.is_empty() {
        return None;
    }
    Some(
        BUCKETS
            .iter()
            .filter_map(|(_, k)| found.remove(k))
            .collect(),
    )
}

fn query(servers: &[(u16, Option<String>)]) -> Option<Vec<baude_accounts::Limit>> {
    for (port, csrf) in servers {
        for secure in [true, false] {
            let body = match summary(*port, csrf.as_deref(), secure, true, Duration::from_secs(8)) {
                Summary::Tls => continue,
                Summary::Failed => None,
                Summary::Body(b) => b,
            };
            if let Some(parsed) = body.as_ref().and_then(parse_buckets) {
                return Some(parsed);
            }
            let Summary::Body(body) = summary(
                *port,
                csrf.as_deref(),
                secure,
                false,
                Duration::from_secs(3),
            ) else {
                continue;
            };
            if let Some(parsed) = body.as_ref().and_then(parse_buckets) {
                return Some(parsed);
            }
        }
    }
    None
}

/// A request to agy over its ACP (JSON-RPC, a line each).
#[derive(Serialize)]
struct Rpc<P> {
    jsonrpc: &'static str,
    id: u64,
    method: &'static str,
    params: P,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Initialize {
    protocol_version: u64,
    client_capabilities: Nothing,
}

/// {}
#[derive(Serialize)]
struct Nothing {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NewSession<'a> {
    cwd: &'a std::path::Path,
    mcp_servers: [(); 0],
}

fn send(stdin: &mut impl std::io::Write, asked: Rpc<impl Serialize>) -> Option<()> {
    let mut line = serde_json::to_vec(&asked).ok()?;
    line.push(b'\n');
    stdin.write_all(&line).ok()
}

/// agy's answer to one: which, and whether it's a refusal.
#[derive(Deserialize)]
struct Reply {
    #[serde(default, deserialize_with = "given::whole")]
    id: Option<i64>,
    error: Option<IgnoredAny>,
}

/// A short-lived `agy acp` of the account's, its quota read once it listens, where none of its is running.
fn read_disposable(home: &str, timeout: Duration) -> Option<Vec<baude_accounts::Limit>> {
    let exe = crate::antigravity::exe()?;
    let home = if home.is_empty() {
        std::env::var("BAUDE_ANTIGRAVITY_HOME")
            .ok()
            .filter(|h| !h.is_empty())
    } else {
        Some(home.to_owned())
    };
    let (args, env) =
        crate::antigravity::launch_spec(&exe, home.as_deref(), &Default::default(), false);
    let deadline = Instant::now() + timeout;
    let cwd = std::env::temp_dir().join(format!(
        "baude-ag-quota-{}",
        &uuid::Uuid::new_v4().to_string()[..8]
    ));
    std::fs::create_dir(&cwd).ok()?;
    let mut cmd = std::process::Command::new(&args[0]);
    cmd.args(&args[1..])
        .current_dir(&cwd)
        .env_clear()
        .envs(env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    crate::platform::detach_std(&mut cmd);
    let found = (|| {
        let mut child = cmd.spawn().ok()?;
        let pid = child.id();
        let result = (|| {
            let mut stdin = child.stdin.take()?;
            let stdout = child.stdout.take()?;
            let (tx, rx) = std::sync::mpsc::channel::<Reply>();
            std::thread::spawn(move || {
                for line in
                    std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok)
                {
                    if let Some(v) = given::parse::<Reply>(line.as_bytes())
                        && tx.send(v).is_err()
                    {
                        return;
                    }
                }
            });
            let reply = |id: i64| loop {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(v) if v.id == Some(id) => return Some(v),
                    Ok(_) => continue,
                    Err(_) => return None,
                }
            };
            let hello = Initialize { protocol_version: 1, client_capabilities: Nothing {} };
            send(&mut stdin, Rpc { jsonrpc: "2.0", id: 1, method: "initialize", params: hello })?;
            reply(1)?;
            let new = NewSession { cwd: &cwd, mcp_servers: [] };
            send(&mut stdin, Rpc { jsonrpc: "2.0", id: 2, method: "session/new", params: new })?;
            let opened = reply(2)?;
            if opened.error.is_some() {
                return None;
            }
            // (looked at till agy listens on its local Connect RPC port)
            while Instant::now() < deadline {
                let ports: Vec<(u16, Option<String>)> =
                    pid_ports(pid).into_iter().map(|p| (p, None)).collect();
                if !ports.is_empty()
                    && let Some(found) = query(&ports)
                {
                    return Some(found);
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            None
        })();
        crate::platform::terminate_group(pid);
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(20));
        }
        if matches!(child.try_wait(), Ok(None)) {
            crate::platform::kill_group(pid);
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    })();
    let _ = std::fs::remove_dir_all(&cwd);
    found
}

/// An account's quota buckets (home: its isolated directory; "": the CLI's own sign-in), from a running language
/// server of its, else (allow_spawn) a disposable one's.
pub(crate) fn read(home: &str, allow_spawn: bool) -> Option<Vec<baude_accounts::Limit>> {
    let found = query(&servers(home));
    if found.is_some() || !allow_spawn {
        return found;
    }
    read_disposable(home, Duration::from_secs(15))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(body: Value) -> Option<Vec<baude_accounts::Limit>> {
        parse_buckets(&given::read_as::<Answer>(&body).unwrap().quota())
    }

    #[test]
    fn reads_buckets_as_antigravityquota_py_does() {
        // (its answer for the same summary: [('gemini_5_hour', 25.0, 1999999999.0), ('gemini_7_day', 100.0, ...),
        // ('claude_gpt_5_hour', 66.7, None)])
        let body = json!({"groups": [{"buckets": [
            {"bucketId": "3p-5h", "remaining": {"case": "remainingFraction", "value": 0.333}},
            {"bucketId": "gemini-weekly", "resetTime": "2033-05-18T03:33:19Z"},
            {"bucketId": "gemini-5h", "remainingFraction": 0.75, "resetTime": 1999999999},
            {"bucketId": "3p-weekly", "remainingFraction": 0.5, "disabled": true},
            {"bucketId": "other", "remainingFraction": 0.1}]}]});
        let got = parsed(body.clone()).unwrap();
        assert_eq!(
            got.iter().map(|l| (l.0.as_str(), l.1)).collect::<Vec<_>>(),
            [
                ("gemini_5_hour", 25.0),
                ("gemini_7_day", 100.0),
                ("claude_gpt_5_hour", 66.7)
            ]
        );
        // (within response, summary or both; not one within anything else)
        let within = [json!({"response": body}), json!({"summary": body}), json!({"response": {"summary": body}}), json!({"response": 5, "summary": null, "groups": body["groups"]})];
        for w in within {
            assert_eq!(parsed(w).as_ref(), Some(&got));
        }
        assert_eq!(parsed(json!({"summary": {"response": body}})), None);
        assert_eq!(parsed(json!({"groups": []})), None);
        let one = |bucket: Value| parsed(json!({"groups": [3, {"buckets": "no"}, {"buckets": [7, bucket]}]})).map(|l| l[0].1);
        assert_eq!(one(json!({"bucketId": "3p-5h", "remaining": {"remainingFraction": 0.25}})), Some(75.0));
        assert_eq!(one(json!({"bucketId": "3p-5h", "remainingFraction": null, "remaining": {"remainingFraction": 1}})), Some(0.0));
        assert_eq!(one(json!({"bucketId": "3p-5h", "remainingFraction": null, "resetTime": 5})), None);
        assert_eq!(one(json!({"bucketId": "3p-5h", "remaining": {"case": "other", "value": 0.5}})), None);
        assert_eq!(one(json!({"bucketId": "3p-5h", "remainingFraction": 1.5})), None);
        // (one said, but not as a number, is left out, not taken for one that's used up)
        for odd in [
            json!({"bucketId": "3p-5h", "remaining": {"remainingFraction": "0.4"}, "resetTime": 5}),
            json!({"bucketId": "3p-5h", "remaining": {"case": "remainingFraction", "value": "0.4"}, "resetTime": 5}),
            json!({"bucketId": "3p-5h", "remainingFraction": "x", "remaining": {"remainingFraction": 0.4}}),
        ] {
            assert_eq!(one(odd), None);
        }
        assert_eq!(one(json!({"bucketId": "3p-5h"})), None);
        assert_eq!(
            gemini_dir("agy acp --gemini-dir /nonexistent/x --app-data-dir y").as_deref(),
            Some("/nonexistent/x")
        );
        assert_eq!(gemini_dir("agy acp"), None);
    }
}
