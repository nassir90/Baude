//! Typed wire and disk structs for Emission: every profile/state file, profile-socket request, tool reply, prompt,
//! download, cookie, pointer event and watch frame (serde derive, no hand-built JSON).

use serde::{Deserialize, Deserializer, Serialize, de};
// Arbitrary JS REPL/DOM results from PAGE_JS and form_input values.
use serde_json::{Number, Value};

// ----------------------------------------------------------------------------------------------- serde helpers

// (a number that may be something else read as serde_json's own: an untagged f64 loses one with a fraction, as if it
// weren't there, with serde_json's arbitrary_precision on)
#[derive(Deserialize)]
#[serde(untagged)]
enum NumOrStr {
    Num(Number),
    Str(String),
    Other(de::IgnoredAny),
}

fn de_opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(de_opt_string_allow_empty(d)?.filter(|s| !s.is_empty()))
}

fn de_opt_string_allow_empty<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<NumOrStr>::deserialize(d)? {
        Some(NumOrStr::Str(s)) => Some(s),
        Some(NumOrStr::Num(n)) => Some(n.to_string()),
        _ => None,
    })
}

fn de_opt_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Option::<NumOrStr>::deserialize(d)? {
        Some(NumOrStr::Num(n)) => n.as_f64(),
        Some(NumOrStr::Str(s)) => s.parse().ok(),
        _ => None,
    })
}

fn de_opt_u32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    de_opt_f64(d).map(|v| v.and_then(|n| (n >= 0.0).then_some(n as u32)))
}

fn de_opt_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    de_opt_f64(d).map(|v| v.map(|n| n as i64))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Truthy {
    Bool(bool),
    Num(Number),
    Str(String),
    Other(de::IgnoredAny),
}

fn truthy_value(v: Truthy) -> bool {
    match v {
        Truthy::Bool(b) => b,
        Truthy::Num(n) => n.as_f64() != Some(0.0),
        Truthy::Str(s) => !s.is_empty(),
        Truthy::Other(_) => true,
    }
}

fn de_truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<Truthy>::deserialize(d)?.is_some_and(truthy_value))
}

fn de_opt_bool_default_true<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<Truthy>::deserialize(d)?.map_or(true, truthy_value))
}

fn default_true() -> bool {
    true
}

// ----------------------------------------------------------------------------------------------- disk files

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub id: String,
    /// The chat id of the Bot it's for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum ProfileEntry {
    Legacy(String),
    Object(RawProfile),
}

