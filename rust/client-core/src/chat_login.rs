//! Signing in to Claude in the chat, on the machine the chat runs on: claude auth login run
//! there by its host (wire's login, on a connection of its own: dropping it stops the sign-in), the page it gives
//! opened here, a code the page shows pasted back (login_code). What the card says is the chat's sign-in as its host
//! has it (ChatLogin, from its attach's answer and login_state), the same for every head, and what this head's own
//! sign-in has said meanwhile.

use baude_wire::types::{Account, AccountKind, AccountProvider, ChatLogin, ChatLoginState, Login, LoginCode, LoginEnd, LoginSaid, Where};

use crate::{
    copy::say,
    state::{AppState, HostItem},
    subscriptions::SignInCard,
};

/// The chat's sign-in as its host has it (a turn failed for want of it, one going on, done, failed), if any.
pub fn login_of(app: &AppState, item: &HostItem) -> Option<ChatLogin> {
    app.hosts.remotes.get(&item.host)?.attached.get(&item.id)?.login.clone().flatten()
}

/// The subscription a chat's on, as its host lists it: its program, and the account's id (None: the CLI's own sign-in).
/// A sign-in, and its card, is one subscription's: not shown once the chat's moved to another.
pub fn subscription_of(app: &AppState, item: &HostItem) -> Option<(&'static str, Option<String>)> {
    let chat = app.hosts.remotes.get(&item.host)?.chats.iter().find(|c| c.id == item.id)?;
    Some((crate::models::program(chat.model.as_ref().and_then(Option::as_deref).unwrap_or_default()), chat.account.clone().flatten().map(|a| a.id)))
}

/// The Claude account a chat's on, where that's one signed in to in place of the CLI's own sign-in: by its folder, or by a
/// token.
pub fn account_of(app: &AppState, item: &HostItem) -> Option<Account> {
    let chat = app.hosts.remotes.get(&item.host)?.chats.iter().find(|c| c.id == item.id)?;
    chat.account.clone().flatten().filter(|a| a.provider == AccountProvider::Claude && matches!(a.kind, AccountKind::Token | AccountKind::Folder))
}

/// Whether a chat whose sign-in was begun on one subscription (on) is on another now. Not listed, as its host's link is
/// down, or as it began: nothing to go by.
pub fn moved(on: &Option<(&'static str, Option<String>)>, now: &Option<(&'static str, Option<String>)>) -> bool {
    on.is_some() && now.is_some() && on != now
}

/// The host reports the first sentence of the sign-in error, capped at
/// 200 characters. Keep unrelated errors and all earlier turns visible.
pub fn replaces_error(last: Option<&crate::history::ChatBlock>, reason: Option<&str>) -> bool {
    let Some(crate::history::ChatBlock::ApiError(text)) = last else { return false };
    let Some(reason) = reason.map(str::trim).filter(|s| !s.is_empty()) else { return false };
    text.trim().strip_prefix(reason).is_some_and(|tail| {
        tail.is_empty() || tail.starts_with(char::is_whitespace) || reason.chars().count() == 200
    })
}

/// What this head's own sign-in hears.
#[derive(Debug)]
pub enum Heard {
    /// A line claude auth login wrote (the sign-in page's address among them).
    Line(String),
    /// It ended: signed in (who as, if claude auth status said), or why not.
    End(Result<Option<String>, String>),
}

