//! The health light at a window's top left (healthlight.HealthLight, BaudeInternal#521, #537): this machine's host's
//! health, quiet in the header's colour (a warning sign while there's something to look at, the recent-notices sign
//! else), and on a click its list: Memory pressure, Disk pressure, OOM Killed with its time, the memory the host and
//! its agents take; then Recent, the notices the app's shown lately.

use std::collections::VecDeque;

use serde_json::{Value, json};

use crate::copy::say;

/// The most notices Recent lists.
pub const RECENT_MOST: usize = 30;

/// The light: its icon and tooltip.
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    pub icon: &'static str,
    pub tip: String,
    /// Something to look at: the warning sign.
    pub warn: bool,
}

/// A row of the list: its icon, title and subtitle.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub icon: &'static str,
    pub title: String,
    pub subtitle: Option<String>,
}

/// A notice the app showed: its words, when, and its button's label (Copy, Open…), if it had one.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub words: String,
    pub at: f64,
    pub button: Option<String>,
}

/// The notices shown lately (widgets.TOAST_LOG), newest last.
#[derive(Clone, Debug, Default)]
pub struct Notices(VecDeque<Notice>);

impl Notices {
    pub fn push(&mut self, words: String, button: Option<String>) {
        let at = jiff::Timestamp::now().as_millisecond() as f64 / 1000.;
        self.0.push_back(Notice { words, at, button });
        while self.0.len() > 200 {
            self.0.pop_front();
        }
    }

    /// Recent's rows: newest first, RECENT_MOST at most.
    pub fn recent(&self) -> Vec<Notice> {
        self.0.iter().rev().take(RECENT_MOST).cloned().collect()
    }
}

/// The list as it is now (on each opening).
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    /// "<host>'s host", over the items, while there are any.
    pub title: Option<String>,
    pub items: Vec<Item>,
    /// Host … · agents … of …, when the machine's memory is known.
    pub memory: Option<String>,
    pub recent_title: String,
    pub recent: Vec<(Notice, String)>,
    /// Recent has nothing: what's said instead.
    pub nothing: String,
    /// An OOM kill's report shown: sent so it goes (health_seen).
    pub seen: Option<Value>,
}

fn entries(health: &Value) -> &[Value] {
    health["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// The light as the host's health is now.
pub fn light(health: &Value) -> Light {
    let n = entries(health).len();
    if n > 0 {
        Light {
            icon: "dialog-warning-symbolic",
            tip: say("health.tip_items", &[("n", n.into())]),
            warn: true,
        }
    } else {
        Light {
            icon: "document-open-recent-symbolic",
            tip: say("health.tip", &[]),
            warn: false,
        }
    }
}

/// The list: health is this machine's host's info's health (null if unknown), host its name.
pub fn list(health: &Value, host: &str, notices: &Notices) -> List {
    let items: Vec<Item> = entries(health).iter().map(item).collect();
    let oom = entries(health).iter().any(|i| i["kind"] == "oom");
    let memory = &health["memory"];
    let memory = memory["total"].as_f64().filter(|t| *t > 0.).map(|_| {
        let b = |k: &str| memory_bytes(memory[k].as_f64());
        say(
            "health.memory_line",
            &[
                ("host", b("host").into()),
                ("agents", b("agents").into()),
                ("total", b("total").into()),
            ],
        )
    });
    List {
        title: (!items.is_empty()).then(|| say("health.title", &[("host", host.into())])),
        items,
        memory,
        recent_title: say("health.recent", &[]),
        recent: notices
            .recent()
            .into_iter()
            .map(|n| {
                let when = clock_when(n.at);
                (n, when)
            })
            .collect(),
        nothing: say("health.nothing_yet", &[]),
        seen: oom.then(|| json!({"op": "health_seen", "kind": "oom"})),
    }
}

fn item(item: &Value) -> Item {
    match item["kind"].as_str() {
        Some("memory") => Item {
            icon: "dialog-warning-symbolic",
            title: say("health.memory_pressure", &[]),
            subtitle: None,
        },
        Some("disk") => Item {
            icon: "drive-harddisk-symbolic",
            title: say("health.disk_pressure", &[]),
            subtitle: Some(say(
                "health.disk_free",
                &[("free", memory_bytes(item["free"].as_f64()).into())],
            )),
        },
        _ => Item {
            icon: "dialog-warning-symbolic",
            title: say(
                "health.oom",
                &[(
                    "time",
                    item["at"]
                        .as_f64()
                        .map(clock_when)
                        .unwrap_or_default()
                        .into(),
                )],
            ),
            subtitle: None,
        },
    }
}

/// Bytes as memory is said (wording.format_bytes(n, "memory")): 1.2 GB, 640 MB, – for unknown.
pub fn memory_bytes(n: Option<f64>) -> String {
    let Some(n) = n else {
        return "–".into();
    };
    let v = n.max(0.);
    if v >= (1u64 << 30) as f64 {
        say(
            "telemetry.size_gb",
            &[("gb", format!("{:.1}", v / (1u64 << 30) as f64).into())],
        )
    } else {
        say(
            "images.size_mb",
            &[("mb", format!("{:.0}", v / (1u64 << 20) as f64).into())],
        )
    }
}

/// When something was, by the clock (widgets.clock_when): 09:12 today, Mon 09:12 in the week before, else 3 Nov.
pub fn clock_when(at: f64) -> String {
    let Ok(stamp) = jiff::Timestamp::from_millisecond((at * 1000.) as i64) else {
        return String::new();
    };
    let tz = jiff::tz::TimeZone::system();
    let then = stamp.to_zoned(tz.clone());
    let today = jiff::Timestamp::now().to_zoned(tz).date();
    let days = (today - then.date()).get_days();
    if then.date() == today {
        then.strftime("%H:%M").to_string()
    } else if days < 7 {
        then.strftime("%a %H:%M").to_string()
    } else {
        format!("{} {}", then.day(), then.strftime("%b"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_warns_only_while_there_is_something() {
        assert!(!light(&Value::Null).warn);
        let h = json!({"items": [{"kind": "disk", "free": 2147483648u64}, {"kind": "oom", "at": 0}],
                       "memory": {"total": 17179869184u64, "host": 104857600, "agents": 1073741824}});
        let l = light(&h);
        assert_eq!(l.tip, "Host health: 2 things to look at");
        let list = list(&h, "studio", &Notices::default());
        assert_eq!(list.title.as_deref(), Some("studio's host"));
        assert_eq!(
            list.items[0].subtitle.as_deref(),
            Some("2.0 GB free where the host keeps its state")
        );
        assert_eq!(
            list.memory.as_deref(),
            Some("Host 100 MB · agents 1.0 GB of 16.0 GB")
        );
        assert!(list.seen.is_some());
        assert_eq!(list.nothing, "Nothing yet");
    }
}
