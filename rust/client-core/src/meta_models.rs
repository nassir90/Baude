//! Meta's tools that set up what runs models on this machine: its host does the work (model_setup) and says what the
//! user's to be asked first; what they said yes to is done, what was added can be undone, and Meta's told once a copy
//! or a build that went on in the background is over.

use std::time::Duration;

use baude_mcp::server::ToolResult;
use baude_wire::types as wire;
use serde::Deserialize;

use crate::{
    copy::say,
    meta::{Env, Journal, error, text},
    network::Network,
    rt,
};

pub const TOOLS: [&str; 8] = [
    "local_models", "check_models", "prune_models", "add_mlx_model", "add_endpoint", "model_files", "fetch_model", "build_apple_adapter",
];

/// The most the host has to answer: a model may take minutes to load, checked.
const WAIT: Duration = Duration::from_secs(330);
/// How long a question waits for the user.
const ASK_WAIT: Duration = Duration::from_secs(600);
/// How often a copy or a build is looked at.
const LOOK: Duration = Duration::from_secs(3);

/// The tools' arguments, as Meta gave them.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Args {
    models: Vec<String>,
    model: String,
    repo: String,
    name: String,
    thinking: Option<bool>,
    url: String,
    key_env: String,
    window: Option<i64>,
    host: String,
    kind: Option<Kind>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Ollama,
    Mlx,
}

/// A copy or a build going on in the background, on the host it's on.
#[derive(Clone, Debug)]
pub struct Job {
    host: String,
    id: String,
}

fn request(what: wire::ModelSetupWhat) -> wire::ModelSetup {
    wire::ModelSetup {
        op: wire::ModelSetupOp::Value,
        req: None,
        trace: None,
        what,
        models: None,
        repo: None,
        name: None,
        thinking: None,
        url: None,
        key_env: None,
        window: None,
        host: None,
        kind: None,
        id: None,
        agreed: None,
    }
}

/// What a tool's call asks of the host.
fn asked(tool: &str, a: &Args) -> Option<wire::ModelSetup> {
    use wire::ModelSetupWhat as What;
    let given = |s: &str| (!s.trim().is_empty()).then(|| Some(s.trim().to_owned()));
    let files = |what| wire::ModelSetup {
        models: Some(Some(vec![a.model.clone()])),
        host: given(&a.host),
        kind: a.kind.map(|k| Some(match k {
            Kind::Ollama => wire::ModelSetupKind::Ollama,
            Kind::Mlx => wire::ModelSetupKind::Mlx,
        })),
        ..request(what)
    };
    Some(match tool {
        "local_models" => request(What::Report),
        "check_models" => wire::ModelSetup { models: Some(Some(a.models.clone())), ..request(What::List) },
        "prune_models" => wire::ModelSetup { models: Some(Some(a.models.clone())), ..request(What::Remove) },
        "add_mlx_model" => {
            wire::ModelSetup { repo: given(&a.repo), name: given(&a.name), thinking: a.thinking.map(Some), ..request(What::AddMlx) }
        }
        "add_endpoint" => wire::ModelSetup {
            name: given(&a.name),
            url: given(&a.url),
            key_env: given(&a.key_env),
            window: a.window.map(|w| Some(w.into())),
            ..request(What::AddServer)
        },
        "model_files" => files(What::Where),
        "fetch_model" => files(What::Copy),
        "build_apple_adapter" => request(What::BuildApple),
        _ => return None,
    })
}

async fn send(network: &Network, host: &str, ask: &wire::ModelSetup) -> Result<wire::ModelSetupReply, String> {
    let away = || say("meta_prompt.host_away", &[("host", say("senders.local", &[]).into())]);
    let client = network.client(host).ok_or_else(away)?;
    client.answered_within(WAIT).call(ask).await.map_err(|e| e.to_string())
}

/// One of these tools, run.
pub(crate) async fn call(journal: &Journal, env: &dyn Env, network: &Network, key: Option<String>, tool: &str, a: Args) -> ToolResult {
    let Some(ask) = asked(tool, &a) else {
        return error(say("meta_prompt.no_tool", &[("tool", tool.into())]));
    };
    let here = network.read(|app| {
        let (host, remote) = app.hosts.remotes.iter().find(|(_, r)| r.mine() && r.alive())?;
        let takes = remote.info.as_ref()?.ops.as_ref().is_none_or(|ops| ops.iter().any(|o| o == "model_setup"));
        Some((host.clone(), takes))
    });
    let host = match here {
        Some((host, true)) => host,
        Some((_, false)) => return error("Baude's background service on this machine is older than the app: update and restart it first."),
        None => return error(say("meta_prompt.host_away", &[("host", say("senders.local", &[]).into())])),
    };
    let done = if tool == "check_models" {
        check(env, network, &host, &ask).await.map(text)
    } else {
        run(journal, env, network, key, &host, ask).await
    };
    done.unwrap_or_else(error)
}

