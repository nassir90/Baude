//! The Git page (gitview.py, schema/ui/Git.panel.json): a branch's history as a log with lanes, what the branch
//! tracks and came from, the pull requests the chat touches, and a commit's card. Everything is read through the
//! chat's host (its git op: hostfiles.git, the whole page as gitread.gather reads it), so a chat on any host reads its
//! own folder. GitView is the page's state for one window; both frontends draw it and send the Asks it makes.

pub mod avatars;
pub mod lanes;
pub mod text;

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};

use baude_wire::{
    Integer,
    types::{
        Autofix, AutofixOp, AutofixReply, Branch as WireBranch, Commit as WireCommit, Dep,
        ErrorCode,
        Git as WireGit, GitFound, GitMade, GitOp, GitParent, GitReply as WireGitReply, GitWhat,
        GitWho, PullInfo, PullLink as WirePullLink,
    },
};
use serde::{Deserialize, Deserializer, Serialize};
// GitReply.files encodes heterogeneous [path, added|null, removed|null, renamed from|null] arrays.
use serde_json::Value;

use super::diff::Diff;
use crate::{connection::Client, copy::say};
use lanes::LaneRow;
use text::{Line, Mark, Text, plain};

// ------------------------------------------------------------------------------------------------- what's read --

fn nullable<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A commit in the log (gitread.git_log).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Commit {
    pub sha: String,
    #[serde(deserialize_with = "nullable")]
    pub parents: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub author: String,
    #[serde(deserialize_with = "nullable")]
    pub email: String,
    pub at: i64,
    pub ct: i64,
    #[serde(deserialize_with = "nullable")]
    pub refs: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub subject: String,
    /// What the log calls it (git_title: a merged pull request's name).
    #[serde(deserialize_with = "nullable")]
    pub title: String,
    pub files: u64,
    pub added: u64,
    pub removed: u64,
    /// Who made it with its author.
    pub co: Vec<Who>,
}

/// Someone on a commit or a pull request beside its author.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Who {
    pub name: String,
    pub email: String,
    /// Their GitHub account, where it's been said.
    pub login: Option<String>,
}

impl Who {
    /// Their page on GitHub, where their account's known.
    pub fn profile(&self) -> Option<String> {
        self.login.as_deref().or_else(|| avatars::github_login(&self.email)).map(|login| format!("https://github.com/{login}"))
    }

    fn all(from: Option<&[GitWho]>) -> Vec<Self> {
        let one = |w: &GitWho| Self { name: w.name.clone().unwrap_or_default(), email: w.email.clone().unwrap_or_default(), login: None };
        from.unwrap_or_default().iter().map(one).collect()
    }
}

/// A branch to choose from (git_checkouts', git_remote_branches', with git_branch_list's touched).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Branch {
    #[serde(deserialize_with = "nullable")]
    pub rev: String,
    pub name: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    pub sha: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub gone: bool,
    pub worktree: Option<String>,
    pub remote: bool,
    pub touched: bool,
}

/// The branch the one shown came from (git_parent_branch).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Parent {
    pub name: String,
    pub base: String,
    pub ahead: u64,
    pub behind: u64,
}

/// A pull request (lookupgit.pull_info): its state open, draft, changes, merged or closed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Pull {
    pub number: u64,
    #[serde(deserialize_with = "nullable")]
    pub title: String,
    pub state: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub url: String,
    pub head: Option<String>,
}

/// What a pull request says (git pull).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullPage {
    /// Its author's GitHub login.
    pub author: String,
    /// When it was opened, epoch seconds.
    pub at: i64,
    /// The branch it's to be merged into.
    pub base: String,
    /// Markdown.
    pub body: String,
    /// Who else made its commits.
    pub co: Vec<Who>,
}

impl PullPage {
    /// Whoever opened it, by their account (its picture's found by it).
    pub fn opener(&self) -> Who {
        Who { name: self.author.clone(), email: format!("{}@users.noreply.github.com", self.author), login: None }
    }
}

/// A commit this chat's own commands made.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Made {
    #[serde(deserialize_with = "nullable")]
    pub sha: String,
    #[serde(deserialize_with = "nullable")]
    pub subject: String,
    pub tool_use_id: Option<String>,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub sha: String,
    pub merge: Option<String>,
}

/// A pull request a reply names: by link (its repository), or a bare #12 (None: the chat's repository's).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct PullLink {
    pub repo: Option<String>,
    pub number: u64,
}

/// The page's whole read (git page: gitread.gather as the host answers it).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PageRead {
    pub top: Option<String>,
    pub folder: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub branches: Vec<Branch>,
    #[serde(deserialize_with = "nullable")]
    pub picked: Vec<String>,
    pub rev: Option<String>,
    pub mine: Option<String>,
    pub branch: Option<Branch>,
    pub parent: Option<Parent>,
    #[serde(deserialize_with = "nullable")]
    pub commits: Vec<Commit>,
    #[serde(deserialize_with = "nullable")]
    pub own: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub theirs: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub revs: Vec<String>,
    pub repo: Option<String>,
    pub every: bool,
    pub fetched: Option<bool>,
    pub found: Option<Found>,
    pub more: bool,
    #[serde(deserialize_with = "nullable")]
    pub made: Vec<Made>,
    #[serde(deserialize_with = "nullable")]
    pub heads: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub opened: Vec<u64>,
    #[serde(deserialize_with = "nullable")]
    pub links: Vec<PullLink>,
    pub prs: Option<Vec<Pull>>,
    pub error: Option<String>,
    pub missing: Option<Dep>,
}

/// A file a commit changed: lines added and removed, None for a binary file's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct FileChange {
    pub path: String,
    /// What it was called, if the commit renamed it.
    pub was: Option<String>,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

impl FileChange {
    /// Its path, after the one it was renamed from.
    pub fn named(&self) -> String {
        self.was.as_ref().map_or_else(|| self.path.clone(), |was| format!("{was} → {}", self.path))
    }
}

/// A commit's card (git card: git_commit_card, the branches that have it, its page on GitHub; GitHub's part after).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    pub sha: String,
    #[serde(deserialize_with = "nullable")]
    pub parents: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub author: String,
    #[serde(deserialize_with = "nullable")]
    pub email: String,
    pub at: i64,
    pub ct: i64,
    #[serde(deserialize_with = "nullable")]
    pub committer: String,
    #[serde(deserialize_with = "nullable")]
    pub message: String,
    pub co: Vec<Who>,
    pub files: Vec<FileChange>,
    pub more_files: bool,
    pub on: Option<Vec<String>>,
    #[serde(deserialize_with = "nullable")]
    pub remotes: Vec<String>,
    pub url: Option<String>,
    pub login: Option<String>,
    /// GitHub's part (gh signed in): the pull requests that have it.
    pub prs: Option<Vec<Pull>>,
}

fn int_i64(n: Option<&Integer>) -> i64 {
    n.and_then(|v| v.as_i64()).unwrap_or(0)
}

fn int_u64(n: Option<&Integer>) -> u64 {
    int_i64(n).max(0) as u64
}

impl Commit {
    fn from_wire(c: &WireCommit) -> Self {
        Self {
            sha: c.sha.clone().unwrap_or_default(),
            parents: c.parents.clone().unwrap_or_default(),
            author: c.author.clone().unwrap_or_default(),
            email: c.email.clone().unwrap_or_default(),
            at: int_i64(c.at.as_ref()),
            ct: int_i64(c.ct.as_ref()),
            refs: c.refs.clone().unwrap_or_default(),
            subject: c.subject.clone().unwrap_or_default(),
            title: c.title.clone().unwrap_or_default(),
            files: int_u64(c.files.as_ref()),
            added: int_u64(c.added.as_ref()),
            removed: int_u64(c.removed.as_ref()),
            co: Who::all(c.co.as_deref()),
        }
    }
}

impl Branch {
    fn from_wire(b: &WireBranch) -> Self {
        Self {
            rev: b.rev.clone().unwrap_or_default(),
            name: b.name.clone().flatten(),
            label: b.label.clone().unwrap_or_default(),
            sha: b.sha.clone().flatten(),
            upstream: b.upstream.clone().flatten(),
            ahead: int_u64(b.ahead.as_ref()),
            behind: int_u64(b.behind.as_ref()),
            gone: b.gone.unwrap_or(false),
            worktree: b.worktree.clone().flatten(),
            remote: b.remote.unwrap_or(false),
            touched: b.touched.unwrap_or(false),
        }
    }
}

impl Parent {
    fn from_wire(p: &GitParent) -> Self {
        Self {
            name: p.name.clone().unwrap_or_default(),
            base: p.base.clone().unwrap_or_default(),
            ahead: int_u64(p.ahead.as_ref()),
            behind: int_u64(p.behind.as_ref()),
        }
    }
}

impl Pull {
    fn from_wire(p: &PullInfo) -> Self {
        Self {
            number: int_u64(p.number.as_ref()),
            title: p.title.clone().unwrap_or_default(),
            state: p.state.clone(),
            url: p.url.clone().unwrap_or_default(),
            head: p.head.clone().flatten(),
        }
    }
}

impl Made {
    fn from_wire(m: &GitMade) -> Self {
        Self {
            sha: m.sha.clone().unwrap_or_default(),
            subject: m.subject.clone().unwrap_or_default(),
            tool_use_id: m.tool_use_id.clone(),
            branch: m.branch.clone().flatten(),
        }
    }
}

impl Found {
    fn from_wire(f: &GitFound) -> Self {
        Self {
            sha: f.sha.clone().unwrap_or_default(),
            merge: f.merge.clone().flatten(),
        }
    }
}

impl PullLink {
    fn from_wire(l: &WirePullLink) -> Self {
        Self {
            repo: l.repo.clone().flatten(),
            number: int_u64(l.number.as_ref()),
        }
    }
}

impl PageRead {
    fn from_wire(r: WireGitReply) -> Self {
        Self {
            top: r.top,
            folder: r.folder,
            branches: r
                .branches
                .unwrap_or_default()
                .iter()
                .map(Branch::from_wire)
                .collect(),
            picked: r.picked.unwrap_or_default(),
            rev: r.rev,
            mine: r.mine.flatten(),
            branch: r.branch.as_ref().map(Branch::from_wire),
            parent: r.parent.flatten().as_ref().map(Parent::from_wire),
            commits: r
                .commits
                .unwrap_or_default()
                .iter()
                .map(Commit::from_wire)
                .collect(),
            own: r.own.unwrap_or_default(),
            theirs: r.theirs.unwrap_or_default(),
            revs: r.revs.unwrap_or_default(),
            repo: r.repo.flatten(),
            every: r.every.unwrap_or(false),
            fetched: r.fetched.flatten(),
            found: r.found.flatten().as_ref().map(Found::from_wire),
            more: r.more.unwrap_or(false),
            made: r
                .made
                .unwrap_or_default()
                .iter()
                .map(Made::from_wire)
                .collect(),
            heads: r.heads.unwrap_or_default(),
            opened: r
                .opened
                .unwrap_or_default()
                .iter()
                .map(|n| int_u64(Some(n)))
                .collect(),
            links: r
                .links
                .unwrap_or_default()
                .iter()
                .map(PullLink::from_wire)
                .collect(),
            prs: r
                .prs
                .flatten()
                .map(|v| v.iter().map(Pull::from_wire).collect()),
            error: r.error,
            missing: r.missing,
        }
    }
}

