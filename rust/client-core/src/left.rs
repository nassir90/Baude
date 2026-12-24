//! The chats no window shows any more, and how long their transcripts are held: as they were left, so one gone back to
//! is there at once, till those left most lately hold MOST between them; then the one left longest ago is let go of. It
//! opens as it does after the app's started anew: its end from this machine's copy (mirror), older pages from its host
//! as they're scrolled to. Without this every chat opened stayed whole till the app quit, the pages scrolled to and the
//! pictures in them too.

use std::collections::BTreeSet;

use crate::hosts::HostBook;
use crate::state::{HostItem, Transcript};

/// What the chats left hold between them, at most.
pub const MOST: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct Left {
    /// Those left, still held, the longest ago first.
    held: Vec<HostItem>,
    /// Those let go of, not opened since.
    gone: BTreeSet<HostItem>,
}

fn transcript<'a>(hosts: &'a mut HostBook, item: &HostItem) -> Option<&'a mut Transcript> {
    hosts.remotes.get_mut(&item.host)?.transcripts.get_mut(&item.id)
}

impl Left {
    pub fn leave(&mut self, item: &HostItem, hosts: &mut HostBook) {
        self.leave_within(item, hosts, MOST);
    }

    fn leave_within(&mut self, item: &HostItem, hosts: &mut HostBook, most: usize) {
        self.held.retain(|i| i != item);
        self.held.push(item.clone());
        let mut weigh = |i: &HostItem| transcript(hosts, i).map_or(0, |t| t.weight());
        let weights: Vec<usize> = self.held.iter().map(&mut weigh).collect();
        let mut total: usize = weights.iter().sum();
        let mut over = 0;
        while total > most {
            total -= weights[over];
            over += 1;
        }
        for item in self.held.drain(..over) {
            if let Some(t) = transcript(hosts, &item) {
                t.let_go();
            }
            self.gone.insert(item);
        }
    }

    pub fn open(&mut self, item: &HostItem, hosts: &mut HostBook) {
        self.held.retain(|i| i != item);
        if self.gone.remove(item)
            && let Some(t) = transcript(hosts, item)
        {
            t.let_go();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::{FoundBy, Remote};

    fn item(id: &str) -> HostItem {
        HostItem { host: "studio".into(), id: id.into() }
    }

    fn hosts(chats: &[(&str, usize)]) -> HostBook {
        let mut remote = Remote::new(0, "studio".into(), crate::wire::types::Where::default(), FoundBy::Local);
        for (id, size) in chats {
            remote.transcripts.entry((*id).to_owned()).or_default().seed_bytes(0, *size as u64, vec![b'\n'; *size]);
        }
        let mut hosts = HostBook::default();
        hosts.remotes.insert("studio".into(), remote);
        hosts
    }

    fn holding(hosts: &HostBook) -> Vec<&str> {
        hosts.remotes["studio"].transcripts.iter().filter(|(_, t)| t.held().is_some()).map(|(id, _)| id.as_str()).collect()
    }

    #[test]
    fn the_chats_left_longest_ago_go_first_and_one_opened_again_stays() {
        let mut hosts = hosts(&[("a", 40), ("b", 40), ("c", 40), ("d", 500)]);
        let mut left = Left::default();
        for id in ["a", "b"] {
            left.leave_within(&item(id), &mut hosts, 100);
        }
        assert_eq!(holding(&hosts), ["a", "b", "c", "d"]);
        // (a gone back to: in a window, so not counted, nor let go of)
        left.open(&item("a"), &mut hosts);
        left.leave_within(&item("c"), &mut hosts, 100);
        assert_eq!(holding(&hosts), ["a", "b", "c", "d"]);
        left.leave_within(&item("a"), &mut hosts, 100);
        assert_eq!(holding(&hosts), ["a", "c", "d"]);
        // (one too large by itself: let go of as it's left, and all those before it)
        left.leave_within(&item("d"), &mut hosts, 100);
        assert!(holding(&hosts).is_empty());
    }

    #[test]
    fn a_page_come_after_its_chat_was_let_go_of_isnt_taken_for_all_of_it() {
        let mut hosts = hosts(&[("a", 200)]);
        let mut left = Left::default();
        left.leave_within(&item("a"), &mut hosts, 100);
        let page = |hosts: &mut HostBook| transcript(hosts, &item("a")).unwrap().seed_bytes(0, 200, vec![b'\n'; 20]);
        page(&mut hosts);
        left.open(&item("a"), &mut hosts);
        assert!(holding(&hosts).is_empty());
        // (opened: what's read of it since stays, opened in another window too)
        page(&mut hosts);
        left.open(&item("a"), &mut hosts);
        assert_eq!(holding(&hosts), ["a"]);
    }

    #[test]
    fn a_message_said_and_not_in_the_transcript_yet_stays() {
        let mut hosts = hosts(&[("a", 200)]);
        let said = serde_json::json!({"type": "_said", "uuid": "u"});
        for frame in [serde_json::json!({"type": "assistant"}), said.clone()] {
            transcript(&mut hosts, &item("a")).unwrap().push_live(frame);
        }
        Left::default().leave_within(&item("a"), &mut hosts, 100);
        let t = transcript(&mut hosts, &item("a")).unwrap();
        assert_eq!((t.held(), t.live.len(), t.live[0].read()), (None, 1, Some(said)));
    }
}
