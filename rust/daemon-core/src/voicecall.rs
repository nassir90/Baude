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
use serde::Serialize;
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
    sync::mpsc,
};

use crate::agentmsg::out::RpcId;
use crate::given;
use crate::server::{Sender, send_on};

/// A line of Codex's app-server (JSON-RPC): a call's answer (id, result or error), or its own request or notice
/// (method, params). What of it the host reads, read once.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Rpc {
    /// Its number (Some(None): given as null, or as neither a number nor text), said back as it came when it's a request of Codex's.
    #[serde(deserialize_with = "id_given")]
    id: Option<Option<RpcId>>,
    #[serde(deserialize_with = "given::string")]
    method: Option<String>,
    /// Whether it has a method at all (a string or not): a request or notice, not an answer.
    #[serde(skip)]
    has_method: bool,
    #[serde(deserialize_with = "given::object")]
    params: RpcParams,
    #[serde(deserialize_with = "given::object")]
    result: RpcResult,
    #[serde(deserialize_with = "given::object")]
    error: RpcError,
}

fn id_given<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<RpcId>>, D::Error> {
    given::lenient(d).map(Some)
}

impl Rpc {
    /// A line read as one (not an object: says nothing).
    fn of(line: &str) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_str(line)?;
        if !value.is_object() {
            return Ok(Self::default());
        }
        let mut rpc: Self = given::read_as(&value).unwrap_or_default();
        rpc.has_method = value.get("method").is_some();
        Ok(rpc)
    }

    /// Its number, if it's a whole one.
    fn number(&self) -> Option<u64> {
        match self.id {
            Some(Some(RpcId::Num(n))) => n.try_into().ok(),
            _ => None,
        }
    }
}

/// A notice's params (the realtime thread's: its SDP answer, what was said, why it closed).
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct RpcParams {
    #[serde(deserialize_with = "given::string")]
    sdp: Option<String>,
    #[serde(deserialize_with = "given::string")]
    message: Option<String>,
    #[serde(deserialize_with = "given::string")]
    reason: Option<String>,
    #[serde(deserialize_with = "given::string")]
    role: Option<String>,
    #[serde(deserialize_with = "given::string")]
    delta: Option<String>,
    #[serde(deserialize_with = "given::string")]
    text: Option<String>,
}