impl Card {
    fn from_wire(r: &WireGitReply) -> Self {
        let files = r
            .files
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|f| {
                // Wire schema `GitReply.files` encodes `[path, added|null, removed|null, renamed from|null]` as
                // heterogeneous JSON arrays.
                Some(FileChange {
                    path: f.first()?.as_str()?.to_owned(),
                    was: f.get(3).and_then(Value::as_str).map(str::to_owned),
                    added: f.get(1).and_then(Value::as_u64),
                    removed: f.get(2).and_then(Value::as_u64),
                })
            })
            .collect();
        Self {
            sha: r.sha.clone().unwrap_or_default(),
            parents: r.parents.clone().unwrap_or_default(),
            author: r.author.clone().unwrap_or_default(),
            email: r.email.clone().unwrap_or_default(),
            at: int_i64(r.at.as_ref()),
            ct: int_i64(r.ct.as_ref()),
            committer: r.committer.clone().unwrap_or_default(),
            message: r.message.clone().unwrap_or_default(),
            co: Who::all(r.co.as_deref()),
            files,
            more_files: r.more_files.unwrap_or(false),
            on: r.on.clone(),
            remotes: r.remotes.clone().unwrap_or_default(),
            url: r.url.clone().flatten(),
            login: r.login.clone().flatten(),
            prs: r
                .prs
                .clone()
                .flatten()
                .map(|v| v.iter().map(Pull::from_wire).collect()),
        }
    }
}

// ----------------------------------------------------------------------------------------------- per chat --

/// What the Git page keeps per chat while another's shown (P141, GitPage.keep): the branches shown (following the
/// ones it touched, or picked), the folder pinned (a link's other repository), every branch or not, the merges opened,
/// the commit in the dock, how many commits were read and where the log was scrolled.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatGit {
    pub follow: bool,
    pub branches: Option<Vec<String>>,
    pub folder: Option<String>,
    pub every_branch: bool,
    pub opened: BTreeMap<String, Vec<Commit>>,
    pub opened_for: Option<(Vec<String>, bool)>,
    /// The commit picked (None: the branch's latest, whichever it comes to be).
    pub commit: Option<String>,
    /// The pull request in the dock, over the commit, and its repository.
    pub pull: Option<(Option<String>, Pull)>,
    /// The commit's dock closed.
    pub closed: bool,
    pub count: usize,
    pub scrolled: ScrolledTo,
}

/// Chats whose page is kept as it was left, at most (GIT_KEPT_CHATS): the one left longest ago goes first.
pub const KEPT_CHATS: usize = 50;
/// A page of the log (GIT_LOG_LIMIT).
pub const LOG_STEP: usize = 50;
/// A merge's own commits shown when it's opened (GIT_MERGE_LIMIT).
pub const MERGE_LIMIT: usize = 200;
/// Seconds a card's branches and pull requests are shown before they're read again (GIT_CARD_FRESH).
pub const CARD_FRESH: Duration = Duration::from_secs(120);
/// Commits' diffs kept, the last shown.
const DIFFS_KEPT: usize = 8;

// ---------------------------------------------------------------------------------------------- the page --

/// A one-shot navigation request from a palette or a text link.
#[derive(Clone, Debug)]
pub struct Revision {
    pub rev: Option<String>,
    pub sha: Option<String>,
    pub folder: Option<String>,
}

/// What the page is for: the open chat (its host, its id), and the folder it works in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Target {
    pub host: String,
    pub session: Option<String>,
    pub folder: Option<String>,
}

/// A typed wire request the Git page sends to a host.
#[derive(Clone, Debug)]
pub enum GitRequest {
    Git(Box<WireGit>),
    Autofix(Autofix),
}

/// A typed reply returned for a `GitRequest`.
#[derive(Clone, Debug)]
pub enum GitReply {
    Git(Box<WireGitReply>),
    Autofix(AutofixReply),
    Error(String),
}

impl GitRequest {
    /// Send the request over `client`, decoding the wire reply into `GitReply`.
    pub async fn send(&self, client: &Client) -> GitReply {
        match self {
            GitRequest::Git(req) => match client
                .call_or_error::<_, WireGitReply>(req.as_ref())
                .await
            {
                Ok(Ok(reply)) => GitReply::Git(Box::new(reply)),
                // (a host from before pull requests could be read here)
                Ok(Err(err)) if req.what == Some(GitWhat::Pull) && err.code == Some(ErrorCode::InvalidDataType) => {
                    GitReply::Error(say("git.host_too_old", &[]))
                }
                Ok(Err(err)) => GitReply::Error(err.error),
                Err(e) => GitReply::Error(e.to_string()),
            },
            GitRequest::Autofix(req) => match client.call_or_error::<_, AutofixReply>(req).await {
                Ok(Ok(reply)) => GitReply::Autofix(reply),
                Ok(Err(err)) => GitReply::Error(err.error),
                Err(e) => GitReply::Error(e.to_string()),
            },
        }
    }
}

fn git_req(what: GitWhat) -> WireGit {
    WireGit {
        op: GitOp::Value,
        req: None,
        trace: None,
        cwd: None,
        number: None,
        what: Some(what),
        rev: None,
        limit: None,
        skip: None,
        sha: None,
        path: None,
        session: None,
        revs: None,
        follow: None,
        every: None,
        first_parent: None,
        fetch: None,
        then: None,
        repo: None,
        head: None,
        people: None,
        fresh: None,
        github: None,
    }
}

/// A repository's pull requests (repo: owner/name; None, folder's own) as folder's host last read them, and whose they
/// are; None where it can't read them (no gh, or signed out).
pub(crate) async fn pulls_of(client: &Client, folder: &str, repo: Option<&str>) -> Result<(Option<String>, Option<Vec<Pull>>), String> {
    let request = WireGit { cwd: Some(folder.to_owned()), repo: repo.map(str::to_owned), ..git_req(GitWhat::Pulls) };
    let reply: WireGitReply = client.call(&request).await.map_err(|e| e.to_string())?;
    if let Some(why) = reply.error {
        return Err(why);
    }
    Ok((reply.repo.flatten(), reply.prs.flatten().map(|prs| prs.iter().map(Pull::from_wire).collect())))
}

/// A request to the chat's host, and what it's for.
#[derive(Clone, Debug)]
pub struct Ask {
    pub host: String,
    pub request: GitRequest,
    pub token: Token,
}

#[derive(Clone, Debug)]
pub struct Token {
    round: u64,
    /// Where it was read.
    place: Place,
    doing: Doing,
}

/// A host, and a folder on it.
type Place = (String, String);

#[derive(Clone, Debug)]
enum Doing {
    Page(bool),
    Pulls,
    Card(String),
    CardGithub(String),
    /// What a pull request says: its repository, its number.
    Pull(Option<String>, u64),
    More,
    Merge(String),
    /// A commit's diff, or a file's in it (its path).
    Diff(String, Option<String>),
    Autofix(bool),
}

/// What the page shows: the log (a commit's dock under it), or that git isn't there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shown {
    #[default]
    List,
    Missing,
}

/// The pull request in the dock: what it says once it's read (else why it couldn't be).
#[derive(Clone, Debug, Default)]
pub struct PullView {
    /// The repository it's one of (owner/name): a number's another pull request in another.
    pub repo: Option<String>,
    pub pull: Pull,
    pub page: Option<Result<Arc<PullPage>, String>>,
    /// When its host was last asked: a page read again at each of a chat's steps doesn't ask again each time.
    asked: Option<Instant>,
}

impl PullView {
    /// Under its title: where it stands, how long ago it was opened, the branch it's from and the one it's to go
    /// into.
    pub fn about(&self) -> String {
        let page = self.page.as_ref().and_then(|p| p.as_ref().ok());
        let opened = page.filter(|p| p.at > 0).map(|p| text::time_ago(p.at, text::now()));
        // (a fork's has no branch of this repository's to name)
        let into = page.filter(|p| !p.base.is_empty()).map(|p| match self.pull.head.as_deref() {
            Some(head) => say("git.pull_into", &[("head", head.into()), ("base", p.base.as_str().into())]),
            None => say("git.pull_into_base", &[("base", p.base.as_str().into())]),
        });
        let all = [text::pr_state(self.pull.state.as_deref()), opened, into];
        all.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

/// What the dock shows of its commit: a file's diff, or what the commit says and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tab {
    /// A file, by its path.
    File(String),
    /// Every file, one after another.
    All,
    /// What it says and what it changed.
    Commit,
}

/// The commit in the dock: being read (card None), not there (error), or read.
#[derive(Clone, Debug, Default)]
pub struct CardView {
    pub sha: String,
    pub card: Option<Card>,
    pub error: Option<String>,
    /// What's opened of it (None: what it says and what it changed).
    pub tab: Option<Tab>,
    /// Its whole diff (its own words if it couldn't be read).
    pub diff: Option<Result<Arc<Diff>, String>>,
    /// The diffs of files its whole one was cut short before the end of, by path.
    pub alone: HashMap<String, Option<Result<Arc<Diff>, String>>>,
}

/// A commit's files by the folder they're in ("" at the top), each its place among them: folders and files in git's
/// order.
pub fn folders(files: &[FileChange]) -> Vec<(&str, Vec<usize>)> {
    let mut all: Vec<(&str, Vec<usize>)> = Vec::new();
    for (n, file) in files.iter().enumerate() {
        let folder = super::diff::name_and_folder(&file.path).1;
        match all.iter_mut().find(|(f, _)| *f == folder) {
            Some((_, inside)) => inside.push(n),
            None => all.push((folder, vec![n])),
        }
    }
    all
}

/// What the dock draws of its commit.
#[derive(Clone, Debug)]
pub enum Pane {
    Reading,
    /// The commit's message, who and when, where it is.
    Commit,
    /// A file with no lines to show, and why (binary, only renamed, empty); or that the diff couldn't be read.
    Said(String),
    /// A file's rows: the diff it's in, which of its files.
    File(Arc<Diff>, usize),
    /// Every file's.
    All(Arc<Diff>),
}

impl CardView {
    /// The tab shown.
    pub fn tab(&self) -> Tab {
        self.tab.clone().unwrap_or(Tab::Commit)
    }

    /// The whole diff's part for a file, if it has all of it.
    fn part(&self, path: &str) -> Option<(&Arc<Diff>, usize)> {
        let diff = self.diff.as_ref()?.as_ref().ok()?;
        let at = diff.files.iter().position(|f| f.path == path)?;
        (!diff.cut || at + 1 < diff.files.len()).then_some((diff, at))
    }

    /// Whether a file's to be read on its own: the whole diff was cut short before its end.
    fn wants(&self, path: &str) -> bool {
        matches!(&self.diff, Some(Ok(d)) if d.cut) && self.part(path).is_none() && !self.alone.contains_key(path)
    }

