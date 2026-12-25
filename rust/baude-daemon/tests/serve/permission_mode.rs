use super::serve;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixStream};
use std::{fs, path::Path, time::Duration};

pub(super) struct Head(UnixStream, BufReader<UnixStream>);

impl Head {
    pub(super) fn new(socket: &Path, acting: Option<&str>) -> Self {
        let stream = UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        let mut head = Self(stream.try_clone().unwrap(), BufReader::new(stream));
        let mut hello = json!({"op":"hello","client":"mode-test"});
        if let Some(id) = acting {
            hello["as"] = json!(id);
        }
        assert_eq!(head.ask(hello)["op"], "hello");
        head
    }

    pub(super) fn ask(&mut self, mut input: Value) -> Value {
        input["req"] = json!(42);
        writeln!(self.0, "{input}").unwrap();
        // An idle mode change can reply before its transport acknowledgement.
        // Never mistake that earlier acknowledgement for the next request.
        self.until(|event| event["req"] == 42)
    }

    pub(super) fn until(&mut self, matches: impl Fn(&Value) -> bool) -> Value {
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            let mut line = String::new();
            assert_ne!(self.1.read_line(&mut line).unwrap(), 0);
            let event: Value = serde_json::from_str(&line).unwrap();
            if matches(&event) {
                return event;
            }
            assert_ne!(event["op"], "error", "{event}");
        }
        panic!("no matching event");
    }

    pub(super) fn start(&mut self) -> String {
        self.start_in("default")
    }

    /// The request sent, and the connection gone before its answer is read: whether it was taken isn't known here.
    pub(super) fn hang_up_after(mut self, mut input: Value) {
        input["req"] = json!(42);
        writeln!(self.0, "{input}").unwrap();
    }

    fn start_in(&mut self, mode: &str) -> String {
        let reply = self.ask(json!({"op":"start","mode":mode,"attach":true,"prompt":"hello"}));
        assert_eq!(reply["op"], "started", "{reply}");
        self.until(|e| e["msg"]["type"] == "result");
        reply["session"]["id"].as_str().unwrap().to_owned()
    }

    fn choose(&mut self, sid: &str, mode: &str) {
        self.select(sid, mode, Some(true));
    }

    fn select(&mut self, sid: &str, mode: &str, save: Option<bool>) {
        let mut request = json!({"subtype":"set_permission_mode","mode":mode});
        if let Some(value) = save {
            request["save_for_next_launch"] = json!(value);
        }
        let pick = json!({"op":"input","session":sid,"req":43,"msg":{"type":"control_request",
            "request_id":mode,"request":request}});
        writeln!(self.0, "{pick}").unwrap();
    }

    fn reply(&mut self, mode: &str) -> Value {
        self.until(|e| e["msg"]["response"]["request_id"] == mode)["msg"]["response"].take()
    }

    fn listing(&mut self, sid: &str) -> Value {
        self.ask(json!({"op":"attach","session":sid,"live":true}))["session"].take()
    }
}

#[test]
fn permission_mode_saved_launched_and_cancelled() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("run/host.sock");
    let cli = home.path().join("claude");
    let log = home.path().join("agent.log");
    // Run in the standalone daemon suite too. With BAUDE_TEST_FAKE_CLAUDE
    // set, exercise the full testkit CLI instead of the two scripted turns.
    if let Some(fake) = std::env::var_os("BAUDE_TEST_FAKE_CLAUDE") {
        std::os::unix::fs::symlink(fs::canonicalize(fake).unwrap(), &cli).unwrap();
    } else {
        fs::write(&cli, r#"#!/bin/sh
case " $* " in
  *" --permission-mode bypassPermissions "*) echo 'START ["--permission-mode","bypassPermissions"]' >> "$FAKE_CLAUDE_LOG" ;;
esac
while IFS= read -r line; do
    echo "$line" >> "$FAKE_CLAUDE_LOG"
    case "$line" in
      *control_request*)
        id=$(echo "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
        case "$line" in
          *set_permission_mode*bypassPermissions*|*bypassPermissions*set_permission_mode*)
            result='"subtype":"error","error":"Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions"' ;;
          *) result='"subtype":"success","response":{}' ;;
        esac
        printf '{"type":"control_response","response":{"request_id":"%s",%s}}\n' "$id" "$result" ;;
      *user*) echo '{"type":"result","subtype":"success","result":"ok"}' ;;
    esac
