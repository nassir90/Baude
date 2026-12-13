//! Voice mode for a head that can't run Codex itself (the phone): voice_call has this host's Codex (`codex app-server`,
//! its ChatGPT sign-in) do a realtime call's signalling for the head's WebRTC offer, as the desktop's voice does on its
//! own machine (baude-voice's realtime); the call's audio then flows between the head and the voice service directly,
//! none of it through here. Its events come back on the connection (voice_event); voice_speak gives it a chat's reply
//! to say, or stops it. The connection gone, Codex is stopped (kill_on_drop).

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use baude_wire::types as wire;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
    sync::mpsc,
};

use crate::server::{Sender, send_on};

/// What a call's asked for while it runs.
enum Ask {
    Say(String),
    Stop,
}

/// The calls running, by id: what to tell each, and the connection that started it (only it may speak or stop it).
static CALLS: LazyLock<Mutex<HashMap<String, (mpsc::UnboundedSender<Ask>, Sender)>>> = LazyLock::new(Default::default);

fn calls() -> std::sync::MutexGuard<'static, HashMap<String, (mpsc::UnboundedSender<Ask>, Sender)>> {
    CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A call's entry, taken out however its task ends (a panic too).
struct Listed(String);

impl Drop for Listed {
    fn drop(&mut self) {
        calls().remove(&self.0);
    }
}

/// How Codex is told, as the desktop's voice tells it (it answers every request it's sent).
const INSTRUCTIONS: &str = "You are the voice interface for Baude. Never run tools or start tasks. Baude handles the chat and all actions.";
const PROMPT: &str = "You are Baude's voice interface. The active chat receives the user's speech automatically and supplies answers. Listen silently until Baude supplies the reply. Never acknowledge or answer transcript fragments. Never execute tasks, never claim approval and never delegate. Speak the provided chat replies naturally.";

fn event(req: &Option<Option<baude_wire::Integer>>, kind: wire::VoiceEventKind, call: Option<&str>, text: Option<String>) -> wire::VoiceEvent {
    wire::VoiceEvent { op: wire::VoiceEventOp::Value, req: Some(req.clone().flatten()), kind, call: call.map(str::to_owned), text }
}

async fn write(pipe: &mut ChildStdin, msg: Value) -> std::io::Result<()> {
    pipe.write_all(format!("{msg}\n").as_bytes()).await
}

/// voice_call: the call run till it closes, the head stops it or the connection goes.
pub(crate) fn call(asked: &wire::VoiceCall, tx: &Sender) {
    let (asked, tx) = (asked.clone(), tx.clone());
    tokio::spawn(async move {
        let id = uuid::Uuid::new_v4().to_string();
        let (ask_tx, ask_rx) = mpsc::unbounded_channel();
        calls().insert(id.clone(), (ask_tx, tx.clone()));
        let listed = Listed(id.clone());
        let req = asked.req.clone();
        send_on(&tx, event(&req, wire::VoiceEventKind::Call, Some(&id), None));
        let why = run(&asked, &tx, ask_rx).await.err().unwrap_or_default();
        drop(listed);
        send_on(&tx, event(&req, wire::VoiceEventKind::Closed, Some(&id), Some(why)));
    });
}

/// voice_speak: a chat's reply for the call to say, or it stopped.
pub(crate) fn speak(asked: &wire::VoiceSpeak, from: &Sender) -> Result<wire::VoiceSpoken, String> {
    let calls = calls();
    // (another connection's call: as if there were none)
    let Some((to, _)) = calls.get(&asked.call).filter(|(_, owner)| owner.same_channel(from)) else {
        return Err("That voice call has ended".to_owned());
    };
    let ask = if asked.stop == Some(true) { Ask::Stop } else { Ask::Say(asked.text.clone().unwrap_or_default()) };
    to.send(ask).map_err(|_| "That voice call has ended".to_owned())?;
    Ok(wire::VoiceSpoken { op: wire::VoiceSpokenOp::Value, req: Some(asked.req.clone().flatten()) })
}