    pub fn pane(&self) -> Pane {
        if self.card.is_none() {
            return self.error.clone().map_or(Pane::Reading, Pane::Said);
        }
        let path = match self.tab() {
            Tab::Commit => return Pane::Commit,
            Tab::All => {
                return match &self.diff {
                    None => Pane::Reading,
                    Some(Err(why)) => Pane::Said(why.clone()),
                    Some(Ok(diff)) if diff.files.is_empty() => Pane::Said(say("git.no_lines", &[])),
                    Some(Ok(diff)) => Pane::All(Arc::clone(diff)),
                };
            }
            Tab::File(path) => path,
        };
        let alone = self.alone.get(&path);
        let (diff, at) = match (self.part(&path), alone, &self.diff) {
            (Some((diff, at)), ..) => (Arc::clone(diff), at),
            (None, Some(Some(Ok(diff))), _) if !diff.files.is_empty() => (Arc::clone(diff), 0),
            (None, Some(Some(Err(e))), _) | (None, None, Some(Err(e))) => return Pane::Said(e.clone()),
            (None, Some(None), _) | (None, None, None) => return Pane::Reading,
            _ => return Pane::Said(say("git.no_lines", &[])),
        };
        let file = &diff.files[at];
        match (&file.was, file.rows.is_empty()) {
            (_, false) => Pane::File(diff, at),
            _ if file.binary => Pane::Said(say("git.binary_file", &[])),
            (Some(was), _) => Pane::Said(say("git.only_renamed", &[("was", was.as_str().into())])),
            _ => Pane::Said(say("git.no_lines", &[])),
        }
    }
}

/// A commit or branch named elsewhere (a Signal link): hover lights its row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitRef {
    Commit { sha: String, repo: Option<String> },
    Branch { name: String, repo: Option<String> },
}

/// One row of the log as drawn.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LogRow {
    pub commit: Commit,
    pub lane: LaneRow,
    /// A merge in a branch's own history: its ▸ (opened: ▾).
    pub merge: bool,
    pub opened: bool,
    /// A commit the branch's parent has that it hasn't: drawn faint.
    pub dim: bool,
    /// One of the branch's own commits: its text a little heavier.
    pub own: bool,
    pub made: Option<Made>,
    /// What names it: its pull requests' pills, then its branches and tags.
    pub refs: Vec<Mark>,
    /// The pull request a merge brought in (#12), said before its title.
    pub number: Option<String>,
    pub title: String,
    /// How long ago, in short.
    pub when: String,
    pub tip: String,
}

/// Co-authors pictured beside an author, at most.
pub const PICTURED: usize = 2;

/// The log as drawn: its rows, and how many lanes across they take.
#[derive(Debug, Default)]
pub struct Log {
    pub rows: Vec<LogRow>,
    pub cols: usize,
    /// The most people a row's author is pictured with (PICTURED at most).
    pub beside: usize,
}

/// Where a log's scrolled to: the row at its top, and how far into it (px).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrolledTo {
    pub row: usize,
    pub into: f32,
}

/// A row of the branch list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BranchRow {
    pub rev: String,
    pub label: String,
    /// The chat's checkout's own.
    pub mine: bool,
    pub picked: bool,
    /// Commits it has that what it tracks hasn't, and the other way.
    pub ahead: u64,
    pub behind: u64,
    pub tip: String,
}

/// What's listed beside the log: the branches to choose from, those the chat touched first, and the pull requests it
/// touches with their tooltips.
#[derive(Debug, Default)]
pub struct Lists {
    pub branches: Vec<BranchRow>,
    pub pulls: Vec<(Pull, String)>,
}

/// Where the branch shown stands beside another: the one it came from, or what it tracks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Standing {
    pub ahead: u64,
    pub behind: u64,
    pub of: String,
    /// What it tracks is gone from the remote.
    pub gone: bool,
}

#[derive(Default)]
pub struct GitView {
    target: Option<Target>,
    round: u64,
    /// Showing the branches the chat touched (as it goes on), not ones picked.
    pub follow: bool,
    pub revs: Option<Vec<String>>,
    /// Another repository's folder (a link's), shown till the chat changes.
    pub pinned: Option<String>,
    pub every: bool,
    pub reading: bool,
    /// The refresh button's fetch, being done (its icon turns).
    pub fetching: bool,
    pub page: Option<PageRead>,
    /// The host's words when the page couldn't be read at all.
    pub failed: Option<String>,
    pub commits: Vec<Commit>,
    pub more: bool,
    pub opened: BTreeMap<String, Option<Vec<Commit>>>,
    opened_for: Option<(Vec<String>, bool)>,
    /// The repository's pull requests as GitHub last said (None: not known).
    pub pulls: Option<Vec<Pull>>,
    /// The branch's own pull request (gh signed in).
    pub pr: Option<Pull>,
    /// {email: picture URL} the repository's recent commits say (gh signed in).
    pub people: HashMap<String, String>,
    pub shown: Shown,
    /// The commit in the dock.
    pub card: Option<CardView>,
    /// A pull request picked: in the dock, in the commit's place.
    pub pull: Option<PullView>,
    /// By host, repository and number: what each said and where it stood, when.
    pull_pages: HashMap<(String, Option<String>, u64), (Arc<PullPage>, Pull, Instant)>,
    /// The commit picked for it (None: the branch's latest).
    picked: Option<String>,
    /// The dock closed, till a commit's picked.
    closed: bool,
    cards: HashMap<(Place, String), (Card, Instant)>,
    diffs: Vec<((Place, String), Arc<Diff>)>,
    /// The log's to be scrolled to the commit in the dock, once (a link asked for it).
    pub scroll_found: bool,
    highlight_after: Option<String>,
    then: Option<String>,
    /// The row a link in the chat points at, lit.
    pub hover: Option<String>,
    view_wanted: Option<(usize, ScrolledTo)>,
    /// Where the log was scrolled when its chat was left: scrolled back once it's drawn (the frontend takes it).
    pub scroll_wanted: Option<ScrolledTo>,
    /// Where the log is scrolled (the frontend says, for keep).
    pub scroll: ScrolledTo,
    /// The pull requests' list's scroll goes back to its top (another chat or checkout).
    pub pulls_top: bool,
    pulls_for: Option<(Option<String>, Option<String>, Option<String>)>,
    /// What's to be said in a toast (the frontend takes them).
    pub toasts: Vec<String>,
    kept: Vec<((String, String), (Option<String>, ChatGit))>,
    pub autofix_asking: bool,
    /// What the chat was last seen doing (its state and prompts): when it goes on, the page's read again.
    went: Option<u64>,
    /// Goes up with every change: what the frontends hash to skip a redraw.
    pub generation: u64,
    /// The log as last laid out, and the minute it was (its rows say how long ago): till what it shows changes.
    log: Option<(i64, Arc<Log>)>,
    /// The branch list and the pull requests as last worked out: till what's shown changes.
    lists: Option<Arc<Lists>>,
    /// Whether whose pictures are to be read has been asked since what's shown last changed.
    pictured: bool,
}

impl GitView {
    fn ask_git(&self, mut request: WireGit, doing: Doing) -> Option<Ask> {
        let place = self.place()?;
        request.cwd = Some(place.1.clone());
        Some(Ask {
            host: place.0.clone(),
            request: GitRequest::Git(Box::new(request)),
            token: Token { round: self.round, place, doing },
        })
    }

    fn ask_autofix(&self, request: Autofix, doing: Doing) -> Option<Ask> {
        let place = self.place()?;
        Some(Ask {
            host: place.0.clone(),
            request: GitRequest::Autofix(request),
            token: Token { round: self.round, place, doing },
        })
    }

    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// The folder read: a link's other repository, else the chat's.
    pub fn folder(&self) -> Option<String> {
        self.pinned
            .clone()
            .or_else(|| self.target.as_ref()?.folder.clone())
    }

    fn place(&self) -> Option<Place> {
        Some((self.target.as_ref()?.host.clone(), self.folder()?))
    }

    /// The repository read (the page's top), once it's in.
    pub fn top(&self) -> Option<&str> {
        self.page.as_ref()?.top.as_deref()
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.log = None;
        self.lists = None;
        self.pictured = false;
    }

    /// Changing projects restores that chat's branches. Apply an explicit pick last
    /// and send only its request, since it supersedes the initial history load.
    pub fn show_requested(&mut self, target: Option<&Target>, stamp: Option<u64>, pick: Option<Revision>) -> Vec<Ask> {
        let mut asks = if self.target() != target { self.show(target.cloned()) } else { Vec::new() };
        if let Some(on) = stamp {
            asks.extend(self.went_on(on));
        }
        if let Some(pick) = pick.filter(|_| target.is_some()) {
            return self.focus(pick.rev, pick.sha, pick.folder);
        }
        asks
    }

    /// The open chat (None: none): another chat's page as it was left there, or a new one's (the branches it touched,
    /// at the top of their log); the same chat in another folder shows the branches it touched there (chat_check).
    pub fn show(&mut self, target: Option<Target>) -> Vec<Ask> {
        if target == self.target {
            return Vec::new();
        }
        let key = |t: &Target| (t.host.clone(), t.session.clone().unwrap_or_default());
        let same_chat = match (&self.target, &target) {
            (Some(a), Some(b)) => key(a) == key(b) && a.session.is_some(),
            _ => false,
        };
        if same_chat {
            self.target = target;
            self.follow = true;
            self.pinned = None;
            return self.load(false, None);
        }
        if let Some(old) = self.target.take()
            && old.session.is_some()
        {
            let kept = self.keep();
            let k = key(&old);
            self.kept.retain(|(key, _)| *key != k);
            self.kept.push((k, (old.folder.clone(), kept)));
            if self.kept.len() > KEPT_CHATS {
                self.kept.remove(0);
            }
        }
        let back = target.as_ref().and_then(|t| {
            let k = key(t);
            let at = self.kept.iter().position(|(key, _)| *key == k)?;
            let (_, (folder, kept)) = self.kept.remove(at);
            (folder == t.folder).then_some(kept)
        });
        self.target = target;
        self.bring_back(back);
        if self.target.is_none() {
            self.page = None;
            self.commits.clear();
            self.changed();
            return Vec::new();
        }
        self.load(false, None)
    }

    /// The page as it is now, to bring back when its chat's shown again (GitPage.keep).
    fn keep(&self) -> ChatGit {
        let (count, scrolled) =
            self.view_wanted.unwrap_or((self.commits.len(), self.scroll_wanted.unwrap_or(self.scroll)));
        ChatGit {
            follow: self.follow,
            branches: self.revs.clone(),
            folder: self.pinned.clone(),
            every_branch: self.every,
            opened: self
                .opened
                .iter()
                .filter_map(|(sha, c)| Some((sha.clone(), c.clone()?)))
                .collect(),
            opened_for: self.opened_for.clone(),
            commit: self.picked.clone(),
            pull: self.pull.as_ref().map(|p| (p.repo.clone(), p.pull.clone())),
            closed: self.closed,
            count,
            scrolled,
        }
    }

    /// A chat's page as keep had it (None: a new chat's), read again: its card and scroll once its log's in.
    fn bring_back(&mut self, kept: Option<ChatGit>) {
        let new = kept.is_none();
        let kept = kept.unwrap_or_default();
        self.round += 1;
        self.follow = new || kept.follow;
        self.revs = kept.branches;
        self.pinned = kept.folder;
        self.every = kept.every_branch;
        self.opened = kept
            .opened
            .into_iter()
            .map(|(sha, c)| (sha, Some(c)))
            .collect();
        self.opened_for = kept.opened_for;
        self.picked = kept.commit;
        self.closed = kept.closed;
        self.view_wanted = Some((kept.count, kept.scrolled));
        self.scroll_wanted = None;
        self.page = None;
        self.failed = None;
        self.commits.clear();
        self.more = false;
        self.pulls = None;
        self.pr = None;
        self.card = None;
        self.pull = kept.pull.map(|(repo, pull)| PullView { repo, pull, ..PullView::default() });
        self.hover = None;
        self.shown = Shown::List;
        self.went = None;
        self.changed();
    }

