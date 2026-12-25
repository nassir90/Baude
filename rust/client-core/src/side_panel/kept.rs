//! What the Subagents, Processes and Artifacts pages keep of one chat, while another chat or page is shown too: its
//! background work read from what its host relays (work.rs), its subagents' files as far as they've been asked for, its
//! processes' output, which rows are open, and since when each has been finished. Each app asks its hosts for what this
//! says to ask for, and draws the rest.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    rows::{Clock, Mark},
    work::{Subagents, SubagentsAsk, SubagentsGot, Work, describe},
};
use crate::{
    copy::say,
    history::ChatBlock,
    state::Transcript,
    wire::types::Session,
};

/// One chat's background work and what its pages keep for it.
#[derive(Default)]
pub struct ChatLists {
    pub work: Work,
    pub subagents: Subagents,
    /// Its subagents' files are being asked for.
    fetching: bool,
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

/// A subagent's page: its header, and its own conversation.
#[derive(Clone, Debug)]
pub struct AgentPage {
    pub id: String,
    /// Its task's id, once it's known.
    pub task_id: Option<String>,
    pub title: String,
    /// Its state and what it's done so far, under its title ("": nothing to say).
    pub info: String,
    pub mark: Mark,
    pub blocks: Vec<Arc<ChatBlock>>,
}

impl ChatLists {
    /// What's come of the chat since it was last read.
    pub fn read(&mut self, transcript: &Transcript) {
        if self.work.update(transcript) {
            self.work.take_subagents(&self.subagents);
        }
    }

    /// The chat is the one open: the transcript of the subagent whose page is open is kept up. Not open: it's let go.
    pub fn open(&mut self, open: bool) {
        let shown = self.agent_shown.as_deref().filter(|_| open);
        let task = shown.and_then(|id| self.work.agent(id)).map(|t| t.task_id.as_str());
        self.subagents.show(shown.map(|id| (id, task)));
    }

    /// What's read again as its pages are next shown, let go of: its transcript was, this chat left a while ago. What
    /// you did there stays (what's open, when what finished did). Not while its subagents are being asked for: what
    /// comes is only what's new since those held. Whether it was let go.
    pub fn let_go(&mut self) -> bool {
        if self.fetching {
            return false;
        }
        self.work = Work::default();
        self.subagents = Subagents::default();
        self.outputs = HashMap::new();
        true
    }

    /// What to ask the chat's host for of its subagents' files, if there's anything new and it's not being asked
    /// already. took_subagents is given what comes of it.
    pub fn ask_subagents(&mut self, listing: Option<&Session>) -> Option<SubagentsAsk> {
        if self.fetching {
            return None;
        }
        let stamp = listing.and_then(|l| l.subagents.as_ref()).map(|n| n.to_string());
        let ask = self.subagents.ask(stamp.as_deref())?;
        self.fetching = true;
        Some(ask)
    }

    /// The host's answer (None: it gave none).
    pub fn took_subagents(&mut self, got: Option<SubagentsGot>) {
        self.fetching = false;
        if let Some(got) = got {
            self.subagents.take(got);
            self.work.take_subagents(&self.subagents);
        }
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

    /// The page of the subagent that's open.
    pub fn agent_page(&self, listing: Option<&Session>) -> Option<AgentPage> {
        let id = self.agent_shown.clone()?;
        let mut task = self.work.agent(&id).cloned().unwrap_or_default();
        // (its numbers, where its stream and notes didn't give them: from its own transcript)
        if !task.told_usage {
            task.usage = self.subagents.usage();
        }
        let status = self.work.status(&task, listing);
        Some(AgentPage {
            id,
            info: describe(&task, status),
            mark: Mark::of(status),
            blocks: self.subagents.blocks().to_vec(),
            title: task
                .description
                .clone()
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| say("side_panel.subagent", &[])),
            task_id: Some(task.task_id.clone()).filter(|t| !t.is_empty()),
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
        assert!(chat.let_go());
        assert!(chat.work.tasks.is_empty() && chat.outputs.is_empty());
        assert!(chat.procs_open.contains("b1"));
    }

    #[test]
    fn a_chat_whose_subagents_are_being_asked_for_isnt_let_go_of() {
        let mut chat = worked();
        chat.fetching = true;
        assert!(!chat.let_go());
        assert_eq!(chat.work.tasks.len(), 1);
        chat.took_subagents(None);
        assert!(chat.let_go());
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