/// The call's signalling, Codex's app-server spoken to over its stdio: signed in with ChatGPT, an ephemeral read-only
/// thread, its realtime call started with the head's offer; the answer and the transcripts sent to the head as they
/// come, replies given it to say. Err: why it ended (Ok: the head stopped it).
async fn run(asked: &wire::VoiceCall, tx: &Sender, mut asks: mpsc::UnboundedReceiver<Ask>) -> Result<(), String> {
    let req = asked.req.clone();
    let say = |kind, text: String| send_on(tx, event(&req, kind, None, Some(text)));
    say(wire::VoiceEventKind::Status, "Connecting Codex…".to_owned());
    let mut child = codex_child()?;
    let mut input = child.stdin.take().ok_or("Codex has no input")?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("Codex has no output")?).lines();
    let io = |e: std::io::Error| format!("Codex: {e}");
    write(&mut input, json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"baude_voice","version":"0.1.0"},"capabilities":{"experimentalApi":true}}})).await.map_err(io)?;
    let (mut thread, mut id, mut ready) = (String::new(), 4u64, false);
    let mut partial = String::new();
    // (replies given it before the call's up: said once it is, as the desktop's voice keeps them)
    let mut pending: std::collections::VecDeque<String> = Default::default();
    let timeout = tokio::time::sleep(Duration::from_secs(30));
    tokio::pin!(timeout);
    loop {
        if ready && let Some(text) = pending.pop_front() {
            id += 1;
            write(&mut input, json!({"id":id,"method":"thread/realtime/appendSpeech","params":{"threadId":thread,"text":text}})).await.map_err(io)?;
            continue;
        }
        let line = tokio::select! {
            _ = &mut timeout, if !ready => return Err("Codex voice connection timed out".to_owned()),
            ask = asks.recv() => {
                match ask {
                    Some(Ask::Say(text)) if !text.trim().is_empty() => pending.push_back(text),
                    Some(Ask::Say(_)) => {}
                    Some(Ask::Stop) | None => {
                        if !thread.is_empty() {
                            let _ = write(&mut input, json!({"id":id + 1,"method":"thread/realtime/stop","params":{"threadId":thread}})).await;
                        }
                        return Ok(());
                    }
                }
                continue;
            }
            // (the head gone: the call with it)
            _ = tx.closed() => return Ok(()),
            line = lines.next_line() => line.map_err(io)?.ok_or("Codex voice disconnected")?,
        };
        let msg: Value = serde_json::from_str(&line).map_err(|e| format!("Codex: {e}"))?;
        if let Some(error) = msg["error"]["message"].as_str() {
            return Err(error.to_owned());
        }
        let p = &msg["params"];
        match msg["method"].as_str() {
            Some("thread/realtime/sdp") => {
                let sdp = p["sdp"].as_str().ok_or("Codex sent no SDP answer")?;
                say(wire::VoiceEventKind::Sdp, sdp.to_owned());
                ready = true;
                say(wire::VoiceEventKind::Status, "Listening".to_owned());
            }
            Some("thread/realtime/error") => return Err(p["message"].as_str().unwrap_or("Codex voice failed").to_owned()),
            Some("thread/realtime/closed") => return Err(format!("Codex ended the call: {}", p["reason"].as_str().unwrap_or_default())),
            Some("thread/realtime/transcript/delta") if p["role"] == "user" => {
                if let Some(delta) = p["delta"].as_str() {
                    if partial.is_empty() {
                        say(wire::VoiceEventKind::SpeechStarted, String::new());
                    }
                    partial.push_str(delta);
                    say(wire::VoiceEventKind::Partial, partial.clone());
                }
            }
            Some("thread/realtime/transcript/done") => {
                if let Some(text) = p["text"].as_str() {
                    if p["role"] == "user" {
                        partial.clear();
                        say(wire::VoiceEventKind::Said, text.trim().to_owned());
                    } else {
                        say(wire::VoiceEventKind::Caption, text.to_owned());
                    }
                }
            }
            // (Codex asking for something it may not do here: refused, as the desktop's voice refuses it)
            Some(_) if msg.get("id").is_some() => {
                let error = json!({"code":-32601,"message":"Use the Baude chat for actions"});
                write(&mut input, json!({"id":msg["id"],"error":error})).await.map_err(io)?;
            }
            Some(_) => {}
            None => match msg["id"].as_u64() {
                Some(1) => {
                    write(&mut input, json!({"method":"initialized"})).await.map_err(io)?;
                    write(&mut input, json!({"id":2,"method":"account/read","params":{}})).await.map_err(io)?;
                }
                Some(2) => {
                    if msg["result"]["account"]["type"] != "chatgpt" {
                        return Err("Sign into Codex using ChatGPT on this host first".to_owned());
                    }
                    write(&mut input, json!({"id":3,"method":"thread/start","params":{"ephemeral":true,"sandbox":"read-only","approvalPolicy":"never","developerInstructions":INSTRUCTIONS}})).await.map_err(io)?;
                }
                Some(3) => {
                    thread = msg["result"]["thread"]["id"].as_str().ok_or("Codex started no thread")?.to_owned();
                    write(&mut input, json!({"id":4,"method":"thread/realtime/start","params":{"threadId":thread,"version":"v3","outputModality":"audio","includeStartupContext":false,"clientManagedHandoffs":true,"prompt":PROMPT,"transport":{"type":"webrtc","sdp":asked.sdp}}})).await.map_err(io)?;
                }
                _ => {}
            },
        }
    }
}

