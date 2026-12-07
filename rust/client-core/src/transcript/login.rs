//! Signing in to Claude from a chat's sign-in card (chatinput.LoginCard, its host's sign-in: _HostLogin): claude auth
//! login run by the chat's host (hostlogin there), on a connection of its own to it, its lines heard as they come, a
//! pasted code passed on; letting go of it (Cancel) stops it there. What the card says as it goes is History's
//! (login_started, login_heard, login_checking, login_ended).

use serde_json::json;
use tokio::sync::mpsc;

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What a sign-in says as it goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A line claude auth login wrote.
    Said(String),
    /// It ended: why not (a problem), its exit code (0: signed in; -15: stopped), who it's signed in as.
    End { why: Option<String>, code: Option<i64>, who: Option<String> },
}

/// A line as the card reads it: its terminal escapes (a link's, a colour's) and claude's code prompt taken out
/// (hostlogin.ESCAPES; its prompt has no line break, so what it says next comes on the prompt's line).
pub fn clean(line: &str) -> String {
    let escapes = regex::Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[A-Za-z]").expect("regex");
    escapes.replace_all(line, "").replace("Paste code here if prompted > ", "").trim().to_owned()
}

/// The sign-in page's address in a line, if it has one.
pub fn page(line: &str) -> Option<String> {
    let url = regex::Regex::new(r"https://\S+").expect("regex");
    url.find(line).map(|m| m.as_str().trim_end_matches(['.', ',', ')']).to_owned())
}

/// A sign-in going on (its events come on the receiver start gives), a pasted code passed on. Dropped (Cancel), its connection's let go of, which
/// stops claude auth login on the host.
pub struct Signing {
    codes: mpsc::UnboundedSender<String>,
    _task: AbortOnDrop,
}

impl Signing {
    /// claude auth login started on the chat's host (key), for the chat there (session, whose sign-in its host moves
    /// as it goes), with claude auth login's arguments. Needs a Tokio runtime. None if the host isn't known here.
    pub fn start(
        network: &crate::network::Network,
        host: &str,
        session: Option<&str>,
        args: Vec<String>,
    ) -> Option<(Self, mpsc::UnboundedReceiver<Event>)> {
        let connect = network.connect_own(host)?;
        let (tx, events) = mpsc::unbounded_channel();
        let (codes, mut code_rx) = mpsc::unbounded_channel::<String>();
        let session = session.map(str::to_owned);
        let task = tokio::spawn(async move {
            let end = |why: String| Event::End { why: Some(why), code: None, who: None };
            let connection = match connect.await {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(end(e.to_string()));
                    return;
                }
            };
            let mut msg = json!({"op": "login", "args": args});
            if let Some(s) = &session {
                msg["session"] = s.clone().into();
            }
            let mut replies = match connection.client.request(msg).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(end(e.to_string()));
                    return;
                }
            };
            loop {
                tokio::select! {
                    got = replies.recv() => match got {
                        Ok(m) => match m["op"].as_str() {
                            Some("login_said") => {
                                let _ = tx.send(Event::Said(m["line"].as_str().unwrap_or_default().to_owned()));
                            }
                            Some("login_end") => {
                                let _ = tx.send(Event::End {
                                    why: m["why"].as_str().map(str::to_owned),
                                    code: m["code"].as_i64(),
                                    who: m["who"].as_str().map(str::to_owned),
                                });
                                return;
                            }
                            Some("error") => {
                                let _ = tx.send(end(m["error"].as_str().unwrap_or_default().to_owned()));
                                return;
                            }
                            _ => {}
                        },
                        Err(e) => {
                            let _ = tx.send(end(e.to_string()));
                            return;
                        }
                    },
                    Some(code) = code_rx.recv() => {
                        let _ = connection.client.notify(json!({"op": "login_code", "code": code})).await;
                    }
                }
            }
        });
        Some((Self { codes, _task: AbortOnDrop(task) }, events))
    }

    /// A code the page showed, passed to claude auth login. False if it's ended.
    pub fn paste(&self, code: &str) -> bool {
        !code.trim().is_empty() && self.codes.send(code.trim().to_owned()).is_ok()
    }
}

/// Signed in afresh: the chat's claude stopped by its host, to start again on its next message as it's signed in now
/// (windowremote.signed_in / restart_claude).
pub async fn restart(client: &crate::connection::Client, session: &str) -> Result<(), crate::connection::Error> {
    let mut replies = client.request(json!({"op": "stop", "session": session, "restart": true})).await?;
    let got = replies.recv().await?;
    match got["op"].as_str() {
        Some("error") => Err(crate::connection::Error::Protocol(got["error"].as_str().unwrap_or_default().to_owned())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_found_in_what_claude_says() {
        let line = "\x1b[2mBrowser didn't open? Use the url below:\x1b[0m https://claude.ai/oauth/authorize?code=1.";
        assert_eq!(page(&clean(line)).as_deref(), Some("https://claude.ai/oauth/authorize?code=1"));
        assert_eq!(clean("Paste code here if prompted > Login failed: bad code"), "Login failed: bad code");
    }
}