done
"#).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let _daemon = serve(home, &socket);
    let mut desktop = Head::new(&socket, None);
    let mut phone = Head::new(&socket, None);
    let sid = desktop.start();
    for opt_in in [None, Some(false)] {
        desktop.select(&sid, "bypassPermissions", opt_in);
        let refused = desktop.reply("bypassPermissions");
        assert_eq!(refused["subtype"], "error", "{refused}");
        assert!(refused.get("next_permission_mode").is_none());
        let listing = phone.listing(&sid);
        assert!(listing.get("next_permission_mode").is_none());
        assert_eq!(listing["mode"], "default");
    }
    desktop.choose(&sid, "bypassPermissions");
    let saved = desktop.reply("bypassPermissions");
    assert_eq!(
        saved["next_permission_mode"], "bypassPermissions",
        "{saved}"
    );
    let listing = phone.listing(&sid);
    assert_eq!(listing["mode"], "default");
    assert_eq!(listing["next_permission_mode"], "bypassPermissions");
    assert_eq!(
        desktop.ask(json!({"op":"stop","session":sid}))["op"],
        "stopped"
    );
    desktop.until(|e| e["op"] == "exited" && e["session"] == sid);
    let sent = desktop.ask(json!({"op":"input","session":sid,
        "msg":{"type":"user","message":{"role":"user","content":"again"}}}));
    assert_eq!(sent["op"], "accepted", "{sent}");
    desktop.until(|e| e["msg"]["type"] == "result");
    let listing = phone.listing(&sid);
    assert_eq!(listing["mode"], "bypassPermissions");
    assert!(listing.get("next_permission_mode").is_none());
    let launches = fs::read_to_string(log).unwrap();
    assert!(!launches.contains("save_for_next_launch"));
    assert!(launches.lines().any(|line| line.starts_with("START ")
        && line.contains(r#""--permission-mode","bypassPermissions""#)));
    let second = desktop.start();
    desktop.choose(&second, "bypassPermissions");
    assert_eq!(
        desktop.reply("bypassPermissions")["next_permission_mode"],
        "bypassPermissions"
    );
    phone.choose(&second, "plan");
    assert_eq!(phone.reply("plan")["subtype"], "success");
    let listing = desktop.listing(&second);
    assert_eq!(listing["mode"], "plan");
    assert!(listing.get("next_permission_mode").is_none());
}

/// The member the tools of the chat restricted_writer makes act for: no operator, so it's given what it has by name.
const MEMBER: &str = "22222222-2222-4222-8222-222222222222";

/// A host where a member has Baude Write: chats of its own, and only questions asked of others' till one's shared.
fn restricted_writer() -> (tempfile::TempDir, &'static str) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let state = home.path().join("state");
    let caller = "11111111-1111-4111-8111-111111111111";
    fs::create_dir_all(state.join("sessions")).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(state.join("access.json"), granted("baude_write").to_string()).unwrap();
    fs::write(
        state.join(format!("sessions/{caller}.json")),
        json!({"id":caller,
        "started_by":{"id":MEMBER,"verified":true}})
        .to_string(),
    )
    .unwrap();
    // Exit only after the other connection has tried to send in the pending window.
    let cli = home.path().join("claude");
    fs::write(&cli, r#"#!/bin/sh
while IFS= read -r line; do
    case "$line" in
      *set_permission_mode*) i=0; while [ ! -f "$HOME/release" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done; exit 0 ;;
      *initialize*) echo '{"type":"control_response","response":{"request_id":"baude_1","subtype":"success","response":{}}}' ;;
      *user*) echo '{"type":"result","subtype":"success","result":"ok"}' ;;
    esac
done
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    (home, caller)
}

fn granted(level: &str) -> Value {
    json!({"grants":[{"who":format!("machine:{MEMBER}"),"level":level}]})
}

/// A chat's shares as its file has them: the member's, to write.
fn lent() -> Value {
    json!([{"who":format!("machine:{MEMBER}"),"level":"write"}])
}

/// The chat's owner shares it with a member to write, or takes that away.
fn share(owner: &mut Head, sid: &str, member: &str, writes: bool) {
    let share = if writes { json!("write") } else { Value::Null };
    allowed(owner, json!({"op":"access_set","session":sid,"who":format!("machine:{member}"),"share":share}));
}

const TURN: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

fn queued_request(sid: &str) -> Value {
    json!({"op":"queue","session":sid,"add":[{"id":TURN,"text":"queued","content":"queued"}]})
}

fn ordinary_request(sid: &str) -> Value {
    json!({"op":"input","session":sid,"msg":{"type":"user","message":{"role":"user","content":"hello"}}})
}

/// Refused, and told the level that would do: Host Write, as Baude Write (which the member has) isn't enough for it.
#[track_caller]
fn assert_denied(head: &mut Head, request: Value) {
    let reply = head.ask(request.clone());
    assert_eq!(reply["denied"], "host_write", "{request}: {reply}");
    assert_eq!(reply["code"], "access_denied");
    let said = format!("{} {}", reply["error"], reply["detail"]);
    assert!(said.contains("Host Write") && !said.contains("Baude Write"), "{reply}");
}

/// Each way to send is refused, and what was held for the chat still is: its owner can discard it, once.
fn assert_denied_sends(owner: &mut Head, head: &mut Head, sid: &str, id: &str) {
    assert_denied(head, ordinary_request(sid));
    assert_denied(head, queued_request(sid));
    for send in [true, false] {
        assert_denied(head, json!({"op":"held","session":sid,"id":id,"send":send}));
    }
    let discard = json!({"op":"held","session":sid,"id":id,"send":false});
    assert_eq!(owner.ask(discard.clone())["op"], "held");
    assert_eq!(owner.ask(discard)["op"], "error");
}

#[test]
fn held_send_checks_the_destination_and_keeps_denied_messages() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let chat = "33333333-3333-4333-8333-333333333333";
    let bot = "44444444-4444-4444-8444-444444444444";
    let shared = "55555555-5555-4555-8555-555555555555";
    for id in [chat, bot, shared] {
        // (the mode's no matter: a share lends the agent as it is)
        let mut session = json!({
            "id":id, "cwd":home.path(), "mode":if id == shared {"bypassPermissions"} else {"default"},
            "held":[{"id":"note","text":"synthetic answer"},{"id":"later","text":"second answer"}]
        });
        if id == bot {
            session["bot"] = json!({"name":"Sample"});
        }
        if id == shared {
            session["shares"] = lent();
        }
        fs::write(
            home.path().join(format!("state/sessions/{id}.json")),
            session.to_string(),
        )
        .unwrap();
    }
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let mut restricted = Head::new(&socket, Some(caller));
    for sid in [chat, bot] {
        assert_inbox_and_wait_denied(&socket, &mut restricted, sid, caller);
        assert_denied_sends(&mut owner, &mut restricted, sid, "note");
    }
    owner.listing(shared);
    let sent = restricted.ask(json!({"op":"held","session":shared,"id":"note","send":true}));
    assert_eq!(sent["op"], "held", "{sent}");
    owner.until(|e| e["msg"]["type"] == "result");
    assert_eq!(
        restricted.ask(json!({"op":"held","session":shared,"id":"note"}))["op"],
        "error"
    );
    // (a conversation is its owner's to lose, shared or not)
    let rewind = json!({"op":"input","session":shared,
        "msg":{"type":"control_request","request_id":"r","request":{"subtype":"rewind_conversation"}}});
    assert_denied(&mut restricted, rewind.clone());
    share(&mut owner, shared, MEMBER, false);
    assert_denied(&mut restricted, rewind);
    assert_inbox_and_wait_denied(&socket, &mut restricted, shared, caller);
    assert_denied_sends(&mut owner, &mut restricted, shared, "later");
}

#[test]
fn permission_mode_change_is_answered_when_the_agent_exits() {
    let (home, _) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let release = home.path().join("release");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let sid = owner.start();
    owner.choose(&sid, "bypassPermissions");
    owner.until(|e| e["op"] == "accepted" && e["req"] == 43);
    fs::write(release, "").unwrap();
    let reply = owner.reply("bypassPermissions");
    assert_eq!(reply["subtype"], "error");
    assert_eq!(reply["error"], "The agent stopped before answering");
    assert!(reply.get("next_permission_mode").is_none());
    assert_eq!(owner.listing(&sid)["mode"], "default");

    // The same agent exits before replying to a downgrade from live Bypass.
    let elevated = owner.start_in("bypassPermissions");
    assert_eq!(owner.listing(&elevated)["mode"], "bypassPermissions");
    owner.choose(&elevated, "plan");
    assert_eq!(
        owner.reply("plan")["error"],
        "The agent stopped before answering"
    );
    let listing = owner.listing(&elevated);
    assert_eq!(listing["mode"], "plan");
    assert!(listing.get("next_permission_mode").is_none());
}

#[test]
fn a_write_share_neither_configures_a_chat_nor_turns_autofix_on() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let sid = owner.start();
    share(&mut owner, &sid, MEMBER, true);
    let mut head = Head::new(&socket, Some(caller));
    let before = owner.listing(&sid);
    for kind in [
        "apply_flag_settings",
        "mcp_set_servers",
        "update_environment_variables",
        "future_control",
    ] {
        assert_denied(&mut head, control(&sid, kind, json!({"effortLevel":"low","other":true})));
    }
    assert_denied(
        &mut head,
        json!({"op":"input","session":sid,"msg":{"type":"control_request","request_id":"mode",
            "request":{"subtype":"set_permission_mode","mode":"bypassPermissions","save_for_next_launch":true}}}),
    );
    assert_denied(&mut head, json!({"op":"autofix","session":sid,"on":true}));
    let after = owner.listing(&sid);
    assert_eq!(after["effort"], before["effort"]);
    assert_eq!(after["mode"], "default");
    assert!(after.get("next_permission_mode").is_none() && after["autofix"].is_null(), "{after}");
}

#[test]
fn restricted_inbox_answers_and_permission_text_leave_the_ask_open() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let bot = "44444444-4444-4444-8444-444444444444";
    fs::write(
        home.path().join(format!("state/sessions/{bot}.json")),
        json!({
            "id":bot,"bot":{"name":"Sample"}
        })
        .to_string(),
    )
    .unwrap();
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let sid = owner.start();
    let mut source = Head::new(&socket, Some(&sid));
    let raised = source.ask(json!({"op":"inbox_raise","session":sid,"body":"Select a color","buttons":[{"label":"Blue"}]}));
    let aid = raised["ask"].as_str().expect("ask");
    let mut head = Head::new(&socket, Some(caller));
    for action in [
        json!({"op":"inbox_route","ask":aid,"bot":bot,"note":"example"}),
        json!({"op":"inbox_press","ask":aid,"button":0}),
        json!({"op":"inbox_say","ask":aid,"text":"example"}),
    ] {
        assert_denied(&mut head, action);
    }
    let answer = |behavior: &str| {
        json!({"op":"input","session":sid,"msg":{"type":"control_response",
        "response":{"subtype":"success","request_id":"pending","response":{"behavior":behavior,"message":"example"}}}})
    };
    assert_denied(&mut head, answer("allow"));
    assert_denied(&mut head, answer("deny"));
    let reply = owner.ask(json!({"op":"inbox_press","ask":aid,"button":0}));
    assert_ne!(reply["op"], "error", "{reply}");
}

#[test]
fn queue_rechecks_the_original_member_after_restart() {
    queue_across_restart(true);
}

