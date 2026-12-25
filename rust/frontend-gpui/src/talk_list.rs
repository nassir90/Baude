//! A conversation's rows in a gpui list, which lays out only what's in sight: spliced as its blocks change, kept where
//! they are as an earlier page comes in front of them, and that page asked for as they're scrolled up to their top.
//! Baude's chats, its panes' and pages' subagents, its Meta's page, and Record's Meta.

use std::sync::Arc;

use client_core::{
    history::ChatBlock,
    network::Network,
    reader::{Earlier, Reading, ask_before},
    state::HostItem,
};
use gpui::{App, Context, Entity, ListAlignment, ListOffset, ListState, px};

use crate::chat_find::ChatFind;

/// A conversation's list: from its top, following its end as it grows.
pub fn new_list() -> ListState {
    let list = ListState::new(0, ListAlignment::Top, px(800.));
    list.set_follow_mode(gpui::FollowMode::Tail);
    list
}

/// A splice only makes sense against the rows the well previously
/// displayed. A changed backing count invalidates the measured ranges.
pub fn splice_rows(list: &ListState, old: usize, new: usize, head: usize, tail: usize) {
    if list.item_count() != old || (head == 0 && tail == 0) {
        list.reset(new);
    } else {
        list.splice(head..old - tail, new - tail - head);
    }
}

/// The rows of blocks as they were, those now: only what's changed between what's the same at the start and at the end
/// (by identity) spliced.
pub fn reshape_rows(list: &ListState, old: &[Arc<ChatBlock>], new: &[Arc<ChatBlock>]) {
    let head = old.iter().zip(new).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
    splice_rows(list, old.len(), new.len(), head, tail);
}

/// Rows made anew by reshape, an earlier page come in front: what's in sight stays, the same block counted from the end at
/// the same place, unless the list's following its end. (The splice alone slips where the first block held changed, a run
/// of calls joined across the page's edge.)
pub fn keep_in_sight(list: &ListState, reshape: impl FnOnce()) {
    let (old, top, following) = (list.item_count(), list.logical_scroll_top(), list.is_following_tail());
    reshape();
    if !following && old > 0 {
        let item_ix = list.item_count().saturating_sub(old.saturating_sub(top.item_ix));
        list.scroll_to(ListOffset { item_ix, offset_in_item: top.offset_in_item });
    }
}

/// Whether a transcript's scrolled near its top, or doesn't fill its view (its newest page short: it's still following
/// its end then): the page before what's held is wanted.
pub fn near_top(list: &ListState) -> bool {
    let unfilled = list.viewport_bounds().size.height > px(1.) && f32::from(list.max_offset_for_scrollbar().y) <= 1.;
    unfilled || !list.is_following_tail() && list.logical_scroll_top().item_ix <= 2
}

/// What a chat block's Markdown views are kept by: its kind and its first words (a reply still coming keeps them as it
/// grows), the same wherever in the list it's moved to.
fn block_key(block: &ChatBlock) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(block).hash(&mut h);
    match block {
        // Sender headers often exceed the prefix used for streaming replies.
        // Include the words so a later message cannot inherit Show more.
        ChatBlock::User(t) if t.starts_with("<baude-sender") => t.hash(&mut h),
        ChatBlock::User(t) | ChatBlock::StartPrompt { text: t, .. } | ChatBlock::Reply(t) | ChatBlock::Thinking(t) | ChatBlock::ApiError(t) => {
            t.chars().take(80).collect::<String>().hash(&mut h)
        }
        ChatBlock::Tool(t) => t.id.hash(&mut h),
        ChatBlock::Tools(run) => run.calls().next().map(|c| c.id.clone()).hash(&mut h),
        ChatBlock::Fold { title, text } => (title, text.chars().take(80).collect::<String>()).hash(&mut h),
        _ => {}
    }
    h.finish() as usize
}

/// Each block's key, one saying what another nearer the end says told apart by how many do, counted from the end (an
/// older page in front doesn't move it).
pub fn block_keys(blocks: &[Arc<ChatBlock>]) -> Vec<usize> {
    let mut seen: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut keys = vec![0usize; blocks.len()];
    for (i, block) in blocks.iter().enumerate().rev() {
        let base = block_key(block);
        let n = seen.entry(base).or_default();
        keys[i] = base ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        *n += 1;
    }
    keys
}