#[derive(Debug, Deserialize)]
pub struct RawProfile {
    #[serde(default)]
    pub name: String,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub bot: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ProfilesFileRead {
    #[serde(default)]
    pub profiles: Vec<ProfileEntry>,
}

#[derive(Debug, Serialize)]
pub struct ProfilesFileWrite<'a> {
    pub profiles: &'a [Profile],
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct TrackingFile {
    #[serde(default)]
    pub blocked: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct OpenPagesData {
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub selected: usize,
    #[serde(default)]
    pub why: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum OpenPagesFile {
    Legacy(Vec<String>),
    Full(OpenPagesData),
}

// ----------------------------------------------------------------------------------------------- shared models

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_before: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiple: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<bool>,
}

impl PromptInfo {
    pub fn is_script_dialog(&self) -> bool {
        matches!(self.kind.as_str(), "alert" | "confirm" | "prompt")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptAnswer {
    #[serde(default, deserialize_with = "de_opt_string")]
    pub id: Option<String>,
    #[serde(
        default = "default_true",
        deserialize_with = "de_opt_bool_default_true"
    )]
    pub accept: bool,
    #[serde(default, deserialize_with = "de_opt_string_allow_empty")]
    pub text: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string_allow_empty")]
    pub user: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string_allow_empty")]
    pub password: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadInfo {
    pub name: String,
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cookie {
    pub name: String,
    #[serde(default)]
    pub value: String,
    pub domain: String,
    #[serde(default)]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub http_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabInfo {
    pub tab: String,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub selected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompts: Option<Vec<PromptInfo>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointerEvent {
    pub seq: u64,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<[f64; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dx: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dy: Option<i64>,
}

impl PointerEvent {
    /// kind at x, y (numbered as it's kept).
    pub fn at(kind: &str, x: f64, y: f64) -> Self {
        Self {
            seq: 0,
            kind: kind.into(),
            x,
            y,
            path: None,
            count: None,
            dx: None,
            dy: None,
        }
    }

    pub fn with_path(mut self, path: Vec<[f64; 2]>) -> Self {
        self.path = Some(path);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageNow {
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    pub progress: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WatchState {
    pub profile: String,
    pub agent: bool,
    pub view: Option<[u32; 2]>,
    pub selected: Option<String>,
    pub tabs: Vec<TabInfo>,
    pub prompts: Vec<PromptInfo>,
    pub downloads: Vec<DownloadInfo>,
    pub now: Option<PageNow>,
    pub pointer: Vec<PointerEvent>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WatchMessage {
    State {
        state: WatchState,
    },
    Frame {
        frame: u64,
        w: u32,
        h: u32,
        jpeg: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        view: Option<[u32; 2]>,
    },
    Error {
        error: String,
    },
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct WatchClientMsg {
    #[serde(default)]
    pub ack: Option<u64>,
    #[serde(default, deserialize_with = "de_opt_u32")]
    pub max_w: Option<u32>,
    #[serde(default, deserialize_with = "de_opt_u32")]
    pub max_h: Option<u32>,
}

// ----------------------------------------------------------------------------------------------- window / socket requests

/// Minimal envelope used before dispatching a profile-socket message.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RequestHead {
    #[serde(default)]
    pub op: String,
    #[serde(default, deserialize_with = "de_truthy")]
    pub from_pane: bool,
    #[serde(default, deserialize_with = "de_truthy")]
    pub restore: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OpenRequest {
    pub op: String,
    #[serde(default)]
    pub urls: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InfoRequest {
    pub op: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct QuitRequest {
    pub op: String,
    #[serde(default, deserialize_with = "de_truthy")]
    pub from_pane: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PhoneNoteRequest {
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct WatchRequest {
    #[serde(default, deserialize_with = "de_truthy")]
    pub from_pane: bool,
    #[serde(default, deserialize_with = "de_opt_u32")]
    pub max_w: Option<u32>,
    #[serde(default, deserialize_with = "de_opt_u32")]
    pub max_h: Option<u32>,
    #[serde(default, deserialize_with = "de_truthy")]
    pub shm: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddCookiesRequest {
    pub op: String,
    pub cookies: Vec<Cookie>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum PathArg {
    File(String),
    Points(Vec<[Number; 2]>),
}

// ----------------------------------------------------------------------------------------------- control requests

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ControlRequest {
    #[serde(default)]
    pub op: String,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub tab: Option<String>,
    #[serde(default, deserialize_with = "de_truthy")]
    pub from_pane: bool,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub url: Option<String>,
    #[serde(rename = "ref", default, deserialize_with = "de_opt_string")]
    pub ref_id: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub frame: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub filter: Option<String>,
    #[serde(default, deserialize_with = "de_opt_i64")]
    pub max_chars: Option<i64>,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub query: Option<String>,
    #[serde(default, deserialize_with = "de_opt_i64")]
    pub limit: Option<i64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub width: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub height: Option<f64>,
    #[serde(default)]
    pub region: Option<Vec<f64>>,
    #[serde(default)]
    pub path: Option<PathArg>,
    #[serde(default, deserialize_with = "de_truthy")]
    pub data: bool,
    #[serde(default, deserialize_with = "de_opt_string_allow_empty")]
    pub text: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string_allow_empty")]
    pub code: Option<String>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub x: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub y: Option<f64>,
    #[serde(default, deserialize_with = "de_truthy")]
    pub css: bool,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub button: Option<String>,
    #[serde(default, deserialize_with = "de_opt_u32")]
    pub count: Option<u32>,
    #[serde(default)]
    pub modifiers: Vec<String>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub press: Option<f64>,
    #[serde(default, deserialize_with = "de_truthy")]
    pub anywhere: bool,
    #[serde(default, deserialize_with = "de_truthy")]
    pub cut: bool,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub keys: Option<String>,
    #[serde(default, deserialize_with = "de_opt_i64")]
    pub dx: Option<i64>,
    #[serde(default, deserialize_with = "de_opt_i64")]
    pub dy: Option<i64>,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub selector: Option<String>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub seconds: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    pub timeout: Option<f64>,
    #[serde(default, deserialize_with = "de_truthy")]
    pub gone: bool,
    #[serde(default, deserialize_with = "de_opt_string")]
    pub pattern: Option<String>,
    #[serde(rename = "onlyErrors", default, deserialize_with = "de_truthy")]
    pub only_errors: bool,
    #[serde(default, deserialize_with = "de_truthy")]
    pub clear: bool,
    #[serde(rename = "urlPattern", default, deserialize_with = "de_opt_string")]
    pub url_pattern: Option<String>,
    #[serde(default, deserialize_with = "de_truthy")]
    pub fit: bool,
    #[serde(default)]
    pub value: Option<FieldValue>,
    #[serde(default)]
    pub cookies: Vec<Cookie>,
    // prompt answer fields
    #[serde(default, deserialize_with = "de_opt_string")]
    pub id: Option<String>,
    #[serde(
        default = "default_true",
        deserialize_with = "de_opt_bool_default_true"
    )]
    pub accept: bool,
    #[serde(default, deserialize_with = "de_opt_string_allow_empty")]
    pub user: Option<String>,
    #[serde(default, deserialize_with = "de_opt_string_allow_empty")]
    pub password: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

impl ControlRequest {
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let trimmed = raw.trim();
        serde_json::from_str(if trimmed.is_empty() { "{}" } else { trimmed })
    }

    pub fn file_path(&self) -> Option<&str> {
        match &self.path {
            Some(PathArg::File(s)) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn drag_points(&self) -> Vec<(f64, f64)> {
        match &self.path {
            Some(PathArg::Points(pts)) => pts.iter().filter_map(|[x, y]| Some((x.as_f64()?, y.as_f64()?))).collect(),
            _ => Vec::new(),
        }
    }

    pub fn prompt_answer(&self) -> PromptAnswer {
        PromptAnswer {
            id: self.id.clone(),
            accept: self.accept,
            text: self.text.clone(),
            user: self.user.clone(),
            password: self.password.clone(),
            files: self.files.clone(),
        }
    }
}

// ----------------------------------------------------------------------------------------------- replies

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OkReply {
    pub ok: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorReply {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompts: Option<Vec<PromptInfo>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InfoReply {
    pub agent: bool,
    pub hosted: bool,
    pub profile: String,
    pub pid: u32,
    pub tabs: usize,
    pub idle_s: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// How many watch it now (a Browser pane elsewhere, the phone): a browser being watched isn't taken over.
    #[serde(default)]
    pub watchers: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryReply {
    pub pid: u32,
    pub tabs: usize,
    pub downloads: usize,
    pub watchers: usize,
    pub prompts: usize,
    pub busy: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TabsReply {
    pub profile: String,
    pub tabs: Vec<TabInfo>,
    pub downloads: Vec<DownloadInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloseTabReply {
    pub closed: String,
    pub tabs: Vec<TabInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PromptsReply {
    pub prompts: Vec<PromptInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnswerPromptReply {
    pub ok: bool,
    pub tabs: Vec<TabInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SitesReply {
    pub profile: String,
    pub sites: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddCookiesReply {
    pub added: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HoveredReply {
    pub hovered: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScrolledQuickReply {
    pub scrolled: [i64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SizeReply {
    pub width: i64,
    pub height: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScrollWhere {
    pub x: f64,
    pub y: f64,
    pub height: f64,
    pub inner: bool,
}

/// A field's value, as form_input sets it and a field has it: its text, a checkbox's state, or a number.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FieldValue {
    Checked(bool),
    Number(serde_json::Number),
    Text(String),
}

/// One of a page's console lines (CONSOLE_JS's).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConsoleEntry {
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub text: String,
    /// When, in milliseconds since the epoch.
    #[serde(default)]
    pub at: Option<f64>,
}

/// One of a page's requests, as the network op reads its performance entries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetworkEntry {
    #[serde(default)]
    pub url: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub status: Option<i64>,
    #[serde(default)]
    pub ms: Option<f64>,
    #[serde(default)]
    pub bytes: Option<i64>,
}

/// Tab-scoped reply: flattens `TabInfo` with the op's optional payload fields.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TabReply {
    #[serde(flatten)]
    pub info: TabInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The elements em.find found, a line each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// What javascript_tool's code returned: any JS value (free form, the page's own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clicked: Option<[f64; 2]>,
    /// The element covering the click target, as em.centre says it (its line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dragged: Option<usize>,
    /// A field's value after form_input or type: its text, or a checkbox's state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<FieldValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pasted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrolled: Option<ScrollWhere>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// What came into view, as em.changes says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited: Option<f64>,
    /// The page's console, as CONSOLE_JS keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<Vec<ConsoleEntry>>,
    /// The page's requests, as the network op reads them from its performance entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<Vec<NetworkEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<SizeReply>,
    /// What changed on screen after an action, as em.changes says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl TabReply {
    pub fn of(info: TabInfo) -> Self {
        Self {
            info,
            image: None,
            mime: None,
            width: None,
            height: None,
            region: None,
            path: None,
            name: None,
            bytes: None,
            data: None,
            page: None,
            found: None,
            text: None,
            result: None,
            clicked: None,
            covered_by: None,
            dragged: None,
            value: None,
            handled: None,
            pasted: None,
            scrolled: None,
            by: None,
            in_view: None,
            waited: None,
            console: None,
            requests: None,
            size: None,
            changed: None,
            note: None,
        }
    }
}

/// Every reply `Control::run` can return, serialized directly to the profile socket.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ControlReply {
    Error(ErrorReply),
    Tabs(TabsReply),
    CloseTab(CloseTabReply),
    Prompts(PromptsReply),
    AnswerPrompt(AnswerPromptReply),
    Sites(SitesReply),
    AddCookies(AddCookiesReply),
    Hovered(HoveredReply),
    ScrolledQuick(ScrolledQuickReply),
    Tab(Box<TabReply>),
}

impl ControlReply {
    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    pub fn set_changed(&mut self, changed: String) {
        if let Self::Tab(tab) = self {
            tab.changed = Some(changed);
        }
    }

    pub fn set_note(&mut self, note: String) {
        match self {
            Self::Tabs(r) => r.note = Some(note),
            Self::CloseTab(r) => r.note = Some(note),
            Self::Prompts(r) => r.note = Some(note),
            Self::AnswerPrompt(r) => r.note = Some(note),
            Self::Sites(r) => r.note = Some(note),
            Self::Tab(r) => {
                r.note = Some(match &r.note {
                    Some(prev) if !prev.is_empty() => format!("{prev} {note}"),
                    _ => note,
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_request_parses_drag_and_save_pdf() {
        let drag = ControlRequest::from_json(r#"{"op":"drag","path":[[10,20],[30,40]]}"#).unwrap();
        assert_eq!(drag.drag_points(), vec![(10.0, 20.0), (30.0, 40.0)]);
        let pdf = ControlRequest::from_json(r#"{"op":"save_pdf","path":"/tmp/a.pdf"}"#).unwrap();
        assert_eq!(pdf.file_path(), Some("/tmp/a.pdf"));
    }

    #[test]
    fn a_point_between_pixels_is_where_it_says() {
        // (as a phone or another machine's Browser page sends a tap, a scroll and a drag)
        let tap = ControlRequest::from_json(r#"{"op":"click","x":200.5,"y":300.2,"press":1,"from_pane":true}"#).unwrap();
        assert_eq!((tap.x, tap.y), (Some(200.5), Some(300.2)));
        let typed = ControlRequest::from_json(r#"{"op":"wait","seconds":"1.5","x":7,"dy":-20.6}"#).unwrap();
        assert_eq!((typed.seconds, typed.x, typed.dy), (Some(1.5), Some(7.0), Some(-20)));
        let drag = ControlRequest::from_json(r#"{"op":"drag","path":[[10.5,20],[30,40.25]]}"#).unwrap();
        assert_eq!(drag.drag_points(), vec![(10.5, 20.0), (30.0, 40.25)]);
        assert!(!ControlRequest::from_json(r#"{"op":"click","css":0.0}"#).unwrap().css);
    }

    #[test]
    fn tab_reply_flattens_tab_info() {
        let reply = ControlReply::Tab(Box::new(TabReply {
            page: Some("hello".into()),
            ..TabReply::of(TabInfo {
                tab: "tab1".into(),
                title: "T".into(),
                url: "https://a".into(),
                loading: false,
                selected: true,
                acted: Some(true),
                prompts: None,
            })
        }));
        let raw = serde_json::to_string(&reply).unwrap();
        assert!(raw.contains("\"tab\":\"tab1\""));
        assert!(raw.contains("\"page\":\"hello\""));
        assert!(raw.contains("\"acted\":true"));
        assert!(!raw.contains("\"prompts\""));
        let back: TabReply = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.info.tab, "tab1");
        assert_eq!(back.page.as_deref(), Some("hello"));
        assert_eq!(back.info.acted, Some(true));
        assert!(back.info.prompts.is_none());
    }
}