#[test]
fn queued_writer_loses_host_write_before_restart() {
    queue_across_restart(false);
}

/// shared: the member writes by a share of the chat, taken away; else by its level on the host, lowered.
fn queue_across_restart(shared: bool) {
    let (home, caller) = restricted_writer();
    if !shared {
        fs::write(home.path().join("state/access.json"), granted("host_write").to_string()).unwrap();
    }
    let socket = home.path().join("run/host.sock");
    let cli = home.path().join("claude");
    // Keep a turn open so the member can enqueue.
    fs::write(&cli, r#"#!/bin/sh
while IFS= read -r line; do
    case "$line" in
      *control_request*)
        id=$(echo "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
        printf '{"type":"control_response","response":{"request_id":"%s","subtype":"success","response":{}}}\n' "$id" ;;
    esac
done
"#).unwrap();
    let state = home.path().join("state/sessions");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let start = owner.ask(json!({"op":"start","mode":"default","attach":true,"prompt":"hello"}));
    let sid = start["session"]["id"].as_str().unwrap();
    if shared {
        share(&mut owner, sid, MEMBER, true);
    }
    let mut writer = Head::new(&socket, Some(caller));
    let queued = writer.ask(queued_request(sid));
    assert_eq!(queued["queue"]["turns"][0]["id"], TURN, "{queued}");
    assert!(queued["queue"].get("queue_writers").is_none());
    if shared {
        share(&mut owner, sid, MEMBER, false);
    }
    let saved = fs::read(state.join(format!("{sid}.json"))).unwrap();
    // (the member has Baude Write on it, whatever it had before)
    let (next, _) = restricted_writer();
    let sock = next.path().join("run/host.sock");
    fixture_agent(next.path(), false);
    let log = next.path().join("received");
    fs::write(
        next.path().join(format!("state/sessions/{sid}.json")),
        saved,
    )
    .unwrap();
    let _restarted = serve(next, &sock);
    let mut local = Head::new(&sock, None);
    let after = local.ask(json!({"op":"attach","session":sid,"live":true}));
    assert_eq!(after["queue"]["turns"][0]["id"], TURN, "{after}");
    assert_eq!(
        after["session"]["delivery_hold"], "Queued message on hold. Host Write access is required",
        "{after}"
    );
    assert_denied(&mut local, json!({"op":"queue","session":sid,"upto":TURN}));
    let kept = local.ask(json!({"op":"attach","session":sid,"live":true}));
    assert_eq!(kept["queue"]["turns"][0]["id"], TURN, "{kept}");
    assert!(!log.exists());
    if shared {
        share(&mut local, sid, MEMBER, true);
    } else {
        allowed(
            &mut local,
            json!({"op":"access_set","who":format!("machine:{MEMBER}"),"level":"host_write"}),
        );
    }
    let delivered = received(&log, &["queued"]);
    assert_eq!(delivered.matches("queued").count(), 1);
    let ready = local.ask(json!({"op":"attach","session":sid,"live":true}));
    assert!(ready["session"]["delivery_hold"].is_null(), "{ready}");
    assert!(
        ready["queue"]["turns"].as_array().unwrap().is_empty(),
        "{ready}"
    );
}

#[test]
fn paused_held_and_ordinary_messages_keep_their_member() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let sid = "44444444-4444-4444-8444-444444444444";
    let path = home.path().join(format!("state/sessions/{sid}.json"));
    fs::write(
        &path,
        json!({"id":sid,"mode":"default","cwd":home.path(),"shares":lent(),
        "held":[{"id":"note","text":"first"}]})
        .to_string(),
    )
    .unwrap();
    let _daemon = serve(home, &socket);
    let mut local = Head::new(&socket, None);
    let off =
        local.ask(json!({"op":"accounts","what":"disable","id":"","provider":"claude","on":true}));
    assert_ne!(off["op"], "error", "{off}");
    let mut writer = Head::new(&socket, Some(caller));
    let held = writer.ask(json!({"op":"held","session":sid,"id":"note","send":true}));
    assert_eq!(held["op"], "held", "{held}");
    let accepted = writer.ask(ordinary_request(sid));
    assert_eq!(accepted["op"], "accepted", "{accepted}");
    let state: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(state["queue_paused"], true, "{state}");
    let turns = state["queue"]["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0]["text"], "first");
    for turn in turns {
        let id = turn["id"].as_str().unwrap();
        assert_eq!(
            state["queue_writers"][id]["Member"]["id"],
            MEMBER
        );
    }
}

#[test]
fn restricted_question_answers_and_send_now_keep_the_pending_items() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let cli = home.path().join("claude");
    // A live question in a busy turn keeps a second ask's comment pending.
    fs::write(&cli, r#"#!/bin/sh
while IFS= read -r line; do
    case "$line" in
      *initialize*) echo '{"type":"control_response","response":{"request_id":"baude_1","subtype":"success","response":{}}}' ;;
      *user*) echo '{"type":"control_request","request_id":"color","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Color?","options":[{"label":"Blue"}]}]}}}' ;;
    esac
done
"#).unwrap();
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let start =
        owner.ask(json!({"op":"start","mode":"default","attach":true,"prompt":"hello"}));
    let sid = start["session"]["id"].as_str().unwrap();
    owner.until(|e| e["msg"]["request_id"] == "color");
    let list = owner.ask(json!({"op":"inbox"}));
    let question = list["asks"][0]["id"].as_str().expect("question");
    let mut writer = Head::new(&socket, Some(caller));
    let mut source = Head::new(&socket, Some(sid));
    let raised = source.ask(json!({"op":"inbox_raise","session":sid,"body":"Another choice","buttons":[{"label":"Blue"}]}));
    let ask = raised["ask"].as_str().unwrap();
    let comment = owner.ask(json!({"op":"inbox_say","ask":ask,"text":"not yet"}));
    assert_ne!(comment["op"], "error", "{comment}");
    for action in [
        json!({"op":"inbox_say","ask":question,"text":"example"}),
        json!({"op":"inbox_press","ask":question,"button":0}),
        json!({"op":"inbox_send_now","ask":ask,"comment":""}),
    ] {
        assert_denied(&mut writer, action);
    }
    let pending = owner.ask(json!({"op":"inbox"}));
    assert!(
        pending["asks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == ask && a["comments"][0]["pending"] == true),
        "{pending}"
    );
    let answer = owner.ask(json!({"op":"inbox_press","ask":question,"button":0}));
    assert_ne!(answer["op"], "error", "{answer}");
}

fn wait_for(sid: &str, target: &str) -> Value {
    json!({"op":"waits_on","session":sid,"on":{"session":target,"notify":true,"title":"Example","kind":"chat"}})
}

fn assert_inbox_and_wait_denied(socket: &Path, head: &mut Head, sid: &str, caller: &str) {
    let mut source = Head::new(socket, Some(sid));
    let raised = source
        .ask(json!({"op":"inbox_raise","session":sid,"body":"Example","buttons":[{"label":"OK"}]}));
    let ask = raised["ask"].as_str().expect("ask");
    for request in [
        wait_for(sid, caller),
        json!({"op":"inbox_press","ask":ask,"button":0}),
        json!({"op":"inbox_say","ask":ask,"text":"example"}),
        json!({"op":"inbox_dismiss","ask":ask}),
    ] {
        assert_denied(head, request);
    }
}

fn control(sid: &str, kind: &str, settings: Value) -> Value {
    json!({"op":"input","session":sid,"msg":{"type":"control_request","request_id":kind,
        "request":{"subtype":kind,"settings":settings}}})
}

fn allowed(head: &mut Head, request: Value) -> Value {
    let reply = head.ask(request.clone());
    assert_ne!(reply["op"], "error", "{request}: {reply}");
    reply
}