fn codex_child() -> Result<tokio::process::Child, String> {
    let exe = crate::codex::exe().ok_or("Codex isn't installed on this host")?;
    Command::new(exe)
        .arg("app-server")
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Couldn't start Codex: {e}"))
}

/// A settings request uses a short-lived app-server, independent of any active call.
pub(crate) async fn settings(
    req: crate::server::Req,
    voice: Option<String>,
) -> Result<wire::VoiceChoices, String> {
    tokio::time::timeout(Duration::from_secs(12), async {
        let mut child = codex_child()?;
        let mut input = child.stdin.take().ok_or("Codex has no input")?;
        let mut lines = BufReader::new(child.stdout.take().ok_or("Codex has no output")?).lines();
        let io = |e: std::io::Error| format!("Codex: {e}");
        write(&mut input, json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"baude_voice","version":"0.1.0"},"capabilities":{"experimentalApi":true}}})).await.map_err(io)?;
        let mut expected = 1;
        loop {
            let line = lines.next_line().await.map_err(io)?.ok_or("Codex disconnected")?;
            let msg: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
            if msg["id"].as_u64() != Some(expected) || msg.get("method").is_some() { continue; }
            if let Some(error) = msg["error"]["message"].as_str() { return Err(error.to_owned()); }
            match expected {
                1 => write(&mut input, json!({"method":"initialized"})).await.map_err(io)?,
                2 | 4 => {
                    let result = &msg["result"];
                    let selected = result["selected"].as_str().ok_or("No selected Codex voice")?.to_owned();
                    let (voices, names): (Vec<_>, Vec<_>) = result["voices"].as_array().ok_or("No Codex voices")?.iter()
                        .filter_map(|v| Some((v["voice"].as_str()?.to_owned(), v["name"].as_str()?.to_owned()))).unzip();
                    if expected == 2 && let Some(pick) = &voice && pick != &selected {
                        if !voices.contains(pick) { return Err("Unknown Codex voice".into()); }
                        expected = 3;
                        write(&mut input, json!({"id":3,"method":"account/voiceSettings/write","params":{"voice":pick}})).await.map_err(io)?;
                        continue;
                    }
                    return Ok(wire::VoiceChoices { op: wire::VoiceChoicesOp::Value, req, selected, voices, names });
                }
                _ => {}
            }
            expected += 1;
            write(&mut input, json!({"id":expected,"method":"account/voiceSettings/read","params":{}})).await.map_err(io)?;
        }
    }).await.map_err(|_| "Codex voice settings timed out".to_string())?
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    #[ignore = "reads the signed-in Codex voice list on this host"]
    async fn phone_reads_account_voices() {
        let reply = super::settings(None, None).await.unwrap();
        assert_eq!(reply.names.len(), reply.voices.len());
        assert!(reply.voices.contains(&reply.selected));
    }
}