    /// The history read again (fetch: the refresh button's: git fetch first, GitHub asked afresh; then: a commit to
    /// find).
    pub fn load(&mut self, fetch: bool, then: Option<String>) -> Vec<Ask> {
        self.round += 1;
        // (a chat at work's page, read again at each step, keeps as many commits as were read)
        let count = self.view_wanted.map_or(self.commits.len(), |v| v.0);
        let limit = count.div_ceil(LOG_STEP).max(1) * LOG_STEP;
        let mut request = git_req(GitWhat::Page);
        request.follow = Some(self.follow);
        request.every = Some(self.every);
        request.fetch = Some(fetch);
        request.limit = Some(Integer::from(limit as i64));
        if let Some(session) = self.target.as_ref().and_then(|t| t.session.clone()) {
            request.session = Some(session);
        }
        if !self.follow
            && let Some(revs) = &self.revs
        {
            request.revs = Some(revs.clone());
        }
        if let Some(then) = &then {
            request.then = Some(then.clone());
        }
        self.then = then;
        let Some(ask) = self.ask_git(request, Doing::Page(fetch)) else {
            return Vec::new();
        };
        self.reading = true;
        self.fetching = fetch;
        self.changed();
        vec![ask]
    }

    /// The refresh button: fetched, and read again.
    pub fn refresh(&mut self) -> Vec<Ask> {
        self.load(true, None)
    }

    /// The chat went on (its state or prompts changed: what it's doing, as a hash): its history read again.
    pub fn went_on(&mut self, stamp: u64) -> Vec<Ask> {
        let before = self.went.replace(stamp);
        if before.is_none() || before == Some(stamp) || self.reading || self.target.is_none() {
            return Vec::new();
        }
        self.load(false, None)
    }

    /// The list toggle: every branch, remote branch and tag in one log, or not.
    pub fn set_every(&mut self, every: bool) -> Vec<Ask> {
        if every == self.every {
            return Vec::new();
        }
        self.every = every;
        self.view_wanted = Some((0, ScrolledTo::default()));
        self.load(false, None)
    }

    /// The branches shown, or asked for and being read: none while every one is.
    fn picks(&self) -> &[String] {
        if self.every {
            return &[];
        }
        self.revs.as_deref().or(self.page.as_ref().map(|p| p.picked.as_slice())).unwrap_or_default()
    }

    /// A branch clicked in the list: it alone shown, or (add) with those shown already, or no longer; the last one
    /// stays.
    pub fn pick_branch(&mut self, rev: &str, add: bool) -> Vec<Ask> {
        let mut revs = if add { self.picks().to_vec() } else { Vec::new() };
        match revs.iter().position(|r| r == rev) {
            Some(at) => drop(revs.remove(at)),
            None => revs.push(rev.to_owned()),
        }
        self.pick(revs)
    }

    /// Show these branches (several: their histories together), and no longer every one.
    pub fn pick(&mut self, revs: Vec<String>) -> Vec<Ask> {
        if revs.is_empty() || revs == self.picks() {
            return Vec::new();
        }
        self.every = false;
        self.revs = Some(revs);
        self.follow = false;
        self.picked = None;
        self.pull = None;
        self.view_wanted = Some((0, ScrolledTo::default()));
        self.load(false, None)
    }

    /// Show a branch (rev), or a commit (sha: a link) in the history of a branch that has it, highlighted, the merge
    /// it came in by opened. folder: another repository's (a commit the chat made there), till the chat changes
    /// (GitPage.focus).
    pub fn focus(
        &mut self,
        rev: Option<String>,
        sha: Option<String>,
        folder: Option<String>,
    ) -> Vec<Ask> {
        self.follow = false;
        self.pinned = folder;
        self.pull = None;
        self.view_wanted = Some((0, ScrolledTo::default()));
        self.scroll_wanted = None;
        if rev.is_some() || sha.is_some() {
            self.revs = rev.map(|r| vec![r]);
        }
        self.load(false, sha)
    }

    /// A commit or branch the pointer is on in the chat, or None: its row lit while it's there, if this history has
    /// it (GitPage.hover). Whether what's lit changed.
    pub fn hover(&mut self, r: Option<GitRef>) -> bool {
        let top = self.top().map(|t| t.trim_end_matches('/').to_owned());
        let other = |repo: &Option<String>| {
            repo.as_deref()
                .is_some_and(|repo| Some(repo.trim_end_matches('/')) != top.as_deref())
        };
        let lit = match &r {
            None => None,
            Some(_) if top.is_none() => None,
            Some(GitRef::Commit { sha, repo }) if !sha.is_empty() && !other(repo) => self
                .shown_commits()
                .find(|c| c.sha.starts_with(sha.as_str()))
                .map(|c| c.sha.clone()),
            Some(GitRef::Branch { name, repo }) if !other(repo) => {
                let name = name
                    .trim_start_matches("refs/heads/")
                    .trim_start_matches("refs/remotes/");
                self.shown_commits()
                    .find(|c| {
                        c.refs.iter().any(|r| {
                            r.trim_start_matches("HEAD -> ").trim_start_matches("tag: ") == name
                        })
                    })
                    .map(|c| c.sha.clone())
            }
            Some(_) => None,
        };
        if lit == self.hover {
            return false;
        }
        self.hover = lit;
        self.generation += 1;
        true
    }

    /// Show more: the next page of the log.
    pub fn show_more(&mut self) -> Vec<Ask> {
        let Some(page) = &self.page else {
            return Vec::new();
        };
        let mut request = git_req(GitWhat::Log);
        request.skip = Some(Integer::from(self.commits.len() as i64));
        request.limit = Some(Integer::from(LOG_STEP as i64));
        request.first_parent = Some(!page.every);
        if page.every {
            request.every = Some(true);
        } else {
            request.revs = Some(page.revs.clone());
        }
        self.ask_git(request, Doing::More).into_iter().collect()
    }

    /// A merge's own commits shown under it (the branch it merged, from where it left), or hidden again.
    pub fn toggle_merge(&mut self, sha: &str) -> Vec<Ask> {
        if self.opened.remove(sha).is_some() {
            self.changed();
            return Vec::new();
        }
        let Some(c) = self.commits.iter().find(|c| c.sha == sha) else {
            return Vec::new();
        };
        if c.parents.len() < 2 {
            return Vec::new();
        }
        let mut request = git_req(GitWhat::Log);
        request.revs = Some(vec![c.parents[1].clone(), format!("^{}", c.parents[0])]);
        request.limit = Some(Integer::from(MERGE_LIMIT as i64));
        self.opened.insert(sha.to_owned(), None);
        self.changed();
        self.ask_git(request, Doing::Merge(sha.to_owned()))
            .into_iter()
            .collect()
    }

    /// A pull request picked: what it says in the dock.
    pub fn open_pull(&mut self, pull: &Pull) -> Vec<Ask> {
        self.closed = false;
        let repo = self.page.as_ref().and_then(|p| p.repo.clone());
        self.pull = Some(PullView { repo, pull: pull.clone(), ..PullView::default() });
        self.changed();
        self.read_pull(false)
    }

    /// What the dock's pull request says, read if it's due (fresh: whether or not); till it's in, what it last said.
    fn read_pull(&mut self, fresh: bool) -> Vec<Ask> {
        let (Some((host, _)), Some(view)) = (self.place(), &mut self.pull) else { return Vec::new() };
        let (repo, number) = (view.repo.clone(), view.pull.number);
        let mut last = view.asked;
        if let Some((page, pull, at)) = self.pull_pages.get(&(host, repo.clone(), number)) {
            view.page = Some(Ok(Arc::clone(page)));
            view.pull = pull.clone();
            last = last.max(Some(*at));
        }
        if !fresh && last.is_some_and(|at| at.elapsed() < CARD_FRESH) {
            return Vec::new();
        }
        view.asked = Some(Instant::now());
        let mut request = git_req(GitWhat::Pull);
        request.number = Some(Integer::from(number as i64));
        request.repo = repo.clone();
        self.ask_git(request, Doing::Pull(repo, number)).into_iter().collect()
    }

    /// Pull requests as GitHub has them now: the dock's, and those whose pages are kept.
    fn pulls_now(&mut self, host: &str, prs: &[Pull]) {
        let Some(repo) = self.page.as_ref().map(|p| p.repo.clone()) else { return };
        for pr in prs {
            if let Some(view) = self.pull.as_mut().filter(|v| v.repo == repo && v.pull.number == pr.number) {
                view.pull.clone_from(pr);
            }
            if let Some((_, kept, _)) = self.pull_pages.get_mut(&(host.to_owned(), repo.clone(), pr.number)) {
                kept.clone_from(pr);
            }
        }
    }

    /// A commit picked: in the dock, what it says.
    pub fn open_card(&mut self, sha: &str) -> Vec<Ask> {
        self.pull = None;
        self.picked = Some(sha.to_owned());
        self.closed = false;
        self.dock(sha)
    }

    /// The dock closed, till a commit's picked.
    pub fn close_dock(&mut self) {
        self.closed = true;
        self.card = None;
        self.pull = None;
        self.changed();
    }

    /// The dock on the commit picked, or the branch's latest while none is.
    fn dock_latest(&mut self) -> Vec<Ask> {
        if self.closed {
            return Vec::new();
        }
        let tip = self.page.as_ref().and_then(|p| p.branch.as_ref()?.sha.clone());
        let latest = || self.commits.iter().find(|c| Some(&c.sha) == tip.as_ref()).or(self.commits.first());
        match self.picked.clone().or_else(|| latest().map(|c| c.sha.clone())) {
            Some(sha) if self.card.as_ref().is_some_and(|c| c.sha == sha) => Vec::new(),
            Some(sha) => self.dock(&sha),
            None => {
                self.card = None;
                Vec::new()
            }
        }
    }

    fn dock(&mut self, sha: &str) -> Vec<Ask> {
        let Some(place) = self.place() else { return Vec::new() };
        let key = (place, sha.to_owned());
        let kept = self.cards.get(&key).cloned();
        let diff = self.diffs.iter().find(|(k, _)| *k == key).map(|(_, d)| Ok(Arc::clone(d)));
        let mut asks = Vec::new();
        if !kept.as_ref().is_some_and(|(_, at)| at.elapsed() < CARD_FRESH) {
            let mut request = git_req(GitWhat::Card);
            request.sha = Some(sha.to_owned());
            asks.extend(self.ask_git(request, Doing::Card(sha.to_owned())));
        }
        if diff.is_none() {
            asks.extend(self.ask_diff(sha, None));
        }
        self.card = Some(CardView { sha: sha.to_owned(), card: kept.map(|(c, _)| c), diff, ..Default::default() });
        self.changed();
        asks
    }

    fn ask_diff(&self, sha: &str, path: Option<&str>) -> Option<Ask> {
        let mut request = git_req(GitWhat::Diff);
        request.sha = Some(sha.to_owned());
        request.path = path.map(str::to_owned);
        self.ask_git(request, Doing::Diff(sha.to_owned(), path.map(str::to_owned)))
    }

    /// A tab of the dock's picked.
    pub fn open_tab(&mut self, tab: Tab) -> Vec<Ask> {
        if let Some(view) = &mut self.card {
            // (what's being read isn't taken away by a newer commit)
            if matches!(tab, Tab::File(_) | Tab::All) {
                self.picked = Some(view.sha.clone());
            }
            view.tab = Some(tab);
        }
        self.generation += 1;
        self.read_alone()
    }

    /// The file shown read on its own, if the commit's whole diff was cut short before its end.
    fn read_alone(&mut self) -> Vec<Ask> {
        let Some(view) = &mut self.card else { return Vec::new() };
        let Tab::File(path) = view.tab() else { return Vec::new() };
        if !view.wants(&path) {
            return Vec::new();
        }
        view.alone.insert(path.clone(), None);
        let sha = view.sha.clone();
        self.ask_diff(&sha, Some(&path)).into_iter().collect()
    }

