//! Subscription calls stay on the selected provider. Forwarded desktops
//! exchange Opus over the authenticated mesh. Phones can supply their own
//! WebRTC offer and keep a direct media path instead.

use base64::{Engine as _, engine::general_purpose::STANDARD};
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
struct Call {
    control: mpsc::UnboundedSender<Ask>,
    owner: Sender,
    audio: Option<mpsc::Sender<Vec<u8>>>,
}

static CALLS: LazyLock<Mutex<HashMap<String, Call>>> = LazyLock::new(Default::default);

fn calls() -> std::sync::MutexGuard<'static, HashMap<String, Call>> {
    CALLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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

fn event(
    req: &Option<Option<baude_wire::Integer>>,
    kind: wire::VoiceEventKind,
    call: Option<&str>,
    text: Option<String>,
) -> wire::VoiceEvent {
    wire::VoiceEvent {
        op: wire::VoiceEventOp::Value,
        req: Some(req.clone().flatten()),
        kind,
        call: call.map(str::to_owned),
        text,
    }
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
        let (mic, frames) = mpsc::channel(16);
        let forward = asked.forward == Some(true);
        calls().insert(
            id.clone(),
            Call {
                control: ask_tx,
                owner: tx.clone(),
                audio: forward.then_some(mic),
            },
        );
        let listed = Listed(id.clone());
        let req = asked.req.clone();
        send_on(
            &tx,
            event(&req, wire::VoiceEventKind::Call, Some(&id), None),
        );
        let result = if forward {
            relay(&asked, &tx, ask_rx, frames).await
        } else {
            run(&asked, &tx, ask_rx).await
        };
        let why = result.err().unwrap_or_default();
        drop(listed);
        send_on(
            &tx,
            event(&req, wire::VoiceEventKind::Closed, Some(&id), Some(why)),
        );
    });
}

/// voice_speak: a chat's reply for the call to say, or it stopped.
pub(crate) fn speak(asked: &wire::VoiceSpeak, from: &Sender) -> Result<wire::VoiceSpoken, String> {
    let calls = calls();
    // (another connection's call: as if there were none)
    let Some(call) = calls
        .get(&asked.call)
        .filter(|c| c.owner.same_channel(from))
    else {
        return Err("That voice call has ended".to_owned());
    };
    let ask = if asked.stop == Some(true) {
        Ask::Stop
    } else {
        Ask::Say(asked.text.clone().unwrap_or_default())
    };
    if let Some(data) = &asked.opus {
        let mic = call.audio.as_ref().ok_or("Not a forwarded call")?;
        if data.is_empty() || data.len() > 1700 {
            return Err("Invalid voice packet".into());
        }
        let packet = STANDARD.decode(data).map_err(|_| "Invalid Opus packet")?;
        // Never block the daemon or accumulate delayed speech.
        let _ = mic.try_send(packet);
    } else {
        call.control
            .send(ask)
            .map_err(|_| "That voice call has ended".to_owned())?;
    }
    Ok(wire::VoiceSpoken {
        op: wire::VoiceSpokenOp::Value,
        req: Some(asked.req.clone().flatten()),
    })
}

fn context(values: &[String]) -> Result<Vec<(&'static str, String)>, String> {
    if values.len() > 64
        || values.len() % 2 != 0
        || values.iter().map(String::len).sum::<usize>() > 8000
    {
        return Err("Invalid voice history".into());
    }
    values
        .chunks_exact(2)
        .map(|pair| {
            let role = match pair[0].as_str() {
                "user" => "user",
                "assistant" => "assistant",
                _ => return Err("Invalid voice role".into()),
            };
            Ok((role, pair[1].clone()))
        })
        .collect()
}

async fn relay(
    asked: &wire::VoiceCall,
    tx: &Sender,
    mut control: mpsc::UnboundedReceiver<Ask>,
    frames: mpsc::Receiver<Vec<u8>>,
) -> Result<(), String> {
    use baude_voice::{Connection, Event};
    use wire::VoiceEventKind as K;
    if !asked.sdp.is_empty() {
        return Err("Forwarded calls cannot supply a WebRTC offer".into());
    }
    let history = context(asked.history.as_deref().unwrap_or_default())?;
    let exe = crate::codex::exe().ok_or("Install Codex on the voice provider")?;
    let (audio, mut packets) = mpsc::channel(16);
    let (send, mut events) = mpsc::unbounded_channel();
    let (speak, commands) = mpsc::unbounded_channel();
    let task = baude_voice::forward(&exe, frames, audio, commands, send, history);
    tokio::pin!(task);
    loop {
        let (kind, text) = tokio::select! {
            result = &mut task => return result.map_err(|e|format!("{e:#}")),
            _ = tx.closed() => break,
            ask = control.recv() => match ask {
                Some(Ask::Say(text)) => { let _ = speak.send((0,text)); continue; }
                _ => break,
            },
            Some(packet) = packets.recv() => (K::Opus,STANDARD.encode(packet)),
            Some(e) = events.recv() => match e {
                Event::Status(s) if s == Connection::Connected.code() => (K::Connected,s),
                Event::Status(s) => (K::Status,s),
                Event::SpeechStarted => (K::SpeechStarted,String::new()),
                Event::Partial(s) => (K::Partial,s),
                Event::Transcript(s) => (K::Transcript,s),
                Event::Caption(s) => (K::Caption,s),
                Event::Said(s) => (K::Said,s),
                Event::Failed(s) => return Err(s),
            }
        };
        if !send_on(tx, event(&asked.req, kind, None, Some(text))) {
            break;
        }
    }
    // Let the peer shut down and reap its app-server even on a mesh disconnect.
    drop(events);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), task).await;
    Ok(())
}

