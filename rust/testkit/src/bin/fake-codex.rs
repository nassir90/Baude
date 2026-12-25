//! A stand-in for `codex app-server --listen stdio://`, for checking Baude's Codex chats without Codex (BAUDE_CODEX).
//! It speaks enough of the App Server's JSON-RPC over stdio:
//! - `initialize` (then `initialized`), `model/list` (two models, the first the default, each with its efforts),
//!   `account/read` (a ChatGPT account), `account/rateLimits/read`;
//! - `thread/start` and `thread/resume` (a thread id of its own, or the one resumed);
//! - `turn/start`: the turn started, an agent message streamed in deltas and completed, the thread's token usage and
//!   the account's limits, the turn completed. A prompt saying "RUN" first runs a command: asking its approval
//!   (`item/commandExecution/requestApproval`) and going on once it's answered (declined, it says so), unless its
//!   thread or turn was told approvalPolicy "never"; one saying "SITE" makes and deploys a ChatGPT Site first;
//! - `turn/interrupt`: the turn (its turnId, if it says one) ended as interrupted, also one waiting on an approval;
//!   `turn/steer`: taken;
//! - the threads it started are kept in $CODEX_HOME/fake-threads, as Codex keeps its rollouts: resuming one it never
//!   started fails as Codex's does ("no rollout found for thread id …").
//!
//! Every line it receives goes to FAKE_CODEX_LOG, after a START line with its arguments. FAKE_CODEX_ANSWERS
//! ({words in the prompt: the answer}) answers as a test wants.

use std::{
    env,
    fs::OpenOptions,
    io::{BufRead, Write},
};

use serde_json::{Value, json};

const MODELS: [(&str, &str); 2] = [("gpt-5.4", "GPT-5.4"), ("gpt-5.4-mini", "GPT-5.4 Mini")];
const WINDOW: i64 = 272_000;

fn out(line: &Value) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn notify(method: &str, params: Value) {
    out(&json!({"method": method, "params": params}));
}

fn log(line: &str) {
    if let Ok(path) = env::var("FAKE_CODEX_LOG")
        && let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// A turn waiting on its command's approval.
struct Waiting {
    rpc: i64,
    thread: String,
    turn: String,
    prompt: String,
}

struct Fake {
    n: u64,
    next_rpc: i64,
    model: String,
    /// What the thread's turns have used so far (input, output).
    used: (i64, i64),
    waiting: Option<Waiting>,
    /// Whether the thread asks before running a command (not with approvalPolicy "never").
    asks: bool,
}

/// Where the threads it started are kept (as Codex keeps its rollouts), if CODEX_HOME says.
fn threads_file() -> Option<std::path::PathBuf> {
    env::var("CODEX_HOME").ok().filter(|h| !h.is_empty()).map(|h| std::path::Path::new(&h).join("fake-threads"))
}

fn kept_thread(id: &str) -> bool {
    threads_file().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|t| t.lines().any(|l| l == id))
}

fn keep_thread(id: &str) {
    if let Some(f) = threads_file()
        && let Ok(mut f) = OpenOptions::new().create(true).append(true).open(f)
    {
        let _ = writeln!(f, "{id}");
    }
}

impl Fake {
    fn id(&mut self, kind: &str) -> String {
        self.n += 1;
        format!("{kind}_{}_{}", std::process::id(), self.n)
    }

    fn answer(&self, prompt: &str) -> String {
        if let Ok(answers) = env::var("FAKE_CODEX_ANSWERS")
            && let Ok(Value::Object(answers)) = serde_json::from_str::<Value>(&answers)
        {
            for (words, said) in answers {
                if prompt.contains(&words) {
                    return said.as_str().unwrap_or_default().to_owned();
                }
            }
        }
        format!("Done: {}.", prompt.trim())
    }

