//! What a session's claude runs, from what it says (Python's ServerSessions.track): a Bash or PowerShell call (its
//! subagents' too) from its tool_use to its tool_result; a background task (not a subagent's) from task_started to
//! task_notification; subagents, and which run in the background. A turn's result ends any call still unanswered
//! but one in a subagent running in the background, which goes on past it.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::state::{id, now};

const COMMAND_TOOLS: &[&str] = &["Bash", "PowerShell"];
const AGENT_TOOLS: &[&str] = &["Agent", "Task"];

#[derive(Default)]
pub(crate) struct Track {
    /// tool_use_id -> {id, what, since, background, parent}, in the order they began.
    calls: BTreeMap<String, Value>,
    order: Vec<String>,
    /// task_id -> {id, what, since, background}: background shells.
    tasks: BTreeMap<String, Value>,
    /// task_id -> the Agent call that started it.
    agent_tasks: BTreeMap<String, Value>,
    /// Agent call id -> (its parent call, whether it was asked to run in the background).
    agent_calls: BTreeMap<String, (Value, bool)>,
    background_agents: BTreeSet<String>,
}

impl Track {
    /// What msg changes; whether it did.
    pub fn follow(&mut self, msg: &Value) -> bool {
        let kind = msg["type"].as_str().unwrap_or_default();
        let parent = id(&msg["parent_tool_use_id"]).map_or(Value::Null, |p| json!(p));
        let blocks: Vec<&Value> = if matches!(kind, "assistant" | "user") {
            msg["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c.is_object())
                .collect()
        } else {
            Vec::new()
        };
        let mut changed = false;
        match kind {
            "assistant" => {
                for c in blocks {
                    let (Some(cid), Some(name)) = (c["id"].as_str(), c["name"].as_str()) else {
                        continue;
                    };
                    if c["type"] != "tool_use" {
                        continue;
                    }
                    let input = if c["input"].is_object() {
                        &c["input"]
                    } else {
                        &Value::Null
                    };
                    if AGENT_TOOLS.contains(&name) {
                        self.agent_calls.insert(
                            cid.to_owned(),
                            (parent.clone(), input["run_in_background"] == true),
                        );
                    } else if COMMAND_TOOLS.contains(&name) && !self.calls.contains_key(cid) {
                        self.calls.insert(
                            cid.to_owned(),
                            json!({"id": cid, "what": what(&input["description"], &input["command"]),
                                   "since": now(), "background": false, "parent": parent}),
                        );
                        self.order.push(cid.to_owned());
                        changed = true;
                    }
                }
            }
            "user" => {
                for c in blocks {
                    if c["type"] != "tool_result" {
                        continue;
                    }
                    let tid = id(&c["tool_use_id"]).unwrap_or_default().to_owned();
                    let call = self.calls.remove(&tid);
                    changed |= call.is_some();
                    let parts = match &c["content"] {
                        Value::Array(parts) => parts.clone(),
                        other => vec![other.clone()],
                    };
                    let text = parts
                        .iter()
                        .map(|p| match p {
                            Value::Object(_) => p["text"].as_str().unwrap_or_default().to_owned(),
                            Value::String(s) => s.clone(),
                            Value::Null => String::new(),
                            other => other.to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    if let Some(call) = &call
                        && let Some(task) = backgrounded(&text)
                        && !self.tasks.contains_key(&task)
                    {
                        self.tasks.insert(
                            task.clone(),
                            json!({"id": task, "what": call["what"], "since": call["since"], "background": true}),
                        );
                        changed = true;
                    } else if self.agent_calls.contains_key(&tid)
                        && text.contains("Async agent launched")
                        && let Some(agent) = async_agent(&text)
                        && !self.agent_tasks.contains_key(&agent)
                    {
                        self.agent_tasks.insert(agent, json!(tid));
                        self.background_agents.insert(tid);
                        changed = true;
                    }
                }
            }
            "system" => {
                let Some(task) = msg["task_id"].as_str() else {
                    return false;
                };
                let subtype = msg["subtype"].as_str().unwrap_or_default();
                if subtype == "task_started" && msg["task_type"] == "local_agent" {
                    let tool = id(&msg["tool_use_id"]).map_or(Value::Null, |t| json!(t));
                    changed |= !self.agent_tasks.contains_key(task);
                    self.agent_tasks.insert(task.to_owned(), tool.clone());
                    let (over, background) = tool
                        .as_str()
                        .and_then(|t| self.agent_calls.get(t))
                        .cloned()
                        .unwrap_or((Value::Null, false));
                    if let Some(tool) = tool.as_str()
                        && (crate::state::truthy(&msg["is_backgrounded"])
                            || background
                            || self.in_background_agent(&over))
                    {
                        self.background_agents.insert(tool.to_owned());
                    }
                } else if subtype == "task_started" && !self.tasks.contains_key(task) {
                    let call = id(&msg["tool_use_id"])
                        .and_then(|t| self.calls.get(t))
                        .cloned()
                        .unwrap_or(Value::Null);
                    let described = what(&msg["description"], &Value::Null);
                    let what = if !described.is_empty() {
                        json!(described)
                    } else if call["what"].as_str().is_some_and(|w| !w.is_empty()) {
                        call["what"].clone()
                    } else {
                        json!("a task")
                    };
                    let since = if call["since"].is_number() {
                        call["since"].clone()
                    } else {
                        json!(now())
                    };
                    self.tasks.insert(
                        task.to_owned(),
                        json!({"id": task, "what": what, "since": since, "background": true}),
                    );
                    changed = true;
                } else if subtype == "task_notification" {
                    changed = self.tasks.remove(task).is_some();
                    if let Some(agent) = self.agent_tasks.remove(task) {
                        changed = true;
                        if let Some(agent) = agent.as_str() {
                            self.background_agents.remove(agent);
                        }
                        self.calls.retain(|_, c| c["parent"] != agent);
                    }
                }
            }
            "result" => {
                let before = self.calls.len();
                let keep: BTreeSet<String> = self
                    .calls
                    .iter()
                    .filter(|(_, c)| self.in_background_agent(&c["parent"]))
                    .map(|(k, _)| k.clone())
                    .collect();
                self.calls.retain(|k, _| keep.contains(k));
                changed = self.calls.len() != before;
            }
            _ => {}
        }
        self.order.retain(|k| self.calls.contains_key(k));
        changed
    }

    fn in_background_agent(&self, tool: &Value) -> bool {
        let mut tool = tool.clone();
        for _ in 0..10 {
            let Some(t) = tool.as_str() else {
                return false;
            };
            if self.background_agents.contains(t) {
                return true;
            }
            tool = self
                .agent_calls
                .get(t)
                .map_or(Value::Null, |(p, _)| p.clone());
        }
        false
    }

    /// What it's running, oldest first: its calls (but one waiting on its own permission ask: not started yet) and
    /// its background tasks other than subagents.
    pub fn commands(&self, asked: &[&Value]) -> Vec<baude_wire::types::Command> {
        let mut running: Vec<&Value> = self
            .order
            .iter()
            .filter_map(|k| self.calls.get(k))
            .filter(|c| !asked.contains(&&c["id"]))
            .chain(self.tasks.values())
            .collect();
        running.sort_by(|a, b| {
            a["since"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["since"].as_f64().unwrap_or(0.0))
        });
        running
            .into_iter()
            .map(|c| baude_wire::types::Command {
                id: c["id"].as_str().unwrap_or_default().to_owned(),
                what: c["what"].as_str().map(str::to_owned),
                since: c["since"].as_f64().map(crate::state::number),
                background: c["background"].as_bool(),
            })
            .collect()
    }

    /// The background tasks (commands and subagents) running now: their task_ids.
    pub fn running_tasks(&self) -> Vec<String> {
        self.tasks
            .keys()
            .chain(self.agent_tasks.keys())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// The subagents running in the background, by id.
    pub fn background_agents(&self) -> Vec<String> {
        self.background_agents.iter().cloned().collect()
    }

    pub fn is_tracking(&self) -> bool {
        !(self.calls.is_empty()
            && self.tasks.is_empty()
            && self.agent_tasks.is_empty()
            && self.agent_calls.is_empty()
            && self.background_agents.is_empty())
    }

    /// Its claude's gone: nothing it ran is running. The task_ids of background tasks and subagents that were.
    pub fn forget(&mut self) -> Vec<String> {
        let ended = self.running_tasks();
        *self = Self::default();
        ended
    }
}

/// A command as a listing shows it: what it says it's for, else its first line; cut short.
pub(crate) fn what(description: &Value, command: &Value) -> String {
    const SHOWN: usize = 80;
    let text = match (description.as_str(), command.as_str()) {
        (Some(d), _) if !d.trim().is_empty() => d,
        (_, Some(c)) => c.trim().lines().next().unwrap_or(""),
        _ => "",
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= SHOWN {
        text
    } else {
        text.chars().take(SHOWN - 1).chain(['…']).collect()
    }
}

/// "Command running in background with ID: <id>. Output is being written to: <path>" -> the id.
fn backgrounded(text: &str) -> Option<String> {
    for lead in [
        "Command running in background with ID: ",
        "Command was manually backgrounded by user with ID: ",
    ] {
        if let Some(rest) = text.split(lead).nth(1) {
            let (task, after) = rest.split_once(char::is_whitespace)?;
            let task = task.strip_suffix('.').unwrap_or(task);
            if !task.is_empty()
                && after
                    .trim_start()
                    .starts_with("Output is being written to: ")
            {
                return Some(task.to_owned());
            }
        }
    }
    None
}

/// "agentId: <word>" -> the word.
fn async_agent(text: &str) -> Option<String> {
    let rest = text.split("agentId: ").nth(1)?;
    let word: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!word.is_empty()).then_some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backgrounded_shell_and_a_subagent_are_followed_till_they_end() {
        let mut t = Track::default();
        t.follow(&json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"sleep 9\nx"}}]}}));
        assert_eq!(t.commands(&[])[0].what.as_deref(), Some("sleep 9"));
        t.follow(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b1",
            "content":"Command running in background with ID: bash_1. Output is being written to: /tmp/o"}]}}));
        assert_eq!(t.running_tasks(), ["bash_1"]);
        t.follow(&json!({"type":"system","subtype":"task_started","task_id":"a9","task_type":"local_agent","tool_use_id":"ag","is_backgrounded":true}));
        t.follow(&json!({"type":"result"}));
        assert_eq!(t.running_tasks(), ["a9", "bash_1"]);
        t.follow(&json!({"type":"system","subtype":"task_notification","task_id":"bash_1"}));
        assert_eq!(t.forget(), ["a9"]);
    }
}
