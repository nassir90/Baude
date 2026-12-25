//! An app with no window, for scenes and by hand: reaches the hosts its machine does, as Baude's window would (the same
//! connections, links and rights), and does what its input says there. A line each:
//!
//!     HOST {"op": …}     asked of the host by that name (as a sidebar has it), its answer printed on a line
//!     HOST               waited for till it's there
//!     wait SECONDS
//!
//! It stays connected till its input ends: what goes with a connection (presence_set) lasts as long.

use std::time::Duration;

use client_core::{
    network::{Network, NetworkOptions},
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

async fn told(network: &Network, line: &str) -> Result<Option<String>, String> {
    if let Some(seconds) = line.strip_prefix("wait ") {
        tokio::time::sleep(Duration::from_secs_f64(seconds.trim().parse().map_err(|_| format!("wait how long: {line}"))?)).await;
        return Ok(None);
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
