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
    let mut held = |session: &str, id: &str, send: bool| {
        restricted.ask(json!({"op":"held","session":session,"id":id,"send":send}))
    };
    for sid in [elevated, saved] {
        let denied = held(sid, "note", true);
        assert_eq!(denied["denied"], "shell", "{denied}");
        // Only the explicit discard may consume the held message.
        assert_eq!(held(sid, "note", false)["op"], "held");
        assert_eq!(held(sid, "note", false)["op"], "error");
    }
    owner.listing(manual);
    let sent = held(manual, "note", true);
    assert_eq!(sent["op"], "held", "{sent}");
    owner.until(|e| e["msg"]["type"] == "result");
    assert_eq!(held(manual, "note", false)["op"], "error");
    owner.choose(manual, "bypassPermissions");
    owner.until(|e| e["op"] == "accepted" && e["req"] == 43);
    let denied = held(manual, "later", true);
    fs::write(release, "").unwrap();
    assert_eq!(denied["denied"], "shell", "{denied}");
    assert_eq!(held(manual, "later", false)["op"], "held");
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
