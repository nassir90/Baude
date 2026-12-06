//! The main area in panes (Tiles.region; tiling.Tiles): chats (each a full chat), terminals and hosts' browsers, in
//! rows and columns of any depth, laid out by Meta (layout, set_layout). A layout is a tree: {"row": [node, …],
//! "sizes": [weight, …]}, {"column": […], "sizes": […]}, or a pane: {"pane": id} for one open already, {"kind":
//! "chat", "chat": id} for a chat in a new pane, {"kind": "terminal" | "browser", "host": name}. With one pane the
//! window is as it always was; with more, each has a bar (icon, title, host dimmed, × but on the last chat's) and the
//! one with the keys is outlined; only that one's chat drives the side panel, the title and the focus (#917).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::state::HostItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Chat,
    Terminal,
    Browser,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Terminal => "terminal",
            Self::Browser => "browser",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Chat => "baude-claude-symbolic",
            Self::Terminal => "utilities-terminal-symbolic",
            Self::Browser => "web-browser-symbolic",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "chat" => Some(Self::Chat),
            "terminal" => Some(Self::Terminal),
            "browser" => Some(Self::Browser),
            _ => None,
        }
    }
}

/// One pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// Its host's name, dimmed after the title.
    pub host: String,
    /// A chat pane's chat (None: a new chat not started yet).
    pub chat: Option<HostItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    Row,
    Column,
}

impl Axis {
    fn key(self) -> &'static str {
        match self {
            Self::Row => "row",
            Self::Column => "column",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Pane(String),
    Split {
        axis: Axis,
        children: Vec<Node>,
        sizes: Vec<f64>,
    },
}

/// A new pane a layout asks for, to be made by the frontend (a terminal opened, a browser reached).
#[derive(Clone, Debug, PartialEq)]
pub struct NewPane {
    pub kind: Kind,
    pub chat: Option<String>,
    pub host: Option<String>,
}

/// Each pane's place in the frame: whether it's at the left edge (its start gap) and the top (its gap under the bar).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub pane: String,
    pub left: bool,
    pub top: bool,
}

/// The panes and their layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiles {
    pub root: Node,
    pub panes: BTreeMap<String, Pane>,
    /// The pane with the keys.
    pub current: String,
    /// Layouts Meta's changes replaced, for Undo.
    pub undo: Vec<Value>,
    next: u64,
}

impl Tiles {
    /// The window's one chat pane.
    pub fn new(chat: Option<HostItem>, title: &str, host: &str) -> Self {
        let pane = Pane {
            id: "p1".into(),
            kind: Kind::Chat,
            title: title.into(),
            host: host.into(),
            chat,
        };
        Self {
            root: Node::Pane("p1".into()),
            current: "p1".into(),
            panes: BTreeMap::from([("p1".into(), pane)]),
            undo: Vec::new(),
            next: 2,
        }
    }

    /// More than one pane: each has its bar.
    pub fn tiled(&self) -> bool {
        self.panes.len() > 1
    }

    pub fn current_pane(&self) -> &Pane {
        &self.panes[&self.current]
    }

    /// The chat with the keys: what drives the side panel, the window's title and the focus.
    pub fn keyed_chat(&self) -> Option<&Pane> {
        let current = self.current_pane();
        if current.kind == Kind::Chat {
            return Some(current);
        }
        self.order()
            .into_iter()
            .map(|id| &self.panes[&id])
            .find(|p| p.kind == Kind::Chat)
    }