    /// The Auto-fix switch turned (on or off) on the chat's host.
    pub fn set_autofix(&mut self, on: bool) -> Vec<Ask> {
        let Some(session) = self.target.as_ref().and_then(|t| t.session.clone()) else {
            return Vec::new();
        };
        self.autofix_asking = true;
        self.changed();
        self.ask_autofix(
            Autofix {
                op: AutofixOp::Value,
                req: None,
                trace: None,
                session,
                on: Some(on),
            },
            Doing::Autofix(on),
        )
        .into_iter()
        .collect()
    }

    /// A reply come back: what it says taken in, and what's to be read next.
    pub fn took(&mut self, token: Token, reply: GitReply) -> Vec<Ask> {
        let stale = match token.doing {
            Doing::Autofix(_) => false,
            // (a commit's the same however often the page around it is read again)
            Doing::Pull(..) => Some(&token.place.0) != self.place().as_ref().map(|p| &p.0),
            Doing::Card(_) | Doing::CardGithub(_) | Doing::Diff(..) => Some(&token.place) != self.place().as_ref(),
            _ => token.round != self.round,
        };
        if stale {
            return Vec::new();
        }
        self.changed();
        match token.doing {
            Doing::Page(fetch) => {
                self.reading = false;
                self.fetching = false;
                let reply = match reply {
                    GitReply::Git(r) => *r,
                    GitReply::Error(e) => {
                        self.failed = Some(e);
                        return Vec::new();
                    }
                    GitReply::Autofix(_) => {
                        self.failed = Some(String::new());
                        return Vec::new();
                    }
                };
                self.page_read(PageRead::from_wire(reply), fetch)
            }
            Doing::Pulls => {
                if let GitReply::Git(r) = reply {
                    if let Some(Some(prs)) = r.prs {
                        let prs: Vec<Pull> = prs.iter().map(Pull::from_wire).collect();
                        self.pulls_now(&token.place.0, &prs);
                        self.pulls = Some(prs);
                    }
                    if let Some(Some(pr)) = r.pr {
                        let pr = Pull::from_wire(&pr);
                        self.pulls_now(&token.place.0, std::slice::from_ref(&pr));
                        self.pr = Some(pr);
                    }
                    if let Some(people) = r.avatars {
                        self.people
                            .extend(people.into_iter().map(|(k, v)| (k.to_lowercase(), v)));
                    }
                }
                Vec::new()
            }
            Doing::Card(sha) => {
                let Some(view) = self.card.as_mut().filter(|c| c.sha == sha) else {
                    return Vec::new();
                };
                match reply {
                    GitReply::Git(r) if r.error.is_none() => {
                        let card = Card::from_wire(&r);
                        let github = !card.remotes.is_empty() && card.url.is_some();
                        let full = card.sha.clone();
                        view.card = Some(card.clone());
                        self.cards.insert((token.place, sha.clone()), (card, Instant::now()));
                        let mut asks = self.read_alone();
                        if github {
                            let mut request = git_req(GitWhat::Card);
                            request.sha = Some(full);
                            request.github = Some(true);
                            asks.extend(self.ask_git(request, Doing::CardGithub(sha)));
                        }
                        return asks;
                    }
                    GitReply::Git(r) => {
                        view.error = Some(r.error.unwrap_or_else(|| {
                            say("git.no_commit", &[("sha", sha.as_str().into())])
                        }))
                    }
                    GitReply::Error(e) => view.error = Some(e),
                    GitReply::Autofix(_) => {
                        view.error = Some(say("git.no_commit", &[("sha", sha.as_str().into())]))
                    }
                }
                Vec::new()
            }
            Doing::CardGithub(sha) => {
                if let GitReply::Git(r) = reply {
                    let login = r.login.flatten();
                    let prs = r
                        .prs
                        .flatten()
                        .map(|v| v.iter().map(Pull::from_wire).collect::<Vec<_>>());
                    let update = |card: &mut Card| {
                        if login.is_some() {
                            card.login = login.clone();
                        }
                        if prs.is_some() {
                            card.prs = prs.clone();
                        }
                    };
                    if let Some((card, _)) = self.cards.get_mut(&(token.place, sha.clone())) {
                        update(card);
                    }
                    if let Some(card) = self
                        .card
                        .as_mut()
                        .filter(|c| c.sha == sha)
                        .and_then(|c| c.card.as_mut())
                    {
                        update(card);
                    }
                }
                Vec::new()
            }
            Doing::Pull(repo, number) => {
                let theirs = |v: &&mut PullView| v.repo == repo && v.pull.number == number;
                let read = match reply {
                    GitReply::Git(r) if r.error.is_none() => {
                        let page = Arc::new(PullPage {
                            author: r.author.unwrap_or_default(),
                            at: int_i64(r.at.as_ref()),
                            base: r.base.unwrap_or_default(),
                            body: r.body.unwrap_or_default(),
                            co: Who::all(r.co.as_deref()),
                        });
                        let now = r.pr.flatten().map(|p| Pull::from_wire(&p));
                        // (its row says where it stands now too)
                        if let Some(now) = now.as_ref().filter(|_| self.page.as_ref().is_some_and(|p| p.repo == repo)) {
                            let listed = self.pulls.iter_mut().flatten().chain(&mut self.pr);
                            listed.filter(|p| p.number == number).for_each(|p| p.clone_from(now));
                        }
                        let now = now.or_else(|| self.pull.as_mut().filter(theirs).map(|v| v.pull.clone()));
                        let now = now.unwrap_or_else(|| Pull { number, ..Pull::default() });
                        let key = (token.place.0, repo.clone(), number);
                        self.pull_pages.insert(key, (Arc::clone(&page), now.clone(), Instant::now()));
                        Ok((page, now))
                    }
                    GitReply::Git(r) => Err(r.error.unwrap_or_default()),
                    GitReply::Error(e) => Err(e),
                    GitReply::Autofix(_) => Err(String::new()),
                };
                let Some(view) = self.pull.as_mut().filter(theirs) else { return Vec::new() };
                match read {
                    Ok((page, pull)) => {
                        view.page = Some(Ok(page));
                        view.pull = pull;
                    }
                    // (what it said before stays, if it's been read)
                    Err(why) if !matches!(view.page, Some(Ok(_))) => {
                        view.page = Some(Err(say("git.pull_unread", &[("why", why.into())])));
                    }
                    Err(_) => {}
                }
                Vec::new()
            }
            Doing::More => {
                if let GitReply::Git(r) = reply
                    && let Some(commits) = r.commits
                {
                    let more: Vec<Commit> = commits.iter().map(Commit::from_wire).collect();
                    self.more = more.len() >= LOG_STEP;
                    self.commits.extend(more);
                }
                Vec::new()
            }
            Doing::Merge(sha) => {
                if !self.opened.contains_key(&sha) {
                    return Vec::new();
                }
                let merged = match reply {
                    GitReply::Git(r) => r
                        .commits
                        .unwrap_or_default()
                        .iter()
                        .map(Commit::from_wire)
                        .collect(),
                    _ => Vec::new(),
                };
                self.opened.insert(sha, Some(merged));
                match self.highlight_after.take() {
                    Some(after) => self.highlight(&after),
                    None => Vec::new(),
                }
            }
            Doing::Diff(sha, path) => {
                let read = match reply {
                    GitReply::Git(r) if r.error.is_none() => {
                        Ok(Arc::new(Diff::new(r.text.unwrap_or_default(), r.truncated == Some(true))))
                    }
                    GitReply::Git(r) => Err(r.error.unwrap_or_default()),
                    GitReply::Error(e) => Err(e),
                    GitReply::Autofix(_) => Err(String::new()),
                };
                if let (None, Ok(diff)) = (&path, &read) {
                    let key = (token.place, sha.clone());
                    self.diffs.retain(|(k, _)| *k != key);
                    if self.diffs.len() >= DIFFS_KEPT {
                        self.diffs.remove(0);
                    }
                    self.diffs.push((key, Arc::clone(diff)));
                }
                let Some(view) = self.card.as_mut().filter(|c| c.sha == sha) else { return Vec::new() };
                match path {
                    Some(path) => {
                        view.alone.insert(path, Some(read));
                    }
                    None => view.diff = Some(read),
                }
                self.read_alone()
            }
            Doing::Autofix(want) => {
                self.autofix_asking = false;
                let why = match reply {
                    GitReply::Autofix(_) => None,
                    GitReply::Git(r) => Some(r.error.unwrap_or_default()),
                    GitReply::Error(e) => Some(e),
                };
                if let Some(why) = why {
                    let key = if want {
                        "autofix.couldnt"
                    } else {
                        "autofix.couldnt_off"
                    };
                    self.toasts.push(say(key, &[("why", why.into())]));
                }
                Vec::new()
            }
        }
    }

    fn page_read(&mut self, mut page: PageRead, fresh: bool) -> Vec<Ask> {
        self.failed = None;
        if page.missing.is_some() {
            self.shown = Shown::Missing;
            self.page = Some(page);
            return Vec::new();
        }
        if self.shown == Shown::Missing {
            self.shown = Shown::List;
        }
        if page.top.is_none() {
            self.page = Some(page);
            self.commits.clear();
            self.more = false;
            self.view_wanted = None;
            self.scroll_wanted = None;
            self.shown = Shown::List;
            return Vec::new();
        }
        self.revs = Some(page.picked.clone());
        self.commits = std::mem::take(&mut page.commits);
        self.more = page.more;
        if page.prs.is_some() {
            self.pulls = page.prs.clone();
        }
        let shown = (page.picked.clone(), page.every);
        if self.opened_for.as_ref() != Some(&shown) {
            self.opened.clear();
            self.opened_for = Some(shown);
        }
        if page.fetched == Some(false) {
            self.toasts.push(say("git.fetch_failed", &[]));
        }
        let pulls_for = (page.repo.clone(), page.folder.clone(), page.mine.clone());
        if self.pulls_for.as_ref() != Some(&pulls_for) {
            self.pulls_for = Some(pulls_for);
            self.pulls_top = true;
        }
        let found = page.found.clone();
        if found.is_some() {
            self.then = None;
        }
        let mut asks = Vec::new();
        // GitHub's part: the pull requests as they stand now, and the branch's own (gh signed in)
        let mut pulls = git_req(GitWhat::Pulls);
        pulls.fresh = Some(fresh);
        pulls.people = Some(avatars::enabled());
        if let Some(name) = page.branch.as_ref().and_then(|b| b.name.clone()) {
            pulls.head = Some(name);
        }
        let has_repo = page.repo.is_some();
        // (another repository's here now: its #12 isn't the one that was picked)
        if self.pull.as_ref().is_some_and(|p| p.repo != page.repo) {
            self.pull = None;
        }
        self.pr = None;
        self.page = Some(page);
        if has_repo {
            asks.extend(self.ask_git(pulls, Doing::Pulls));
        }
        if let Some(found) = found {
            if let Some(merge) = found.merge {
                self.highlight_after = Some(found.sha);
                if !self.opened.contains_key(&merge) {
                    asks.extend(self.toggle_merge(&merge));
                } else if let Some(after) = self.highlight_after.take() {
                    asks.extend(self.highlight(&after));
                }
            } else {
                asks.extend(self.highlight(&found.sha));
            }
            self.view_wanted = None;
        } else if let Some(then) = self.then.take() {
            self.view_wanted = None;
            asks.extend(self.open_card(&then));
        } else {
            self.scroll_wanted = self.view_wanted.take().map(|(_, scrolled)| scrolled).or(self.scroll_wanted);
            asks.extend(self.dock_latest());
            asks.extend(self.read_pull(fresh));
        }
        asks
    }