/// Whether the page before what's held is wanted: it's scrolled near the top, or its find's looking in it.
pub fn wants_earlier(list: &ListState, find: Option<&Entity<ChatFind>>, cx: &App) -> bool {
    near_top(list) || find.is_some_and(|find| find.read(cx).wants_earlier())
}

/// The page before what's held asked for, if it's to be (came: told whether it did); its find told if it can't be had.
pub fn ask_earlier<T: 'static>(
    earlier: Earlier,
    find: Option<&Entity<ChatFind>>,
    network: &Network,
    runtime: &tokio::runtime::Handle,
    cx: &mut Context<T>,
    came: impl FnOnce(&mut T, &HostItem, bool) + 'static,
) {
    let (item, before) = match earlier {
        Earlier::Ask { item, before } => (item, before),
        Earlier::Nothing => return,
        Earlier::Away => {
            if let Some(find) = find {
                find.update(cx, |find, cx| if find.wants_earlier() { find.not_read(cx) });
            }
            return;
        }
    };
    let (network, of) = (network.clone(), item.clone());
    let task = runtime.spawn(async move { ask_before(&network, &of, before).await });
    cx.spawn(async move |weak, cx| {
        let got = task.await.unwrap_or(false);
        let _ = weak.update(cx, |this, cx| {
            came(this, &item, got);
            cx.notify();
        });
    })
    .detach();
}

/// What's come of a transcript read apart from the window, then handed back (Reader::come).
pub fn read_apart<T: 'static>(reading: Reading, cx: &mut Context<T>, come: impl FnOnce(&mut T, Reading, &mut Context<T>) + 'static) {
    cx.spawn(async move |weak, cx| {
        let read = cx.background_executor().spawn(async move { reading.run() }).await;
        let _ = weak.update(cx, |this, cx| {
            come(this, read, cx);
            cx.notify();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_rows_preserve_the_tail_across_paging_and_recover_a_stale_count() {
        let list = ListState::new(4, ListAlignment::Top, px(800.));
        list.scroll_to(ListOffset { item_ix: 2, offset_in_item: px(3.) });
        splice_rows(&list, 4, 16, 0, 4);
        assert_eq!(list.item_count(), 16);
        assert_eq!(list.logical_scroll_top().item_ix, 14);
        splice_rows(&list, 16, 15, 14, 1);
        assert_eq!(list.item_count(), 15);
        list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        list.scroll_to(ListOffset { item_ix: 14, offset_in_item: px(0.) });
        assert_eq!(list.logical_scroll_top().item_ix, 14);
        // The pane's source now has fewer rows than GPUI measured.
        splice_rows(&list, 3, 4, 2, 0);
        assert_eq!(list.item_count(), 4);
        splice_rows(&list, 12, 2, 0, 2);
        assert_eq!(list.item_count(), 2);
    }

    #[test]
    fn a_page_come_in_front_leaves_whats_in_sight_where_it_is() {
        let said = |text: &str| Arc::new(ChatBlock::Reply(text.into()));
        let (first, kept) = (said("cut in two"), [said("b"), said("c")]);
        let old: Vec<_> = [first].into_iter().chain(kept.clone()).collect();
        let new: Vec<_> = (0..5).map(|n| said(&n.to_string())).chain([said("whole")]).chain(kept).collect();
        // (at the block that changed, its other half come with the page)
        let list = ListState::new(3, ListAlignment::Top, px(800.));
        list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(7.) });
        keep_in_sight(&list, || reshape_rows(&list, &old, &new));
        let top = list.logical_scroll_top();
        assert_eq!((list.item_count(), top.item_ix, top.offset_in_item), (8, 5, px(7.)));
    }

    #[test]
    fn sender_expansion_distinguishes_messages_with_the_same_header() {
        let header = format!("<baude-sender kind=\"chat\">{} </baude-sender>", "x".repeat(90));
        let first = ChatBlock::User(format!("{header}\n\nFirst message"));
        let next = ChatBlock::User(format!("{header}\n\nNext message"));
        assert_ne!(block_key(&first), block_key(&next));
    }
}