/// A sign-in running on its own connection to the chat's host: dropping it closes that connection, which stops it.
pub struct ChatSignIn {
    client: crate::connection::Client,
    _connection: crate::connection::Connection,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ChatSignIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ChatSignIn {
    /// claude auth login run on the host at address for session (args: its own, --console …), what it says given to
    /// heard.
    pub async fn start(
        address: Where,
        session: Option<String>,
        args: Vec<String>,
        heard: tokio::sync::mpsc::UnboundedSender<Heard>,
    ) -> Result<Self, String> {
        let endpoint = crate::connection::Endpoint::try_from(address).map_err(|e| e.to_string())?;
        let connection = crate::connection::Connection::connect(&endpoint, &crate::connection::Identity::default())
            .await
            .map_err(|e| e.to_string())?;
        let client = connection.client.clone();
        let message = Login { op: Default::default(), req: None, trace: None, args: Some(args), session: Some(session) };
        let mut replies = client.stream(&message).await.map_err(|e| e.to_string())?;
        let task = tokio::spawn(async move {
            // (its last words: why it failed, when its end doesn't say (a nonzero exit))
            let mut last = String::new();
            loop {
                let Ok(frame) = replies.recv().await else {
                    let _ = heard.send(Heard::End(Err(say("host_status.connection_dropped", &[]))));
                    return;
                };
                match frame.op.as_str() {
                    "login_said" => {
                        if let Ok(said) = frame.decode::<LoginSaid>() {
                            if !said.line.trim().is_empty() {
                                last = said.line.trim().to_owned();
                            }
                            let _ = heard.send(Heard::Line(said.line));
                        }
                    }
                    "login_end" => {
                        let end = frame.decode::<LoginEnd>().ok();
                        let code = end.as_ref().and_then(|e| e.code.clone().flatten()).and_then(|c| c.as_i64());
                        let got = match (code, end) {
                            (Some(0), Some(end)) => Ok(end.who.flatten()),
                            (_, Some(end)) => Err(end.why.or((!last.is_empty()).then(|| last.clone())).unwrap_or_else(|| say("sign_in.failed", &[]))),
                            (_, None) => Err(say("sign_in.failed", &[])),
                        };
                        let _ = heard.send(Heard::End(got));
                        return;
                    }
                    "error" => {
                        let why = frame
                            .decode::<baude_wire::types::Error>()
                            .map(|e| e.error)
                            .unwrap_or_else(|_| say("host_status.no_answer", &[]));
                        let _ = heard.send(Heard::End(Err(why)));
                        return;
                    }
                    _ => {}
                }
            }
        });
        Ok(Self { client, _connection: connection, task })
    }

    /// The code the sign-in page showed, passed to it.
    pub async fn code(&self, code: &str) -> bool {
        let message = LoginCode { op: Default::default(), req: None, trace: None, code: code.trim().to_owned() };
        self.client.send(&message).await.is_ok()
    }
}

/// The card for a chat's sign-in as its host has it (no sign-in of this head's going on): None when there's nothing to
/// say. host: the other machine's name, None for this one's. account: the one the chat's on, if it isn't the CLI's own
/// sign-in: the card names it, as the phone's does. Its Sign in shown for needed and failed.
pub fn card_of(login: &ChatLogin, host: Option<&str>, account: Option<&Account>) -> SignInCard {
    let mut card = SignInCard::default();
    let on = |key: &str, here: &str| match host {
        Some(h) => say(key, &[("host", h.into())]),
        None => say(here, &[]),
    };
    match login.state {
        ChatLoginState::Needed => {
            card.title = if let Some(account) = account {
                let heading = match account.kind {
                    AccountKind::Token => "subscriptions.replace_heading",
                    _ => "subscriptions.sign_in_heading",
                };
                say(heading, &[("name", account.name.as_str().into())])
            } else if login.expired == Some(true) {
                on("sign_in.expired_on", "sign_in.expired")
            } else {
                on("sign_in.not_signed_in_on", "sign_in.not_signed_in")
            };
            card.body = login.reason.clone().flatten().map(|r| (r, None, String::new()));
            card.again = true;
        }
        ChatLoginState::SigningIn => {
            card.title = say("sign_in.signing_in", &[]);
            card.body = Some((say("sign_in.starting", &[]), None, String::new()));
            card.dim = true;
        }
        ChatLoginState::SignedIn => {
            // (a token isn't tried till the next message: it's said to be replaced, no more)
            let token = account.is_some_and(|a| a.kind == AccountKind::Token);
            card.title = say(if token { "subscriptions.token_saved" } else { "sign_in.signed_in" }, &[]);
            let who = login.who.clone().flatten().map(|w| say("sign_in.as_who", &[("who", w.as_str().into())]));
            card.body = Some((who.unwrap_or_default(), None, String::new()));
            card.done = true;
        }
        ChatLoginState::Failed => {
            card.title = say("sign_in.failed", &[]);
            card.body = login.reason.clone().flatten().map(|r| (r, None, String::new()));
            card.again = true;
            card.dim = true;
        }
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(state: ChatLoginState) -> ChatLogin {
        ChatLogin {
            state,
            method: None,
            url: None,
            code: None,
            port: None,
            opened: None,
            expired: None,
            reason: Some(Some("OAuth token has expired".into())),
            who: Some(Some("naza@example.com".into())),
            turn: None,
        }
    }

    #[test]
    fn an_accounts_card_names_it() {
        let account = |kind: &str| -> Account {
            serde_json::from_value(serde_json::json!({"id":"a","name":"Work","provider":"claude","kind":kind})).unwrap()
        };
        let title = |state, kind| card_of(&login(state), Some("Studio"), Some(&account(kind))).title;
        assert_eq!(title(ChatLoginState::Needed, "token"), say("subscriptions.replace_heading", &[("name", "Work".into())]));
        assert_eq!(title(ChatLoginState::Needed, "folder"), say("subscriptions.sign_in_heading", &[("name", "Work".into())]));
        assert_eq!(title(ChatLoginState::SignedIn, "token"), say("subscriptions.token_saved", &[]));
        assert_eq!(title(ChatLoginState::SignedIn, "folder"), say("sign_in.signed_in", &[]));
    }

    #[test]
    fn a_chat_not_listed_isnt_moved() {
        let (cli, work) = (Some(("claude", None)), Some(("claude", Some("work".to_owned()))));
        assert!(moved(&cli, &work) && moved(&work, &cli) && moved(&cli, &Some(("codex", None))));
        assert!(!moved(&work, &work) && !moved(&cli, &None) && !moved(&None, &work));
    }

    #[test]
    fn only_a_matching_trailing_login_error_is_replaced() {
        use crate::history::ChatBlock;
        let error = ChatBlock::ApiError("OAuth token has expired. Please sign in again.".into());
        let reason = Some("OAuth token has expired.");
        assert!(replaces_error(Some(&error), reason));
        assert!(!replaces_error(Some(&error), Some("OAuth token has expire")));
        assert!(!replaces_error(Some(&error), None));
        assert!(!replaces_error(Some(&ChatBlock::ApiError("API Error: 529".into())), reason));
        assert!(!replaces_error(Some(&ChatBlock::Reply("OAuth token has expired.".into())), reason));
    }

    #[test]
    fn what_the_card_says_for_each_state() {
        let needed = card_of(&login(ChatLoginState::Needed), Some("naza-cache"), None);
        assert!(needed.title.contains("naza-cache") && needed.again);
        let mut expired = login(ChatLoginState::Needed);
        expired.expired = Some(true);
        let expired = card_of(&expired, Some("Studio"), None);
        assert!(expired.title.contains("Studio") && expired.again && !expired.done);
        let starting = card_of(&login(ChatLoginState::SigningIn), None, None);
        assert!(!starting.again && !starting.done);
        let failed = card_of(&login(ChatLoginState::Failed), None, None);
        assert!(failed.again && !failed.done);
        let done = card_of(&login(ChatLoginState::SignedIn), None, None);
        assert!(done.done && done.body.unwrap().0.contains("naza@example.com"));
    }
}