    /// A commit a link asked for: in the dock, the log scrolled to it.
    fn highlight(&mut self, sha: &str) -> Vec<Ask> {
        self.shown = Shown::List;
        self.scroll_found = true;
        self.scroll_wanted = None;
        self.open_card(sha)
    }

    // ------------------------------------------------------------------------------------- what's drawn --

    fn made(&self, sha: &str) -> Option<&Made> {
        self.page
            .as_ref()?
            .made
            .iter()
            .find(|m| !m.sha.is_empty() && sha.starts_with(&m.sha))
    }

    /// The commits as the log draws them: in a branch's history (first parent only), a merge's own under it once
    /// it's opened: (the commit, the parents it's drawn with, a merge in the branch's own line).
    fn shown_rows(&self) -> impl Iterator<Item = (&Commit, &[String], bool)> {
        let every = self.page.as_ref().is_some_and(|p| p.every);
        self.commits.iter().flat_map(move |c| {
            let merge = !every && c.parents.len() > 1;
            let merged = self.opened.get(&c.sha).filter(|_| merge).and_then(Option::as_ref);
            let parents = if merge && merged.is_none() { &c.parents[..1] } else { &c.parents[..] };
            let own = merged.into_iter().flatten().map(|m| (m, m.parents.as_slice(), false));
            std::iter::once((c, parents, merge)).chain(own)
        })
    }

    fn shown_commits(&self) -> impl Iterator<Item = &Commit> {
        self.shown_rows().map(|(c, _, _)| c)
    }

    /// The log laid out: kept till what it shows changes, or its rows' times would say another minute.
    pub fn log(&mut self) -> Arc<Log> {
        let now = text::now();
        if let Some((minute, log)) = &self.log
            && *minute == now / 60
        {
            return Arc::clone(log);
        }
        let log = Arc::new(self.lay_out(now));
        self.log = Some((now / 60, Arc::clone(&log)));
        log
    }

    fn lay_out(&self, now: i64) -> Log {
        let lanes = lanes::lanes(self.shown_rows().map(|(c, parents, _)| (c.sha.as_str(), parents)));
        let cols = lanes::columns(&lanes);
        let page = self.page.as_ref();
        let set = |shas: fn(&PageRead) -> &Vec<String>| -> std::collections::HashSet<&str> {
            page.map(|p| shas(p).iter().map(String::as_str).collect()).unwrap_or_default()
        };
        let (own, theirs) = (set(|p| &p.own), set(|p| &p.theirs));
        let heads = text::pull_heads(self.pulls.as_deref().unwrap_or_default());
        let repo = page.and_then(|p| p.repo.as_deref());
        let rows = self
            .shown_rows()
            .zip(lanes)
            .map(|((c, _, merge), lane)| {
                let made = self.made(&c.sha).cloned();
                let (number, title) = text::numbered(&c.title);
                LogRow {
                    number,
                    title,
                    refs: text::marks(c, &heads, repo),
                    when: text::time_short(c.at, now),
                    tip: text::commit_tip(c, made.as_ref()),
                    opened: merge && self.opened.contains_key(&c.sha),
                    dim: theirs.contains(c.sha.as_str()),
                    own: own.contains(c.sha.as_str()),
                    merge,
                    lane,
                    made,
                    commit: c.clone(),
                }
            })
            .collect();
        let beside = self.shown_commits().map(|c| c.co.len()).max().unwrap_or(0).min(PICTURED);
        Log { rows, cols, beside }
    }

    /// The top line: the repository's folder when it isn't the chat's own (home as ~), "Reading the history…" till
    /// it's first read, the folder when it isn't a repository.
    pub fn where_said(&self, home: Option<&str>) -> String {
        if self.reading && self.page.is_none() {
            return say("git.reading_history", &[]);
        }
        let pretty = |p: &str| match home {
            Some(home) if !home.is_empty() && p.starts_with(home) => {
                format!("~{}", &p[home.len()..])
            }
            _ => p.to_owned(),
        };
        match &self.page {
            Some(page) => match &page.top {
                None => pretty(page.folder.as_deref().unwrap_or("")),
                Some(top) => {
                    let norm = |p: &str| p.trim_end_matches('/').to_owned();
                    if Some(norm(top)) == page.folder.as_deref().map(norm) {
                        String::new()
                    } else {
                        pretty(top)
                    }
                }
            },
            None => self.failed.clone().unwrap_or_default(),
        }
    }

    /// Whether the folder's a repository (the picker, the log and the pull requests show).
    pub fn is_repo(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.top.is_some())
    }

    /// Where the branch shown stands: beside the one it came from, and what it tracks where they differ.
    pub fn standing(&self) -> Vec<Standing> {
        let Some(page) = self.page.as_ref().filter(|p| p.top.is_some()) else { return Vec::new() };
        let from = page.parent.as_ref().map(|p| Standing {
            ahead: p.ahead,
            behind: p.behind,
            of: p.name.strip_prefix("origin/").unwrap_or(&p.name).to_owned(),
            gone: false,
        });
        let tracks = page.branch.as_ref().and_then(|b| {
            let up = b.upstream.as_ref().filter(|_| b.gone || b.ahead + b.behind > 0)?;
            Some(Standing { ahead: b.ahead, behind: b.behind, of: up.clone(), gone: b.gone })
        });
        from.into_iter().chain(tracks).collect()
    }

    /// Where the branch shown stands, said in full: what it tracks, the branch it came from, its pull request.
    pub fn info(&self) -> String {
        let Some(page) = self.page.as_ref().filter(|p| p.top.is_some()) else { return String::new() };
        let mut lines = Vec::new();
        if page.every {
            lines.push(say("git.every_branch", &[]));
        }
        lines.extend(page.branch.as_ref().and_then(text::tracks));
        lines.extend(page.parent.as_ref().map(text::came_from));
        lines.extend(self.pr.as_ref().map(|pr| text::pr_title(pr, page.repo.as_deref())));
        lines.join("\n")
    }

    /// The host's words for a folder that isn't a repository.
    pub fn not_a_repo(&self) -> Option<String> {
        let page = self.page.as_ref().filter(|p| p.top.is_none())?;
        Some(page.error.clone().unwrap_or_else(|| say("host_errors.not_a_repo", &[])))
    }

    /// What's listed beside the log: kept till what's shown changes.
    pub fn lists(&mut self) -> Arc<Lists> {
        if let Some(lists) = &self.lists {
            return Arc::clone(lists);
        }
        let mut lists = Lists { pulls: self.shown_pulls(), ..Lists::default() };
        if let Some(page) = &self.page {
            let row = |b: &Branch| BranchRow {
                rev: b.rev.clone(),
                label: b.label.clone(),
                mine: page.mine.as_deref() == Some(b.rev.as_str()),
                picked: self.picks().contains(&b.rev),
                ahead: b.ahead,
                behind: b.behind,
                tip: text::branch_tip(b),
            };
            lists.branches = page.branches.iter().map(row).collect();
        }
        let lists = Arc::new(lists);
        self.lists = Some(Arc::clone(&lists));
        lists
    }

    /// The pull requests this chat touches, and the branch shown's own.
    fn shown_pulls(&self) -> Vec<(Pull, String)> {
        let (Some(page), Some(prs)) = (&self.page, &self.pulls) else {
            return Vec::new();
        };
        if page.top.is_none() || page.repo.is_none() {
            return Vec::new();
        }
        let repo = page.repo.as_deref();
        let mut pulls = text::touched_pulls(prs, repo, &page.heads, &page.opened, &page.links);
        // (the branch shown's own, first, if it's none of those)
        if let Some(pr) = self.pr.as_ref().filter(|pr| pulls.iter().all(|p| p.number != pr.number)) {
            let known = prs.iter().find(|p| p.number == pr.number);
            pulls.insert(0, known.unwrap_or(pr).clone());
        }
        let tip = |p: &Pull| format!("{}\n{}", text::pr_title(p, repo), p.url);
        pulls.into_iter().map(|p| { let tip = tip(&p); (p, tip) }).collect()
    }

    /// The picker's words: the branch shown (the one it's all placed by first), how many more, and its tooltip.
    pub fn picker(&self) -> (String, usize, String) {
        let tip = say("git.branches_tip", &[]);
        let Some(page) = &self.page else { return (String::new(), 0, tip) };
        if self.every {
            return (say("git.every", &[]), 0, tip);
        }
        let on = page.branch.as_ref().map(|b| b.rev.as_str());
        let mut shown: Vec<&Branch> = page.branches.iter().filter(|b| self.picks().contains(&b.rev)).collect();
        shown.sort_by_key(|b| Some(b.rev.as_str()) != on);
        let name = |b: &&Branch| b.name.clone().unwrap_or_else(|| b.label.clone());
        let names: Vec<String> = shown.iter().map(name).collect();
        let more = names.len().saturating_sub(1);
        (names.first().cloned().unwrap_or_default(), more, if more > 0 { names.join("\n") } else { tip })
    }

    /// Whether the Auto-fix row shows (a host's chat, not Claude Desktop's, not a link's folder): while it's on, or
    /// while the branch shown is the chat's own and its pull request's open (GitPage.show_autofix).
    pub fn autofix_shown(&self, on: bool, desktop: bool) -> bool {
        let chat = self.target.as_ref().is_some_and(|t| t.session.is_some())
            && self.pinned.is_none()
            && !desktop;
        let Some(page) = &self.page else {
            return false;
        };
        let open = self.pr.as_ref().is_some_and(|pr| {
            pr.state
                .as_deref()
                .unwrap_or("")
                .eq_ignore_ascii_case("open")
        }) && page
            .branch
            .as_ref()
            .and_then(|b| b.name.as_deref())
            .is_some_and(|name| page.mine.as_deref() == Some(name));
        chat && page.top.is_some() && (on || open)
    }

    /// When a commit was made in full, and who committed it if that's someone else
    /// or later (GitPage.when_markup).
    pub fn card_when(card: &Card) -> Vec<Line> {
        let mut lines = vec![vec![plain(text::full_time(card.at))]];
        if card.committer != card.author || (card.ct - card.at).abs() > 60 {
            let args = [("committer", card.committer.as_str().into()), ("when", text::full_time(card.ct).into())];
            lines.push(vec![Text { faint: true, ..plain(say("git.committed_by", &args)) }]);
        }
        lines
    }

    /// A card's title (a merged pull request's name, its message below in full) and the rest of its message, without the
    /// lines naming those it's pictured with.
    pub fn card_title(card: &Card) -> (String, String) {
        let message = if card.co.is_empty() { card.message.clone() } else { text::without_co(&card.message, &Self::card_people(card)) };
        let (subject, rest) = message.split_once('\n').unwrap_or((&message, ""));
        let named = title_of(subject, rest);
        if named != subject {
            (named, message.trim().to_owned())
        } else {
            (named, rest.trim().to_owned())
        }
    }

    /// Who made a commit: its author, and those they made it with.
    pub fn card_people(card: &Card) -> Vec<Who> {
        std::iter::once(Who { name: card.author.clone(), email: card.email.clone(), login: card.login.clone() }).chain(card.co.iter().cloned()).collect()
    }

    /// The card's total: "N files" (bold) +a −r, and against which parent for a merge.
    pub fn card_total(card: &Card) -> Line {
        let sum = |of: fn(&FileChange) -> Option<u64>| card.files.iter().filter_map(of).sum();
        let files = say(if card.more_files { "git.more_files" } else { "git.files" }, &[("n", card.files.len().into())]);
        let mut line = vec![Text { bold: true, ..plain(files) }, plain("  ")];
        line.extend(text::delta(sum(|f| f.added), sum(|f| f.removed)));
        if let [first, _, ..] = &card.parents[..] {
            let sha = &first[..first.len().min(7)];
            line.push(Text { faint: true, ..plain(format!("  {}", say("git.against_parent", &[("sha", sha.into())]))) });
        }
        line
    }

    /// The card's "On …" line: the branches that have it.
    pub fn card_on(card: &Card) -> String {
        let Some(on) = &card.on else {
            return say("git.on_reading", &[]);
        };
        let all: Vec<&String> = on.iter().chain(&card.remotes).collect();
        if all.is_empty() {
            return say("git.on_no_branch", &[]);
        }
        let first: Vec<&str> = all.iter().take(8).map(|s| s.as_str()).collect();
        if all.len() > 8 {
            say(
                "git.on_branches_more",
                &[
                    ("branches", first.join(", ").into()),
                    ("n", (all.len() - 8).into()),
                ],
            )
        } else {
            say("git.on_branches", &[("branches", first.join(", ").into())])
        }
    }

    /// The card's pull requests (gh signed in), as the log's pills are.
    pub fn card_prs(&self, card: &Card) -> Vec<(Pull, String)> {
        let repo = self.page.as_ref().and_then(|p| p.repo.as_deref());
        card.prs.iter().flatten().map(|p| (p.clone(), text::pr_title(p, repo))).collect()
    }

    /// The authors of what's shown whose pictures are to be read now: (email, URL), each asked once.
    pub fn pictures_wanted(&mut self) -> Vec<(String, String)> {
        if std::mem::replace(&mut self.pictured, true) {
            return Vec::new();
        }
        let said = self.pull.as_ref().and_then(|p| p.page.as_ref()?.as_ref().ok());
        let mut docked: Vec<Who> = said.into_iter().flat_map(|p| std::iter::once(p.opener()).chain(p.co.iter().cloned())).collect();
        // (a commit opened from a link may not be one the log has)
        docked.extend(self.card.iter().filter_map(|c| c.card.as_ref()).flat_map(Self::card_people));
        let mut seen = std::collections::HashSet::new();
        avatars::wanted(
            self.shown_commits()
                .flat_map(|c| std::iter::once(c.email.as_str()).chain(c.co.iter().map(|w| w.email.as_str())))
                .chain(docked.iter().map(|w| w.email.as_str()))
                .filter(|email| !email.is_empty() && seen.insert(email.to_lowercase()))
                .map(|email| {
                    let email = email.to_lowercase();
                    let url = self.people.get(&email).cloned();
                    (email, url)
                }),
        )
    }

    /// The commit this chat made, if it made the card's.
    pub fn made_of(&self, sha: &str) -> Option<Made> {
        self.made(sha).cloned()
    }
}

