//! A box's draft, as its host keeps it (Python's drafts.py, ChatDraft): what's written in a box and not sent, the same
//! on every head that shows it. A chat's box keeps its in its session's meta (composer), an Inbox ask's box in the ask
//! (_draft); both written with draft_save and told the other heads as draft_changed. The last write wins; one written
//! before the draft's last send (its epoch less) isn't kept (stale_draft); one a send makes (sent) empties it and
//! starts the next epoch, once for each send.

use baude_wire::{constants, types as wire};

use crate::state::{now, number, shorten};

pub(crate) enum SaveOutcome {
    Saved {
        draft: wire::ChatDraft,
        keep: Option<wire::ChatDraft>,
    },
    Invalid,
    Stale {
        draft: wire::ChatDraft,
    },
}

/// (was: the draft kept now; d: a draft_save) -> typed outcome (Saved, Invalid, or Stale).
pub(crate) fn save(was: Option<&wire::ChatDraft>, d: &wire::DraftSave) -> SaveOutcome {
    if d.text.chars().count() > constants::DRAFT_CHARS_MAX as usize {
        return SaveOutcome::Invalid;
    }
    let empty = wire::ChatDraft::default();
    let was_ref = was.unwrap_or(&empty);
    let epoch = was_ref.epoch.as_ref().and_then(|e| e.as_i64()).unwrap_or(0);
    let sent = d.sent.as_ref().and_then(|o| o.as_deref());
    let was_sent = was_ref.sent.as_ref().and_then(|o| o.as_deref());
    if sent.is_some() && sent == was_sent {
        // (that send's own, made again: it's emptied it already)
        return SaveOutcome::Saved {
            draft: was_ref.clone(),
            keep: None,
        };
    }
    let Some(asked) = d.epoch.as_i64().filter(|&asked| asked >= epoch) else {
        return SaveOutcome::Stale {
            draft: was_ref.clone(),
        };
    };
    let next_rev = was_ref.rev.as_i64().unwrap_or(0).saturating_add(1);
    let next_epoch = asked.max(epoch).saturating_add(i64::from(sent.is_some()));
    let next_sent = sent
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| was_sent.map(str::to_owned));
    let head = d
        .head
        .as_ref()
        .and_then(|o| o.as_deref())
        .map(|s| shorten(s, 64));
    let draft = wire::ChatDraft {
        text: if sent.is_some() {
            String::new()
        } else {
            d.text.clone()
        },
        rev: next_rev.into(),
        epoch: Some(next_epoch.into()),
        sent: Some(next_sent),
        head: Some(head),
        at: Some(Some(number(now()))),
    };
    SaveOutcome::Saved {
        keep: Some(draft.clone()),
        draft,
    }
}
