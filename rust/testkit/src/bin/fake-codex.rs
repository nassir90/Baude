//! A stand-in for `codex app-server --listen stdio://`, for checking Baude's Codex chats without Codex (BAUDE_CODEX).
//! It speaks enough of the App Server's JSON-RPC over stdio:
//! - `initialize` (then `initialized`), `model/list` (two models, the first the default, each with its efforts),
//!   `account/read` (a ChatGPT account), `account/rateLimits/read`;
//! - `thread/start` and `thread/resume` (a thread id of its own, or the one resumed);
//! - `turn/start`: the turn started, an agent message streamed in deltas and completed, the thread's token usage and
//!   the account's limits, the turn completed. A prompt saying "run" first runs a command, asking its approval
//!   (`item/commandExecution/requestApproval`) and going on once it's answered: declined, it says so;
//! - `turn/interrupt`: the turn ended as interrupted (also one waiting on an approval); `turn/steer`: taken.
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
        if prompt.contains("run") {
            let item = self.id("cmd");
            notify("item/started", json!({"threadId": thread, "turnId": turn, "item": {
                "type": "commandExecution", "id": item, "command": "ls -la", "cwd": env::current_dir().unwrap_or_default(),
                "status": "inProgress"}}));
            self.next_rpc += 1;
            let rpc = self.next_rpc;
            out(&json!({"id": rpc, "method": "item/commandExecution/requestApproval", "params": {
                "threadId": thread, "turnId": turn, "itemId": item, "command": "ls -la",
                "cwd": env::current_dir().unwrap_or_default(), "availableDecisions": ["accept", "decline"]}}));
            self.waiting = Some(Waiting { rpc, thread: thread.to_owned(), turn, prompt: format!("{item}\u{0}{prompt}") });
            return;
        }
        self.reply(thread, &turn, prompt);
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
            "account/read" => json!({"account": {"type": "chatgpt", "email": "someone@example.com", "planType": "plus"}}),
            "account/rateLimits/read" => json!({"rateLimits": limits()}),
            "thread/start" | "thread/resume" => {
                if let Some(model) = p["model"].as_str() {
                    self.model = model.to_owned();
                }
                let thread = p["threadId"].as_str().map_or_else(|| self.id("thread"), str::to_owned);
                json!({"thread": {"id": thread}, "model": self.model, "reasoningEffort": p["effort"]})
            }
            "turn/start" => {
                let thread = p["threadId"].as_str().unwrap_or_default().to_owned();
                let prompt: String = p["input"].as_array().into_iter().flatten()
                    .filter_map(|i| i["text"].as_str()).collect::<Vec<_>>().join("\n");
                if let Some(model) = p["model"].as_str() {
                    self.model = model.to_owned();
                }
                // (answered first, as Codex does: then the turn's own notifications)
                let turn = self.id("turn");
                out(&json!({"id": id, "result": {"turn": {"id": turn, "status": "inProgress"}}}));
                self.turn(&thread, turn, &prompt);
                return;
            }
            "turn/interrupt" => {
                out(&json!({"id": id, "result": {}}));
                if let Some(waiting) = self.waiting.take() {
                    notify("turn/completed", json!({"threadId": waiting.thread, "turn": {"id": waiting.turn, "status": "interrupted"}}));
                }
                return;
            }
            "turn/steer" => json!({}),
            _ => {
                out(&json!({"id": id, "error": {"code": -32601, "message": format!("fake-codex: no {method}")}}));
                return;
            }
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
    let mut fake = Fake { n: 0, next_rpc: 1000, model: MODELS[0].0.to_owned(), used: (0, 0), waiting: None };
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        log(&line);
        if let Ok(msg) = serde_json::from_str::<Value>(&line) {
            fake.take(&msg);
        }
    }
}
