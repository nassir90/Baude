//! The chat header's subscription picker (GTK's account dropdown): for a chat on Claude's,
//! Codex's or Antigravity's model whose host has more than one subscription for it, each by its name, the chat's own
//! picked, disabled ones dimmed; picking another goes on with the chat under it (accounts' use), said in a toast.
//! What it lists is client-core's (account_picker), the same as GTK's; a host's subscriptions asked for every
//! ACCOUNTS_S at most.

use std::time::{Duration, Instant};

use client_core::{
    account_picker::{self, Choice, Picker},
    copy::say,
    wire::types::AccountsReply,
};
use gpui::Context;

use super::Shell;

/// How long a host's list of subscriptions is taken as it is before it's asked for again.
const ACCOUNTS_S: u64 = 30;

impl Shell {
    /// Whether what's sent to the chat waits for its subscription (disabled, or used up till it resets): its host keeps
    /// it queued, sent once it's back (account_picker::asleep).
    pub(super) fn chat_asleep(&self, item: &client_core::state::HostItem, cx: &mut Context<Self>) -> bool {
        let Some(chat) = self.current().filter(|c| c.id == item.id).cloned() else { return false };
        let accounts = self.accounts_of(&item.host, cx);
        account_picker::asleep(&chat, accounts.as_ref())
    }

    /// A host's subscriptions as last listed, asked for again if that was ACCOUNTS_S ago (the header drawn again
    /// once it answers).
    fn accounts_of(&self, host: &str, cx: &mut Context<Self>) -> Option<AccountsReply> {
        let (fresh, kept) = match self.host_accounts.borrow().get(host) {
            Some((at, kept)) => (at.elapsed() < Duration::from_secs(ACCOUNTS_S), kept.clone()),
            None => (false, None),
        };
        if !fresh {
            self.host_accounts.borrow_mut().insert(host.to_owned(), (Instant::now(), kept.clone()));
            if let Some(client) = self.network.client(host) {
                let host = host.to_owned();
                let task = self.runtime.spawn(async move {
                    client.call::<_, AccountsReply>(&client_core::subscriptions::list_msg()).await
                });
                cx.spawn(async move |weak, cx| {
                    let Ok(Ok(reply)) = task.await else { return };
                    let _ = weak.update(cx, |this, cx| {
                        // (Antigravity's CLI still being looked for: asked again in a second, not in ACCOUNTS_S)
                        let at = if reply.antigravity_cli_pending == Some(true) {
                            Instant::now().checked_sub(Duration::from_secs(ACCOUNTS_S - 1)).unwrap_or_else(Instant::now)
                        } else {
                            Instant::now()
                        };
                        let pending = reply.antigravity_cli_pending == Some(true);
                        this.host_accounts.borrow_mut().insert(host, (at, Some(reply)));
                        cx.notify();
                        // (looked at again in a second: it's asked for again then)
                        if pending {
                            cx.spawn(async move |weak, cx| {
                                cx.background_executor().timer(Duration::from_millis(1100)).await;
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            })
                            .detach();
                        }
                    });
                })
                .detach();
            }
        }
        kept
    }

    /// The open chat's subscription picker, if there's one to pick from (or a New session draft's under another chat:
    /// the one it'll start on, its parent's at first).
    pub(super) fn account_picker(&self, cx: &mut Context<Self>) -> Option<Picker> {
        // (its host's own choice, below Host Write there)
        if self.held() {
            return None;
        }
        let value = self.model_value().unwrap_or_default();
        let program = account_picker::program_of(&value)?;
        if let (Some(item), Some(chat)) = (self.view.selected_chat.clone(), self.current().cloned()) {
            let accounts = self.accounts_of(&item.host, cx)?;
            // (moved here, not listed so yet: shown on the one it's moved to)
            let mut chat = chat;
            let listed = chat.account.clone().flatten().map(|a| a.id).unwrap_or_default();
            let moved = self.account_moved.borrow().get(&item).cloned();
            match moved {
                Some(to) if to == listed => {
                    self.account_moved.borrow_mut().remove(&item);
                }
                Some(to) => {
                    chat.account = Some(accounts.accounts.iter().flatten().find(|a| a.id == to).cloned());
                    chat.account_gone = Some(false);
                }
                None => {}
            }
            return account_picker::picker(program, Some(&chat), None, &accounts);
        }
        if self.view.selected_chat.is_some() {
            return None;
        }
        let child = self.new_child.clone()?;
        let accounts = self.accounts_of(&child.host, cx)?;
        account_picker::picker(program, None, Some(child.account.as_deref().unwrap_or("")), &accounts)
    }

    /// The chat goes on under the subscription picked (accounts' use), said in a toast; a New session draft's: the
    /// one it'll start on, nothing asked of its host yet.
    pub(super) fn use_account(&mut self, choice: Choice, cx: &mut Context<Self>) {
        self.menu = None;
        if choice.gone {
            return;
        }
        let Some(item) = self.view.selected_chat.clone() else {
            if let Some(child) = self.new_child.as_mut() {
                child.account = Some(choice.id.clone());
            }
            cx.notify();
            return;
        };
        let Some(client) = self.network.client(&item.host) else { return };
        let msg = account_picker::use_msg(&item.id, &choice.id);
        let task = self.runtime.spawn(async move { client.call::<_, AccountsReply>(&msg).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |this, cx| {
                let said = match reply {
                    Ok(Ok(r)) if r.error.is_none() => {
                        // (its host's list as it answered: the picker drawn from it, on the one it's moved to)
                        this.host_accounts.borrow_mut().insert(item.host.clone(), (Instant::now(), Some(r)));
                        this.child_drafts.account_selected(&item, &choice.id);
                        this.account_moved.borrow_mut().insert(item.clone(), choice.id.clone());
                        account_picker::moved_note(&choice.label)
                    }
                    Ok(Ok(r)) => r.error.unwrap_or_else(|| say("subscriptions.gone", &[])),
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.to_string(),
                };
                this.toast(said, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
