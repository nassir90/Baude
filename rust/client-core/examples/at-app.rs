//! An app with no window, for scenes and by hand: reaches the hosts its machine does, as Baude's window would (the same
//! connections, links and rights), and does what its input says there. A line each:
//!
//!     HOST {"op": …}     asked of the host by that name (as a sidebar has it), its answer printed on a line
//!     HOST               waited for till it's there
//!     HOST presence CHAT who else is in it, as that host's last said: [["Sam","typing"],["Mina","here"]]
//!     HOST chat CHAT     that chat, as that host last listed it (null: it isn't listed)
//!     HOST chats         every chat it lists, by its title
//!     HOST all           all of them, whole
//!     wait SECONDS
//!
//! It stays connected till its input ends: what goes with a connection (presence_set) lasts as long.

use std::time::Duration;

use client_core::{
    hosts::Remote,
    network::{Network, NetworkOptions},
    presence,
    state::AppState,
    wire::{Kind, Message},
};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
struct Asked(serde_json::Value);

impl Message for Asked {
    const OP: &'static str = "";
    const KIND: Kind = Kind::Request;
}

async fn host(network: &Network, name: &str) -> Result<client_core::connection::Client, String> {
    for _ in 0..300 {
        let key = network.read(|app| app.hosts.remotes.values().find(|r| r.alive() && r.label() == Some(name)).map(|r| r.key.clone()));
        if let Some(client) = key.and_then(|key| network.client(&key)) {
            return Ok(client);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let there = network.read(|app| app.hosts.remotes.values().map(|r| format!("{:?}", r.label())).collect::<Vec<_>>().join(", "));
    Err(format!("{name} isn't reached: {there}"))
}

fn here(remote: &Remote, app: &AppState, chat: &str) -> serde_json::Result<String> {
    let all = presence::on_host(app, &remote.key);
    let said: Vec<_> = all.get(chat).into_iter().flatten().map(|h| [h.person.name.as_str(), if h.typing { "typing" } else { "here" }]).collect();
    serde_json::to_string(&said)
}

fn chat(remote: &Remote, _: &AppState, chat: &str) -> serde_json::Result<String> {
    serde_json::to_string(&remote.chats.iter().find(|c| c.id == chat))
}

fn all(remote: &Remote, _: &AppState, _: &str) -> serde_json::Result<String> {
    serde_json::to_string(&remote.chats)
}

fn titles(remote: &Remote, _: &AppState, _: &str) -> serde_json::Result<String> {
    serde_json::to_string(&remote.chats.iter().map(|c| c.title.as_ref().and_then(|t| t.as_deref()).unwrap_or_default()).collect::<Vec<_>>())
}

async fn told(network: &Network, line: &str) -> Result<Option<String>, String> {
    if let Some(seconds) = line.strip_prefix("wait ") {
        tokio::time::sleep(Duration::from_secs_f64(seconds.trim().parse().map_err(|_| format!("wait how long: {line}"))?)).await;
        return Ok(None);
    }
    // (asked of what the host has told this app, not of the host again)
    for (word, said) in [(" presence", here as fn(&Remote, &AppState, &str) -> serde_json::Result<String>), (" chats", titles), (" all", all), (" chat ", chat)] {
        if let Some((name, rest)) = line.split_once(word).filter(|_| !line.contains('{')) {
            host(network, name.trim()).await?;
            let told = network.read(|app| Some(said(app.hosts.remotes.values().find(|r| r.label() == Some(name.trim()))?, app, rest.trim())));
            return told.transpose().map_err(|e| e.to_string());
        }
    }
    let (name, asked) = line.split_once(" {").map_or((line, None), |(name, rest)| (name, Some(format!("{{{rest}"))));
    let client = host(network, name.trim()).await?;
    let Some(asked) = asked else { return Ok(None) };
    let asked = Asked(serde_json::from_str(&asked).map_err(|e| format!("{e}: {asked}"))?);
    if asked.0["op"] == "presence_set" {
        // (never answered)
        client.send(&asked).await.map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let mut answers = client.stream(&asked).await.map_err(|e| e.to_string())?;
    let answer = tokio::time::timeout(Duration::from_secs(60), answers.recv()).await.map_err(|_| "no answer".to_owned())?;
    answer.map(|frame| Some(frame.raw().trim().to_owned())).map_err(|e| e.to_string())
}

#[tokio::main]
async fn main() {
    let network = Network::start(NetworkOptions { readonly: true, ..Default::default() }).expect("the hosts it knows");
    let (said, mut lines) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || std::io::stdin().lines().map_while(Result::ok).try_for_each(|line| said.send(line)));
    let mut failed = false;
    while let Some(line) = lines.recv().await {
        match told(&network, line.trim()).await {
            Ok(Some(answer)) => {
                failed |= answer.starts_with(r#"{"op":"error""#);
                println!("{answer}");
            }
            Ok(None) => {}
            Err(why) => {
                failed = true;
                eprintln!("at-app: {why}");
            }
        }
    }
    std::process::exit(i32::from(failed));
}
