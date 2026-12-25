//! The chat header's subscription picker: for a chat on Claude's, Codex's or
//! Antigravity's model whose host has more than one subscription for it, each one by its name (the CLI's own sign-in
//! first; Antigravity's only when signed in), the chat's own picked, disabled ones dimmed, one since removed listed as
//! that and picked till another is. Picking another goes on with the chat under it (accounts' use). What every head
//! draws; GTK and GPUI alike.
use crate::{
    copy::say,
    subscriptions::{ANTIGRAVITY_CLI, CODEX_CLI},
    wire::types::{Accounts, AccountsOp, AccountsReply, AccountsWhat, Session},
};

/// A choice's id: "" the CLI's own sign-in, else the account's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// Disabled on its host (nothing's started on it), or its limits used up: dimmed in the list, still pickable.
    pub dimmed: bool,
    /// The removed one the chat's on: shown, not to be picked.
    pub gone: bool,
}

/// What the picker shows: its choices and the one picked (an index into them).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Picker {
    pub choices: Vec<Choice>,
    pub picked: usize,
}

/// What a disabled subscription's listed under (accounts' usage_key).
fn key_of(program: &str, id: &str) -> String {
    match (id, program) {
        (id, _) if !id.is_empty() => id.to_owned(),
        (_, "claude") => String::new(),
        (_, "antigravity") => ANTIGRAVITY_CLI.into(),
        _ => CODEX_CLI.into(),
    }
}

/// The picker for chat (as its host lists it; None: a new chat's draft, picked: the draft's choice) on a model of
/// program ("claude", "codex", "antigravity"), its host's accounts as last listed. None: nothing to pick (another
/// provider's model, a Claude Desktop chat its host only lists, one subscription or none).
pub fn picker(program: &str, chat: Option<&Session>, draft_pick: Option<&str>, accounts: &AccountsReply) -> Option<Picker> {
    if !matches!(program, "claude" | "codex" | "antigravity") || chat.is_some_and(|c| c.taken_up == Some(false)) {
        return None;
    }
    let disabled = accounts.disabled.clone().unwrap_or_default();
    let cli = program != "antigravity" || accounts.antigravity_cli == Some(true);
    let mut choices: Vec<Choice> = Vec::new();
    if cli {
        choices.push(Choice { id: String::new(), label: say("subscriptions.cli_default", &[]), dimmed: false, gone: false });
    }
    for a in accounts.accounts.iter().flatten() {
        if crate::subscriptions::provider_str(a.provider) == program {
            choices.push(Choice { id: a.id.clone(), label: a.name.clone(), dimmed: false, gone: false });
        }
    }
    // (disabled on its host, or its limits used up as its host last read them: greyed;
    // still there to pick)
    let used_up = |key: &str| used_up(accounts, program, key);
    for c in &mut choices {
        let key = key_of(program, &c.id);
        c.dimmed = disabled.contains(&key) || used_up(&key);
    }
    let gone = chat.is_some_and(|c| c.account_gone == Some(true));
    let on = match chat {
        Some(c) => c.account.clone().flatten().map(|a| a.id).unwrap_or_default(),
        None => draft_pick.unwrap_or("").to_owned(),
    };
    // (the chat's own subscription disabled since its host listed them: as the chat says; not when it's on one since
    // removed, which isn't among them)
    if !gone
        && let Some(c) = chat
        && let Some(off) = c.account_disabled
        && let Some(choice) = choices.iter_mut().find(|ch| ch.id == on)
    {
        choice.dimmed = off;
    }
    if gone {
        choices.push(Choice { id: String::new(), label: say("subscriptions.removed_account", &[]), dimmed: false, gone: true });
    }
    if choices.len() < 2 {
        return None;
    }
    let picked = if gone { choices.len() - 1 } else { choices.iter().position(|c| c.id == on).unwrap_or(0) };
    Some(Picker { choices, picked })
}

/// Whether a subscription's limits are used up, as its host last read them.
fn used_up(accounts: &AccountsReply, program: &str, key: &str) -> bool {
    accounts.last_usage.as_ref().and_then(|last| last.get(key)).is_some_and(|reading| {
        crate::subscriptions::exhausted(&crate::subscriptions::limits_of(&reading.usage), program)
    })
}

/// Whether what's sent to a chat waits for its subscription (disabled, or used up till it resets): its host keeps it
/// queued, sent once the subscription's back, and each queued message shows a muted zzz (as an offline one's cloud).
pub fn asleep(chat: &Session, accounts: Option<&AccountsReply>) -> bool {
    if chat.account_disabled == Some(true) || crate::chat::exhausted(chat) {
        return true;
    }
    let Some(program) = chat.model.clone().flatten().as_deref().and_then(program_of) else { return false };
    let id = chat.account.clone().flatten().map(|a| a.id).unwrap_or_default();
    accounts.is_some_and(|a| used_up(a, program, &key_of(program, &id)))
}