/// The call's signalling, Codex's app-server spoken to over its stdio: signed in with ChatGPT, an ephemeral read-only
/// thread, its realtime call started with the head's offer; the answer and the transcripts sent to the head as they
/// come, replies given it to say. Err: why it ended (Ok: the head stopped it).
async fn run(
    asked: &wire::VoiceCall,
    tx: &Sender,
    mut asks: mpsc::UnboundedReceiver<Ask>,
) -> Result<(), String> {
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
            Some("thread/realtime/error") => {
                return Err(p["message"]
                    .as_str()
                    .unwrap_or("Codex voice failed")
                    .to_owned());
            }
            Some("thread/realtime/closed") => {
                return Err(format!(
                    "Codex ended the call: {}",
                    p["reason"].as_str().unwrap_or_default()
                ));
            }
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
                write(&mut input, json!({"id":msg["id"],"error":error}))
                    .await
                    .map_err(io)?;
            }
            Some(_) => {}
            None => match msg["id"].as_u64() {
                Some(1) => {
                    write(&mut input, json!({"method":"initialized"}))
                        .await
                        .map_err(io)?;
                    write(
                        &mut input,
                        json!({"id":2,"method":"account/read","params":{}}),
                    )
                    .await
                    .map_err(io)?;
                }
                Some(2) => {
                    if msg["result"]["account"]["type"] != "chatgpt" {
                        return Err("Sign into Codex using ChatGPT on this host first".to_owned());
                    }
                    write(&mut input, json!({"id":3,"method":"thread/start","params":{"ephemeral":true,"sandbox":"read-only","approvalPolicy":"never","developerInstructions":INSTRUCTIONS}})).await.map_err(io)?;
                }
                Some(3) => {
                    thread = msg["result"]["thread"]["id"]
                        .as_str()
                        .ok_or("Codex started no thread")?
                        .to_owned();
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
    #[test]
    fn only_originating_connection_can_speak_or_stop() {
        use super::*;
        let id = uuid::Uuid::new_v4().to_string();
        let (owner, _rx) = mpsc::unbounded_channel();
        let (stranger, _other) = mpsc::unbounded_channel();
        let (control, mut commands) = mpsc::unbounded_channel();
        let (audio, mut frames) = mpsc::channel(1);
        calls().insert(
            id.clone(),
            Call {
                owner: owner.clone(),
                control,
                audio: Some(audio),
            },
        );
        let _listed = Listed(id.clone());
        let mut req = wire::VoiceSpeak {
            call: id,
            opus: Some(STANDARD.encode([1, 2, 3])),
            ..Default::default()
        };
        assert!(speak(&req, &stranger).is_err());
        assert!(frames.try_recv().is_err());
        speak(&req, &owner).unwrap();
        assert_eq!(frames.try_recv().unwrap(), [1, 2, 3]);
        req.opus = Some("!".into());
        assert!(speak(&req, &owner).is_err());
        req.opus = None;
        req.stop = Some(true);
        assert!(speak(&req, &stranger).is_err());
        assert!(commands.try_recv().is_err());
        speak(&req, &owner).unwrap();
        assert!(matches!(commands.try_recv(), Ok(Ask::Stop)));
    }

    #[test]
    fn bounded_voice_context() {
        let parse = |values: &[&str]| {
            super::context(&values.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(
            parse(&["user", "a", "assistant", "b"]).unwrap(),
            [("user", "a".into()), ("assistant", "b".into())]
        );
        assert!(parse(&["system", "a"]).is_err());
        assert!(parse(&["user"]).is_err());
        assert!(parse(&["user", &"x".repeat(8001)]).is_err());
    }

    #[tokio::test]
    #[ignore = "reads the signed-in Codex voice list on this host"]
    async fn phone_reads_account_voices() {
        let reply = super::settings(None, None).await.unwrap();
        assert_eq!(reply.names.len(), reply.voices.len());
        assert!(reply.voices.contains(&reply.selected));
    }
}
