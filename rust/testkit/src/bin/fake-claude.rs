//! A stand-in for `claude -p --input-format stream-json --output-format stream-json …`, for the scene renders and
//! the web fuzz rig (BAUDE_CLAUDE). It speaks enough of stream-json: it answers `initialize` and the other control
//! requests, and plays one scripted turn per user message:
//! - FAKE_ANSWERS ({words in the message: the answer}) answers as a scene wants;
//! - FAKE_CLAUDE_REJECTED says each turn's rate_limit_event rejected (a usage limit refused it);
//! - a side question gets a short answer, FAKE_SIDE_S after it's asked (0);
//! - "STEPS" runs FAKE_STEPS Bash calls, each FAKE_STEP_S apart, taking in messages sent meanwhile; a step's command
//!   asked to the background (background_tasks) goes there, a background task till the turn ends;
//! - "QUESTION" asks AskUserQuestion;
//! - "ASKPERSON" asks its person in the Inbox (mcp__chat__ask_user: the ask raised on its host, at
//!   $BAUDE_RUNTIME_DIR/host.sock), a long one, and ends its turn;
//! - "search the web" searches it (WebSearch, as an Antigravity web search is shown too), its prose result Markdown;
//! - "BACKGROUND" starts a background task (as a run_in_background shell or a Monitor) and ends its turn, the task
//!   left running;
//! - "SUBAGENTS" starts three subagents in the background, the first of which starts one of its own, and ends its turn:
//!   each works for FAKE_AGENTS_S (30), a step each FAKE_STEP_S, its transcript kept as claude keeps one; the third
//!   ends after its first step;
//! - "COMPACT" compacts the conversation, FAKE_COMPACT_S long (1), its mark and summary kept in its transcript;
//! - "SHELLS" leaves three commands running in the background, then two end, one of them failed;
//! - anything else gets thinking, streamed markdown, a Bash call that asks permission, its result and a closing line.
//!
//! `auth login` is a sign-in: a page (example.org's, never opened by it) and a code asked for, "right" the right one;
//! `auth status` says whether its config folder had one.
//!
//! Every line it receives goes to FAKE_CLAUDE_LOG, after a START line. FAKE_CLAUDE_SESSION_IDS takes the id it's
//! given (--session-id, --resume; a fork gets its own); FAKE_CLAUDE_TRANSCRIPTS keeps transcripts in
//! $CLAUDE_CONFIG_DIR/projects as claude does.

use std::{
    env,
    fs::{self, OpenOptions},
    io::{BufRead, Write},
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn arg(flag: &str) -> Option<String> {
    let args: Vec<String> = env::args().collect();
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1).cloned())
}

fn has(flag: &str) -> bool {
    env::args().any(|a| a == flag)
}

fn now_stamp() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

struct Fake {
    session: String,
    model: String,
    effort: Option<String>,
    mode: String,
    messages: u64,
    said_text: String,
    said_thinking: String,
    log: Option<fs::File>,
    inbox: Receiver<String>,
}

impl Fake {
    fn record(&mut self, line: &str) {
        if let Some(log) = &mut self.log {
            let _ = writeln!(log, "{}", line.trim_end_matches('\n'));
        }
    }

    /// Where transcripts are kept (FAKE_CLAUDE_TRANSCRIPTS, only in $CLAUDE_CONFIG_DIR), if they are.
    fn kept_in() -> Option<PathBuf> {
        env::var_os("FAKE_CLAUDE_TRANSCRIPTS")?;
        let root = env::var_os("CLAUDE_CONFIG_DIR")?;
        let cwd = env::current_dir().ok()?.display().to_string();
        let name: String = cwd
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        Some(PathBuf::from(root).join("projects").join(name))
    }

