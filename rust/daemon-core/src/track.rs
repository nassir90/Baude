//! What a session's claude runs, from what it says (Python's ServerSessions.track): a Bash or PowerShell call (its
//! subagents' too) from its tool_use to its tool_result; a background task (not a subagent's) from task_started to
//! task_notification; subagents, and which run in the background. A turn's result ends any call still unanswered
//! but one in a subagent running in the background, which goes on past it.

use std::collections::{BTreeMap, BTreeSet};

use crate::{agentmsg::Said, state::{is_id, now}};

const COMMAND_TOOLS: &[&str] = &["Bash", "PowerShell"];
const AGENT_TOOLS: &[&str] = &["Agent", "Task"];

/// A command running: its call's (or its background task's) id, what it's for, since when, whether it's in the
/// background, and the subagent call it's in (none: the turn's own agent's).
#[derive(Clone, Debug, Default)]
struct Running {
    id: String,
    what: String,
    since: f64,
    background: bool,
    parent: Option<String>,
}

#[derive(Default)]
pub(crate) struct Track {
    /// tool_use_id -> its command, in the order they began.
    calls: BTreeMap<String, Running>,
    order: Vec<String>,
    /// task_id -> its command: background shells.
    tasks: BTreeMap<String, Running>,
    /// task_id -> the Agent call that started it (if it said).
    agent_tasks: BTreeMap<String, Option<String>>,
    /// Agent call id -> (its parent call, whether it was asked to run in the background).
    agent_calls: BTreeMap<String, (Option<String>, bool)>,
    background_agents: BTreeSet<String>,
}

/// An id an agent gives, if it's one.
fn given_id(id: Option<&str>) -> Option<String> {
    id.filter(|i| is_id(i)).map(str::to_owned)
}