    fn turn(&mut self, thread: &str, turn: String, prompt: &str) {
        notify("turn/started", json!({"threadId": thread, "turn": {"id": turn, "status": "inProgress"}}));
        if prompt.contains("RUN") {
            let item = self.id("cmd");
            notify("item/started", json!({"threadId": thread, "turnId": turn, "item": {
                "type": "commandExecution", "id": item, "command": "ls -la", "cwd": env::current_dir().unwrap_or_default(),
                "status": "inProgress"}}));
            if !self.asks {
                notify("item/completed", json!({"threadId": thread, "turnId": turn, "item": {
                    "type": "commandExecution", "id": item, "command": "ls -la", "status": "completed",
                    "aggregatedOutput": "total 0\n", "exitCode": 0}}));
                self.reply(thread, &turn, prompt);
                return;
            }
            self.next_rpc += 1;
            let rpc = self.next_rpc;
            out(&json!({"id": rpc, "method": "item/commandExecution/requestApproval", "params": {
                "threadId": thread, "turnId": turn, "itemId": item, "command": "ls -la",
                "cwd": env::current_dir().unwrap_or_default(), "availableDecisions": ["accept", "decline"]}}));
            self.waiting = Some(Waiting { rpc, thread: thread.to_owned(), turn, prompt: format!("{item}\u{0}{prompt}") });
            return;
        }
        if prompt.contains("SITE") {
            self.site(thread, &turn);
        }
        self.reply(thread, &turn, prompt);
    }

    /// A ChatGPT Site made and deployed, as Codex's Sites app answers: up only once its deployment's asked after.
    fn site(&mut self, thread: &str, turn: &str) {
        let (title, slug) = ("Garden planner", "garden-planner-12");
        let deployment = |status: &str, url: Option<String>| json!({"title": title, "status": status, "type": "publish", "url": url});
        let url = format!("https://{slug}.example-0001.chatgpt.site");
        for (tool, arguments, text, structured) in [
            ("sites.create_site", json!({"title": title, "slug": slug}), "Site created.".to_owned(),
                json!({"title": title, "slug": slug, "expected_url": url, "source_repository_credential": {"token": "fake"}})),
            ("sites.save_version_and_deploy_private", json!({"project_id": "p1"}), "Deployment pending.".to_owned(), deployment("pending", None)),
            ("sites.get_deployment_status", json!({"project_id": "p1"}), format!("Site URL: {url}"), deployment("succeeded", Some(url.clone()))),
        ] {
            let item = self.id("mcp");
            let call = json!({"type": "mcpToolCall", "id": item, "server": "codex_apps", "tool": tool, "arguments": arguments, "status": "inProgress"});
            notify("item/started", json!({"threadId": thread, "turnId": turn, "item": call}));
            let mut done = call;
            done["status"] = json!("completed");
            done["result"] = json!({"content": [{"type": "text", "text": text}], "structuredContent": structured});
            notify("item/completed", json!({"threadId": thread, "turnId": turn, "item": done}));
        }
    }