    fn keep(&mut self, kind: &str, message: &Value, extra: &[(&str, Value)]) {
        let Some(folder) = Self::kept_in() else {
            return;
        };
        let mut message = message.clone();
        if kind == "assistant" {
            // (what was streamed is the chat's own: kept with the message that follows it)
            let mut content = message["content"].as_array().cloned().unwrap_or_default();
            if !self.said_text.is_empty() && !content.iter().any(|c| c["type"] == "text") {
                content.insert(0, json!({"type": "text", "text": self.said_text}));
            }
            if !self.said_thinking.is_empty() && !content.iter().any(|c| c["type"] == "thinking") {
                content.insert(
                    0,
                    json!({"type": "thinking", "thinking": self.said_thinking, "signature": ""}),
                );
            }
            message["content"] = json!(content);
            self.said_text.clear();
            self.said_thinking.clear();
        }
        let _ = fs::create_dir_all(&folder);
        let mut rec = json!({"parentUuid": null, "isSidechain": false, "type": kind,
            "uuid": uuid::Uuid::new_v4().to_string(), "timestamp": now_stamp(), "sessionId": self.session,
            "cwd": env::current_dir().map(|d| d.display().to_string()).unwrap_or_default(),
            "entrypoint": "sdk-cli", "message": message});
        for (k, v) in extra {
            rec[*k] = v.clone();
        }
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join(format!("{}.jsonl", self.session)))
        {
            let _ = writeln!(f, "{rec}");
        }
    }

    fn out(&mut self, mut obj: Value) {
        // (a message is told by the uuid its transcript keeps it by)
        if matches!(obj["type"].as_str(), Some("assistant" | "user")) && obj["uuid"].is_null() {
            obj["uuid"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let mut stdout = std::io::stdout().lock();
        if obj["type"] == "result" {
            let _ = writeln!(stdout, "{}", self.rate_limit_event());
        }
        let _ = writeln!(stdout, "{obj}");
        let _ = stdout.flush();
        drop(stdout);
        match obj["type"].as_str() {
            Some("stream_event") if obj["event"]["type"] == "content_block_delta" => {
                let d = &obj["event"]["delta"];
                self.said_text
                    .push_str(d["text"].as_str().unwrap_or_default());
                self.said_thinking
                    .push_str(d["thinking"].as_str().unwrap_or_default());
            }
            Some(kind @ ("assistant" | "user")) => {
                let kind = kind.to_owned();
                let mut extra = vec![("uuid", obj["uuid"].clone())];
                // (a compaction's summary, streamed as a synthetic message)
                if obj["isSynthetic"] == true {
                    extra.push(("isCompactSummary", json!(true)));
                }
                self.keep(&kind, &obj["message"], &extra);
            }
            Some("result") if !self.said_text.is_empty() => {
                self.keep(
                    "assistant",
                    &json!({"role": "assistant", "model": "fake", "content": []}),
                    &[],
                );
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    fn rate_limit_event(&self) -> Value {
        let now = jiff::Timestamp::now().as_second();
        let used: f64 = env::var("FAKE_CLAUDE_FIVE_HOUR")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.42);
        // (FAKE_CLAUDE_REJECTED: a usage limit refused the turn)
        let status = if env::var_os("FAKE_CLAUDE_REJECTED").is_some() { "rejected" } else { "allowed" };
        json!({"type": "rate_limit_event", "rate_limit_info": {
            "status": status, "resetsAt": now + 3 * 3600, "rateLimitType": "five_hour", "utilization": used,
            "unifiedWindows": {"five_hour": {"utilization": used, "resetsAt": now + 3 * 3600, "status": "allowed"},
                               "seven_day": {"utilization": 0.17, "resetsAt": now + 4 * 86400, "status": "allowed"}},
            "overageStatus": if used >= 1.0 { "allowed" } else { "rejected" }, "isUsingOverage": used >= 1.0},
            "uuid": uuid::Uuid::new_v4().to_string(), "session_id": self.session})
    }

    fn stream(&mut self, ev: Value) {
        let s = self.session.clone();
        self.out(json!({"type": "stream_event", "event": ev, "parent_tool_use_id": null, "session_id": s}));
    }

    fn say(&mut self, text: &str, mid: &str) {
        self.stream(json!({"type": "message_start", "message": {"id": mid}}));
        self.stream(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}));
        self.stream(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}));
        let s = self.session.clone();
        self.out(json!({"type": "assistant", "parent_tool_use_id": null, "session_id": s,
            "message": {"id": mid, "model": "fake", "role": "assistant", "content": [{"type": "text", "text": text}]}}));
    }

    fn result(&mut self, text: &str) {
        let s = self.session.clone();
        self.out(json!({"type": "result", "subtype": "success", "is_error": false, "session_id": s, "result": text,
            "total_cost_usd": 0.001, "num_turns": 1, "duration_ms": 300, "usage": {"input_tokens": 10, "output_tokens": 5}}));
    }

    /// stdin's next line ("" once it's closed); None if none came within timeout.
    fn next_line(&self, timeout: Option<Duration>) -> Option<String> {
        match timeout {
            None => Some(self.inbox.recv().unwrap_or_default()),
            Some(t) => match self.inbox.recv_timeout(t) {
                Ok(l) => Some(l),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(String::new()),
            },
        }
    }

    /// The answer to the control request with this id (anything else before it, recorded and passed over).
    fn wait_answer(&mut self, request_id: &str) -> Value {
        loop {
            let line = self.next_line(None).unwrap_or_default();
            if line.is_empty() {
                std::process::exit(0);
            }
            self.record(&line);
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if msg["type"] == "control_response" && msg["response"]["request_id"] == request_id {
                return msg["response"]["response"].clone();
            }
        }
    }

    fn context_usage(&self) -> Value {
        let used = 24000 + 1500 * self.messages;
        json!({"categories": [{"name": "System prompt", "tokens": 3000, "kind": "used"},
                              {"name": "System tools", "tokens": 17000, "kind": "used"},
                              {"name": "Messages", "tokens": used - 20000, "kind": "used"},
                              {"name": "Free space", "tokens": 200000 - used, "kind": "free"}],
               "totalTokens": used, "maxTokens": 200000, "percentage": (100 * used / 200000)})
    }

    fn control(&mut self, msg: &Value) {
        let req = &msg["request"];
        let sub = req["subtype"].as_str().unwrap_or_default();
        let rid = msg["request_id"].clone();
        if sub == "set_permission_mode" && req["mode"] == "bypassPermissions" && !self.can_bypass()
        {
            self.out(json!({"type": "control_response", "response": {"subtype": "error", "request_id": rid,
                "error": "Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions"}}));
            return;
        }
        let resp = match sub {
            "initialize" => {
                json!({"commands": commands(), "models": models(), "current_permission_mode": self.mode})
            }
            "set_model" => {
                self.model = req["model"].as_str().unwrap_or("opus").to_owned();
                if self.model == "claude-haiku-4-5" {
                    self.effort = None;
                }
                json!({})
            }
            "apply_flag_settings" if req["settings"].get("effortLevel").is_some() => {
                self.effort = req["settings"]["effortLevel"].as_str().map(str::to_owned);
                json!({})
            }
            "get_settings" => json!({"applied": {"model": self.model, "effort": self.effort}}),
            "get_context_usage" => self.context_usage(),
            "rename_session" => {
                if let Some(folder) = Self::kept_in()
                    && let Ok(mut f) = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(folder.join(format!("{}.jsonl", self.session)))
                {
                    let _ = writeln!(
                        f,
                        "{}",
                        json!({"type": "custom-title", "customTitle": req["title"], "sessionId": self.session})
                    );
                }
                json!({})
            }
            "rewind_conversation" => self.rewind(req["target_message_uuid"].as_str().unwrap_or_default()),
            _ => json!({}),
        };
        self.out(json!({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": resp}}));
        let s = self.session.clone();
        match sub {
            "stop_task" => self.out(json!({"type": "system", "subtype": "task_notification", "task_id": req["task_id"], "status": "stopped",
                "summary": "Stopped", "output_file": "", "uuid": uuid::Uuid::new_v4().to_string(), "session_id": s})),
            "set_permission_mode" => {
                self.mode = req["mode"].as_str().unwrap_or("default").to_owned();
                self.out(json!({"type": "system", "subtype": "status", "status": null, "permissionMode": req["mode"], "session_id": s}));
            }
            "rename_session" => self.out(json!({"type": "system", "subtype": "session_title_changed", "session_id": s, "title": req["title"]})),
            "initialize" => {
                let cwd = env::current_dir().map(|d| d.display().to_string()).unwrap_or_default();
                self.out(json!({"type": "system", "subtype": "init", "session_id": s, "cwd": cwd, "model": "fake-model", "tools": ["Bash", "Read"]}));
            }
            _ => {}
        }
    }

    /// A message taken back with all after it: said in the transcript as claude does, by the last record it keeps.
    fn rewind(&self, target: &str) -> Value {
        if has("--no-session-persistence") {
            return json!({"rewound": true});
        }
        let Some(file) = Self::kept_in().map(|f| f.join(format!("{}.jsonl", self.session))) else {
            return json!({"rewound": false, "error": "no transcript is kept"});
        };
        let mut kept = Value::Null;
        for line in fs::read_to_string(&file).unwrap_or_default().lines() {
            let id = serde_json::from_str::<Value>(line).map(|r| r["uuid"].clone()).unwrap_or_default();
            if id == target {
                if let Ok(mut f) = OpenOptions::new().append(true).open(&file) {
                    let _ = writeln!(f, "{}", json!({"type": "last-prompt", "rewound": true, "leafUuid": kept, "sessionId": self.session}));
                }
                return json!({"rewound": true});
            }
            if !id.is_null() {
                kept = id;
            }
        }
        json!({"rewound": false, "error": "the message isn't in the conversation"})
    }

    fn can_bypass(&self) -> bool {
        arg("--permission-mode").as_deref() == Some("bypassPermissions")
            || has("--dangerously-skip-permissions")
            || has("--allow-dangerously-skip-permissions")
    }

    /// The default turn: thinking, streamed markdown, a Bash call that asks permission, its result, a closing line.
    fn turn(&mut self, n: u64) {
        let mid = format!("msg{n}a");
        self.stream(json!({"type": "message_start", "message": {"id": mid}}));
        self.stream(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}));
        self.stream(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "The user wants a file listing."}}));
        self.stream(json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}));
        for chunk in [
            "## Plan\n",
            "I'll **list** the files ",
            "with `ls`:\n",
            "```bash\nls -la\n```\n",
        ] {
            self.stream(json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": chunk}}));
        }
        let tid = format!("tool{n}");
        self.stream(json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": tid, "name": "Bash", "input": {}}}));
        for c in ["{\"comm", "and\": \"ls -la\"}"] {
            self.stream(json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": c}}));
        }
        let s = self.session.clone();
        self.out(json!({"type": "assistant", "parent_tool_use_id": null, "session_id": s,
            "message": {"id": mid, "model": "fake", "role": "assistant",
                        "content": [{"type": "tool_use", "id": tid, "name": "Bash", "input": {"command": "ls -la"}}]}}));
        let rid = format!("perm{n}");
        self.out(json!({"type": "control_request", "request_id": rid,
            "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls -la"}, "tool_use_id": tid}}));
        let answer = self.wait_answer(&rid);
        let allowed = answer["behavior"] == "allow";
        self.out(json!({"type": "user", "session_id": s, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "is_error": !allowed,
             "content": if allowed { "total 8\nREADME.md" } else { "Permission denied by user" }}]}}));
        let done = if allowed {
            "Done, one file."
        } else {
            "OK, skipped it."
        };
        self.stream(json!({"type": "message_start", "message": {"id": format!("msg{n}b")}}));
        self.stream(json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}));
        self.stream(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": done}}));
        self.out(json!({"type": "result", "subtype": "success", "is_error": false, "session_id": s, "result": done,
            "total_cost_usd": 0.0125, "num_turns": 2, "duration_ms": 1500, "usage": {"input_tokens": 1000, "output_tokens": 50}}));
    }

    /// "search the web": a WebSearch call, its query, and a prose result with links, then a line on it.
    fn web_search(&mut self, n: u64) {
        let tid = format!("search{n}");
        let s = self.session.clone();
        self.out(json!({"type": "assistant", "parent_tool_use_id": null, "session_id": s, "message": {"id": format!("msg{n}"),
            "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": tid, "name": "WebSearch",
            "input": {"query": "tea \"history\" China"}}]}}));
        let found = "Tea was first drunk in **southwest China**, as a medicine, then as a drink by the Tang dynasty \
            ([Wikipedia](https://en.wikipedia.org/wiki/History_of_tea)). It reached Europe through Portuguese and Dutch \
            traders in the 16th and 17th centuries ([Britannica](https://www.britannica.com/topic/tea-beverage)).";
        self.out(json!({"type": "user", "session_id": s, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "is_error": false, "content": found}]}}));
        self.say("Tea began in southwest China and reached Europe in the 1500s.", &format!("msg{n}b"));
        self.result("searched");
    }

    /// "ASKPERSON": an ask of its person raised in the Inbox as mcp__chat__ask_user raises one (inbox_raise on its host,
    /// for this chat), long enough to be cut where it's shown; its call and its result (the ask's id) in the turn.
    fn ask_person(&mut self, n: u64) {
        use std::io::BufReader;
        let tid = format!("askp{n}");
        let s = self.session.clone();
        let body = "The release notes for 2.4 are drafted. Before they go out, a few things to settle:\n\n\
            1. **The headline.** \"Faster sync\" or \"Offline first\"? Sync is 3x faster, but offline is what people asked for.\n\
            2. **The migration note.** Settings move to a new file; the old one is read once and left in place.\n\
            3. **Known issues.** Two flaky tests on CI, both in the importer; neither shows outside CI.\n\
            4. **Thanks.** Twelve outside contributors this release; I'd list them all by name.\n\
            5. **Screenshots.** The new settings page and the sync status light, light and dark.\n\
            6. **Upgrade path.** 2.2 and older go through 2.3 first; the note says so at the top.\n\
            7. **Date.** Thursday morning, after the last CI run is green.\n\n\
            Pick a headline, or tell me what to change.";
        let input = json!({"title": "Release notes for 2.4", "body": body, "buttons": ["Faster sync", "Offline first"]});
        let raised = (|| -> Result<String, String> {
            let dir = env::var("BAUDE_RUNTIME_DIR").map_err(|_| "no BAUDE_RUNTIME_DIR".to_owned())?;
            let stream = std::os::unix::net::UnixStream::connect(format!("{dir}/host.sock")).map_err(|e| format!("{dir}/host.sock: {e}"))?;
            stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
            let mut write = stream.try_clone().map_err(|e| e.to_string())?;
            writeln!(write, "{}", json!({"op": "hello", "client": "fake-claude", "as": s, "req": 0})).map_err(|e| e.to_string())?;
            writeln!(write, "{}", json!({"op": "inbox_raise", "session": s, "title": input["title"], "body": input["body"],
                "buttons": [{"label": "Faster sync"}, {"label": "Offline first"}], "req": 1})).map_err(|e| e.to_string())?;
            for line in BufReader::new(stream).lines() {
                let msg: Value = serde_json::from_str(&line.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                if msg["req"] == 1 {
                    return msg["ask"].as_str().map(str::to_owned).ok_or_else(|| msg.to_string());
                }
            }
            Err("the host said nothing".to_owned())
        })();
        self.out(json!({"type": "assistant", "parent_tool_use_id": null, "session_id": s, "message": {"id": format!("msg{n}"),
            "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": tid, "name": "mcp__chat__ask_user", "input": input}]}}));
        let said = match &raised {
            Ok(ask) => json!({"ask": ask, "version": 1, "status": "waiting"}).to_string(),
            Err(why) => format!("the ask couldn't be raised: {why}"),
        };
        self.out(json!({"type": "user", "session_id": s, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "is_error": raised.is_err(), "content": said}]}}));
        self.say("I've asked you in the Inbox.", &format!("msg{n}b"));
        self.result("asked");
    }

    /// "QUESTION": AskUserQuestion, asked as a permission; its answers said back.
    fn ask_question(&mut self, n: u64) {
        let (tid, rid) = (format!("ask{n}"), format!("perm{n}"));
        let questions = json!([
            {"question": "Where should each app's category be stored?", "header": "Store", "multiSelect": false, "options": [
                {"label": "Org setting (Recommended)", "description": "Next to the org's default dock; admins assign them."},
                {"label": "Client only", "description": "A constant for built-in apps; everything else under Other."},
                {"label": "Inferred at install", "description": "A model call picks one from the name and description."}]},
            {"question": "Which sections should fold?", "header": "Folding", "multiSelect": true, "options": [
                {"label": "Docked", "description": "The apps pinned to the dock."},
                {"label": "Uncategorised", "description": "Apps with no category."}]}]);
        let s = self.session.clone();
        self.out(json!({"type": "assistant", "parent_tool_use_id": null, "session_id": s, "message": {"id": format!("msg{n}"),
            "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": tid, "name": "AskUserQuestion", "input": {"questions": questions}}]}}));
        self.out(json!({"type": "control_request", "request_id": rid, "request": {"subtype": "can_use_tool",
            "tool_name": "AskUserQuestion", "input": {"questions": questions}, "tool_use_id": tid}}));
        let r = self.wait_answer(&rid);
        let answers: Vec<(String, String)> =
            r["updatedInput"]["answers"]
                .as_object()
                .map_or_else(Vec::new, |a| {
                    a.iter()
                        .map(|(q, v)| (q.clone(), v.as_str().unwrap_or_default().to_owned()))
                        .collect()
                });
        let allowed = r["behavior"] == "allow";
        let said = if allowed {
            let pairs: Vec<String> = answers
                .iter()
                .map(|(q, a)| format!("\"{q}\"=\"{a}\""))
                .collect();
            format!(
                "User has answered your questions: {}. You can now continue with the user's answers in mind.",
                pairs.join(", ")
            )
        } else {
            r["message"].as_str().unwrap_or_default().to_owned()
        };
        self.out(
            json!({"type": "user", "session_id": s, "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tid, "is_error": !allowed, "content": said}]}}),
        );
        let text = if answers.is_empty() {
            "Carrying on without answers.".to_owned()
        } else {
            format!(
                "Going with {}.",
                answers
                    .iter()
                    .map(|(_, a)| a.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        };
        self.say(&text, &format!("msg{n}b"));
        self.result("asked");
    }

    /// "STEPS": FAKE_STEPS Bash calls, FAKE_STEP_S apart, taking in what's sent meanwhile; an interrupt stops it.
    fn steps(&mut self, n: u64) {
        let count: u64 = env::var("FAKE_STEPS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4);
        let step_s: f64 = env::var("FAKE_STEP_S")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2.0);
        let mut took: Vec<String> = Vec::new();
        let mut fresh = false;
        let s = self.session.clone();
        for i in 1..=count {
            let tid = format!("step{n}_{i}");
            let also = match took.last() {
                Some(t) if i > 1 && fresh => format!(" Also doing what you sent: {t}"),
                _ => String::new(),
            };
            fresh = false;
            self.say(
                &format!("Step {i} of {count}.{also}"),
                &format!("steps{n}_{i}"),
            );
            self.out(json!({"type": "assistant", "parent_tool_use_id": null, "session_id": s, "message": {"id": format!("steps{n}_{i}t"),
                "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": tid, "name": "Bash",
                "input": {"command": format!("./build.sh --part {i}"), "description": format!("Build part {i}")}}]}}));
            let mut backgrounded = false;
            let end = Instant::now() + Duration::from_secs_f64(step_s);
            while let Some(left) = end
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
            {
                let Some(line) = self.next_line(Some(left)) else {
                    break;
                };
                if line.is_empty() {
                    std::process::exit(0);
                }
                self.record(&line);
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if msg["type"] == "user" {
                    self.keep_queued(&msg);
                    took.push(text_of(&msg["message"]["content"], false));
                    fresh = true;
                } else if msg["type"] == "control_request"
                    && msg["request"]["subtype"] == "background_tasks"
                    && msg["request"]["tool_use_id"] == tid.as_str()
                {
                    // (this step's command moved to the background: a task of its own, its result said so)
                    let rid = msg["request_id"].clone();
                    self.out(json!({"type": "control_response", "response": {"subtype": "success", "request_id": rid,
                        "response": {"backgrounded": true}}}));
                    let task = format!("bg_{tid}");
                    self.out(json!({"type": "system", "subtype": "task_started", "task_id": task, "tool_use_id": tid, "task_type": "local_bash",
                        "description": format!("Build part {i}"), "session_id": s}));
                    self.out(json!({"type": "user", "session_id": s, "message": {"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": tid, "is_error": false,
                         "content": format!("Command was manually backgrounded by user with ID: {task}")}]}}));
                    backgrounded = true;
                    break;
                } else if msg["type"] == "control_request"
                    && msg["request"]["subtype"] == "interrupt"
                {
                    self.control(&msg);
                    self.out(json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "session_id": s,
                        "total_cost_usd": 0.001, "num_turns": i, "duration_ms": 300, "usage": {"input_tokens": 10, "output_tokens": 5}}));
                    return;
                } else if msg["type"] == "control_request" {
                    self.control(&msg);
                }
            }
            if !backgrounded {
                self.out(json!({"type": "user", "session_id": s, "message": {"role": "user", "content": [
                    {"type": "tool_result", "tool_use_id": tid, "is_error": false, "content": format!("part {i} built")}]}}));
            }
        }
        let done = if took.is_empty() {
            format!("All {count} steps done.")
        } else {
            format!(
                "All {count} steps done, and {} message(s) you sent taken in.",
                took.len()
            )
        };
        self.say(&done, &format!("steps{n}_end"));
        self.result(&done);
    }

    /// "COMPACT": the conversation compacted, as claude tells it, live and in the transcript.
    fn compact(&mut self, n: u64) {
        let s = self.session.clone();
        let long = env::var("FAKE_COMPACT_S").ok().and_then(|v| v.parse().ok()).unwrap_or(1.);
        self.out(json!({"type": "system", "subtype": "status", "status": "compacting", "session_id": s}));
        std::thread::sleep(Duration::from_secs_f64(long));
        self.out(json!({"type": "system", "subtype": "status", "status": null, "compact_result": "success", "session_id": s}));
        let id = json!(uuid::Uuid::new_v4().to_string());
        self.out(json!({"type": "system", "subtype": "compact_boundary", "uuid": id, "session_id": s,
            "compact_metadata": {"trigger": "auto", "pre_tokens": 167_000, "post_tokens": 18_000, "duration_ms": 41_000}}));
        self.keep("system", &Value::Null, &[("subtype", json!("compact_boundary")), ("uuid", id),
            ("compactMetadata", json!({"trigger": "auto", "preTokens": 167_000, "postTokens": 18_000, "durationMs": 41_000}))]);
        let steps: Vec<String> = (1..=12).map(|i| format!("{i}. Went over part {i} of the notes, and wrote down what it settled.")).collect();
        let summary = format!("This session is being continued from a previous conversation that ran out of context. The notes were read from the start.\n\n## What was done\n\n{}\n\n## What's left\n\n- The open questions at the end\n<system-reminder><tools-used-before-summary>Read, Grep</tools-used-before-summary></system-reminder>", steps.join("\n"));
        // (as blocks: how claude streams the summary of a compaction it did itself. /compact's is a string)
        let content = json!([{"type": "text", "text": summary}]);
        self.out(json!({"type": "user", "isSynthetic": true, "uuid": uuid::Uuid::new_v4().to_string(), "session_id": s, "message": {"role": "user", "content": content}}));
        self.say("Carrying on from the notes.", &format!("compact{n}"));
        self.result("compacted");
    }

    /// "SHELLS": three commands left running in the background (run_in_background) as the turn ends, each writing to a
    /// file; then one completes and one fails, as claude tells it, live and in the transcript.
    fn shells(&mut self, n: u64) {
        let s = self.session.clone();
        let folder = env::temp_dir().join(format!("fake-claude-{}", std::process::id()));
        let _ = fs::create_dir_all(&folder);
        let commands = [
            ("Run the tests", "cargo test --workspace", "running 214 tests\ntest result: ok. 214 passed; 0 failed\n", Some("completed")),
            ("Build the site", "npm run build", "vite v7.1.0 building for production...\nerror: Could not resolve \"./tokens.css\" from \"src/main.ts\"\n", Some("failed")),
            ("Watch the log", "tail -f server.log", "GET /health 200 2ms\n", None),
        ];
        for (i, (about, command, output, _)) in commands.iter().enumerate() {
            let (call, task, file) = (format!("shell{n}_{i}"), format!("b{n}{i}"), folder.join(format!("b{n}{i}.output")));
            let _ = fs::write(&file, output);
            self.say(&format!("{about}, in the background."), &format!("shells{n}_{i}"));
            self.out(json!({"type": "assistant", "parent_tool_use_id": null, "session_id": s, "message": {"id": format!("{call}m"),
                "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": call, "name": "Bash",
                "input": {"command": command, "description": about, "run_in_background": true}}]}}));
            self.out(json!({"type": "system", "subtype": "task_started", "task_id": task, "tool_use_id": call,
                "task_type": "local_bash", "description": about, "session_id": s}));
            self.out(json!({"type": "user", "session_id": s, "message": {"role": "user", "content": [{"type": "tool_result",
                "tool_use_id": call, "is_error": false, "content": format!(
                    "Command running in background with ID: {task}. Output is being written to: {}. You will be notified when it completes.", file.display())}]}}));
        }
        self.say("All three are running.", &format!("shells{n}e"));
        self.result("running");
        std::thread::sleep(Duration::from_secs(1));
        for (i, (about, _, _, end)) in commands.iter().enumerate() {
            let Some(status) = end else { continue };
            let (call, task, file) = (format!("shell{n}_{i}"), format!("b{n}{i}"), folder.join(format!("b{n}{i}.output")));
            let code = if *status == "failed" { "failed with exit code 1" } else { "completed (exit code 0)" };
            let summary = format!("Background command \"{about}\" {code}");
            self.out(json!({"type": "system", "subtype": "task_notification", "task_id": task, "tool_use_id": call, "status": status,
                "summary": summary, "output_file": file.display().to_string(), "uuid": uuid::Uuid::new_v4().to_string(), "session_id": s}));
            let told = format!("<task-notification>\n<task-id>{task}</task-id>\n<tool-use-id>{call}</tool-use-id>\n<output-file>{}</output-file>\n<status>{status}</status>\n<summary>{summary}</summary>\n</task-notification>", file.display());
            self.keep("user", &json!({"role": "user", "content": told}), &[]);
        }
    }

    /// A line of a subagent's transcript (or its meta.json, whole), where claude keeps them.
    fn keep_agent(&self, agent: &str, kind: &str, content: Value) {
        let Some(folder) = Self::kept_in().map(|f| f.join(&self.session).join("subagents")) else { return };
        let _ = fs::create_dir_all(&folder);
        if kind == "meta" {
            let _ = fs::write(folder.join(format!("agent-{agent}.meta.json")), content.to_string());
            return;
        }
        let role = if kind == "assistant" { "assistant" } else { "user" };
        let line = json!({"parentUuid": null, "isSidechain": true, "agentId": agent, "type": kind, "uuid": uuid::Uuid::new_v4().to_string(),
            "timestamp": now_stamp(), "sessionId": self.session,
            "message": {"id": uuid::Uuid::new_v4().to_string(), "model": "fake", "role": role, "content": content}});
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(folder.join(format!("agent-{agent}.jsonl"))) {
            let _ = writeln!(f, "{line}");
        }
    }

    fn subagents(&mut self, n: u64) {
        let secs = |name: &str, or: f64| env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
        let (lasts, step_s) = (secs("FAKE_AGENTS_S", 30.0), secs("FAKE_STEP_S", 2.0));
        let s = self.session.clone();
        // (what each is for, its kind, the one that started it, and what it looks at, step by step)
        let agents = [
            ("Trace the login redirect", "Explore", None, ["src/login/session.rs", "src/login/token.rs", "tests/login.rs"]),
            ("Check the settings format", "Explore", None, ["src/settings/format.rs", "src/settings/load.rs", "README.md"]),
            ("Read the deploy notes", "general-purpose", None, ["deploy/compose.yaml", "README.md", "README.md"]),
            ("Find where the token is refreshed", "Explore", Some(0), ["src/login/token.rs", "src/login/session.rs", "src/main.rs"]),
        ];
        let call = |i: usize| format!("agent{n}_{i}");
        let task = |i: usize| format!("a{n}{i}");
        for (i, (what, kind, parent, _)) in agents.iter().enumerate() {
            let prompt = format!("{what}, and say what you find in a few lines.");
            self.out(json!({"type": "assistant", "parent_tool_use_id": parent.map(call), "session_id": s, "message": {"id": format!("{}m", call(i)),
                "model": "fake", "role": "assistant", "content": [{"type": "tool_use", "id": call(i), "name": "Agent",
                "input": {"description": what, "prompt": prompt, "subagent_type": kind, "run_in_background": true}}]}}));
            self.out(json!({"type": "system", "subtype": "task_started", "task_id": task(i), "tool_use_id": call(i), "task_type": "local_agent",
                "description": what, "subagent_type": kind, "is_backgrounded": true, "session_id": s}));
            let mut meta = json!({"agentType": kind, "description": what, "toolUseId": call(i), "spawnDepth": 1});
            if let Some(p) = parent {
                meta["parentAgentId"] = json!(task(*p));
            }
            self.keep_agent(&task(i), "meta", meta);
            self.keep_agent(&task(i), "user", json!(prompt));
            // (FAKE_AGENT_DID: what the first has done already, that many steps of 5 KB)
            for k in 0..if i == 0 { secs("FAKE_AGENT_DID", 0.0) as usize } else { 0 } {
                let (file, tool) = (agents[i].3[k % 3], format!("{}_did{k}", call(i)));
                self.keep_agent(&task(i), "assistant", json!([{"type": "text", "text": format!("Looked at `{file}`, {k} so far.")}]));
                self.keep_agent(&task(i), "assistant", json!([{"type": "tool_use", "id": tool, "name": "Read", "input": {"file_path": file}}]));
                self.keep_agent(&task(i), "user", json!([{"type": "tool_result", "tool_use_id": tool, "content": format!("{k}\tlet next = token();\n").repeat(200)}]));
            }
            self.out(json!({"type": "user", "parent_tool_use_id": parent.map(call), "session_id": s, "message": {"role": "user", "content": [{"type": "tool_result",
                "tool_use_id": call(i), "is_error": false, "content": format!("Async agent launched successfully.\nagentId: {} (internal ID)", task(i))}]}}));
        }
        self.say("Four subagents are looking into it.", &format!("agents{n}"));
        self.result("looking into it");
        let began = Instant::now();
        let mut step = 0;
        while began.elapsed().as_secs_f64() < lasts {
            for (i, (what, kind, _, files)) in agents.iter().enumerate() {
                let file = files[step % files.len()];
                if i == 2 && step > 0 {
                    continue;
                }
                let tool = format!("{}_{step}", call(i));
                self.keep_agent(&task(i), "assistant", json!([{"type": "text", "text": format!("Reading `{file}` next.")}]));
                self.keep_agent(&task(i), "assistant", json!([{"type": "tool_use", "id": tool, "name": "Read", "input": {"file_path": file}}]));
                self.keep_agent(&task(i), "user", json!([{"type": "tool_result", "tool_use_id": tool, "content": format!("1\t// {file}\n2\tfn main() {{}}")}]));
                if i == 2 {
                    self.keep_agent(&task(i), "assistant", json!([{"type": "text", "text": "The notes cover **one** service, started by `docker compose up`."}]));
                    self.keep_agent(&task(i), "meta", json!({"agentType": kind, "description": what, "toolUseId": call(i), "spawnDepth": 1, "finished": true}));
                    self.out(json!({"type": "system", "subtype": "task_notification", "task_id": task(i), "tool_use_id": call(i), "status": "completed",
                        "summary": format!("Agent \"{what}\" completed"), "session_id": s}));
                }
            }
            step += 1;
            std::thread::sleep(Duration::from_secs_f64(step_s));
        }
    }

    /// A message sent while a turn runs, kept as claude keeps one it takes into the turn (a queued_command).
    fn keep_queued(&self, msg: &Value) {
        let Some(folder) = Self::kept_in() else {
            return;
        };
        let rec = json!({"parentUuid": null, "isSidechain": false, "type": "attachment", "uuid": uuid::Uuid::new_v4().to_string(),
            "timestamp": now_stamp(), "sessionId": self.session,
            "cwd": env::current_dir().map(|d| d.display().to_string()).unwrap_or_default(),
            "attachment": {"type": "queued_command", "prompt": msg["message"]["content"], "commandMode": "prompt",
                           "source_uuid": msg["uuid"], "timestamp": now_stamp()}});
        let _ = fs::create_dir_all(&folder);
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join(format!("{}.jsonl", self.session)))
        {
            let _ = writeln!(f, "{rec}");
        }
    }
}