impl Track {
    /// What said changes; whether it did.
    pub fn follow(&mut self, said: &Said) -> bool {
        let parent = given_id(said.parent_tool_use_id.as_deref());
        let mut changed = false;
        match said.kind.as_deref().unwrap_or_default() {
            "assistant" => {
                for c in said.blocks() {
                    let (Some(cid), Some(name)) = (c.id.as_deref(), c.name.as_deref()) else {
                        continue;
                    };
                    if !c.is("tool_use") {
                        continue;
                    }
                    if AGENT_TOOLS.contains(&name) {
                        let background = c.input.get("run_in_background") == Some(&serde_json::Value::Bool(true));
                        self.agent_calls.insert(cid.to_owned(), (parent.clone(), background));
                    } else if COMMAND_TOOLS.contains(&name) && !self.calls.contains_key(cid) {
                        self.calls.insert(
                            cid.to_owned(),
                            Running {
                                id: cid.to_owned(),
                                what: what(c.input_str("description"), c.input_str("command")),
                                since: now(),
                                background: false,
                                parent: parent.clone(),
                            },
                        );
                        self.order.push(cid.to_owned());
                        changed = true;
                    }
                }
            }
            "user" => {
                for c in said.blocks() {
                    if !c.is("tool_result") {
                        continue;
                    }
                    let tid = given_id(c.tool_use_id.as_deref()).unwrap_or_default();
                    let call = self.calls.remove(&tid);
                    changed |= call.is_some();
                    let text = &c.content;
                    if let Some(call) = &call
                        && let Some(task) = backgrounded(text)
                        && !self.tasks.contains_key(&task)
                    {
                        self.tasks.insert(
                            task.clone(),
                            Running { id: task, what: call.what.clone(), since: call.since, background: true, parent: None },
                        );
                        changed = true;
                    } else if self.agent_calls.contains_key(&tid)
                        && text.contains("Async agent launched")
                        && let Some(agent) = async_agent(text)
                        && !self.agent_tasks.contains_key(&agent)
                    {
                        self.agent_tasks.insert(agent, Some(tid.clone()));
                        self.background_agents.insert(tid);
                        changed = true;
                    }
                }
            }
            "system" => {
                let Some(task) = said.task_id.as_deref() else {
                    return false;
                };
                let tool = given_id(said.tool_use_id.as_deref());
                if said.subtype_is("task_started") && said.task_type.as_deref() == Some("local_agent") {
                    changed |= !self.agent_tasks.contains_key(task);
                    self.agent_tasks.insert(task.to_owned(), tool.clone());
                    let (over, background) =
                        tool.as_deref().and_then(|t| self.agent_calls.get(t)).cloned().unwrap_or((None, false));
                    if let Some(tool) = tool
                        && (said.is_backgrounded || background || self.in_background_agent(over.as_deref()))
                    {
                        self.background_agents.insert(tool);
                    }
                } else if said.subtype_is("task_started") && !self.tasks.contains_key(task) {
                    let call = tool.as_deref().and_then(|t| self.calls.get(t)).cloned();
                    let described = what(said.description.as_deref(), None);
                    let what = if !described.is_empty() {
                        described
                    } else {
                        call.as_ref().map(|c| c.what.clone()).filter(|w| !w.is_empty()).unwrap_or_else(|| "a task".into())
                    };
                    let since = call.map_or_else(now, |c| c.since);
                    self.tasks.insert(
                        task.to_owned(),
                        Running { id: task.to_owned(), what, since, background: true, parent: None },
                    );
                    changed = true;
                } else if said.subtype_is("task_notification") {
                    changed = self.tasks.remove(task).is_some();
                    if let Some(agent) = self.agent_tasks.remove(task) {
                        changed = true;
                        if let Some(agent) = &agent {
                            self.background_agents.remove(agent);
                        }
                        self.calls.retain(|_, c| c.parent != agent);
                    }
                }
            }
            "result" => {
                let before = self.calls.len();
                let keep: BTreeSet<String> = self
                    .calls
                    .iter()
                    .filter(|(_, c)| self.in_background_agent(c.parent.as_deref()))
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

    fn in_background_agent(&self, tool: Option<&str>) -> bool {
        let mut tool = tool.map(str::to_owned);
        for _ in 0..10 {
            let Some(t) = tool else {
                return false;
            };
            if self.background_agents.contains(&t) {
                return true;
            }
            tool = self.agent_calls.get(&t).and_then(|(p, _)| p.clone());
        }
        false
    }

    /// What it's running, oldest first: its calls (but one waiting on its own permission ask, asked: not started
    /// yet) and its background tasks other than subagents.
    pub fn commands(&self, asked: &[&str]) -> Vec<baude_wire::types::Command> {
        let mut running: Vec<&Running> = self
            .order
            .iter()
            .filter_map(|k| self.calls.get(k))
            .filter(|c| !asked.contains(&c.id.as_str()))
            .chain(self.tasks.values())
            .collect();
        running.sort_by(|a, b| a.since.total_cmp(&b.since));
        running
            .into_iter()
            .map(|c| baude_wire::types::Command {
                id: c.id.clone(),
                what: Some(c.what.clone()),
                since: Some(crate::state::number(c.since)),
                background: Some(c.background),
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
pub(crate) fn what(description: Option<&str>, command: Option<&str>) -> String {
    const SHOWN: usize = 80;
    let text = match (description, command) {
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
    use serde_json::json;

    fn follow(t: &mut Track, msg: serde_json::Value) {
        t.follow(&Said::of(&msg));
    }

    #[test]
    fn a_backgrounded_shell_and_a_subagent_are_followed_till_they_end() {
        let mut t = Track::default();
        follow(&mut t, json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"sleep 9\nx"}}]}}));
        assert_eq!(t.commands(&[])[0].what.as_deref(), Some("sleep 9"));
        follow(&mut t, json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b1",
            "content":"Command running in background with ID: bash_1. Output is being written to: /tmp/o"}]}}));
        assert_eq!(t.running_tasks(), ["bash_1"]);
        follow(&mut t, json!({"type":"system","subtype":"task_started","task_id":"a9","task_type":"local_agent","tool_use_id":"ag","is_backgrounded":true}));
        follow(&mut t, json!({"type":"result"}));
        assert_eq!(t.running_tasks(), ["a9", "bash_1"]);
        follow(&mut t, json!({"type":"system","subtype":"task_notification","task_id":"bash_1"}));
        assert_eq!(t.forget(), ["a9"]);
    }
}
