//! Provider selection and subscription audio over the owning mesh connection.
use client_core::copy::say;
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::types::{
    VoiceCall, VoiceChoices, VoiceEvent, VoiceEventKind as Kind, VoiceSettings, VoiceSpeak,
};
use client_core::{connection::Client, network::Network};
use std::{io, path::PathBuf, time::Duration};

#[derive(Clone, Default)]
pub struct Provider {
    selected: String,
    host: Option<String>,
}

impl Provider {
    pub fn load(path: io::Result<PathBuf>, host: Option<String>) -> Self {
        let selected = path
            .and_then(|p| {
                let file = p.with_extension("provider");
                if file.exists() {
                    return std::fs::read_to_string(file);
                }
                let default = client_core::voice_route::preference(None, false, false)?;
                std::fs::read_to_string(default.with_extension("provider"))
            })
            .unwrap_or_default();
        Self { selected, host }
    }
    pub fn select(&mut self, path: io::Result<PathBuf>, key: String) -> io::Result<()> {
        let file = path?.with_extension("provider");
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(file, &key)?;
        self.selected = key;
        Ok(())
    }
    pub fn rows(&self, network: &Network) -> Vec<picker::Row> {
        let mut choices = network.read(|app| {
            let mut list = vec![(say("emission.this_device", &[]), ".".to_owned())];
            for (key, r) in &app.hosts.remotes {
                if r.mine() || r.phone() || r.deactivated || (!r.alive() && *key != self.selected) {
                    continue;
                }
                let mut label = r.label().unwrap_or(key).to_owned();
                if !r.alive() {
                    label = say("speech.host_offline", &[("host", label.into())]);
                }
                list.push((label, key.clone()));
            }
            list
        });
        choices[1..].sort();
        if !self.selected.is_empty() && !choices.iter().any(|(_, key)| key == &self.selected) {
            choices.push((say("speech.host_unavailable", &[]), self.selected.clone()));
        }
        let label = self.host.as_ref().and_then(|h| {
            network.read(|a| {
                a.hosts
                    .remotes
                    .get(h)
                    .and_then(|r| r.label().map(str::to_owned))
            })
        });
        choices.insert(
            0,
            (
                label.map_or_else(|| say("speech.chat_host_unnamed", &[]), |name| say("speech.chat_host", &[("host", name.into())])),
                String::new(),
            ),
        );
        choices
            .into_iter()
            .map(|(label, key)| picker::Row {
                group: say("meta_settings.provider", &[]),
                label,
                checked: key == self.selected,
                icon: "baude-model-openai-symbolic",
                choice: Some(picker::Choice::Provider(key)),
            })
            .collect()
    }
    pub fn resolve(&self, network: &Network) -> Result<Option<Client>> {
        let key = match self.selected.as_str() {
            "." => return Ok(None),
            "" => match self.host.as_deref() {
                Some(key) => key,
                None => return Ok(None),
            },
            key => key,
        };
        network.read(|app| {
            let remote = app
                .hosts
                .remotes
                .get(key)
                .with_context(|| say("speech.provider_unavailable", &[]))?;
            if remote.mine() {
                return Ok(None);
            }
            if remote.deactivated || remote.phone() {
                bail!(say("speech.provider_off", &[]));
            }
            Ok(Some(remote.client.clone().with_context(|| say("speech.provider_offline", &[]))?))
        })
    }
    pub async fn voices(self, network: Network, pick: Option<String>) -> Result<picker::Account> {
        let Some(client) = self.resolve(&network)? else {
            return account_voices(pick).await;
        };
        let list: VoiceChoices = client
            .call(&VoiceSettings {
                voice: pick,
                ..Default::default()
            })
            .await?;
        Ok(picker::Account::Ready {
            selected: list.selected,
            voices: list.voices.into_iter().zip(list.names).collect(),
        })
    }
}