/// An answer's result: account/read's account, thread/start's thread, the voice settings' choices.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct RpcResult {
    #[serde(deserialize_with = "given::object")]
    account: Kind,
    #[serde(deserialize_with = "given::object")]
    thread: Named,
    #[serde(deserialize_with = "given::string")]
    selected: Option<String>,
    /// (None: not a list)
    #[serde(deserialize_with = "given::lenient")]
    voices: Option<Vec<given::Lenient<given::Object<Voice>>>>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Kind {
    #[serde(rename = "type", deserialize_with = "given::string")]
    kind: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Named {
    #[serde(deserialize_with = "given::string")]
    id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Voice {
    #[serde(deserialize_with = "given::string")]
    voice: Option<String>,
    #[serde(deserialize_with = "given::string")]
    name: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct RpcError {
    #[serde(deserialize_with = "given::string")]
    message: Option<String>,
}

/// A line for Codex's app-server: a call (id) or a notice.
#[derive(Serialize)]
struct Line<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    #[serde(flatten)]
    asked: Asked<'a>,
}

impl<'a> Line<'a> {
    fn call(id: u64, asked: Asked<'a>) -> Self {
        Self { id: Some(id), asked }
    }
}

/// What Codex's app-server is asked, by its method.
#[derive(Serialize)]
#[serde(tag = "method", content = "params", rename_all_fields = "camelCase")]
enum Asked<'a> {
    #[serde(rename = "initialize")]
    Initialize { client_info: ClientInfo, capabilities: Capabilities },
    #[serde(rename = "initialized")]
    Initialized,
    #[serde(rename = "account/read")]
    Account {},
    #[serde(rename = "account/voiceSettings/read")]
    VoiceSettings {},
    #[serde(rename = "account/voiceSettings/write")]
    PickVoice { voice: &'a str },
    #[serde(rename = "thread/start")]
    StartThread {
        ephemeral: bool,
        sandbox: &'static str,
        approval_policy: &'static str,
        developer_instructions: &'static str,
    },
    #[serde(rename = "thread/realtime/start")]
    StartVoice {
        thread_id: &'a str,
        version: &'static str,
        output_modality: &'static str,
        include_startup_context: bool,
        client_managed_handoffs: bool,
        prompt: &'static str,
        transport: Transport<'a>,
    },
    #[serde(rename = "thread/realtime/appendSpeech")]
    Speak { thread_id: &'a str, text: &'a str },
    #[serde(rename = "thread/realtime/stop")]
    StopVoice { thread_id: &'a str },
}

#[derive(Serialize)]
struct ClientInfo {
    name: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    experimental_api: bool,
}

#[derive(Serialize)]
struct Transport<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    sdp: &'a str,
}

const INITIALIZE: Asked = Asked::Initialize {
    client_info: ClientInfo { name: "baude_voice", version: "0.1.0" },
    capabilities: Capabilities { experimental_api: true },
};

/// A request of Codex's own, refused.
#[derive(Serialize)]
struct Refused {
    id: Option<RpcId>,
    error: Refusal,
}

#[derive(Serialize)]
struct Refusal {
    code: i64,
    message: &'static str,
}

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

async fn write(pipe: &mut ChildStdin, line: impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(&line)?;
    line.push(b'\n');
    pipe.write_all(&line).await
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
                // (dictation's only)
                Event::Cut => continue,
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
    write(&mut input, Line::call(1, INITIALIZE)).await.map_err(io)?;
    let (mut thread, mut id, mut ready) = (String::new(), 4u64, false);
    let mut partial = String::new();
    // (replies given it before the call's up: said once it is, as the desktop's voice keeps them)
    let mut pending: std::collections::VecDeque<String> = Default::default();
    let timeout = tokio::time::sleep(Duration::from_secs(30));
    tokio::pin!(timeout);
    loop {
        if ready && let Some(text) = pending.pop_front() {
            id += 1;
            write(&mut input, Line::call(id, Asked::Speak { thread_id: &thread, text: &text })).await.map_err(io)?;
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
                            let _ = write(&mut input, Line::call(id + 1, Asked::StopVoice { thread_id: &thread })).await;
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
        let msg = Rpc::of(&line).map_err(|e| format!("Codex: {e}"))?;
        if let Some(error) = msg.error.message {
            return Err(error);
        }
        let p = &msg.params;
        match msg.method.as_deref() {
            Some("thread/realtime/sdp") => {
                let sdp = p.sdp.clone().ok_or("Codex sent no SDP answer")?;
                say(wire::VoiceEventKind::Sdp, sdp);
                ready = true;
                say(wire::VoiceEventKind::Status, "Listening".to_owned());
            }
            Some("thread/realtime/error") => {
                return Err(p.message.clone().unwrap_or_else(|| "Codex voice failed".to_owned()));
            }
            Some("thread/realtime/closed") => {
                return Err(format!(
                    "Codex ended the call: {}",
                    p.reason.as_deref().unwrap_or_default()
                ));
            }
            Some("thread/realtime/transcript/delta") if p.role.as_deref() == Some("user") => {
                if let Some(delta) = p.delta.as_deref() {
                    if partial.is_empty() {
                        say(wire::VoiceEventKind::SpeechStarted, String::new());
                    }
                    partial.push_str(delta);
                    say(wire::VoiceEventKind::Partial, partial.clone());
                }
            }
            Some("thread/realtime/transcript/done") => {
                if let Some(text) = p.text.as_deref() {
                    if p.role.as_deref() == Some("user") {
                        partial.clear();
                        say(wire::VoiceEventKind::Said, text.trim().to_owned());
                    } else {
                        say(wire::VoiceEventKind::Caption, text.to_owned());
                    }
                }
            }
            // (Codex asking for something it may not do here: refused, as the desktop's voice refuses it)
            Some(_) if msg.id.is_some() => {
                let error = Refusal { code: -32601, message: "Use the Baude chat for actions" };
                write(&mut input, Refused { id: msg.id.clone().flatten(), error })
                    .await
                    .map_err(io)?;
            }
            Some(_) => {}
            None => match msg.number() {
                Some(1) => {
                    write(&mut input, Line { id: None, asked: Asked::Initialized }).await.map_err(io)?;
                    write(&mut input, Line::call(2, Asked::Account {})).await.map_err(io)?;
                }
                Some(2) => {
                    if msg.result.account.kind.as_deref() != Some("chatgpt") {
                        return Err("Sign into Codex using ChatGPT on this host first".to_owned());
                    }
                    let start = Asked::StartThread {
                        ephemeral: true,
                        sandbox: "read-only",
                        approval_policy: "never",
                        developer_instructions: INSTRUCTIONS,
                    };
                    write(&mut input, Line::call(3, start)).await.map_err(io)?;
                }
                Some(3) => {
                    thread = msg.result.thread.id.clone().ok_or("Codex started no thread")?;
                    let start = Asked::StartVoice {
                        thread_id: &thread,
                        version: "v3",
                        output_modality: "audio",
                        include_startup_context: false,
                        client_managed_handoffs: true,
                        prompt: PROMPT,
                        transport: Transport { kind: "webrtc", sdp: &asked.sdp },
                    };
                    write(&mut input, Line::call(4, start)).await.map_err(io)?;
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
        write(&mut input, Line::call(1, INITIALIZE)).await.map_err(io)?;
        let mut expected = 1;
        loop {
            let line = lines.next_line().await.map_err(io)?.ok_or("Codex disconnected")?;
            let msg = Rpc::of(&line).map_err(|e| e.to_string())?;
            if msg.number() != Some(expected) || msg.has_method { continue; }
            if let Some(error) = msg.error.message { return Err(error); }
            match expected {
                1 => write(&mut input, Line { id: None, asked: Asked::Initialized }).await.map_err(io)?,
                2 | 4 => {
                    let result = msg.result;
                    let selected = result.selected.ok_or("No selected Codex voice")?;
                    let (voices, names): (Vec<_>, Vec<_>) = result.voices.ok_or("No Codex voices")?.into_iter()
                        .filter_map(|given::Lenient(given::Object(v))| Some((v.voice?, v.name?))).unzip();
                    if expected == 2 && let Some(pick) = &voice && pick != &selected {
                        if !voices.contains(pick) { return Err("Unknown Codex voice".into()); }
                        expected = 3;
                        write(&mut input, Line::call(3, Asked::PickVoice { voice: pick })).await.map_err(io)?;
                        continue;
                    }
                    return Ok(wire::VoiceChoices { op: wire::VoiceChoicesOp::Value, req, selected, voices, names });
                }
                _ => {}
            }
            expected += 1;
            write(&mut input, Line::call(expected, Asked::VoiceSettings {})).await.map_err(io)?;
        }
    }).await.map_err(|_| "Codex voice settings timed out".to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_originating_connection_can_speak_or_stop() {
        use super::*;
        let id = uuid::Uuid::new_v4().to_string();
        let (owner, _rx) = crate::outbox::channel();
        let (stranger, _other) = crate::outbox::channel();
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

#[cfg(test)]
mod rpc_tests {
    use super::*;

    #[test]
    fn codex_is_asked_in_its_own_words() {
        let line = |line: Line| serde_json::to_string(&line).unwrap();
        assert_eq!(
            line(Line::call(1, INITIALIZE)),
            r#"{"id":1,"method":"initialize","params":{"clientInfo":{"name":"baude_voice","version":"0.1.0"},"capabilities":{"experimentalApi":true}}}"#
        );
        assert_eq!(line(Line { id: None, asked: Asked::Initialized }), r#"{"method":"initialized"}"#);
        assert_eq!(line(Line::call(2, Asked::Account {})), r#"{"id":2,"method":"account/read","params":{}}"#);
        assert_eq!(
            line(Line::call(5, Asked::Speak { thread_id: "t1", text: "hi" })),
            r#"{"id":5,"method":"thread/realtime/appendSpeech","params":{"threadId":"t1","text":"hi"}}"#
        );
        let start = Asked::StartThread { ephemeral: true, sandbox: "read-only", approval_policy: "never", developer_instructions: "x" };
        assert_eq!(
            line(Line::call(3, start)),
            r#"{"id":3,"method":"thread/start","params":{"ephemeral":true,"sandbox":"read-only","approvalPolicy":"never","developerInstructions":"x"}}"#
        );
        let start = Asked::StartVoice {
            thread_id: "t1",
            version: "v3",
            output_modality: "audio",
            include_startup_context: false,
            client_managed_handoffs: true,
            prompt: "p",
            transport: Transport { kind: "webrtc", sdp: "v=0" },
        };
        assert_eq!(
            line(Line::call(4, start)),
            r#"{"id":4,"method":"thread/realtime/start","params":{"threadId":"t1","version":"v3","outputModality":"audio","includeStartupContext":false,"clientManagedHandoffs":true,"prompt":"p","transport":{"type":"webrtc","sdp":"v=0"}}}"#
        );
        let refused = Refused { id: None, error: Refusal { code: -32601, message: "no" } };
        assert_eq!(serde_json::to_string(&refused).unwrap(), r#"{"id":null,"error":{"code":-32601,"message":"no"}}"#);
    }

    #[test]
    fn codex_app_server_lines_read_as_the_call_reads_them() {
        let sdp = Rpc::of(r#"{"method":"thread/realtime/sdp","params":{"sdp":"v=0"}}"#).unwrap();
        assert_eq!((sdp.method.as_deref(), sdp.params.sdp.as_deref(), sdp.id), (Some("thread/realtime/sdp"), Some("v=0"), None));
        // (a request of Codex's: its id said back as it came, null too)
        let asked = Rpc::of(r#"{"id":"x7","method":"tool/call","params":{}}"#).unwrap();
        assert_eq!(asked.id, Some(Some(RpcId::Text("x7".into()))));
        assert_eq!(Rpc::of(r#"{"id":null,"method":"m"}"#).unwrap().id, Some(None));
        let odd = Rpc::of(r#"{"id":1.5,"method":"m"}"#).unwrap();
        assert_eq!((odd.id, odd.method.as_deref()), (Some(Some(RpcId::Odd(serde_json::Number::from_f64(1.5).unwrap()))), Some("m")));
        assert_eq!(Rpc::of(r#"{"id":true,"method":"m"}"#).unwrap().id, Some(None));
        let account = Rpc::of(r#"{"id":2,"result":{"account":{"type":"chatgpt"}}}"#).unwrap();
        assert_eq!((account.number(), account.result.account.kind.as_deref()), (Some(2), Some("chatgpt")));
        let thread = Rpc::of(r#"{"id":3,"result":{"thread":{"id":"t1"}}}"#).unwrap();
        assert_eq!(thread.result.thread.id.as_deref(), Some("t1"));
        let failed = Rpc::of(r#"{"id":3,"error":{"message":"no"}}"#).unwrap();
        assert_eq!(failed.error.message.as_deref(), Some("no"));
        // (voices: a list, its items read where they're voices; not a list: none)
        let voices = Rpc::of(r#"{"id":2,"result":{"selected":"a","voices":[{"voice":"a","name":"A"},"junk",{"voice":"b"}]}}"#).unwrap();
        assert_eq!(voices.result.voices.as_ref().map(Vec::len), Some(3));
        assert!(Rpc::of(r#"{"id":2,"result":{"voices":"no"}}"#).unwrap().result.voices.is_none());
        // (a line that isn't an object says nothing)
        assert!(Rpc::of(r#"[1,"thread/realtime/sdp"]"#).unwrap().method.is_none());
        assert!(Rpc::of("not json").is_err());
        // (a method that isn't a string is still one: not an answer)
        assert!(Rpc::of(r#"{"id":1,"method":null,"result":{}}"#).unwrap().has_method);
        assert!(!Rpc::of(r#"{"id":1,"result":{}}"#).unwrap().has_method);
    }
}
