use super::{ask, serve};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixStream};
use std::{fs, path::Path, time::Duration};

struct Head(UnixStream, BufReader<UnixStream>);

impl Head {
    fn new(socket: &Path, acting: Option<&str>) -> Self {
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

    fn ask(&mut self, mut input: Value) -> Value {
        input["req"] = json!(42);
        ask(&mut self.0, &mut self.1, &input.to_string())
    }

    fn until(&mut self, matches: impl Fn(&Value) -> bool) -> Value {
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            let mut line = String::new();
            assert_ne!(self.1.read_line(&mut line).unwrap(), 0);
            let event: Value = serde_json::from_str(&line).unwrap();
            assert_ne!(event["op"], "error", "{event}");
            if matches(&event) {
                return event;
            }
        }
        panic!("no matching event");
    }

    fn start(&mut self) -> String {
        self.start_in("default")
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

fn restricted_writer() -> (tempfile::TempDir, &'static str) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let state = home.path().join("state");
    let caller = "11111111-1111-4111-8111-111111111111";
    fs::create_dir_all(state.join("sessions")).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        state.join("access.json"),
        r#"{"rules":{"shell":{"who":"nobody"}}}"#,
    )
    .unwrap();
    fs::write(
        state.join(format!("sessions/{caller}.json")),
        json!({"id":caller,
        "started_by":{"id":"22222222-2222-4222-8222-222222222222","verified":true}})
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

const TURN: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

fn queued_request(sid: &str) -> Value {
    json!({"op":"queue","session":sid,"add":[{"id":TURN,"text":"queued","content":"queued"}]})
}

fn ordinary_request(sid: &str) -> Value {
    json!({"op":"input","session":sid,"msg":{"type":"user","message":{"role":"user","content":"hello"}}})
}

fn assert_denied(head: &mut Head, request: Value, cap: &str) {
    let reply = head.ask(request);
    assert_eq!(reply["denied"], cap, "{reply}");
    assert_eq!(reply["code"], "access_denied");
    if cap == "shell" {
        assert!(
            reply["error"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("shell access"),
            "{reply}"
        );
    }
}

fn assert_denied_sends(head: &mut Head, sid: &str, id: &str, cap: &str) {
    assert_denied(head, ordinary_request(sid), cap);
    assert_denied(head, queued_request(sid), cap);
    assert_denied(
        head,
        json!({"op":"held","session":sid,"id":id,"send":true}),
        cap,
    );
    let discard = json!({"op":"held","session":sid,"id":id,"send":false});
    assert_eq!(head.ask(discard.clone())["op"], "held");
    assert_eq!(head.ask(discard)["op"], "error");
}

#[test]
fn held_send_checks_the_destination_and_keeps_denied_messages() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let release = home.path().join("release");
    let elevated = "33333333-3333-4333-8333-333333333333";
    let saved = "44444444-4444-4444-8444-444444444444";
    let manual = "55555555-5555-4555-8555-555555555555";
    for id in [elevated, saved, manual] {
        let mut session = json!({
            "id":id, "cwd":home.path(), "mode":if id == elevated {"bypassPermissions"} else {"default"},
            "held":[{"id":"note","text":"synthetic answer"},{"id":"later","text":"second answer"}]
        });
        if id == saved {
            session["next_permission_mode"] = json!("bypassPermissions");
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
    for sid in [elevated, saved] {
        assert_denied_sends(&mut restricted, sid, "note", "shell");
    }
    for kind in ["initialize", "rewind_conversation"] {
        assert_denied(
            &mut restricted,
            json!({"op":"input","session":saved,
            "msg":{"type":"control_request","request_id":"r","request":{"subtype":kind}}}),
            "shell",
        );
    }
    assert_eq!(
        owner.listing(saved)["next_permission_mode"],
        "bypassPermissions"
    );
    owner.listing(manual);
    let sent = restricted.ask(json!({"op":"held","session":manual,"id":"note","send":true}));
    assert_eq!(sent["op"], "held", "{sent}");
    owner.until(|e| e["msg"]["type"] == "result");
    assert_eq!(
        restricted.ask(json!({"op":"held","session":manual,"id":"note"}))["op"],
        "error"
    );
    owner.choose(manual, "bypassPermissions");
    owner.until(|e| e["op"] == "accepted" && e["req"] == 43);
    assert_denied_sends(&mut restricted, manual, "later", "shell");
    fs::write(release, "").unwrap();
}

#[test]
fn permission_mode_exit_and_shell_gate_on_pending_input() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let release = home.path().join("release");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let mut restricted = Head::new(&socket, Some(caller));
    let sid = owner.start();
    owner.choose(&sid, "bypassPermissions");
    owner.until(|e| e["op"] == "accepted" && e["req"] == 43);
    let denied = restricted.ask(json!({"op":"input","session":sid,
        "msg":{"type":"user","message":{"role":"user","content":"check"}}}));
    fs::write(release, "").unwrap();
    assert_eq!(denied["denied"], "shell", "{denied}");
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
fn bot_sends_need_browser_write_even_with_shell() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let bot = "44444444-4444-4444-8444-444444444444";
    fs::write(
        home.path().join("state/access.json"),
        r#"{"rules":{"shell":{"who":"everybody"},"browser_write":{"who":"nobody"}}}"#,
    )
    .unwrap();
    fs::write(
        home.path().join(format!("state/sessions/{bot}.json")),
        json!({
            "id":bot,"bot":{"name":"Sample"},"held":[{"id":"note","text":"synthetic"}]
        })
        .to_string(),
    )
    .unwrap();
    let _daemon = serve(home, &socket);
    let mut head = Head::new(&socket, Some(caller));
    assert_denied_sends(&mut head, bot, "note", "browser_write");
}

#[test]
fn restricted_settings_and_autofix_do_not_change_a_manual_chat() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let _daemon = serve(home, &socket);
    let mut owner = Head::new(&socket, None);
    let sid = owner.start();
    let mut head = Head::new(&socket, Some(caller));
    let before = owner.listing(&sid);
    for kind in [
        "apply_flag_settings",
        "mcp_set_servers",
        "update_environment_variables",
        "future_control",
    ] {
        assert_denied(
            &mut head,
            json!({"op":"input","session":sid,
            "msg":{"type":"control_request","request_id":"settings","request":{"subtype":kind,"settings":{"effortLevel":"low"}}}}),
            "shell",
        );
    }
    assert_denied(
        &mut head,
        json!({"op":"autofix","session":sid,"on":true}),
        "shell",
    );
    assert_eq!(owner.listing(&sid)["effort"], before["effort"]);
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
    let sid = owner.start_in("bypassPermissions");
    let mut source = Head::new(&socket, Some(&sid));
    let raised = source.ask(json!({"op":"inbox_raise","session":sid,"body":"Select a color","buttons":[{"label":"Blue"}]}));
    let aid = raised["ask"].as_str().expect("ask");
    let mut head = Head::new(&socket, Some(caller));
    for action in [
        json!({"op":"inbox_route","ask":aid,"bot":bot,"note":"example"}),
        json!({"op":"inbox_press","ask":aid,"button":0}),
        json!({"op":"inbox_say","ask":aid,"text":"example"}),
    ] {
        let reply = head.ask(action);
        assert!(
            reply["error"]
                .as_str()
                .unwrap_or_default()
                .contains("Shell access"),
            "{reply}"
        );
    }
    for behavior in ["deny", "allow"] {
        assert_denied(
            &mut head,
            json!({"op":"input","session":sid,"msg":{"type":"control_response",
            "response":{"subtype":"success","request_id":"pending","response":{"behavior":behavior,"message":"example"}}}}),
            "shell",
        );
    }
    let reply = owner.ask(json!({"op":"inbox_press","ask":aid,"button":0}));
    assert_ne!(reply["op"], "error", "{reply}");
}

#[test]
fn queue_rechecks_the_original_member_after_restart() {
    queue_across_restart(false);
}

#[test]
fn queued_writer_loses_shell_before_restart() {
    queue_across_restart(true);
}

fn queue_across_restart(revoked: bool) {
    let (home, caller) = restricted_writer();
    if revoked {
        fs::write(
            home.path().join("state/access.json"),
            r#"{"rules":{"shell":{"who":"everybody"}}}"#,
        )
        .unwrap();
    }
    let socket = home.path().join("run/host.sock");
    let cli = home.path().join("claude");
    // Keep a Manual turn open so the restricted writer can enqueue.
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
    let mode = if revoked {
        "bypassPermissions"
    } else {
        "default"
    };
    let start = owner.ask(json!({"op":"start","mode":mode,"attach":true,"prompt":"hello"}));
    let sid = start["session"]["id"].as_str().unwrap();
    let mut writer = Head::new(&socket, Some(caller));
    let queued = writer.ask(queued_request(sid));
    assert_eq!(queued["queue"]["turns"][0]["id"], TURN, "{queued}");
    assert!(queued["queue"].get("queue_writers").is_none());
    // In one case the destination changes, in the other the member
    // loses shell access while the same mode remains in force.
    if !revoked {
        owner.choose(sid, "bypassPermissions");
        assert_eq!(owner.reply("bypassPermissions")["subtype"], "success");
    }
    let saved = fs::read(state.join(format!("{sid}.json"))).unwrap();
    let (next, _) = restricted_writer();
    let sock = next.path().join("run/host.sock");
    fs::write(
        next.path().join(format!("state/sessions/{sid}.json")),
        saved,
    )
    .unwrap();
    let _restarted = serve(next, &sock);
    let mut local = Head::new(&sock, None);
    let after = local.ask(json!({"op":"attach","session":sid,"live":true}));
    assert_eq!(after["session"]["mode"], "bypassPermissions", "{after}");
    assert_eq!(after["queue"]["turns"][0]["id"], TURN, "{after}");
    let reply = local.ask(json!({"op":"queue","session":sid,"upto":TURN}));
    assert!(
        reply["error"]
            .as_str()
            .unwrap_or_default()
            .contains("Shell access"),
        "{reply}"
    );
    let kept = local.ask(json!({"op":"attach","session":sid,"live":true}));
    assert_eq!(kept["queue"]["turns"][0]["id"], TURN, "{kept}");
}

#[test]
fn paused_held_and_ordinary_messages_keep_their_member() {
    let (home, caller) = restricted_writer();
    let socket = home.path().join("run/host.sock");
    let sid = "44444444-4444-4444-8444-444444444444";
    let path = home.path().join(format!("state/sessions/{sid}.json"));
    fs::write(
        &path,
        json!({"id":sid,"mode":"default","cwd":home.path(),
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
            "22222222-2222-4222-8222-222222222222"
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
        owner.ask(json!({"op":"start","mode":"bypassPermissions","attach":true,"prompt":"hello"}));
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
        let reply = writer.ask(action);
        assert!(
            reply["error"]
                .as_str()
                .unwrap_or_default()
                .contains("Shell access"),
            "{reply}"
        );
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