pub(super) async fn run(
    client: Client,
    mut mic: Frames,
    play: Playback,
    mut commands: Commands,
    events: Events,
    history: Vec<(&'static str, String)>,
) -> Result<()> {
    let mut enc = opus::Encoder::new(48000, opus::Channels::Mono, opus::Application::Voip)?;
    let mut dec = opus::Decoder::new(48000, opus::Channels::Mono)?;
    let mut packet = [0u8; 1275];
    let mut samples = [0f32; 5760];
    let mut onset = realtime::LocalOnset::default();
    let vad = if local::root().join("silero_vad.onnx").is_file() {
        local::vad(true).ok()
    } else {
        None
    };
    let history = history
        .into_iter()
        .flat_map(|(role, text)| [role.to_string(), text])
        .collect();
    let mut stream = client
        .stream(&VoiceCall {
            forward: Some(true),
            history: Some(history),
            sdp: String::new(),
            ..Default::default()
        })
        .await?;
    let first = tokio::time::timeout(Duration::from_secs(10), stream.recv())
        .await??
        .decode::<VoiceEvent>()?;
    let call = first
        .call
        .with_context(|| say("speech.provider_old", &[]))?;
    let msg = || VoiceSpeak {
        call: call.clone(),
        ..Default::default()
    };
    let result: Result<()> = async {
        let mut ready = false;
        let mut connected = false;
        let timeout = tokio::time::sleep(Duration::from_secs(40));
        tokio::pin!(timeout);
        loop {
            let ev = tokio::select! {
                _ = events.closed() => break,
                _=&mut timeout,if !ready => bail!(say("speech.provider_timed_out", &[])),
                frame = mic.recv() => {
                    let Some(frame)=frame else { break; };
                    if !ready { continue; }
                    if let Some(vad)=&vad {
                        if onset.heard(vad, &frame) {
                            play.realtime_onset();
                            let _ = events.send(Event::SpeechStarted);
                        }
                        play.hearing.store(onset.talking,Ordering::Relaxed);
                    }
                    let n = enc.encode_float(&frame,&mut packet)?;
                    let message = VoiceSpeak { opus: Some(STANDARD.encode(&packet[..n])), ..msg() };
                    tokio::select! {
                        _ = events.closed() => break,
                        result = tokio::time::timeout(Duration::from_secs(3), client.send(&message)) =>
                            result.with_context(|| say("speech.provider_stopped", &[]))??,
                    }
                    continue;
                }
                command = commands.recv(),if ready => {
                    let Some((ticket,text))=command else{break};
                    if ticket == play.ticket() {
                        client.send(&VoiceSpeak { text: Some(text), ..msg() }).await?;
                    }
                    continue;
                }
                frame = stream.recv() => frame?.decode::<VoiceEvent>()?,
            };
            let text = ev.text.unwrap_or_default();
            let e = match ev.kind {
                Kind::Call => continue,
                Kind::Connected => {
                    ready = true;
                    *play.connection.lock().unwrap() = Connection::Connected;
                    if !connected{realtime::connected_chime(&play);connected = true;}
                    Event::Status(Connection::Connected.label())
                }
                Kind::Status => {
                    let state=[Connection::SigningIn,Connection::Starting,Connection::Connecting,Connection::Reconnecting,Connection::WaitingForAudio,Connection::RetryingAudio,Connection::NoAudio].into_iter().find(|c|c.code()==text).unwrap_or(Connection::Connecting);
                    if ready && !state.online(){timeout.as_mut().reset(tokio::time::Instant::now()+Duration::from_secs(40));}
                    ready = state.online();
                    *play.connection.lock().unwrap() = state;
                    Event::Status(state.label())
                }
                Kind::Opus => {
                    if text.len()>8000{bail!("Invalid voice packet")}
                    let bytes = STANDARD.decode(text)?;
                    if let Ok(n) = dec.decode_float(&bytes,&mut samples,false){
                        play.push(play.ticket(),&samples[..n],48000);
                    }
                    continue;
                }
                Kind::SpeechStarted => {if vad.is_none() || play.muted.load(Ordering::SeqCst){play.realtime_onset();}Event::SpeechStarted}
                Kind::Transcript => Event::Transcript(text),
                Kind::Said => Event::Said(text),
                Kind::Caption => Event::Caption(text),
                Kind::Partial => Event::Partial(text),
                Kind::Sdp => bail!(say("speech.provider_old", &[])),
                Kind::Closed if text.is_empty() => break,
                Kind::Closed => bail!("{text}"),
            };
            if events.send(e).is_err(){break;}
        }
        Ok(())
    }.await;
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        client.send(&VoiceSpeak {
            stop: Some(true),
            ..msg()
        }),
    )
    .await;
    result
}