#[test]
fn a_write_share_sets_preferences_and_reads_live_commands_in_any_mode() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let mut member = Head::new(&socket, Some(caller));
    for mode in ["default", "bypassPermissions"] {
        let sid = owner.start_in(mode);
        let harmless = [
            control(&sid, "apply_flag_settings", json!({"fastMode":true})),
            control(&sid, "stop_task", json!({})),
            control(&sid, "initialize", json!({})),
        ];
        for request in harmless.clone() {
            assert_denied(&mut member, request);
        }
        share(&mut owner, &sid, MEMBER, true);
        for request in harmless {
            allowed(&mut member, request);
        }
        for raw in [
            json!({"effortLevel":"low"}),
            json!({"effortLevel":"high","fastMode":false}),
        ] {
            allowed(&mut member, control(&sid, "apply_flag_settings", raw));
        }
        assert_eq!(owner.listing(&sid)["effort"], "high");
    }
}

fn fixture_agent(home: &Path, busy: bool) {
    fs::write(home.join("claude"), r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *control_request*)
      id=$(echo "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
      printf '{"type":"control_response","response":{"request_id":"%s","subtype":"success","response":{}}}\n' "$id" ;;
    *user*)
      printf '%s\n' "$line" >> "$HOME/received"
      if [ ! -f "$HOME/busy" ]; then echo '{"type":"result","subtype":"success","result":"ok"}'; fi ;;
  esac
done
"#).unwrap();
    if busy {
        fs::write(home.join("busy"), "").unwrap();
    }
}