/// A message's words (blocks: their text joined; only text blocks if text_only).
fn text_of(content: &Value, text_only: bool) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| !text_only || b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn commands() -> Value {
    json!([
        {"name": "debug", "description": "Enable debug logging", "argumentHint": "[issue]", "builtin": true},
        {"name": "deep-research", "description": "Fan-out web research", "argumentHint": "", "builtin": true},
        {"name": "design", "description": "Make a new Design artifact", "argumentHint": "[what]", "builtin": true},
        {"name": "clear", "description": "Clear conversation", "argumentHint": "", "builtin": true},
        {"name": "compact", "description": "Compact conversation", "argumentHint": "", "builtin": true},
        {"name": "code-review", "description": "Review the current diff", "argumentHint": "", "builtin": false},
    ])
}

fn models() -> Value {
    json!([
        {"value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)",
         "supportsEffort": true, "supportedEffortLevels": LEVELS, "supportsFastMode": true},
        {"value": "opus", "resolvedModel": "claude-opus-5-5", "displayName": "Opus 5.5",
         "supportsEffort": true, "supportedEffortLevels": LEVELS, "supportsFastMode": true},
        {"value": "sonnet", "resolvedModel": "claude-sonnet-5-5", "displayName": "Sonnet 5.5",
         "supportsEffort": true, "supportedEffortLevels": &LEVELS[..4]},
        {"value": "claude-haiku-4-5", "resolvedModel": "claude-haiku-4-5", "displayName": "Haiku 4.5"},
    ])
}

