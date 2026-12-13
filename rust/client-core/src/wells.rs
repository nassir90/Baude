//! A window's chat wells: the chat column itself, as many times as the window's split to hold (owner, 2026-12-13:
//! "allowing the main well to exist in multiple places in a single window"), one of them active (the window's open
//! chat: what its header, side panel and left bar follow). Each well is the same well; this is which there are, in
//! the order they were made, and which is active. Every head's windows keep one.

use serde::{Deserialize, Serialize};

/// A well's id in its window: 0 the window's first (never closed), the rest numbered as they're made.
pub type WellId = u32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wells {
    ids: Vec<WellId>,
    active: WellId,
    next: WellId,
}

impl Default for Wells {
    fn default() -> Self {
        Self { ids: vec![0], active: 0, next: 1 }
    }
}

impl Wells {
    /// A new well's id (not active till activate says).
    pub fn add(&mut self) -> WellId {
        let id = self.next;
        self.next += 1;
        self.ids.push(id);
        id
    }

    /// id closed (the first never is): the one active after (the first, if it was this one).
    pub fn remove(&mut self, id: WellId) -> Result<WellId, String> {
        if id == 0 {
            return Err("The window's first chat stays: close another".into());
        }
        let Some(at) = self.ids.iter().position(|w| *w == id) else {
            return Err(format!("No chat pane {id}"));
        };
        self.ids.remove(at);
        if self.active == id {
            self.active = self.ids[at.saturating_sub(1).min(self.ids.len() - 1)];
        }
        Ok(self.active)
    }

    /// id made the active one; false if there's no such well.
    pub fn activate(&mut self, id: WellId) -> bool {
        let known = self.ids.contains(&id);
        if known {
            self.active = id;
        }
        known
    }

    pub fn active(&self) -> WellId {
        self.active
    }

    /// Every well, in the order made.
    pub fn ids(&self) -> &[WellId] {
        &self.ids
    }

    /// Every well but the active one: those drawn as they are, beside it.
    pub fn inactive(&self) -> impl Iterator<Item = WellId> + '_ {
        self.ids.iter().copied().filter(move |w| *w != self.active)
    }
}

/// A well a restart brings back (beside the window's first): its chat, the well it was split beside, and which side.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WellState {
    pub id: WellId,
    pub session: Option<String>,
    /// The well it was split beside (0: the window's first).
    pub of: WellId,
    /// left, right, above or below.
    pub side: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wells_added_activated_and_closed() {
        let mut wells = Wells::default();
        let (a, b) = (wells.add(), wells.add());
        assert_eq!((a, b), (1, 2));
        assert!(wells.activate(b));
        assert_eq!(wells.inactive().collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(wells.remove(b), Ok(1));
        assert!(wells.remove(0).is_err());
        assert_eq!(wells.remove(a), Ok(0));
        assert!(!wells.activate(a));
        assert_eq!(wells.add(), 3);
    }
}