    /// Each pane's id, in the layout's order.
    pub fn order(&self) -> Vec<String> {
        fn walk(node: &Node, out: &mut Vec<String>) {
            match node {
                Node::Pane(id) => out.push(id.clone()),
                Node::Split { children, .. } => children.iter().for_each(|c| walk(c, out)),
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    pub fn chats(&self) -> usize {
        self.panes.values().filter(|p| p.kind == Kind::Chat).count()
    }

    /// The pane focused (a click, the focus coming into it).
    pub fn focus(&mut self, id: &str) -> bool {
        if self.panes.contains_key(id) && self.current != id {
            self.current = id.to_owned();
            true
        } else {
            false
        }
    }

    /// Whether a pane has its ×: every one but the last chat's.
    pub fn closable(&self, id: &str) -> bool {
        self.panes
            .get(id)
            .is_some_and(|p| p.kind != Kind::Chat || self.chats() > 1)
    }

    /// The layout as set_layout takes it, each pane with its kind, title and host to read.
    pub fn layout(&self) -> Value {
        self.spec(&self.root)
    }

    fn spec(&self, node: &Node) -> Value {
        match node {
            Node::Pane(id) => {
                let p = &self.panes[id];
                json!({"pane": id, "kind": p.kind.key(), "title": p.title, "host": p.host})
            }
            Node::Split {
                axis,
                children,
                sizes,
            } => {
                let total: f64 = sizes.iter().sum();
                let sizes: Vec<i64> = sizes
                    .iter()
                    .map(|s| ((1000.0 * s / total).round() as i64).max(1))
                    .collect();
                json!({axis.key(): children.iter().map(|c| self.spec(c)).collect::<Vec<_>>(), "sizes": sizes})
            }
        }
    }

    /// Meta's set_layout: panes named by id kept, new ones asked for (made: their panes, in the order asked), those
    /// left out closed (never every chat). Returns the panes closed. Err: what's wrong, the layout left as it was.
    pub fn set_layout(
        &mut self,
        spec: &Value,
        make: &mut dyn FnMut(&NewPane) -> Result<Pane, String>,
    ) -> Result<Vec<Pane>, String> {
        let mut named = Vec::new();
        let mut new = 0;
        walk_spec(spec, &mut |node| {
            check_node(node)?;
            if let Some(id) = node.get("pane").and_then(Value::as_str) {
                named.push(id.to_owned());
            } else if node.get("kind").is_some() {
                new += 1;
                let kind = node["kind"].as_str().and_then(Kind::parse);
                if kind.is_none() {
                    return Err(format!(
                        "A new pane's kind is chat, terminal or browser, not {}.",
                        node["kind"]
                    ));
                }
            }
            Ok(())
        })?;
        let chat_kept = named
            .iter()
            .any(|id| self.panes.get(id).is_some_and(|p| p.kind == Kind::Chat));
        let chat_new = {
            let mut found = false;
            let _ = walk_spec(spec, &mut |n| {
                found |= n.get("kind").and_then(Value::as_str) == Some("chat");
                Ok(())
            });
            found
        };
        if !chat_kept && !chat_new {
            return Err("A chat's pane must stay in the layout.".into());
        }
        let missing: Vec<_> = named
            .iter()
            .filter(|id| !self.panes.contains_key(*id))
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "No pane {}: the panes are {}.",
                missing.join(", "),
                self.order().join(", ")
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        if !named.iter().all(|id| seen.insert(id.clone())) {
            return Err("A pane can be in the layout only once.".into());
        }
        let before = self.layout();
        let mut made = Vec::new();
        let root = self.build(spec, make, &mut made)?;
        self.root = root;
        for pane in &made {
            self.panes.insert(pane.id.clone(), pane.clone());
        }
        let order = self.order();
        let closed: Vec<Pane> = self
            .panes
            .keys()
            .filter(|id| !order.contains(id))
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|id| self.panes.remove(&id))
            .collect();
        if !self.panes.contains_key(&self.current) {
            self.current = order
                .iter()
                .find(|id| self.panes[*id].kind == Kind::Chat)
                .cloned()
                .unwrap_or_else(|| order[0].clone());
        }
        let _ = new;
        self.undo.push(before);
        Ok(closed)
    }

    fn build(
        &mut self,
        spec: &Value,
        make: &mut dyn FnMut(&NewPane) -> Result<Pane, String>,
        made: &mut Vec<Pane>,
    ) -> Result<Node, String> {
        if let Some(id) = spec.get("pane").and_then(Value::as_str) {
            return Ok(Node::Pane(id.to_owned()));
        }
        for axis in [Axis::Row, Axis::Column] {
            if let Some(children) = spec.get(axis.key()).and_then(Value::as_array) {
                let sizes: Vec<f64> = spec
                    .get("sizes")
                    .and_then(Value::as_array)
                    .map(|s| s.iter().filter_map(Value::as_f64).collect())
                    .unwrap_or_else(|| vec![1.0; children.len()]);
                let nodes = children
                    .iter()
                    .map(|c| self.build(c, make, made))
                    .collect::<Result<Vec<_>, _>>()?;
                return Ok(if nodes.len() == 1 {
                    nodes
                        .into_iter()
                        .next()
                        .unwrap_or(Node::Pane(String::new()))
                } else {
                    Node::Split {
                        axis,
                        children: nodes,
                        sizes,
                    }
                });
            }
        }
        let ask = NewPane {
            kind: spec["kind"]
                .as_str()
                .and_then(Kind::parse)
                .unwrap_or(Kind::Chat),
            chat: spec.get("chat").and_then(Value::as_str).map(str::to_owned),
            host: spec.get("host").and_then(Value::as_str).map(str::to_owned),
        };
        let mut pane = make(&ask)?;
        pane.id = format!("p{}", self.next);
        self.next += 1;
        let id = pane.id.clone();
        made.push(pane);
        Ok(Node::Pane(id))
    }

    /// × on a pane (not the last chat's): the panes beside it take its room.
    pub fn close(&mut self, id: &str) -> Option<Pane> {
        if !self.closable(id) {
            return None;
        }
        let spec = prune(&revive_ids(&self.layout()), id);
        self.set_layout(&spec, &mut |_| Err("nothing new".into()))
            .ok()?
            .into_iter()
            .next()
    }

    /// Undo on Meta's change: the layout before it (closed panes opened again by make).
    pub fn undo(
        &mut self,
        make: &mut dyn FnMut(&NewPane) -> Result<Pane, String>,
    ) -> Result<(), String> {
        let Some(before) = self.undo.pop() else {
            return Ok(());
        };
        let spec = reopen(&before, &self.panes);
        self.set_layout(&spec, make)?;
        self.undo.pop();
        Ok(())
    }

    /// The gaps each pane is set into the frame with (tiling.edges).
    pub fn edges(&self) -> Vec<Edge> {
        fn walk(node: &Node, left: bool, top: bool, out: &mut Vec<Edge>) {
            match node {
                Node::Pane(id) => out.push(Edge {
                    pane: id.clone(),
                    left,
                    top,
                }),
                Node::Split { axis, children, .. } => {
                    for (i, child) in children.iter().enumerate() {
                        match axis {
                            Axis::Row => walk(child, left && i == 0, top, out),
                            Axis::Column => walk(child, left, top && i == 0, out),
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, true, true, &mut out);
        out
    }

    /// The gap between two panes dragged: the split at path's sizes set.
    pub fn resize(&mut self, path: &[usize], sizes: Vec<f64>) {
        let mut node = &mut self.root;
        for &i in path {
            match node {
                Node::Split { children, .. } if i < children.len() => node = &mut children[i],
                _ => return,
            }
        }
        if let Node::Split {
            sizes: own,
            children,
            ..
        } = node
            && sizes.len() == children.len()
        {
            *own = sizes;
        }
    }
}

fn walk_spec(
    spec: &Value,
    visit: &mut dyn FnMut(&Value) -> Result<(), String>,
) -> Result<(), String> {
    visit(spec)?;
    for axis in ["row", "column"] {
        for child in spec
            .get(axis)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            walk_spec(child, visit)?;
        }
    }
    Ok(())
}

/// A layout's node as set_layout takes it, or what's wrong (tiling.check_node).
pub fn check_node(node: &Value) -> Result<(), String> {
    let Some(obj) = node.as_object() else {
        return Err("A layout's node is an object: a row, a column or a pane.".into());
    };
    let axis = ["row", "column"].into_iter().find(|a| obj.contains_key(*a));
    let Some(axis) = axis else {
        if !obj.contains_key("pane") && !obj.contains_key("kind") {
            return Err(
                "A layout's node is {\"row\": […]}, {\"column\": […]}, {\"pane\": id} or {\"kind\": …, \"host\": …}."
                    .into(),
            );
        }
        return Ok(());
    };
    let children = obj[axis].as_array().filter(|c| !c.is_empty());
    let Some(children) = children else {
        return Err(format!("A {axis} needs one pane or more."));
    };
    if let Some(sizes) = obj.get("sizes").filter(|s| !s.is_null()) {
        let ok = sizes.as_array().is_some_and(|s| {
            s.len() == children.len()
                && s.iter()
                    .all(|x| x.as_f64().is_some_and(|x| x > 0.0) && !x.is_boolean())
        });
        if !ok {
            return Err(format!(
                "sizes: one positive number for each of the {axis}'s {} panes.",
                children.len()
            ));
        }
    }
    Ok(())
}

/// A layout as layout() gives it, as set_layout takes it: each pane by its id alone.
pub fn revive_ids(spec: &Value) -> Value {
    if let Some(id) = spec.get("pane") {
        return json!({"pane": id});
    }
    let axis = if spec.get("row").is_some() {
        "row"
    } else {
        "column"
    };
    let children: Vec<Value> = spec[axis]
        .as_array()
        .into_iter()
        .flatten()
        .map(revive_ids)
        .collect();
    json!({axis: children, "sizes": spec["sizes"]})
}

/// A layout from before, its panes that have gone asked for again (by what they were).
fn reopen(spec: &Value, panes: &BTreeMap<String, Pane>) -> Value {
    if let Some(id) = spec.get("pane").and_then(Value::as_str) {
        if panes.contains_key(id) {
            return json!({"pane": id});
        }
        let mut node = json!({"kind": spec["kind"]});
        if let Some(host) = spec
            .get("host")
            .filter(|h| h.as_str().is_some_and(|h| !h.is_empty()))
        {
            node["host"] = host.clone();
        }
        return node;
    }
    let axis = if spec.get("row").is_some() {
        "row"
    } else {
        "column"
    };
    let children: Vec<Value> = spec[axis]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| reopen(c, panes))
        .collect();
    json!({axis: children, "sizes": spec["sizes"]})
}

/// spec without the pane id (a row or column left with one pane: that pane).
pub fn prune(spec: &Value, id: &str) -> Value {
    for axis in ["row", "column"] {
        if let Some(children) = spec.get(axis).and_then(Value::as_array) {
            let sizes: Vec<Value> = spec
                .get("sizes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_else(|| vec![json!(1); children.len()]);
            let kept: Vec<(Value, Value)> = children
                .iter()
                .zip(sizes)
                .filter(|(c, _)| c.get("pane").and_then(Value::as_str) != Some(id))
                .map(|(c, s)| (prune(c, id), s))
                .collect();
            if kept.len() == 1 {
                return kept
                    .into_iter()
                    .next()
                    .map(|(c, _)| c)
                    .unwrap_or(Value::Null);
            }
            let (c, s): (Vec<_>, Vec<_>) = kept.into_iter().unzip();
            return json!({axis: c, "sizes": s});
        }
    }
    spec.clone()
}

/// Where a new pane goes beside another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Tiles {
    /// A new pane beside of (the one with the keys, if none) on side: given the keys.
    pub fn open(&mut self, mut pane: Pane, side: Side, of: Option<&str>) -> String {
        let of = of.unwrap_or(&self.current).to_owned();
        pane.id = format!("p{}", self.next);
        self.next += 1;
        let id = pane.id.clone();
        fn place(node: &mut Node, of: &str, new: &str, side: Side) -> bool {
            match node {
                Node::Pane(p) if p == of => {
                    let (axis, first) = match side {
                        Side::Left => (Axis::Row, true),
                        Side::Right => (Axis::Row, false),
                        Side::Above => (Axis::Column, true),
                        Side::Below => (Axis::Column, false),
                    };
                    let old = Node::Pane(of.to_owned());
                    let new = Node::Pane(new.to_owned());
                    let children = if first {
                        vec![new, old]
                    } else {
                        vec![old, new]
                    };
                    *node = Node::Split {
                        axis,
                        children,
                        sizes: vec![1.0, 1.0],
                    };
                    true
                }
                Node::Pane(_) => false,
                Node::Split { children, .. } => {
                    children.iter_mut().any(|c| place(c, of, new, side))
                }
            }
        }
        place(&mut self.root, &of, &id, side);
        self.panes.insert(id.clone(), pane);
        self.current = id.clone();
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn maker(kind: &NewPane) -> Result<Pane, String> {
        Ok(Pane {
            id: String::new(),
            kind: kind.kind,
            title: kind.kind.key().into(),
            host: kind.host.clone().unwrap_or_default(),
            chat: None,
        })
    }

    #[test]
    fn meta_lays_out_and_panes_close() {
        let mut tiles = Tiles::new(None, "Chat", "local");
        assert!(!tiles.tiled());
        tiles
            .set_layout(&json!({"row": [{"pane": "p1"}, {"kind": "terminal", "host": "box"}], "sizes": [2, 1]}), &mut maker)
            .unwrap();
        assert!(tiles.tiled());
        assert_eq!(tiles.order(), ["p1", "p2"]);
        assert!(!tiles.closable("p1"));
        assert_eq!(
            tiles.edges()[1],
            Edge {
                pane: "p2".into(),
                left: false,
                top: true
            }
        );
        tiles.focus("p2");
        assert_eq!(tiles.keyed_chat().unwrap().id, "p1");
        let closed = tiles.close("p2").unwrap();
        assert_eq!(closed.kind, Kind::Terminal);
        assert!(!tiles.tiled());
        assert_eq!(tiles.current, "p1");
    }

    #[test]
    fn refuses_bad_layouts() {
        let mut tiles = Tiles::new(None, "Chat", "local");
        assert!(
            tiles
                .set_layout(&json!({"kind": "terminal"}), &mut maker)
                .is_err()
        );
        assert!(
            tiles
                .set_layout(
                    &json!({"row": [{"pane": "p1"}, {"pane": "p9"}]}),
                    &mut maker
                )
                .is_err()
        );
        assert!(
            tiles
                .set_layout(
                    &json!({"row": [{"pane": "p1"}, {"pane": "p1"}]}),
                    &mut maker
                )
                .is_err()
        );
        assert!(
            tiles
                .set_layout(&json!({"row": [], "sizes": []}), &mut maker)
                .is_err()
        );
        assert_eq!(tiles.order(), ["p1"]);
    }

    #[test]
    fn undo_reopens() {
        let mut tiles = Tiles::new(None, "Chat", "local");
        tiles.open(
            maker(&NewPane {
                kind: Kind::Browser,
                chat: None,
                host: None,
            })
            .unwrap(),
            Side::Below,
            None,
        );
        assert_eq!(tiles.current, "p2");
        tiles
            .set_layout(&json!({"pane": "p1"}), &mut maker)
            .unwrap();
        tiles.undo(&mut maker).unwrap();
        assert_eq!(tiles.panes.len(), 2);
    }
}