async fn run(journal: &Journal, env: &dyn Env, network: &Network, key: Option<String>, host: &str, mut ask: wire::ModelSetup) -> Result<ToolResult, String> {
    let mut reply = send(network, host, &ask).await?;
    // (asked again if what it'd do has changed since: the yes was to something else)
    while let Some(question) = reply.ask.flatten() {
        let button = reply.button.flatten().unwrap_or_else(|| say("common.ok", &[]));
        let answer = rt::timeout(ASK_WAIT, env.confirm(&question, &button)).await.ok().flatten();
        env.unasked();
        match answer {
            Some(true) => {}
            Some(false) => return Ok(text("The user said no: nothing was done.")),
            None => return Ok(text("The user hasn't answered: nothing was done.")),
        }
        ask.agreed = Some(reply.token.flatten());
        reply = send(network, host, &ask).await?;
    }
    let said = reply.said.flatten().unwrap_or_default();
    let Some(id) = reply.id.flatten() else { return Ok(text(said)) };
    let Some(name) = reply.added.flatten() else {
        env.watch(Job { host: host.to_owned(), id });
        return Ok(text(said));
    };
    let label = match ask.what {
        wire::ModelSetupWhat::AddMlx => say("meta_actions.added_mlx", &[("model", name.into())]),
        _ => say("meta_actions.added_server", &[("name", name.into())]),
    };
    // (done again under the same id, the yes said to it standing)
    ask.id = Some(Some(id.clone()));
    let action = journal.added_model(key, label, Added { host: host.to_owned(), id, ask });
    Ok(text(format!("{action}: {said}")))
}

/// Ollama's models checked one at a time, till Meta's stopped.
async fn check(env: &dyn Env, network: &Network, host: &str, list: &wire::ModelSetup) -> Result<String, String> {
    let names = send(network, host, list).await?.names.flatten().unwrap_or_default();
    let (mut lines, mut bad) = (Vec::new(), 0);
    for name in names {
        if env.stopped() {
            lines.push("(stopped: the rest weren't checked)".to_owned());
            break;
        }
        let one = wire::ModelSetup { models: Some(Some(vec![name.clone()])), ..request(wire::ModelSetupWhat::Check) };
        let (verdict, why) = match send(network, host, &one).await {
            Ok(reply) => (reply.verdict.flatten(), reply.said.flatten()),
            Err(e) => (None, Some(e)),
        };
        let verdict = match verdict {
            Some(wire::ModelSetupReplyVerdict::Works) => "works",
            Some(wire::ModelSetupReplyVerdict::Unhealthy) => {
                bad += 1;
                "unhealthy"
            }
            _ => "unsure",
        };
        lines.push(format!("{name}: {verdict}{}", why.map(|w| format!(": {w}")).unwrap_or_default()));
    }
    if lines.is_empty() {
        return Ok("Ollama has no models.".into());
    }
    if bad > 0 {
        lines.push(format!("{bad} unhealthy: prune_models removes them (the user's asked). An unsure one may be fine: say so, don't remove it."));
    }
    Ok(lines.join("\n"))
}

/// Waits for a copy or a build to be over, and says how it went, for Meta to be told with the next message.
pub async fn over(network: &Network, job: &Job) -> String {
    let ask = wire::ModelSetup { id: Some(Some(job.id.clone())), ..request(wire::ModelSetupWhat::Job) };
    loop {
        rt::sleep(LOOK).await;
        match send(network, &job.host, &ask).await {
            Ok(reply) if reply.running.flatten() == Some(true) => {}
            Ok(reply) => return format!("({})", reply.said.flatten().unwrap_or_default()),
            // (the connection gone for a moment, or the host's process: another has none of its work)
            Err(_) if network.client(&job.host).is_none() => {}
            Err(e) => return format!("(What was going on in the background can't be followed any more: {e}. local_models says what's there.)"),
        }
    }
}

/// A model or a server added: taken out to undo it, asked for as it was to do it again.
#[derive(Clone, Debug)]
pub(crate) struct Added {
    host: String,
    id: String,
    ask: wire::ModelSetup,
}

pub(crate) async fn put_back(network: &Network, added: &Added, undo: bool) -> Result<(), String> {
    let out = wire::ModelSetup { id: Some(Some(added.id.clone())), ..request(wire::ModelSetupWhat::TakeOut) };
    let reply = send(network, &added.host, if undo { &out } else { &added.ask }).await?;
    // (never taken as done while there's something to ask)
    reply.ask.flatten().map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_tool_is_listed_and_asks_the_host_for_its_own() {
        let listed: Vec<String> = crate::meta::tools().into_iter().map(|t| t.name).collect();
        for tool in TOOLS {
            assert!(listed.iter().any(|n| n == tool), "{tool}");
            assert!(asked(tool, &Args::default()).is_some_and(|a| a.agreed.is_none()), "{tool}");
        }
        let args: Args = serde_json::from_value(serde_json::json!({"model": "tiny:1b", "host": " Desk ", "kind": "ollama"})).unwrap();
        let copy = serde_json::to_value(asked("fetch_model", &args).unwrap()).unwrap();
        assert_eq!(copy, serde_json::json!({"op": "model_setup", "what": "copy", "models": ["tiny:1b"], "host": "Desk", "kind": "ollama"}));
        assert!(asked("rename_chat", &args).is_none());
    }
}