/// The program a model value runs on for the picker: "claude", "codex" or "antigravity", or None for another
/// provider's (a value with another provider before a slash: ollama/…, mlx/…) or none known.
pub fn program_of(value: &str) -> Option<&'static str> {
    if value.is_empty() || (value.contains('/') && !value.starts_with("codex/") && !value.starts_with("antigravity/")) {
        return None;
    }
    Some(crate::models::program(value))
}

/// The chat goes on under the subscription id ("": the CLI's own sign-in) on its host (accounts' use).
pub fn use_msg(session: &str, id: &str) -> Accounts {
    Accounts {
        op: AccountsOp::default(),
        what: AccountsWhat::Use,
        session: Some(session.to_owned()),
        id: Some(id.to_owned()),
        ..crate::subscriptions::list_msg()
    }
}

/// The note said in the chat as it's moved (subscriptions.account_note).
pub fn moved_note(label: &str) -> String {
    say("subscriptions.account_note", &[("name", label.into())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(json: serde_json::Value) -> AccountsReply {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn two_claude_subscriptions_make_a_picker_one_does_not() {
        let r = reply(serde_json::json!({"op": "accounts", "what": "list", "accounts": [
            {"id": "a1", "provider": "claude", "name": "Fun Account", "kind": "token"},
            {"id": "c1", "provider": "codex", "name": "Work Codex", "kind": "token"}
        ], "disabled": ["a1"]}));
        let p = picker("claude", None, Some("a1"), &r).unwrap();
        assert_eq!(p.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["CLI default", "Fun Account"]);
        assert_eq!(p.picked, 1);
        assert!(p.choices[1].dimmed && !p.choices[0].dimmed);
        assert!(picker("codex", None, None, &r).is_some());
        let none = reply(serde_json::json!({"op": "accounts", "what": "list", "accounts": []}));
        assert!(picker("claude", None, None, &none).is_none());
        assert!(picker("ollama", None, None, &r).is_none());
        assert_eq!(program_of("ollama/llama3"), None);
        assert_eq!(program_of(""), None);
        assert_eq!(program_of("codex/gpt-6"), Some("codex"));
        assert_eq!(program_of("opus"), Some("claude"));
    }

    #[test]
    fn named_and_cli_choices_target_the_same_chat() {
        for program in ["claude", "codex"] {
            let accounts = reply(serde_json::json!({"op":"accounts","what":"list","accounts":[
                {"id":"work","provider":program,"name":"Work","kind":"token"}
            ]}));
            for id in ["work", ""] {
                let menu = picker(program, None, Some(id), &accounts).unwrap();
                assert_eq!(menu.choices.len(), 2);
                let msg = use_msg("draft", &menu.choices[menu.picked].id);
                assert_eq!(msg.session.as_deref(), Some("draft"));
                assert_eq!(msg.id.as_deref(), Some(id));
            }
        }
    }

    #[test]
    fn a_chat_waits_for_its_subscription_as_its_host_says() {
        let chat = |more: serde_json::Value| {
            let mut chat = serde_json::json!({"id": "c1", "model": "opus"});
            chat.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value::<Session>(chat).unwrap()
        };
        let now = crate::when::now();
        assert!(!asleep(&chat(serde_json::json!({})), None));
        assert!(asleep(&chat(serde_json::json!({"account_disabled": true})), None));
        // (its usage not read here yet: its host's word is enough)
        assert!(asleep(&chat(serde_json::json!({"account_exhausted": true, "account_resets": now + 600.0})), None));
        assert!(!asleep(&chat(serde_json::json!({"account_exhausted": true, "account_resets": now - 1.0})), None), "reset since");
    }

    #[test]
    fn a_chat_whose_first_message_waits_may_still_change_program() {
        let untold = |json: serde_json::Value| crate::chat::untold(&serde_json::from_value::<Session>(json).unwrap());
        assert!(untold(serde_json::json!({"id": "a", "draft": true})));
        assert!(untold(serde_json::json!({"id": "a", "draft": false, "size": 0, "state": "stopped"})), "its message waiting");
        assert!(!untold(serde_json::json!({"id": "a", "draft": false, "size": 0, "state": "working"})), "just given it");
        assert!(!untold(serde_json::json!({"id": "a", "draft": false, "size": 120, "state": "stopped"})));
        assert!(!untold(serde_json::json!({"id": "a"})), "a host that doesn't say");
    }

    #[test]
    fn a_used_up_subscription_is_greyed_as_a_disabled_one_is() {
        let r = reply(serde_json::json!({"op": "accounts", "what": "list", "accounts": [
            {"id": "a1", "provider": "claude", "name": "Fun Account", "kind": "token"}
        ], "last_usage": {
            "": {"read": 1, "usage": [{"key": "five_hour", "name": "5 hours", "percent": 40}]},
            "a1": {"read": 1, "usage": [{"key": "seven_day", "name": "7 days", "percent": 100}]}
        }}));
        let p = picker("claude", None, Some(""), &r).unwrap();
        assert!(!p.choices[0].dimmed, "the CLI's own, 40% used");
        assert!(p.choices[1].dimmed, "Fun Account, its week used up");
    }
}