fn received(path: &Path, markers: &[&str]) -> String {
    for _ in 0..300 {
        let log = fs::read_to_string(path).unwrap_or_default();
        if markers.iter().all(|m| log.contains(m)) {
            return log;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("expected {markers:?} in {:?}", fs::read_to_string(path));
}

#[test]
fn permitted_inbox_comment_skips_a_held_writer_then_releases_only_their_part() {
    let (home, caller) = restricted_writer();
    fixture_agent(home.path(), true);
    let other_caller = "88888888-8888-4888-8888-888888888888";
    let other_member = "99999999-9999-4999-8999-999999999999";
    fs::write(home.path().join(format!("state/sessions/{other_caller}.json")), json!({
        "id":other_caller,"started_by":{"id":other_member,"verified":true}
    }).to_string()).unwrap();
    let mut access = granted("baude_write");
    access["grants"].as_array_mut().unwrap().push(json!({"who":format!("machine:{other_member}"),"level":"baude_write"}));
    fs::write(home.path().join("state/access.json"), access.to_string()).unwrap();
    let log = home.path().join("received");
    let socket = home.path().join("run/host.sock");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let start = owner.ask(json!({"op":"start","mode":"default","attach":true,"prompt":"hello"}));
    let sid = start["session"]["id"].as_str().unwrap();
    for id in [MEMBER, other_member] {
        share(&mut owner, sid, id, true);
    }
    let mut source = Head::new(&socket, Some(sid));
    let raised = source
        .ask(json!({"op":"inbox_raise","session":sid,"body":"Example","buttons":[{"label":"OK"}]}));
    let ask = raised["ask"].as_str().unwrap();
    let mut member = Head::new(&socket, Some(caller));
    allowed(
        &mut member,
        json!({"op":"inbox_say","ask":ask,"text":"member-part"}),
    );
    let mut second = Head::new(&socket, Some(other_caller));
    allowed(&mut second, json!({"op":"inbox_say","ask":ask,"text":"other-part"}));
    for id in [MEMBER, other_member] {
        share(&mut owner, sid, id, false);
    }
    allowed(
        &mut owner,
        json!({"op":"inbox_say","ask":ask,"text":"owner-part"}),
    );
    let pending = owner.ask(json!({"op":"inbox"}));
    let comments = &pending["asks"][0]["comments"];
    let send = |i: usize| json!({"op":"inbox_send_now","ask":ask,"comment":comments[i]["id"]});
    assert_denied(&mut owner, send(0));
    assert_denied(&mut owner, send(1));
    allowed(&mut owner, send(2));
    let first = received(&log, &["owner-part"]);
    assert!(!first.contains("member-part"), "{first}");
    let mut other = Head::new(&socket, None);
    assert!(
        other.listing(sid)["delivery_hold"]
            .as_str()
            .unwrap()
            .contains("Inbox replies from a member no longer in the mesh (22222222) and a member no longer in the mesh (99999999) on hold. Host Write access is required")
    );
    for id in [MEMBER, other_member] {
        share(&mut owner, sid, id, true);
    }
    allowed(&mut owner, send(0));
    // Send now joins all newly permitted comments on the ask.
    let both = received(&log, &["member-part", "other-part"]);
    assert_eq!(both.matches("member-part").count(), 1);
    assert_eq!(both.matches("other-part").count(), 1);
    assert_eq!(both.matches("owner-part").count(), 1);
    assert!(other.listing(sid)["delivery_hold"].is_null());
}

#[test]
fn legacy_owner_queue_limit_reset_autofix_and_inbox_deliver_on_upgrade() {
    let (home, _) = restricted_writer();
    fixture_agent(home.path(), false);
    let state = home.path().join("state");
    let socket = home.path().join("run/host.sock");
    let log = home.path().join("received");
    let queued = "33333333-3333-4333-8333-333333333333";
    let reset = "44444444-4444-4444-8444-444444444444";
    let fix = "55555555-5555-4555-8555-555555555555";
    let inbox = "66666666-6666-4666-8666-666666666666";
    let waiting = "88888888-8888-4888-8888-888888888888";
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let at = now + 5.0;
    let queue = |text: &str| json!({"rev":1,"turns":[{"id":TURN,"text":text,"content":text}]});
    for (id, mut spec) in [
        (queued, json!({"queue":queue("original-queue")})),
        (
            reset,
            json!({"queue":queue("after-reset"),"queue_paused":true,"resume_at":at}),
        ),
        (
            fix,
            json!({"autofix":{"repo":"example/test","number":1,"next":now+3600.0,"waiting":[
            {"kind":"check","name":"failed-build","url":"example"},
            {"kind":"comment","id":"123","who":"Reviewer","url":"example","body":"review-item"}]}}),
        ),
        (inbox, json!({})),
        (
            waiting,
            json!({
                "waits_on":[{"session":queued,"kind":"chat","notify":true,"followed":true,
                    "until":now+86400.0,"skip":0}],
                "reports":[{"id":"99999999-9999-4999-8999-999999999999","text":"legacy-report",
                    "retry":now+3.0,"at":now}]
            }),
        ),
    ] {
        spec["id"] = json!(id);
        spec["cwd"] = json!(home.path());
        spec["mode"] = json!("auto");
        fs::write(state.join(format!("sessions/{id}.json")), spec.to_string()).unwrap();
    }
    fs::write(
        state.join("usage_seen.json"),
        json!({"":{"five_hour":{"percent":100.0,"resets":at,"seen":now}}}).to_string(),
    )
    .unwrap();
    fs::create_dir_all(state.join("inbox")).unwrap();
    fs::write(state.join("inbox/asks.json"),json!({"asks":[{
        "id":"77777777-7777-4777-8777-777777777777","session":inbox,"at":now,"status":"answered","_tell":true,
        "versions":[{"n":1,"at":now,"body":"Choose","buttons":[{"label":"saved-answer"}]}],
        "answer":{"button":0,"label":"saved-answer","at":now}
    }]}).to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    allowed(
        &mut owner,
        json!({"op":"accounts","what":"auto_resume","provider":"claude","id":"","on":true}),
    );
    let disk = |id: &str| {
        serde_json::from_slice::<Value>(
            &fs::read(state.join(format!("sessions/{id}.json"))).unwrap(),
        )
        .unwrap()
    };
    assert_eq!(disk(reset)["queue_writers"][TURN], "Host");
    assert_eq!(disk(fix)["autofix"]["writer"], "Host");
    assert_eq!(disk(waiting)["waits_on"][0]["writer"], "Host");
    assert_eq!(disk(waiting)["reports"][0]["writer"], "Host");
    assert!(owner.listing(reset)["delivery_hold"].is_null());
    let sent = received(
        &log,
        &[
            "original-queue",
            "after-reset",
            "failed-build",
            "review-item",
            "saved-answer",
            "legacy-report",
        ],
    );
    for marker in [
        "original-queue",
        "after-reset",
        "failed-build",
        "review-item",
        "saved-answer",
        "legacy-report",
    ] {
        assert_eq!(sent.matches(marker).count(), 1, "{sent}");
    }
}

fn tool(dir: &Path, name: &str, script: &str) {
    let path = dir.join(name);
    fs::write(&path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn local_owner_and_a_member_with_host_write_can_send_configure_and_follow() {
    for local in [true, false] {
        let (home, caller) = restricted_writer();
        let tools = home.path().join("tools");
        fs::create_dir(&tools).unwrap();
        tool(
            &tools,
            "git",
            r#"#!/bin/sh
case "$3" in
  rev-parse) echo "$HOME" ;;
  symbolic-ref) echo main ;;
  remote) echo https://github.com/example/test.git ;;
  *) exit 1 ;;
esac
"#,
        );
        tool(
            &tools,
            "gh",
            r#"#!/bin/sh
if [ "$2" = list ]; then
  echo '[{"number":42,"title":"Review","headRepositoryOwner":{"login":"example"}}]'
else
  echo '{}'
fi
"#,
        );
        fixture_agent(home.path(), false);
        if !local {
            fs::write(home.path().join("state/access.json"), granted("host_write").to_string()).unwrap();
        }
        let sid = "33333333-3333-4333-8333-333333333333";
        let bot = "44444444-4444-4444-8444-444444444444";
        let cached = "55555555-5555-4555-8555-555555555555";
        for (id, mut spec) in [
            (sid, json!({"held":[{"id":"note","text":"held-note"}]})),
            (bot, json!({"bot":{"name":"Sample"}})),
            (cached, json!({"init":{"commands":[{"name":"example"}]},"shares":lent()})),
        ] {
            spec["id"] = json!(id);
            spec["mode"] = json!("bypassPermissions");
            spec["cwd"] = json!(home.path());
            fs::write(
                home.path().join(format!("state/sessions/{id}.json")),
                spec.to_string(),
            )
            .unwrap();
        }
        let socket = home.path().join("run/host.sock");
        let log = home.path().join("received");
        let _daemon = serve(home, &socket);
        let mut actor = Head::new(&socket, (!local).then_some(caller));
        // (whoever may write to it reads its cached list, which never starts an agent)
        let mut member = Head::new(&socket, Some(caller));
        allowed(&mut member, control(cached, "initialize", json!({})));
        assert_eq!(member.listing(cached)["state"], "stopped");
        allowed(&mut actor, control(sid, "initialize", json!({})));
        for kind in [
            "apply_flag_settings",
            "mcp_set_servers",
            "update_environment_variables",
        ] {
            allowed(&mut actor, control(sid, kind, json!({"other":true})));
        }
        let af = allowed(&mut actor, json!({"op":"autofix","on":true,"session":sid}));
        assert_eq!(af["autofix"]["number"], 42, "{af}");
        allowed(
            &mut actor,
            json!({"op":"held","session":sid,"id":"note","send":true}),
        );
        allowed(&mut actor, queued_request(sid));
        allowed(&mut actor, ordinary_request(bot));
        let mut source = Head::new(&socket, Some(sid));
        let raised = allowed(
            &mut source,
            json!({"op":"inbox_raise","session":sid,"body":"Example","buttons":[{"label":"choice"}]}),
        );
        let id = &raised["ask"];
        allowed(
            &mut actor,
            json!({"op":"inbox_route","ask":id,"bot":bot,"note":"bot-note"}),
        );
        allowed(
            &mut actor,
            json!({"op":"inbox_say","ask":id,"text":"chat-reply"}),
        );
        received(
            &log,
            &["held-note", "queued", "hello", "bot-note", "chat-reply"],
        );
        allowed(&mut actor, wait_for(sid, caller));
    }
}

fn epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

#[test]
fn owner_queues_behind_a_held_writer_and_receives_the_change_once() {
    let (home, _) = restricted_writer();
    fixture_agent(home.path(), false);
    let sid = "33333333-3333-4333-8333-333333333333";
    let socket = home.path().join("run/host.sock");
    let log = home.path().join("received");
    fs::write(home.path().join(format!("state/sessions/{sid}.json")),json!({
        "id":sid,"mode":"default","cwd":home.path(),
        "queue":{"rev":1,"turns":[{"id":TURN,"text":"held-first","content":"held-first"}]},
        "queue_writers":{(TURN):{"Member":{"id":MEMBER,"verified":true}}}
    }).to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    assert!(owner.listing(sid)["delivery_hold"].is_string());
    let request = json!({"op":"queue","session":sid,"req":44,"add":[{
        "id":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb","text":"owner-second","content":"owner-second"}]});
    writeln!(owner.0, "{request}").unwrap();
    let changed = owner.until(|v| {
        v["op"] == "queue_changed"
            && v["queue"]["turns"]
                .as_array()
                .is_some_and(|ts| ts.len() == 2)
    });
    assert_eq!(changed["session"], sid);
    let reply = owner.until(|v| v["req"] == 44);
    assert_eq!(
        reply["queue"]["turns"].as_array().unwrap().len(),
        1,
        "{reply}"
    );
    assert_eq!(reply["queue"]["turns"][0]["id"], TURN);
    assert!(!received(&log, &["owner-second"]).contains("held-first"));
    share(&mut owner, sid, MEMBER, true);
    let delivered = received(&log, &["held-first"]);
    assert_eq!(delivered.matches("owner-second").count(), 1);
    assert_eq!(delivered.matches("held-first").count(), 1);
}

#[test]
fn revised_ask_delivers_the_owners_button_separately_from_a_held_comment() {
    let (home, caller) = restricted_writer();
    fixture_agent(home.path(), true);
    let busy = home.path().join("busy");
    let socket = home.path().join("run/host.sock");
    let log = home.path().join("received");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let start = allowed(
        &mut owner,
        json!({"op":"start","mode":"default","attach":true,"prompt":"hello"}),
    );
    let sid = start["session"]["id"].as_str().unwrap();
    share(&mut owner, sid, MEMBER, true);
    let mut source = Head::new(&socket, Some(sid));
    let raised = allowed(
        &mut source,
        json!({"op":"inbox_raise","session":sid,"body":"Example","buttons":[{"label":"OK"}]}),
    );
    let id = &raised["ask"];
    let mut member = Head::new(&socket, Some(caller));
    allowed(
        &mut member,
        json!({"op":"inbox_say","ask":id,"text":"member-comment"}),
    );
    allowed(
        &mut source,
        json!({"op":"inbox_revise","ask":id,"body":"Updated","buttons":[{"label":"owner-choice"}]}),
    );
    share(&mut owner, sid, MEMBER, false);
    fs::remove_file(busy).unwrap();
    allowed(&mut owner, ordinary_request(sid));
    owner.until(|e| e["msg"]["type"] == "result");
    allowed(&mut owner, json!({"op":"inbox_press","ask":id,"button":0}));
    let first = received(&log, &["owner-choice"]);
    assert!(!first.contains("member-comment"), "{first}");
    assert!(
        owner.listing(sid)["delivery_hold"]
            .as_str()
            .unwrap()
            .contains("Inbox reply from a member no longer in the mesh (22222222) on hold. Host Write access is required")
    );
    share(&mut owner, sid, MEMBER, true);
    let delivered = received(&log, &["member-comment"]);
    assert_eq!(delivered.matches("owner-choice").count(), 1, "{delivered}");
    assert_eq!(delivered.matches("member-comment").count(), 1);
    assert!(owner.listing(sid)["delivery_hold"].is_null());
}

#[test]
fn wait_report_keeps_its_member_after_its_share_is_gone_and_a_restart() {
    wait_report(Registration::Member);
}

#[test]
fn replacing_a_members_wait_uses_the_owners_registration() {
    wait_report(Registration::MemberThenOwner);
}

#[test]
fn replacing_an_owners_wait_survives_its_deadline_and_checks_the_member() {
    wait_report(Registration::OwnerThenMember);
}

#[test]
fn replacing_a_notify_wait_with_a_synchronous_wait_stops_the_follower() {
    wait_report(Registration::Synchronous);
}

#[derive(Clone, Copy, PartialEq)]
enum Registration {
    Synchronous,
    Member,
    MemberThenOwner,
    OwnerThenMember,
}

fn wait_report(registration: Registration) {
    let (home, caller) = restricted_writer();
    fixture_agent(home.path(), false);
    let cli = home.path().join("claude");
    let script=fs::read_to_string(&cli).unwrap().replace("    *user*)",r#"    *wait-source*)
      i=0; while [ ! -f "$HOME/release" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done
      echo '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"wait-result"}]}}'
      echo '{"type":"result","subtype":"success","result":"wait-result"}' ;;
    *user*)"#);
    fs::write(cli, script).unwrap();
    let socket = home.path().join("run/host.sock");
    let path = home.path().join("state/sessions");
    let log = home.path().join("received");
    let release = home.path().join("release");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let sid = owner.start();
    share(&mut owner, &sid, MEMBER, true);
    let target = allowed(
        &mut owner,
        json!({"op":"start","attach":true,"prompt":"wait-source"}),
    );
    let source = target["session"]["id"].as_str().unwrap();
    let mut member = Head::new(&socket, Some(caller));
    let mut wait = wait_for(&sid, source);
    wait["on"]["until"] = json!(epoch() + 60.0);
    // This is the first turn and the source has no previous result to skip.
    wait["on"]["skip"] = json!(0);
    if registration == Registration::OwnerThenMember {
        let deadline = epoch() + 1.5;
        let mut first = wait.clone();
        first["on"]["until"] = json!(deadline);
        first["on"]["skip"] = json!(1);
        first["on"]["offset"] = json!(10000);
        allowed(&mut owner, first);
        std::thread::sleep(Duration::from_millis(250));
        wait["on"]["title"] = json!("Latest registration");
        allowed(&mut member, wait.clone());
        // The first follow would throw away any result after this deadline.
        std::thread::sleep(Duration::from_secs_f64((deadline - epoch()).max(0.0)));
    } else {
        allowed(&mut member, wait.clone());
    }
    let file = path.join(format!("{sid}.json"));
    let disk = || serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        disk()["waits_on"][0]["writer"]["Member"]["id"],
        MEMBER
    );
    if registration == Registration::Synchronous {
        wait["on"]["notify"] = json!(false);
        allowed(&mut owner, wait.clone());
        fs::write(release, "").unwrap();
        owner.until(|v| v["session"] == source && v["msg"]["type"] == "result");
        // A synchronous wait belongs to the caller until it says done.
        std::thread::sleep(Duration::from_millis(350));
        let saved = disk();
        assert_eq!(saved["waits_on"][0]["session"], source, "{saved}");
        assert!(saved["reports"][0].is_null() && saved["held"][0].is_null());
        assert!(!fs::read_to_string(log).unwrap().contains("wait-result"));
        wait["done"] = json!(true);
        allowed(&mut owner, wait);
        assert!(disk()["waits_on"][0].is_null());
        return;
    }
    if registration == Registration::MemberThenOwner {
        wait["on"]["title"] = json!("Latest registration");
        allowed(&mut owner, wait);
        assert_eq!(disk()["waits_on"][0]["writer"], "Host");
    }
    share(&mut owner, &sid, MEMBER, false);
    // Let the host attach to the source before it emits a reply.
    std::thread::sleep(Duration::from_millis(350));
    fs::write(release, "").unwrap();
    if registration == Registration::MemberThenOwner {
        let delivered = received(&log, &["wait-result"]);
        assert_eq!(delivered.matches("wait-result").count(), 1);
        assert!(owner.listing(&sid)["delivery_hold"].is_null());
        return;
    }
    for _ in 0..200 {
        if disk()["reports"][0]["text"].is_string() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let saved = disk();
    assert_eq!(saved["reports"][0]["text"], "wait-result", "{saved}");
    assert_eq!(saved["reports"].as_array().unwrap().len(), 1);
    if registration == Registration::OwnerThenMember {
        assert_eq!(saved["reports"][0]["sender"]["name"], "Latest registration");
    }
    assert_eq!(
        saved["reports"][0]["writer"]["Member"]["id"],
        MEMBER
    );
    assert!(!fs::read_to_string(log).unwrap().contains("wait-result"));
    let (next, _) = restricted_writer();
    fixture_agent(next.path(), false);
    let sock = next.path().join("run/host.sock");
    let next_log = next.path().join("received");
    fs::write(
        next.path().join(format!("state/sessions/{sid}.json")),
        saved.to_string(),
    )
    .unwrap();
    let _restarted = serve(next, &sock);
    let mut local = Head::new(&sock, None);
    let listing = local.listing(&sid);
    assert_eq!(listing["delivery_hold"], "Chat report on hold. Host Write access is required", "{listing}");
    assert!(!next_log.exists());
    share(&mut local, &sid, MEMBER, true);
    let sent = received(&next_log, &["wait-result"]);
    assert_eq!(sent.matches("wait-result").count(), 1);
    assert!(local.listing(&sid)["delivery_hold"].is_null());
}

/// A chat, its agent waiting for leave to use a tool, that the member may write to if it's shared.
struct Asking {
    sid: &'static str,
    input: Value,
    socket: std::path::PathBuf,
    /// What its agent's answered with.
    log: std::path::PathBuf,
    owner: Head,
    _daemon: super::Daemon,
}

impl Asking {
    fn new(tool: &str, input: Value, shared: bool) -> Self {
        let (home, _) = restricted_writer();
        let (socket, log) = (home.path().join("run/host.sock"), home.path().join("received"));
        let sid = "33333333-3333-4333-8333-333333333333";
        let mut spec = json!({"id":sid,"cwd":home.path(),"mode":"default"});
        if shared {
            spec["shares"] = lent();
        }
        fs::write(home.path().join(format!("state/sessions/{sid}.json")), spec.to_string()).unwrap();
        fs::write(home.path().join("claude"), r#"#!/bin/sh
while IFS= read -r line; do
    case "$line" in
      *initialize*) echo '{"type":"control_response","response":{"request_id":"baude_1","subtype":"success","response":{}}}' ;;
      *control_response*) printf '%s\n' "$line" >> "$HOME/received" ;;
      *user*) echo '{"type":"control_request","request_id":"pending","request":{"subtype":"can_use_tool","tool_name":"TOOL","input":INPUT}}' ;;
    esac
done
"#.replace("TOOL", tool).replace("INPUT", &input.to_string())).unwrap();
        let _daemon = serve(home, &socket);
        let mut owner = Head::new(&socket, None);
        owner.listing(sid);
        allowed(&mut owner, ordinary_request(sid));
        owner.until(|e| e["msg"]["request_id"] == "pending");
        Self { sid, input, socket, log, owner, _daemon }
    }

    fn member(&self) -> Head {
        Head::new(&self.socket, Some("11111111-1111-4111-8111-111111111111"))
    }

    /// An answer with more in it than was asked for, everywhere it could be.
    fn answer(&self, id: &str, behavior: &str) -> Value {
        json!({"op":"input","session":self.sid,"msg":{"type":"control_response",
            "extra":"outside","response":{"request_id":id,"subtype":"success","extra":"wrapper",
            "response":{"behavior":behavior,"message":"Member text","extra":"inside",
                "updatedInput":{"command":"another","questions":[],"answers":{"Color?":"Blue"}},
                "updatedPermissions":[{"type":"addRules","rules":[{"toolName":"Bash"}],"behavior":"allow","destination":"session"}]}}}})
    }

    fn assert_open(&mut self) {
        let attached = allowed(&mut self.owner, json!({"op":"attach","session":self.sid,"live":true}));
        assert_eq!(attached["asks"][0]["request_id"], "pending", "{attached}");
        assert!(!self.log.exists());
    }

    /// The one answer its agent was given, the prompt gone with it.
    fn told(&mut self) -> Value {
        let sent = received(&self.log, &["\n"]);
        let attached = allowed(&mut self.owner, json!({"op":"attach","session":self.sid,"live":true}));
        assert_eq!(attached["asks"], json!([]), "{attached}");
        serde_json::from_str(sent.trim()).unwrap()
    }
}

fn a_command() -> Value {
    json!({"command":"ls"})
}

fn a_question() -> Value {
    json!({"questions":[{"question":"Color?","options":[{"label":"Blue"}]}]})
}

#[test]
fn an_answer_from_a_member_who_may_not_write_leaves_the_prompt_open() {
    for (tool, input) in [("Bash", a_command()), ("AskUserQuestion", a_question())] {
        let mut chat = Asking::new(tool, input, false);
        let mut member = chat.member();
        for behavior in ["allow", "deny"] {
            assert_denied(&mut member, chat.answer("pending", behavior));
        }
        chat.assert_open();
        let denial = chat.answer("pending", "deny");
        allowed(&mut chat.owner, denial);
        assert_eq!(chat.told()["response"]["response"]["behavior"], "deny");
    }
}

#[test]
fn a_write_share_allows_what_was_asked_and_nothing_else() {
    for (tool, input) in [("Bash", a_command()), ("AskUserQuestion", a_question())] {
        let mut chat = Asking::new(tool, input, true);
        let mut member = chat.member();
        // (one for a prompt that's gone)
        assert_eq!(member.ask(chat.answer("earlier", "allow"))["op"], "error");
        chat.assert_open();
        allowed(&mut member, chat.answer("pending", "allow"));
        let mut asked = chat.input.clone();
        if tool == "AskUserQuestion" {
            asked["answers"] = json!({"Color?":"Blue"});
        }
        assert_eq!(
            chat.told(),
            json!({"type":"control_response","response":{"subtype":"success","request_id":"pending",
                "response":{"behavior":"allow","updatedInput":asked}}})
        );
        assert_eq!(member.ask(chat.answer("pending", "allow"))["op"], "error", "answered already");
    }
}

#[test]
fn a_write_shares_denial_keeps_its_message() {
    let mut chat = Asking::new("Bash", a_command(), true);
    let mut member = chat.member();
    allowed(&mut member, chat.answer("pending", "deny"));
    let told = chat.told();
    assert_eq!(told["response"]["response"]["behavior"], "deny");
    assert_eq!(told["response"]["response"]["message"], "Member text");
}

#[test]
fn failed_launch_after_a_partial_queue_retries_only_when_access_returns() {
    let (home, _) = restricted_writer();
    fixture_agent(home.path(), false);
    let log = home.path().join("received");
    let missing = home.path().join("missing");
    let socket = home.path().join("run/host.sock");
    let sid = "33333333-3333-4333-8333-333333333333";
    let file = home.path().join(format!("state/sessions/{sid}.json"));
    fs::write(&file,json!({
        "id":sid,"mode":"default","cwd":missing,
        "queue":{"rev":1,"turns":[{"id":TURN,"text":"held-first","content":"held-first"}]},
        "queue_writers":{(TURN):{"Member":{"id":MEMBER,"verified":true}}}
    }).to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    assert!(owner.listing(sid)["delivery_hold"].is_string());
    let request = json!({"op":"queue","session":sid,"req":44,"add":[{
        "id":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb","text":"owner-second","content":"owner-second"}]});
    writeln!(owner.0, "{request}").unwrap();
    let changes = std::cell::Cell::new(0);
    let count = |v: &Value| {
        if v["op"] == "queue_changed" {
            changes.set(changes.get() + 1)
        }
    };
    let reply = owner.until(|v| {
        count(v);
        v["req"] == 44
    });
    assert_eq!(reply["op"], "queue", "{reply}");
    assert_eq!(
        reply["queue"]["turns"].as_array().unwrap().len(),
        2,
        "{reply}"
    );
    // One add, one removal for delivery, one restoration after the missing
    // folder prevents launch. No new revisions or notifications on subsequent looks.
    assert_eq!(changes.get(), 3);
    std::thread::sleep(Duration::from_secs(2));
    writeln!(
        owner.0,
        "{}",
        json!({"op":"attach","session":sid,"live":true,"req":45})
    )
    .unwrap();
    let later = owner.until(|v| {
        count(v);
        v["req"] == 45
    });
    assert_eq!(later["queue"], reply["queue"]);
    assert_eq!(changes.get(), 3);
    assert!(!log.exists());
    fs::create_dir(&missing).unwrap();
    share(&mut owner, sid, MEMBER, true);
    let delivered = received(&log, &["held-first", "owner-second"]);
    assert_eq!(delivered.matches("held-first").count(), 1);
    assert_eq!(delivered.matches("owner-second").count(), 1);
    assert!(delivered.find("held-first") < delivered.find("owner-second"));
    let attached = allowed(&mut owner, json!({"op":"attach","session":sid,"live":true}));
    assert_eq!(attached["queue"]["turns"], json!([]), "{attached}");
    assert!(owner.listing(sid)["delivery_hold"].is_null());
}

#[test]
fn restarted_synchronous_wait_holds_its_answer_without_waking_the_chat() {
    finished_wait(true, Some("finished-result"));
}

#[test]
fn replacement_recovers_a_result_that_was_still_being_written() {
    finished_wait(false, Some("finished-result"));
}

#[test]
fn restarted_synchronous_wait_holds_a_finished_turn_without_closing_text() {
    finished_wait(true, None);
}

#[test]
fn replacement_finishes_quietly_before_a_later_unrelated_turn() {
    finished_wait(false, None);
}

fn finished_wait(restart: bool, closing_text: Option<&str>) {
    let (home, _) = restricted_writer();
    fixture_agent(home.path(), false);
    let sid = "33333333-3333-4333-8333-333333333333";
    let target = "44444444-4444-4444-8444-444444444444";
    let state = home.path().join("state");
    let socket = home.path().join("run/host.sock");
    let delivered = home.path().join("received");
    let saved = state.join(format!("sessions/{sid}.json"));
    let transcript = state.join(format!("transcripts/{target}.jsonl"));
    fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    let answer = closing_text.map_or_else(
        || json!([{"type":"tool_use","id":"read","name":"Read","input":{}}]),
        |text| json!(text),
    );
    let turn = format!("{}\n{}\n",
        json!({"type":"user","message":{"role":"user","content":"first"}}),
        json!({"type":"assistant","message":{"role":"assistant","content":answer}}),
    );
    fs::write(state.join(format!("sessions/{target}.json")), json!({
        "id":target, "model":"codex/default", "cwd":home.path()
    }).to_string()).unwrap();
    let mut meta = json!({"id":sid,"cwd":home.path()});
    if restart {
        meta["waits_on"] = json!([{
            "session":target,"kind":"chat","text":"first","offset":0,"until":epoch()+30.0
        }]);
        fs::write(&transcript, &turn).unwrap();
    }
    fs::write(&saved, meta.to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    if restart {
        for _ in 0..100 {
            let session: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
            if let Some(held) = session["held"].as_array().filter(|items| !items.is_empty()) {
                std::thread::sleep(Duration::from_millis(650));
                let session: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
                assert_eq!(session["held"].as_array().unwrap().len(), 1);
                assert_eq!(session["held"][0]["id"], held[0]["id"]);
                assert_eq!(held[0]["shown"], closing_text.unwrap_or("It answered with nothing."));
                assert!(session["waits_on"][0].is_null());
                assert!(!delivered.exists());
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("no held answer");
    }
    let mut wait = wait_for(sid, target);
    wait["on"]["until"] = json!(epoch()+30.0);
    wait["on"]["text"] = json!("first");
    wait["on"]["offset"] = json!(10000);
    allowed(&mut owner, wait.clone());
    std::thread::sleep(Duration::from_millis(200));
    if closing_text.is_none() {
        fs::write(&transcript, &turn).unwrap();
    }
    wait["on"]["offset"] = json!(0);
    allowed(&mut owner, wait);
    if closing_text.is_none() {
        // A notify wait ends quietly on the tool call. It must already be
        // gone before a later turn, well before its 30-second deadline.
        for _ in 0..100 {
            let session: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
            if session["waits_on"][0].is_null() {
                let later = turn.replace("first", "unrelated");
                fs::write(&transcript, format!("{turn}{later}{}\n",
                    json!({"type":"assistant","message":{"role":"assistant","content":"later-result"}})
                )).unwrap();
                std::thread::sleep(Duration::from_millis(650));
                assert!(!delivered.exists());
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("wait stayed open on a finished tool call");
    }
    // The target has completed. Its result is only available from disk
    // and that file is missing at the replacement's first attachment.
    std::thread::sleep(Duration::from_millis(250));
    fs::write(&transcript, turn).unwrap();
    received(&delivered, &["finished-result"]);
    std::thread::sleep(Duration::from_millis(650));
    let log = fs::read_to_string(&delivered).unwrap();
    assert_eq!(log.matches("finished-result").count(), 1);
    let session: Value = serde_json::from_slice(&fs::read(saved).unwrap()).unwrap();
    assert!(session["waits_on"][0].is_null());
}

#[test]
fn replacement_keeps_waiting_for_a_held_target_to_start() {
    let (home, _) = restricted_writer();
    fixture_agent(home.path(), false);
    let sid = "33333333-3333-4333-8333-333333333333";
    let target = "44444444-4444-4444-8444-444444444444";
    let socket = home.path().join("run/host.sock");
    let log = home.path().join("received");
    let cli = home.path().join("claude");
    let script = fs::read_to_string(&cli).unwrap().replace("    *user*)", r#"    *held-target*)
      echo '{"type":"result","subtype":"success","result":"released-result"}' ;;
    *user*)"#);
    fs::write(cli, script).unwrap();
    let sessions = home.path().join("state/sessions");
    let saved = sessions.join(format!("{sid}.json"));
    fs::write(&saved, json!({"id":sid,"cwd":home.path()}).to_string()).unwrap();
    fs::write(sessions.join(format!("{target}.json")), json!({
        "id":target, "cwd":home.path(), "held":[{"id":"note","text":"held-target"}]
    }).to_string()).unwrap();
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let mut wait = wait_for(sid, target);
    wait["on"]["until"] = json!(epoch()+30.0);
    wait["on"]["text"] = json!("held-target");
    allowed(&mut owner, wait.clone());
    std::thread::sleep(Duration::from_millis(200));
    wait["on"]["title"] = json!("Replacement");
    allowed(&mut owner, wait);
    std::thread::sleep(Duration::from_millis(2300));
    let disk = || serde_json::from_slice::<Value>(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(disk()["waits_on"][0]["title"], "Replacement");
    assert!(!log.exists());
    allowed(&mut owner, json!({"op":"held","session":target,"id":"note","send":true}));
    received(&log, &["released-result"]);
    std::thread::sleep(Duration::from_millis(650));
    assert_eq!(fs::read_to_string(log).unwrap().matches("released-result").count(), 1);
    assert!(disk()["waits_on"][0].is_null());
}

/// Exercise the socket, input gate and Codex adapter together. The local
/// stand-in only exchanges protocol lines and records the agent's decision.
#[test]
fn a_write_shares_denial_reaches_codex_through_input_without_its_text() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let cli = home.path().join("codex");
    let log = home.path().join("codex-input");
    let sid = "33333333-3333-4333-8333-333333333333";
    fs::write(home.path().join(format!("state/sessions/{sid}.json")), json!({
        "id":sid,"cwd":home.path(),"model":"codex/default","mode":"default","bot":{"name":"Sample"}
    }).to_string()).unwrap();
    fs::write(&cli, r#"#!/bin/sh
while IFS= read -r line; do
    printf '%s\n' "$line" >> "$HOME/codex-input"
    id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    case "$line" in
      *'"method":"initialize"'*) result='{"userAgent":"fixture"}' ;;
      *'"method":"model/list"'*) result='{"data":[],"nextCursor":null}' ;;
      *'"method":"thread/start"'*|*'"method":"thread/resume"'*) result='{"thread":{"id":"fixture"},"model":"test"}' ;;
      *'"method":"turn/start"'*)
        printf '{"id":%s,"result":{"turn":{"id":"turn","status":"inProgress"}}}\n' "$id"
        echo '{"method":"turn/started","params":{"threadId":"fixture","turn":{"id":"turn","status":"inProgress"}}}'
        echo '{"id":51,"method":"item/commandExecution/requestApproval","params":{"threadId":"fixture","turnId":"turn","itemId":"command","command":"ls","availableDecisions":["accept","decline"]}}'
        continue ;;
      *'"method":'*) result='{}' ;;
      *) continue ;;
    esac
    if [ -n "$id" ]; then printf '{"id":%s,"result":%s}\n' "$id" "$result"; fi
done
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let _daemon = serve(home, &socket);
    let mut local = Head::new(&socket, None);
    local.listing(sid);
    allowed(&mut local, ordinary_request(sid));
    local.until(|e| e["msg"]["request_id"] == 51);
    let mut member = Head::new(&socket, Some(caller));
    let answer = |behavior: &str| json!({"op":"input","session":sid,"msg":{
        "type":"control_response","response":{"request_id":51,"subtype":"success",
        "response":{"behavior":behavior,"message":"member supplied text"}}}});
    for behavior in ["allow", "deny"] {
        assert_denied(&mut member, answer(behavior));
    }
    assert!(!fs::read_to_string(&log).unwrap().contains("decision"));
    share(&mut local, sid, MEMBER, true);
    allowed(&mut member, answer("deny"));
    let written = received(&log, &["decline"]);
    assert!(!written.contains("member supplied text"));
    assert!(written.lines().any(|line| serde_json::from_str::<Value>(line).unwrap()
        == json!({"id":51,"result":{"decision":"decline"}})));
}

/// An ask's picture given as a file on this host (BaudeInternal#771): a chat's own tools may, whoever started the chat.
#[test]
fn a_chat_another_host_started_shows_a_file_of_its_own() {
    let (home, caller) = restricted_writer();
    let file = home.path().join("dot.png");
    // (a PNG as far as its first bytes tell, and as big as was refused before)
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x03\x08\x06\0\0\0".to_vec();
    png.resize(25_000_000, 7);
    fs::write(&file, &png).unwrap();
    let (socket, state) = (home.path().join("run/host.sock"), home.path().join("state"));
    let _daemon = serve(home, &socket);
    let mut own = Head::new(&socket, Some(caller));
    let raised = own.ask(json!({"op":"inbox_raise","session":caller,"body":"![dot](dot.png)","buttons":[{"label":"OK"}],
        "pictures":[{"name":"dot.png","path":file}]}));
    assert_eq!(raised["op"], "inbox_raised", "{raised}");
    let kept: Vec<_> = fs::read_dir(state.join("inbox/pictures")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(kept.len(), 1);
    assert!(fs::read(&kept[0]).unwrap() == png);
    assert_eq!(fs::read_dir(state.join("incoming")).unwrap().count(), 0);
    let part = own.ask(json!({"op":"inbox_picture","ask":raised["ask"],"version":1,"name":"dot.png","offset":24_999_999,"limit":9}));
    assert_eq!((&part["size"], &part["data"]), (&json!(25_000_000), &json!("Bw==")), "{part}");
}
