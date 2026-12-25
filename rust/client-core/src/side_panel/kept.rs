//! What the Subagents, Processes and Artifacts pages keep of one chat, while another chat or page is shown too: its
//! background work read from what its host relays (work.rs), its processes' output, which rows are open, and since when
//! each has been finished. Its subagents' files are each app's to hold beside it (work::Subagents).

use std::collections::{HashMap, HashSet};

use super::{
    rows::{Clock, Mark},
    work::{Subagents, Work, describe},
};
use crate::{
    copy::say,
    state::Transcript,
    wire::types::Session,
};

/// One chat's background work and what its pages keep for it.
#[derive(Default)]
pub struct ChatLists {
    pub work: Work,
    pub agents_clock: Clock,
    pub procs_clock: Clock,
    /// The subagent whose page is open (its row's id).
    pub agent_shown: Option<String>,
    /// Whether each page's Finished is open.
    pub agents_finished: bool,
    pub procs_finished: bool,
    /// The processes open under their lines, and the one filling the page.
    pub procs_open: HashSet<String>,
    pub proc_shown: Option<String>,
    /// The end of what each process wrote, by its task ("" asked for, or nothing written yet).
    pub outputs: HashMap<String, String>,
}

/// A subagent's page's header.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentHead {
    pub id: String,
    pub title: String,
    /// Its state and what it's done so far, under its title ("": nothing to say).
    pub info: String,
    pub mark: Mark,
}

impl ChatLists {
    /// What's come of the chat since it was last read.
    pub fn read(&mut self, transcript: &Transcript, files: &Subagents) {
        if self.work.update(transcript) {
            self.work.take_subagents(files);
        }
    }

    /// What's read again as its pages are next shown, let go of: its transcript was, this chat left a while ago. What
    /// you did there stays (what's open, when what finished did).
    pub fn let_go(&mut self) {
        self.work = Work::default();
        self.outputs = HashMap::new();
    }

    /// The processes whose output to read now, each with its file: those running and those never read (all: every
    /// one). Marked asked for, so those that have ended aren't asked for again however often this is.
    pub fn ask_outputs(&mut self, listing: Option<&Session>, all: bool) -> Vec<(String, String)> {
        let asks: Vec<(String, String)> = self
            .work
            .tasks
            .iter()
            .filter(|t| !t.is_agent())
            .filter(|t| all || self.work.status(t, listing) == "running" || !self.outputs.contains_key(&t.task_id))
            .filter_map(|t| Some((t.task_id.clone(), t.output_file.clone()?)))
            .collect();
        for (task, _) in &asks {
            self.outputs.entry(task.clone()).or_default();
        }
        asks
    }

    /// The outputs read. Whether any isn't what it was.
    pub fn took_outputs(&mut self, tails: Vec<(String, String)>) -> bool {
        let mut changed = false;
        for (task, text) in tails {
            if self.outputs.get(&task) != Some(&text) {
                self.outputs.insert(task, text);
                changed = true;
            }
        }
        changed
    }

    /// A process opened under its line, or closed.
    pub fn toggle_process(&mut self, id: &str) {
        if !self.procs_open.remove(id) {
            self.procs_open.insert(id.to_owned());
        }
    }

    /// The header of the subagent's page that's open.
    pub fn agent_head(&self, listing: Option<&Session>, files: &Subagents) -> Option<AgentHead> {
        let id = self.agent_shown.clone()?;
        let mut task = self.work.agent(&id).cloned().unwrap_or_default();
        // (its numbers, where its stream and notes didn't give them: from its own transcript)
        if !task.told_usage {
            task.usage = files.usage();
        }
        let status = self.work.status(&task, listing);
        Some(AgentHead {
            info: describe(&task, status),
            mark: Mark::of(status),
            title: task.description.filter(|d| !d.is_empty()).unwrap_or_else(|| say("side_panel.subagent", &[])),
            id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worked() -> ChatLists {
        let mut chat = ChatLists::default();
        chat.work.take(
            &serde_json::json!({"type": "system", "subtype": "task_started", "task_id": "b1", "tool_use_id": "t1", "description": "Build"}),
            true,
        );
        chat.outputs.insert("b1".into(), "Compiling".into());
        chat.procs_open.insert("b1".into());
        assert_eq!(chat.work.tasks.len(), 1);
        chat
    }

    #[test]
    fn a_chat_let_go_of_keeps_what_you_did_there() {
        let mut chat = worked();
        chat.let_go();
        assert!(chat.work.tasks.is_empty() && chat.outputs.is_empty());
        assert!(chat.procs_open.contains("b1"));
    }

    #[test]
    fn a_finished_process_is_read_once() {
        let mut chat = ChatLists::default();
        for (id, status) in [("b1", "running"), ("b2", "completed")] {
            chat.work.take(
                &serde_json::json!({"type": "system", "subtype": "task_started", "task_id": id, "task_type": "local_bash", "output_file": format!("/tmp/{id}.output")}),
                false,
            );
            if status == "completed" {
                chat.work.take(&serde_json::json!({"type": "system", "subtype": "task_notification", "task_id": id, "status": status}), false);
            }
        }
        let ids = |asks: Vec<(String, String)>| asks.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids(chat.ask_outputs(None, false)), ["b1", "b2"]);
        assert_eq!(ids(chat.ask_outputs(None, false)), ["b1"]);
        assert_eq!(ids(chat.ask_outputs(None, true)), ["b1", "b2"]);
        assert!(chat.took_outputs(vec![("b1".into(), "one".into())]));
        assert!(!chat.took_outputs(vec![("b1".into(), "one".into())]));
    }
}