    /// The rest of a turn: its message, its usage, its end.
    fn reply(&mut self, thread: &str, turn: &str, prompt: &str) {
        let text = self.answer(prompt);
        let item = self.id("msg");
        notify("item/started", json!({"threadId": thread, "turnId": turn, "item": {"type": "agentMessage", "id": item, "text": ""}}));
        let mid = text.len() / 2;
        let cut = (mid..=text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
        for delta in [&text[..cut], &text[cut..]] {
            notify("item/agentMessage/delta", json!({"threadId": thread, "turnId": turn, "itemId": item, "delta": delta}));
        }
        notify("item/completed", json!({"threadId": thread, "turnId": turn, "item": {"type": "agentMessage", "id": item, "text": text}}));
        let last = (1200 + prompt.len() as i64, 40 + text.len() as i64);
        self.used = (self.used.0 + last.0, self.used.1 + last.1);
        let tokens = |(input, output): (i64, i64)| json!({"inputTokens": input, "cachedInputTokens": input / 2,
            "outputTokens": output, "reasoningOutputTokens": 0, "totalTokens": input + output});
        notify("thread/tokenUsage/updated", json!({"threadId": thread, "turnId": turn, "tokenUsage": {
            "total": tokens(self.used), "last": tokens(last), "modelContextWindow": WINDOW}}));
        notify("account/rateLimits/updated", json!({"rateLimits": limits()}));
        notify("turn/completed", json!({"threadId": thread, "turn": {"id": turn, "status": "completed", "durationMs": 900}}));
    }

    fn take(&mut self, msg: &Value) {
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or_default();
        let p = &msg["params"];
        // (an answer of the client's: a command's approval)
        if method.is_empty() {
            let Some(waiting) = self.waiting.take_if(|w| msg["id"].as_i64() == Some(w.rpc)) else { return };
            let (item, prompt) = waiting.prompt.split_once('\u{0}').unwrap_or_default();
            let accepted = matches!(msg["result"]["decision"].as_str(), Some("accept" | "acceptForSession"));
            let (status, output, code) = if accepted { ("completed", "total 0\n", json!(0)) } else { ("declined", "", Value::Null) };
            notify("item/completed", json!({"threadId": waiting.thread, "turnId": waiting.turn, "item": {
                "type": "commandExecution", "id": item, "command": "ls -la", "status": status,
                "aggregatedOutput": output, "exitCode": code}}));
            let prompt = if accepted { prompt.to_owned() } else { format!("declined: {prompt}") };
            self.reply(&waiting.thread, &waiting.turn, &prompt);
            return;
        }
        let result = match method {
            "initialize" => json!({"userAgent": "fake-codex/0.1"}),
            "initialized" => return,
            "model/list" => json!({"data": MODELS.iter().enumerate().map(|(i, (id, name))| json!({
                "id": id, "model": id, "displayName": name, "description": format!("{name}, a stand-in"),
                "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "medium"}, {"reasoningEffort": "high"}],
                "defaultReasoningEffort": "medium", "isDefault": i == 0, "hidden": false})).collect::<Vec<_>>(),
                "nextCursor": null}),
            // (voice's: voicecall.rs checks a ChatGPT account before a call)
            "account/read" => json!({"account": {"type": "chatgpt", "email": "someone@example.com", "planType": "plus"}}),
            "account/rateLimits/read" => json!({"rateLimits": limits()}),
            "thread/start" | "thread/resume" => {
                if let Some(model) = p["model"].as_str() {
                    self.model = model.to_owned();
                }
                self.asks = p["approvalPolicy"].as_str() != Some("never");
                let thread = match p["threadId"].as_str() {
                    Some(id) if method == "thread/resume" && threads_file().is_some() && !kept_thread(id) => {
                        out(&json!({"id": id, "error": {"code": -32600, "message": format!("No rollout found for thread id {id}")}}));
                        return;
                    }
                    Some(id) => id.to_owned(),
                    None => {
                        let id = self.id("thread");
                        keep_thread(&id);
                        id
                    }
                };
                json!({"thread": {"id": thread}, "model": self.model, "reasoningEffort": p["effort"]})
            }
            "turn/start" => {
                let thread = p["threadId"].as_str().unwrap_or_default().to_owned();
                let prompt: String = p["input"].as_array().into_iter().flatten()
                    .filter_map(|i| i["text"].as_str()).collect::<Vec<_>>().join("\n");
                if let Some(model) = p["model"].as_str() {
                    self.model = model.to_owned();
                }
                if let Some(policy) = p["approvalPolicy"].as_str() {
                    self.asks = policy != "never";
                }
                // (answered first, as Codex does: then the turn's own notifications)
                let turn = self.id("turn");
                out(&json!({"id": id, "result": {"turn": {"id": turn, "status": "inProgress"}}}));
                self.turn(&thread, turn, &prompt);
                return;
            }
            "turn/interrupt" => {
                out(&json!({"id": id, "result": {}}));
                let asked = p["turnId"].as_str();
                if let Some(waiting) = self.waiting.take_if(|w| asked.is_none_or(|t| t == w.turn)) {
                    notify("turn/completed", json!({"threadId": waiting.thread, "turn": {"id": waiting.turn, "status": "interrupted"}}));
                }
                return;
            }
            "turn/steer" => json!({}),
            // (a request it doesn't know refused, as Codex does; a notice it doesn't know let be)
            _ if id.is_some() => {
                out(&json!({"id": id, "error": {"code": -32601, "message": format!("fake-codex: no {method}")}}));
                return;
            }
            _ => return,
        };
        out(&json!({"id": id, "result": result}));
    }
}

fn limits() -> Value {
    json!({"limitId": "codex", "primary": {"usedPercent": 12, "windowDurationMins": 300, "resetsAt": 1_900_000_000},
        "secondary": {"usedPercent": 30, "windowDurationMins": 10080, "resetsAt": 1_900_500_000}})
}

fn main() {
    log(&format!("START {}", env::args().skip(1).collect::<Vec<_>>().join(" ")));
    let mut fake = Fake { n: 0, next_rpc: 1000, model: MODELS[0].0.to_owned(), used: (0, 0), waiting: None, asks: true };
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        log(&line);
        if let Ok(msg) = serde_json::from_str::<Value>(&line) {
            fake.take(&msg);
        }
    }
}
