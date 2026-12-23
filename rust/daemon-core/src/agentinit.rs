//! What a chat's agent said of itself as it started (claude's initialize answer: its commands, agents, models), kept
//! for a head attaching while no agent runs. Every chat ever had here keeps one, archived ones too, and they hardly
//! differ: held as a parsed Value each, 582 chats' were most of a host's memory. So each part is held as its JSON's
//! text, once however many chats have it.

use std::{
    collections::HashSet,
    sync::{Arc, LazyLock, Mutex},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// An agent's init: its fields' names, each with its value's JSON text.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AgentInit(Arc<[(Arc<str>, Arc<str>)]>);

/// The texts held, and how many there were after those no chat holds were last let go.
#[derive(Default)]
struct Texts {
    held: HashSet<Arc<str>>,
    kept: usize,
}

static TEXTS: LazyLock<Mutex<Texts>> = LazyLock::new(Default::default);

impl Texts {
    fn one(&mut self, text: &str) -> Arc<str> {
        if let Some(had) = self.held.get(text) {
            return Arc::clone(had);
        }
        // (those only this set holds let go each time it's doubled)
        if self.held.len() >= (self.kept * 2).max(256) {
            self.held.retain(|t| Arc::strong_count(t) > 1);
            self.kept = self.held.len();
        }
        let new: Arc<str> = text.into();
        self.held.insert(Arc::clone(&new));
        new
    }
}

impl AgentInit {
    /// An init as its agent said it (any JSON it says; one that isn't an object says nothing).
    pub(crate) fn of(said: &Value) -> Self {
        let Some(said) = said.as_object() else { return Self::default() };
        // (written out before the lock's taken)
        let parts: Vec<(&String, String)> = said.iter().map(|(k, v)| (k, v.to_string())).collect();
        let mut texts = TEXTS.lock().unwrap_or_else(|e| e.into_inner());
        Self(parts.iter().map(|(k, v)| (texts.one(k), texts.one(v))).collect())
    }

    /// It as JSON again.
    pub(crate) fn value(&self) -> Value {
        let parts = self.0.iter().filter_map(|(k, v)| Some((k.to_string(), serde_json::from_str(v).ok()?)));
        Value::Object(parts.collect::<Map<_, _>>())
    }
}

impl Serialize for AgentInit {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.value().serialize(s)
    }
}

impl<'de> Deserialize<'de> for AgentInit {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(|said| Self::of(&said))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_init_comes_back_as_it_was_said() {
        let said = json!({"commands": [{"name": "b", "n": 1.50}, {"name": "a", "é": null}], "account": {}, "applied": true});
        let init = AgentInit::of(&said);
        assert_eq!(init.value(), said);
        // (its fields in the order they were said)
        assert_eq!(serde_json::to_string(&init).unwrap(), said.to_string());
        let read: AgentInit = serde_json::from_str(&said.to_string()).unwrap();
        assert_eq!(read, init);
        assert_eq!(AgentInit::of(&json!([1])).value(), json!({}));
    }

    #[test]
    fn chats_with_the_same_part_share_it() {
        let a = AgentInit::of(&json!({"commands": ["shared by two"], "pid": 1}));
        let b = AgentInit::of(&json!({"commands": ["shared by two"], "pid": 2}));
        assert!(Arc::ptr_eq(&a.0[0].1, &b.0[0].1));
        assert_ne!(a, b);
    }

    #[test]
    fn texts_no_chat_holds_are_let_go() {
        let mut texts = Texts::default();
        let kept = texts.one("kept");
        for n in 0..10_000 {
            texts.one(&n.to_string());
        }
        assert!(texts.held.len() <= 257, "{}", texts.held.len());
        assert!(Arc::ptr_eq(&kept, &texts.one("kept")));
    }

    /// (by hand: what this machine's chats' inits take, a parsed Value each as they were kept before, then as kept now)
    #[test]
    #[ignore]
    fn what_the_inits_here_take() {
        #[derive(Deserialize)]
        struct Kept {
            init: Option<Value>,
        }
        let footprint = || {
            let said = crate::machine::own_memory();
            said.iter().find(|(name, _)| *name == "footprint").unwrap().1 as f64 / 1048576.0
        };
        let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".local/share/baude/server/sessions");
        let files: Vec<Vec<u8>> = std::fs::read_dir(dir).unwrap().flatten().filter_map(|e| std::fs::read(e.path()).ok()).collect();
        let each = || files.iter().filter_map(|f| serde_json::from_slice::<Kept>(f).ok()?.init);
        let start = footprint();
        let t = std::time::Instant::now();
        let now: Vec<AgentInit> = each().map(|v| AgentInit::of(&v)).collect();
        let (after, took) = (footprint(), t.elapsed());
        let t = std::time::Instant::now();
        let before: Vec<Value> = each().collect();
        eprintln!(
            "{} inits: {:.1} MB as Values ({:?}), {:.1} MB now ({took:?})",
            before.len(), footprint() - after, t.elapsed(), after - start
        );
        assert!(now.iter().zip(&before).all(|(a, b)| a.value() == *b));
    }
}