/// What a commit's called (gitread.git_title): a pull request GitHub merged by #78 and its name (the merge's body's
/// first line), else its subject.
pub fn title_of(subject: &str, body: &str) -> String {
    use std::sync::OnceLock;
    static MERGE: OnceLock<regex::Regex> = OnceLock::new();
    static TRAILER: OnceLock<regex::Regex> = OnceLock::new();
    let merge = MERGE.get_or_init(|| {
        regex::Regex::new(r"^Merge pull request #(\d+) from (?:[^\s/]+/(\S+)|.+)$").unwrap()
    });
    let trailer = TRAILER.get_or_init(|| {
        regex::Regex::new(
            r"(?i)^(co-authored|signed-off|reviewed|tested|acked|reported|suggested|helped)-by: ",
        )
        .unwrap()
    });
    let Some(m) = merge.captures(subject) else {
        return subject.to_owned();
    };
    let name = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if !name.is_empty() && !trailer.is_match(name) {
        return format!("#{} {name}", &m[1]);
    }
    match m.get(2) {
        Some(branch) => format!("#{} {}", &m[1], branch.as_str()),
        None => subject.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(sha: &str, parents: &[&str]) -> Commit {
        Commit {
            sha: sha.into(),
            parents: parents.iter().map(|p| (*p).into()).collect(),
            title: sha.into(),
            subject: sha.into(),
            ..Commit::default()
        }
    }

    fn view() -> GitView {
        let mut v = GitView::default();
        v.show(Some(Target {
            host: "h".into(),
            session: Some("s1".into()),
            folder: Some("/r".into()),
        }));
        v
    }

    #[test]
    fn palette_revision_follows_project_selection_once() {
        let mut v = GitView::default();
        let mut target = Target { host: "studio".into(), session: Some("first".into()), folder: Some("/repo".into()) };
        let pick = Revision { rev: Some("rainfall".into()), sha: None, folder: None };
        let asks = v.show_requested(Some(&target), Some(1), Some(pick));
        assert_eq!(asks.len(), 1);
        let GitRequest::Git(req) = &asks[0].request else { panic!() };
        assert_eq!(req.revs.as_deref(), Some(&["rainfall".to_owned()][..]));
        assert_eq!(req.session.as_deref(), Some("first"));
        assert!(v.show_requested(Some(&target), Some(1), None).is_empty());
        target.session = Some("second".into());
        let asks = v.show_requested(Some(&target), Some(2), None);
        let GitRequest::Git(req) = &asks[0].request else { panic!() };
        assert_eq!(req.revs, None);
        assert_eq!(req.follow, Some(true));
    }

    fn wire_reply(s: &str) -> GitReply {
        GitReply::Git(Box::new(serde_json::from_str::<WireGitReply>(s).unwrap()))
    }

    #[test]
    fn page_then_merge_folding() {
        let mut v = view();
        let page = wire_reply(
            r#"{"op": "git", "top": "/r", "folder": "/r", "picked": ["main"], "commits": [
                {"sha": "m", "parents": ["b", "s"]}, {"sha": "b", "parents": ["a"]}, {"sha": "a", "parents": []}],
                "branches": [{"rev": "main", "name": "main", "label": "main", "touched": true},
                             {"rev": "x", "name": "x", "label": "x"}]}"#,
        );
        let asks = v.load(false, None);
        let token = asks[0].token.clone();
        v.took(token, page);
        let log = v.log();
        let (rows, cols) = (&log.rows, log.cols);
        assert_eq!(rows.len(), 3);
        assert!(rows[0].merge && !rows[0].opened);
        assert_eq!(
            cols, 1,
            "an unopened merge draws as if it had only its first parent"
        );
        let asks = v.toggle_merge("m");
        assert_eq!(asks.len(), 1);
        v.took(
            asks[0].token.clone(),
            wire_reply(r#"{"op": "git", "commits": [{"sha": "s", "parents": ["a"]}]}"#),
        );
        let log = v.log();
        let (rows, cols) = (&log.rows, log.cols);
        assert_eq!(rows.len(), 4);
        assert!(rows[0].opened);
        assert_eq!(cols, 2);
        let lists = v.lists();
        assert!(lists.branches[0].picked && !lists.branches[1].picked);
        // (one added before the first's been read, then both but it)
        assert_eq!(v.pick_branch("x", true).len(), 1);
        assert_eq!(v.revs.as_deref().unwrap(), ["main", "x"]);
        assert!(v.lists().branches[1].picked);
        v.pick_branch("main", true);
        assert_eq!(v.revs.as_deref().unwrap(), ["x"]);
        assert!(v.pick_branch("x", true).is_empty(), "the last one stays");
        // (every branch shown: none's picked, till one is)
        v.set_every(true);
        assert!(v.lists().branches.iter().all(|b| !b.picked));
        assert_eq!(v.pick_branch("x", false).len(), 1);
        assert!(!v.every && v.lists().branches[1].picked);
    }

    #[test]
    fn the_log_is_laid_out_once() {
        let mut v = view();
        let token = v.load(false, None)[0].token.clone();
        v.took(token, wire_reply(r#"{"op": "git", "top": "/r", "folder": "/r", "commits": [{"sha": "abc"}]}"#));
        let log = v.log();
        // (the pointer over a link in the chat lights a row, and moves nothing)
        assert!(v.hover(Some(GitRef::Commit { sha: "abc".into(), repo: None })));
        assert!(Arc::ptr_eq(&log, &v.log()) || text::now() % 60 == 0);
        v.load(false, None);
        assert!(!Arc::ptr_eq(&log, &v.log()));
    }

    #[test]
    fn kept_per_chat() {
        let mut v = view();
        v.every = true;
        v.revs = Some(vec!["dev".into()]);
        v.follow = false;
        v.show(Some(Target {
            host: "h".into(),
            session: Some("s2".into()),
            folder: Some("/q".into()),
        }));
        assert!(v.follow && !v.every, "a new chat: the branches it touched");
        v.show(Some(Target {
            host: "h".into(),
            session: Some("s1".into()),
            folder: Some("/r".into()),
        }));
        assert!(v.every && !v.follow);
        assert_eq!(v.revs, Some(vec!["dev".into()]));
    }

    const TWO: &str = r#"{"op": "git", "top": "/r", "folder": "/r", "branch": {"rev": "main", "sha": "b2"},
        "commits": [{"sha": "a1"}, {"sha": "b2"}]}"#;
    const CARD: &str = r#"{"op": "git", "sha": "b2", "message": "Two", "files": [["x.rs", 1, 0], ["y.rs", 1, 0]]}"#;

    fn patch(name: &str) -> String {
        format!("diff --git a/{name} b/{name}\\n--- a/{name}\\n+++ b/{name}\\n@@ -0,0 +1 @@\\n+{name}\\n")
    }

    fn answer(v: &mut GitView, asks: Vec<Ask>, replies: &[&str]) -> Vec<Ask> {
        assert_eq!(asks.len(), replies.len());
        asks.into_iter().zip(replies).flat_map(|(a, r)| v.took(a.token, wire_reply(r))).collect()
    }

    fn shown_file(v: &GitView) -> Option<String> {
        match v.card.as_ref()?.pane() {
            Pane::File(diff, at) => Some(diff.files[at].path.clone()),
            _ => None,
        }
    }

    #[test]
    fn the_dock_follows_the_branch_till_a_commits_picked() {
        let mut v = view();
        let asks = v.load(false, None);
        // (the branch's own tip, not the newest commit)
        let asks = answer(&mut v, asks, &[TWO]);
        assert_eq!(v.card.as_ref().unwrap().sha, "b2");
        let diff = format!(r#"{{"op": "git", "text": "{}{}"}}"#, patch("x.rs"), patch("y.rs"));
        answer(&mut v, asks, &[CARD, &diff]);
        assert!(matches!(v.card.as_ref().unwrap().pane(), Pane::Commit), "what it says, till a file's picked");
        assert!(v.open_tab(Tab::File("y.rs".into())).is_empty(), "one read has every file's");
        assert_eq!(shown_file(&v).as_deref(), Some("y.rs"));
        // (read again as the chat goes on: the tab stays)
        let asks = v.load(false, None);
        assert!(answer(&mut v, asks, &[TWO]).is_empty());
        assert_eq!(shown_file(&v).as_deref(), Some("y.rs"));
        let reading = v.open_card("a1");
        let asks = v.load(false, None);
        answer(&mut v, asks, &[TWO]);
        assert_eq!(v.card.as_ref().unwrap().sha, "a1");
        // (what was being read of it comes in, though the page was read again meanwhile)
        let diff = format!(r#"{{"op": "git", "text": "{}"}}"#, patch("a.rs"));
        answer(&mut v, reading, &[r#"{"op": "git", "sha": "a1", "files": [["a.rs", 1, 0]]}"#, &diff]);
        v.open_tab(Tab::File("a.rs".into()));
        assert_eq!(shown_file(&v).as_deref(), Some("a.rs"));
        assert!(v.open_card("b2").is_empty(), "read already");
        v.close_dock();
        let asks = v.load(false, None);
        assert!(answer(&mut v, asks, &[TWO]).is_empty() && v.card.is_none(), "closed till one's picked");
    }

    #[test]
    fn a_file_past_the_diffs_end_is_read_alone() {
        let mut v = view();
        let asks = v.open_card("b2");
        // (cut short within y.rs)
        let diff = format!(r#"{{"op": "git", "truncated": true, "text": "{}{}"}}"#, patch("x.rs"), patch("y.rs"));
        assert!(answer(&mut v, asks, &[CARD, &diff]).is_empty());
        assert!(v.open_tab(Tab::File("x.rs".into())).is_empty());
        assert_eq!(shown_file(&v).as_deref(), Some("x.rs"));
        let asks = v.open_tab(Tab::File("y.rs".into()));
        assert!(matches!(v.card.as_ref().unwrap().pane(), Pane::Reading));
        answer(&mut v, asks, &[&format!(r#"{{"op": "git", "text": "{}"}}"#, patch("y.rs"))]);
        assert_eq!(shown_file(&v).as_deref(), Some("y.rs"));
        assert!(v.open_tab(Tab::File("y.rs".into())).is_empty());
    }

    #[test]
    fn a_pull_request_in_the_dock() {
        let mut v = view();
        v.page = Some(PageRead { top: Some("/r".into()), repo: Some("example/shop".into()), ..PageRead::default() });
        let pull = Pull { number: 12, title: "Totals".into(), state: Some("open".into()), head: Some("totals".into()), ..Pull::default() };
        let asks = v.open_pull(&pull);
        let GitRequest::Git(req) = &asks[0].request else { panic!() };
        assert_eq!((asks.len(), req.what, req.repo.as_deref()), (1, Some(GitWhat::Pull), Some("example/shop")));
        assert_eq!(req.number, Some(Integer::from(12)));
        assert!(v.pull.as_ref().unwrap().page.is_none());
        v.took(
            asks[0].token.clone(),
            wire_reply(r#"{"op": "git", "author": "ada", "at": 1, "base": "main", "body": "**Why**",
                "pr": {"number": 12, "title": "Totals", "state": "merged", "head": "totals"}}"#),
        );
        let shown = v.pull.clone().unwrap();
        assert_eq!(shown.page.as_ref().unwrap().as_ref().unwrap().body, "**Why**");
        assert_eq!(shown.pull.state.as_deref(), Some("merged"), "as GitHub has it now");
        let about = shown.about();
        assert!(about.starts_with("Merged · ") && !about.contains("ada") && about.ends_with(" · totals into main"), "{about}");
        // (kept for a while: opened again, nothing's asked)
        v.open_card("m");
        assert!(v.pull.is_none());
        assert!(v.open_pull(&pull).is_empty());
        assert!(v.pull.as_ref().unwrap().page.is_some());
        // (a read that fails leaves what was read)
        let asks = v.read_pull(true);
        v.took(asks[0].token.clone(), GitReply::Error("offline".into()));
        assert!(matches!(v.pull.as_ref().unwrap().page, Some(Ok(_))));
        // (one never read says why; the page read again soon after doesn't ask again, a click does)
        let thirteen = Pull { number: 13, ..Pull::default() };
        let asks = v.open_pull(&thirteen);
        assert!(v.read_pull(false).is_empty(), "being read");
        v.took(asks[0].token.clone(), GitReply::Error("offline".into()));
        assert!(v.read_pull(false).is_empty(), "asked just now");
        let asks = v.open_pull(&thirteen);
        v.took(asks[0].token.clone(), GitReply::Error("offline".into()));
        assert!(matches!(&v.pull.as_ref().unwrap().page, Some(Err(why)) if why.contains("offline")));
        // (each chat's own)
        let first = v.target().cloned();
        v.show(Some(Target { host: "h".into(), session: Some("s2".into()), folder: Some("/r".into()) }));
        assert!(v.pull.is_none());
        v.show(first);
        assert_eq!(v.pull.as_ref().unwrap().pull.number, 13);
        v.close_dock();
        assert!(v.pull.is_none());
    }

    #[test]
    fn a_docked_pull_request_is_its_repositorys() {
        let of = |repo: &str| PageRead { top: Some("/r".into()), repo: Some(repo.into()), ..PageRead::default() };
        let twelve = Pull { number: 12, title: "Totals".into(), state: Some("open".into()), ..Pull::default() };
        let mut v = view();
        v.page_read(of("example/shop"), false);
        let asks = v.open_pull(&twelve);
        // (the same repository's page read again: still there, and where it stands follows the list)
        let again = v.page_read(of("example/shop"), false);
        assert_eq!(v.pull.as_ref().unwrap().pull, twelve);
        let pulls = again.iter().find(|a| matches!(a.token.doing, Doing::Pulls)).unwrap().token.clone();
        v.took(pulls, wire_reply(r#"{"op": "git", "prs": [{"number": 12, "title": "Totals", "state": "merged"}]}"#));
        assert_eq!(v.pull.as_ref().unwrap().pull.state.as_deref(), Some("merged"));
        // (another's: gone, and what was being read of it isn't taken for the other's #12)
        v.page_read(of("example/till"), false);
        assert!(v.pull.is_none());
        let other = v.open_pull(&twelve);
        assert_eq!(other.len(), 1);
        let said = |body: &str| wire_reply(&format!(r#"{{"op": "git", "author": "ada", "base": "main", "body": "{body}"}}"#));
        v.took(asks[0].token.clone(), said("the shop's"));
        assert!(v.pull.as_ref().unwrap().page.is_none());
        v.took(other[0].token.clone(), said("the till's"));
        let view = v.pull.clone().unwrap();
        assert_eq!(view.page.as_ref().unwrap().as_ref().unwrap().body, "the till's");
        assert!(view.about().ends_with(" · into main"), "a fork's: {}", view.about());
        // (a link followed from the chat shows its commit)
        v.focus(None, Some("a1".into()), None);
        assert!(v.pull.is_none());
    }

    #[test]
    fn a_commits_files_by_folder() {
        let files: Vec<_> = ["a/x.rs", "b/x.rs", "a/y.rs", "z.rs"].iter().map(|p| FileChange { path: (*p).into(), ..Default::default() }).collect();
        assert_eq!(folders(&files), [("a", vec![0, 2]), ("b", vec![1]), ("", vec![3])]);
    }

    #[test]
    fn a_commit_says_who_made_it_together() {
        let r = r#"{"op": "git", "sha": "b2", "author": "Ada", "at": 1, "ct": 1, "committer": "Ada", "files": [],
            "message": "Round it\n\nEach line.\n\nCo-Authored-By: Claude <c@example.com>",
            "co": [{"name": "Claude", "email": "c@example.com"}, {"name": "Bo", "email": "b@example.com"}]}"#;
        let GitReply::Git(r) = wire_reply(r) else { panic!() };
        let mut card = Card::from_wire(&r);
        assert_eq!(GitView::card_title(&card), ("Round it".into(), "Each line.".into()));
        assert_eq!(text::together(&card.author, &card.co), "Ada with Claude and Bo");
        // (someone it names who isn't pictured is still read; its author's account is known from what GitHub said)
        card.message += "\nCo-authored-by: Cy";
        card.login = Some("ada".into());
        assert_eq!(GitView::card_title(&card).1, "Each line.\n\nCo-authored-by: Cy");
        let people = GitView::card_people(&card);
        assert_eq!((people[0].profile().as_deref(), people[1].profile()), (Some("https://github.com/ada"), None));
        // (an older host doesn't say who: its message whole)
        card.co.clear();
        assert!(GitView::card_title(&card).1.contains("Claude"));
    }

    #[test]
    fn a_file_being_read_stays_when_the_chat_commits() {
        let mut v = view();
        let page = |tip: &str| format!(r#"{{"op": "git", "top": "/r", "folder": "/r", "commits": [{{"sha": "{tip}"}}, {{"sha": "a1"}}]}}"#);
        let asks = v.load(false, None);
        answer(&mut v, asks, &[&page("b2")]);
        assert_eq!(v.card.as_ref().map(|c| c.sha.as_str()), Some("b2"));
        v.open_tab(Tab::File("x.rs".into()));
        let asks = v.load(false, None);
        answer(&mut v, asks, &[&page("c3")]);
        assert_eq!(v.card.as_ref().map(|c| (c.sha.as_str(), c.tab())), Some(("b2", Tab::File("x.rs".into()))));
    }

    #[test]
    fn reading_again_keeps_what_was_read() {
        let mut v = view();
        let commits: Vec<_> = (0..120).map(|n| format!(r#"{{"sha": "{n}"}}"#)).collect();
        let page = format!(r#"{{"op": "git", "top": "/r", "folder": "/r", "commits": [{}]}}"#, commits.join(","));
        let asks = v.load(false, None);
        answer(&mut v, asks, &[&page]);
        let asked = |asks: &[Ask]| match &asks[0].request {
            GitRequest::Git(r) => r.limit.as_ref().and_then(Integer::as_i64),
            GitRequest::Autofix(_) => None,
        };
        assert_eq!(asked(&v.load(false, None)), Some(150));
        assert_eq!(asked(&v.pick(vec!["x".into()])), Some(50), "another branch's from its top");
    }

    #[test]
    fn stale_replies_dropped() {
        let mut v = view();
        let old = v.load(false, None)[0].token.clone();
        v.load(false, None);
        v.took(
            old,
            wire_reply(r#"{"op": "git", "top": "/r", "commits": [{"sha": "a"}]}"#),
        );
        assert!(v.commits.is_empty());
    }

    #[test]
    fn titles() {
        assert_eq!(
            title_of("Merge pull request #7 from o/feat", "The feature\n"),
            "#7 The feature"
        );
        assert_eq!(
            title_of("Merge pull request #7 from o/feat", "Co-authored-by: x"),
            "#7 feat"
        );
        assert_eq!(title_of("Plain", ""), "Plain");
    }

    #[test]
    fn hover_lights_rows() {
        let mut v = view();
        let t = v.load(false, None)[0].token.clone();
        v.took(
            t,
            wire_reply(
                r#"{"op": "git", "top": "/r", "folder": "/r", "commits": [
                    {"sha": "abcdef", "refs": ["HEAD -> main", "origin/main"]}]}"#,
            ),
        );
        assert!(v.hover(Some(GitRef::Branch {
            name: "refs/heads/main".into(),
            repo: None
        })));
        assert_eq!(v.hover.as_deref(), Some("abcdef"));
        assert!(!v.hover(Some(GitRef::Commit {
            sha: "abc".into(),
            repo: Some("/r/".into())
        })));
        assert!(v.hover(Some(GitRef::Commit {
            sha: "abc".into(),
            repo: Some("/other".into())
        })));
        assert!(v.hover.is_none());
        let _ = commit("x", &[]);
    }
}
