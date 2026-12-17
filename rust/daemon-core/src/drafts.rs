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

#[cfg(test)]
mod tests {
    use super::*;

    fn draft_save(text: &str, epoch: i64, sent: Option<&str>) -> wire::DraftSave {
        serde_json::from_value(serde_json::json!({"op": "draft_save", "text": text, "epoch": epoch, "sent": sent})).unwrap()
    }

    fn saved(out: SaveOutcome) -> wire::ChatDraft {
        match out {
            SaveOutcome::Saved { draft, .. } => draft,
            SaveOutcome::Invalid => panic!("invalid"),
            SaveOutcome::Stale { .. } => panic!("stale"),
        }
    }

    /// P512: the last write wins, each one a revision on.
    #[test]
    fn a_drafts_last_write_wins() {
        let one = saved(save(None, &draft_save("hel", 0, None)));
        let two = saved(save(Some(&one), &draft_save("hello", 0, None)));
        assert_eq!((two.text.as_str(), two.rev.as_i64()), ("hello", Some(2)));
    }

    /// P566: an Enter's send empties the box and starts the next epoch, once however often it's told; a write made
    /// before that send (an older epoch) never brings what was sent back (splashback).
    #[test]
    fn sent_text_never_comes_back_into_a_box() {
        let typed = saved(save(None, &draft_save("ship it", 0, None)));
        let sent = saved(save(Some(&typed), &draft_save("ship it", 0, Some("send-1"))));
        assert_eq!(sent.text, "");
        assert_eq!(sent.epoch.as_ref().and_then(|e| e.as_i64()), Some(1));
        let again = saved(save(Some(&sent), &draft_save("ship it", 0, Some("send-1"))));
        assert_eq!(again, sent, "the same send told again: as it was");
        assert!(matches!(save(Some(&sent), &draft_save("ship it", 0, None)), SaveOutcome::Stale { .. }), "a late write from before the send");
        let next = saved(save(Some(&sent), &draft_save("next", 1, None)));
        assert_eq!(next.text, "next");
        let too_long = "x".repeat(constants::DRAFT_CHARS_MAX as usize + 1);
        assert!(matches!(save(None, &draft_save(&too_long, 0, None)), SaveOutcome::Invalid));
    }
}
