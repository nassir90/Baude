//! Typed wire and disk structs for Emission: every profile/state file, profile-socket request, tool reply, prompt,
//! download, cookie, pointer event and watch frame (serde derive, no hand-built JSON).

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

// ----------------------------------------------------------------------------------------------- serde helpers

fn de_opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

fn de_opt_string_allow_empty<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::String(s)) => Some(s),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

fn de_opt_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(v.and_then(|v| {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    }))
}

fn de_opt_u32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    de_opt_f64(d).map(|v| v.and_then(|n| (n >= 0.0).then_some(n as u32)))
}

fn de_opt_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    de_opt_f64(d).map(|v| v.map(|n| n as i64))
}

fn de_truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        Some(Value::Bool(b)) => b,
        Some(Value::Null) | None => false,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    })
}

fn de_opt_bool_default_true<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(match v {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    })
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
    Points(Vec<[f64; 2]>),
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
    pub value: Option<Value>,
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
            Some(PathArg::Points(pts)) => pts.iter().map(|p| (p[0], p[1])).collect(),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clicked: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered_by: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dragged: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pasted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrolled: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_view: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<SizeReply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Value>,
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

    pub fn set_changed(&mut self, changed: Value) {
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
        let v = serde_json::to_value(&reply).unwrap();
        assert_eq!(v["tab"], "tab1");
        assert_eq!(v["page"], "hello");
        assert_eq!(v["acted"], true);
        assert!(v.get("prompts").is_none());
    }
}