/// What a sign-in here leaves in its config folder, for `auth status` to find.
fn signed_in() -> Option<std::path::PathBuf> {
    Some(std::path::Path::new(&env::var_os("CLAUDE_CONFIG_DIR")?).join("fake-signed-in"))
}

/// `auth status --json`: signed in where `auth login` was gone through, in the same config folder.
fn auth_status() {
    let logged_in = signed_in().is_some_and(|f| f.exists());
    println!("{}", json!({"loggedIn": logged_in, "email": logged_in.then_some("juniper@example.org")}));
}

/// `auth login`: a page to open, then the code it shows asked for till it's "right".
fn auth_login() {
    println!("Opening browser to sign in…");
    println!("If the browser didn't open, visit: https://example.org/sign-in");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        if line.trim() == "right" {
            if let Some(f) = signed_in() {
                std::fs::write(f, "").expect("the config folder takes a file");
            }
            println!("Login successful.");
            return;
        }
        println!("Invalid code. Please make sure the full code was copied.");
    }
    std::process::exit(1);
}

fn main() {
    if env::args().skip(1).take(2).eq(["auth", "login"]) {
        return auth_login();
    }
    if env::args().skip(1).take(2).eq(["auth", "status"]) {
        return auth_status();
    }
    let mut session = "fake-session-0001".to_owned();
    let mut forked_from = None;
    if env::var_os("FAKE_CLAUDE_SESSION_IDS").is_some() {
        session = arg("--session-id")
            .or_else(|| arg("--resume"))
            .unwrap_or(session);
        if has("--fork-session") && arg("--resume").is_some() {
            session = uuid::Uuid::new_v4().to_string();
            forked_from = arg("--resume");
        }
    }
    let (tx, inbox) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
        let _ = tx.send(String::new());
    });
    let log = env::var_os("FAKE_CLAUDE_LOG")
        .and_then(|p| OpenOptions::new().create(true).append(true).open(p).ok());
    let model = arg("--model").unwrap_or_else(|| "opus".into());
    let mode = match arg("--permission-mode").as_deref() {
        None | Some("manual") => "default".to_owned(),
        Some(m) => m.to_owned(),
    };
    let mut fake = Fake {
        session,
        effort: arg("--effort").or_else(|| (model != "claude-haiku-4-5").then(|| "medium".into())),
        model,
        mode,
        messages: 0,
        said_text: String::new(),
        said_thinking: String::new(),
        log,
        inbox,
    };
    let argv: Vec<String> = env::args().skip(1).collect();
    let cwd = env::current_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_default();
    fake.record(&format!("START cwd={cwd} argv={}", json!(argv)));
    // (a fork's transcript begins as a copy of the one it was forked from, as claude's does)
    if let (Some(folder), Some(from)) = (Fake::kept_in(), forked_from) {
        if let Ok(text) = fs::read(folder.join(format!("{from}.jsonl"))) {
            let _ = fs::create_dir_all(&folder);
            if let Ok(mut f) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(folder.join(format!("{}.jsonl", fake.session)))
            {
                let _ = f.write_all(&text);
            }
        }
    }
    let answers: Vec<(String, String)> = env::var("FAKE_ANSWERS")
        .ok()
        .and_then(|a| serde_json::from_str::<serde_json::Map<String, Value>>(&a).ok())
        .map(|m| {
            m.into_iter()
                .map(|(k, v)| (k, v.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let mut turns = 0;
    loop {
        let line = fake.next_line(None).unwrap_or_default();
        if line.is_empty() {
            return;
        }
        fake.record(&line);
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg["type"] == "control_request" {
            fake.control(&msg);
            continue;
        }
        if msg["type"] != "user" {
            continue;
        }
        let mut extra = Vec::new();
        if msg.get("uuid").is_some_and(|u| !u.is_null()) {
            extra.push(("uuid", msg["uuid"].clone()));
        }
        fake.keep("user", &msg["message"], &extra);
        turns += 1;
        fake.messages += 1;
        let text = text_of(&msg["message"]["content"], true);
        // (what was asked, not what the app told it with it: Meta's index names every chat)
        let text = text.split("\n\n<app_index>").next().unwrap_or_default().to_owned();
        if has("--no-session-persistence") {
            // (a side question: a short answer, no tools, FAKE_SIDE_S after it's asked)
            if let Some(wait) = env::var("FAKE_SIDE_S").ok().and_then(|v| v.parse().ok()) {
                std::thread::sleep(Duration::from_secs_f64(wait));
            }
            let question = text.rsplit("\n\n").next().unwrap_or_default().to_owned();
            let from = match (has("--fork-session"), arg("--resume")) {
                (true, Some(r)) => format!("forked from {r}"),
                _ => "no context".to_owned(),
            };
            let known = answers.iter().find(|(k, _)| question.contains(k.as_str())).map(|(_, a)| a.clone());
            let answer = known.unwrap_or_else(|| format!("Side answer ({from}) to: {question}"));
            fake.say(&answer, &format!("btw{turns}"));
            fake.result("side answer");
        } else if let Some((_, a)) = answers.iter().find(|(k, _)| text.contains(k.as_str())) {
            let a = a.clone();
            fake.say(&a, &format!("answer{turns}"));
            fake.result(&a);
        } else if text.contains("ASKPERSON") {
            fake.ask_person(turns);
        } else if text.contains("QUESTION")
            || msg["message"]["content"].to_string().contains("QUESTION")
        {
            fake.ask_question(turns);
        } else if text.to_lowercase().contains("search the web") {
            fake.web_search(turns);
        } else if text.contains("SUBAGENTS") {
            fake.subagents(turns);
        } else if text.contains("COMPACT") {
            fake.compact(turns);
        } else if text.contains("SHELLS") {
            fake.shells(turns);
        } else if text.contains("BACKGROUND") {
            // (a task left running in the background, as run_in_background or Monitor leaves one, the turn over)
            let s = fake.session.clone();
            fake.out(json!({"type": "system", "subtype": "task_started", "task_id": "bg1",
                "description": "watch the build", "session_id": s}));
            fake.say("Watching the build in the background.", &format!("answer{turns}"));
            fake.result("watching");
        } else if text.contains("STEPS") {
            fake.steps(turns);
        } else {
            fake.turn(turns);
        }
    }
}
