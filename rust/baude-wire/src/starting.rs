//! One way to start a session on a host, for everything that starts one: the app (New session, a draft moved to
//! another host, Meta's form) and the mesh's start_session tool. Each reaches the host by its own channel; what's
//! asked, what's done when the host is away, restarting or its answer's lost, and when to give up is here
//! (BaudeInternal#751: the app gave up in silence where the tool tried again).

use std::time::Duration;

use crate::types::{ErrorCode, Session, Start};

/// How long after one try the next is made.
pub const AGAIN: Duration = Duration::from_secs(2);

/// A start being made: asked under a key of its own, so one whose answer was lost is found, not made twice.
#[derive(Clone, Debug)]
pub struct Starting {
    request: Start,
    patience: Duration,
    any_account: bool,
    lost: bool,
}

/// What came of a try, short of a session.
#[derive(Clone, Debug, PartialEq)]
pub enum Came {
    /// There was no way to the host: why.
    Unreached(String),
    /// It was asked, and its answer never came: it may have started.
    Lost(String),
    /// The host said no: its words.
    Refused { error: String, code: Option<ErrorCode> },
}

/// What to do about it.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// Tried again, after AGAIN, or sooner if the host's known to be back.
    Again,
    /// Asked again at once: the request's changed to one the host takes.
    Now,
    /// Given up, for the reason that came.
    Failed(Came),
}

impl Starting {
    /// A start of request, under key (unless it has one), given up patience after it began if the host's not there.
    pub fn new(mut request: Start, key: String, patience: Duration) -> Self {
        request.start_key.get_or_insert(key);
        Self { request, patience, any_account: false, lost: false }
    }

    /// The subscription it names is a preference: a host that refuses it starts the session on its own default.
    pub fn any_account(mut self) -> Self {
        self.any_account = true;
        self
    }

    pub fn request(&self) -> &Start {
        &self.request
    }

    /// Whether a try's answer was lost: the host's sessions are looked at (started) before it's asked again.
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// The session a try whose answer was lost did start, among those the host lists.
    pub fn started<'a>(&self, listed: &'a [Session]) -> Option<&'a Session> {
        let key = self.request.start_key.as_deref().filter(|_| self.lost)?;
        listed.iter().find(|s| s.start_key.as_ref().and_then(Option::as_deref) == Some(key))
    }

    /// What to do after a try, since: how long ago the start began.
    pub fn after(&mut self, came: Came, since: Duration) -> Next {
        match &came {
            // (a host restarting: back in a while)
            Came::Refused { error, .. } if error.contains("host process is stopping") => {}
            Came::Refused { error, code } => {
                let named = self.request.account.as_deref().is_some_and(|a| !a.is_empty());
                if self.any_account && named && (error.contains("no subscription account") || *code == Some(ErrorCode::AccessDenied)) {
                    self.request.account = None;
                    return Next::Now;
                }
                return Next::Failed(came);
            }
            Came::Lost(_) => self.lost = true,
            Came::Unreached(_) => {}
        }
        if since + AGAIN > self.patience { Next::Failed(came) } else { Next::Again }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATE: Duration = Duration::from_secs(9);

    fn starting() -> Starting {
        let request = Start { account: Some("work".into()), ..Default::default() };
        Starting::new(request, "key".into(), Duration::from_secs(10))
    }

    fn refused(error: &str) -> Came {
        Came::Refused { error: error.into(), code: None }
    }

    #[test]
    fn away_or_restarting_is_tried_again_till_patience_runs_out() {
        for came in [Came::Unreached("no route".into()), Came::Lost("closed".into()), refused("this host process is stopping")] {
            assert_eq!(starting().after(came.clone(), Duration::ZERO), Next::Again);
            assert_eq!(starting().after(came.clone(), LATE), Next::Failed(came));
        }
    }

    #[test]
    fn a_refusal_is_said_at_once() {
        assert_eq!(starting().after(refused("not a folder here: /x"), Duration::ZERO), Next::Failed(refused("not a folder here: /x")));
        // (a subscription asked for by name is refused; one only preferred is let go of, once)
        let no = refused("no subscription account work here");
        assert_eq!(starting().after(no.clone(), Duration::ZERO), Next::Failed(no.clone()));
        let mut any = starting().any_account();
        assert_eq!(any.after(no.clone(), Duration::ZERO), Next::Now);
        assert_eq!(any.request().account, None);
        assert_eq!(any.after(no.clone(), Duration::ZERO), Next::Failed(no));
    }

    #[test]
    fn one_whose_answer_was_lost_is_found_by_its_key() {
        let mut s = starting();
        let listed = [Session { id: "other".into(), ..Default::default() }, Session { id: "mine".into(), start_key: Some(Some("key".into())), ..Default::default() }];
        assert!(s.started(&listed).is_none(), "nothing asked yet");
        s.after(Came::Lost(String::new()), Duration::ZERO);
        assert_eq!(s.started(&listed).map(|s| s.id.as_str()), Some("mine"));
        assert!(s.started(&listed[..1]).is_none());
    }
}
