//! The Docker view's state (dockerview.DockerView), laid out as the Kubernetes view is: the host's Docker contexts,
//! its categories in the sidebar (Containers, running and all; Images; Volumes; Networks; Compose Projects), a page's
//! objects in a [`Table`], one inspected beside it (JSON or YAML), and a container or Compose project started,
//! stopped, restarted or removed (a remove asked first). No I/O: each step gives the `docker` request to send.

use serde_json::{Map, Value, json};

use crate::{
    copy::say,
    resources::{
        Act, Ask, Choice, Column, Confirm, Details, Fault, ResourceView, Row, RowButtons, Screen,
        SideRow, Step, Table,
    },
};

pub const HIDDEN_SETTING: &str = "docker_hidden";

/// A page of the sidebar: what one of its rows lists.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub title: String,
    pub key: String,
    pub what: String,
}

impl Page {
    fn from_wire(v: &Value) -> Self {
        Self {
            title: v["title"].as_str().unwrap_or_default().to_owned(),
            key: v["key"].as_str().unwrap_or_default().to_owned(),
            what: v["what"].as_str().unwrap_or_default().to_owned(),
        }
    }

    /// Running containers: the page the view opens on.
    pub fn running() -> Self {
        Self {
            title: "Running".into(),
            key: "running".into(),
            what: "running containers".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub icon: String,
    pub pages: Vec<Page>,
}

impl Section {
    pub fn single(&self) -> bool {
        self.pages.len() == 1 && self.pages[0].title == self.title
    }
}

/// An action's label in a row's ⋮.
pub fn action_label(action: &str) -> String {
    say(
        match action {
            "start" => "new_session.start",
            "stop" => "common.stop",
            "restart" => "shared_settings.restart",
            _ => "common.remove",
        },
        &[],
    )
}

#[derive(Clone, Debug, Default)]
pub struct Docker {
    pub contexts: Vec<(String, bool)>,
    pub context: Option<String>,
    pub sections: Vec<Section>,
    pub page: Option<Page>,
    pub table: Table,
    table_page: Option<String>,
    pub screen: Option<Screen>,
    pub status_reading: String,
    pub details: Option<Details>,
    /// Inspected as YAML (docker_inspect), else JSON.
    pub yaml: bool,
    generation: u64,
}

fn docker(what: &str) -> Value {
    json!({"op": "docker", "what": what})
}

impl Docker {
    pub fn new(settings: &Map<String, Value>) -> Self {
        Self {
            page: Some(Page::running()),
            screen: Some(Screen::Reading),
            yaml: settings.get("docker_inspect").and_then(Value::as_str) == Some("yaml"),
            ..Self::default()
        }
    }

    pub fn page(&self) -> Page {
        self.page.clone().unwrap_or_else(Page::running)
    }

    fn ask(&self, mut request: Value, step: Step) -> Ask {
        if let Some(c) = &self.context {
            request["context"] = json!(c);
        }
        Ask {
            generation: self.generation,
            step,
            request,
        }
    }

    fn next(&mut self, request: Value, step: Step) -> Ask {
        self.generation += 1;
        self.ask(request, step)
    }

    fn failed(&mut self, reply: &Value) -> bool {
        if let Some(dep) = reply.get("missing").filter(|d| d.is_object()) {
            self.screen = Some(Screen::Missing(dep.clone()));
            return true;
        }
        if let Some(fault) = Fault::of(reply) {
            self.table.set_rows(vec![]);
            self.screen = Some(Screen::Fault(fault));
            return true;
        }
        false
    }

    /// contexts' answer: the categories, the contexts; the one wanted read (the one shown last (docker_context),
    /// else docker's current, else the first).
    fn got_contexts(&mut self, reply: &Value, last: Option<&str>) -> Option<Ask> {
        if reply.get("missing").is_some_and(Value::is_object) {
            self.failed(reply);
            return None;
        }
        self.sections = reply["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| Section {
                title: s["title"].as_str().unwrap_or_default().into(),
                icon: s["icon"].as_str().unwrap_or_default().into(),
                pages: s["pages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(Page::from_wire)
                    .collect(),
            })
            .collect();
        self.contexts = reply["contexts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                (
                    c["name"].as_str().unwrap_or_default().to_owned(),
                    c["current"].as_bool().unwrap_or(false),
                )
            })
            .collect();
        if self.failed(reply) {
            return None;
        }
        if self.contexts.is_empty() {
            let said = say("docker.no_context", &[]);
            self.status_reading = said.clone();
            self.screen = Some(Screen::Empty(said));
            return None;
        }
        let want = last
            .filter(|l| self.contexts.iter().any(|(n, _)| n == l))
            .map(str::to_owned)
            .or_else(|| {
                self.contexts
                    .iter()
                    .find(|(_, c)| *c)
                    .map(|(n, _)| n.clone())
            })
            .unwrap_or_else(|| self.contexts[0].0.clone());
        Some(self.switch(&want).0)
    }

    pub fn load(&mut self) -> Ask {
        let page = self.page();
        let mut msg = docker("list");
        msg["page"] = json!(page.key);
        self.next(msg, Step::List)
    }

    fn listed(&mut self, reply: &Value, settings: &Map<String, Value>) {
        if self.failed(reply) {
            return;
        }
        let page = self.page();
        let columns: Vec<Column> = reply["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Column::from_wire)
            .collect();
        if self.table_page.as_deref() != Some(&page.key) || self.table.columns != columns {
            let selected = self
                .table
                .selected
                .take()
                .filter(|_| self.table_page.as_deref() == Some(&page.key));
            self.table = Table::new(&page.key, columns, settings, HIDDEN_SETTING);
            self.table.selected = selected;
            self.table_page = Some(page.key.clone());
        }
        self.table.set_rows(
            reply["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned()
                .map(Row::from_wire)
                .collect(),
        );
        self.screen = Some(Screen::Table);
    }

    fn inspect_ask(&self) -> Option<Ask> {
        let id = self.details.as_ref()?.key.clone();
        Some(Ask {
            generation: self.generation,
            step: Step::Details(id.clone()),
            request: json!({"op": "docker", "what": "inspect", "context": self.context, "page": self.page().key,
                            "id": id, "format": if self.yaml { "yaml" } else { "json" }}),
        })
    }

    /// JSON or YAML picked: the object inspected again; the settings change (docker_inspect).
    pub fn set_yaml(&mut self, yaml: bool) -> (Map<String, Value>, Option<Ask>) {
        self.yaml = yaml;
        let change = Map::from_iter([(
            "docker_inspect".into(),
            json!(if yaml { "yaml" } else { "json" }),
        )]);
        if let Some(d) = self.details.as_mut() {
            d.text = None;
        }
        (change, self.inspect_ask())
    }

    /// A container's or a Compose project's log followed in the dock (docker_follow logs).
    pub fn logs_request(&self, row: usize) -> Option<(String, Value)> {
        let row = self.table.rows.get(row)?;
        (row.obj["logs"].as_bool() == Some(true)).then(|| {
            (
                row.text("name").to_owned(),
                json!({"op": "docker_follow", "what": "logs", "context": self.context, "page": self.page().key,
                       "id": row.text("id")}),
            )
        })
    }
}

impl ResourceView for Docker {
    fn title(&self) -> String {
        say("window.docker", &[])
    }

    fn hidden_setting(&self) -> &'static str {
        HIDDEN_SETTING
    }

    fn contexts(&self) -> (Vec<String>, Option<String>) {
        (
            self.contexts.iter().map(|(n, _)| n.clone()).collect(),
            self.context.clone(),
        )
    }

    fn context_tip(&self) -> String {
        say("docker.context_tip", &[])
    }

    fn read_contexts(&mut self, host: &str) -> Ask {
        self.status_reading = say("kube.connecting", &[("context", host.into())]);
        self.screen = Some(Screen::Reading);
        self.next(docker("contexts"), Step::Contexts)
    }

    fn switch(&mut self, name: &str) -> (Ask, Map<String, Value>) {
        self.context = Some(name.to_owned());
        self.details = None;
        self.table.selected = None;
        (
            self.load(),
            Map::from_iter([("docker_context".into(), json!(name))]),
        )
    }

    fn reload(&mut self) -> Option<Ask> {
        self.context.as_ref()?;
        matches!(self.screen, Some(Screen::Table | Screen::Fault(_))).then(|| self.load())
    }

    fn answer(&mut self, ask: &Ask, reply: &Value, settings: &Map<String, Value>) -> Option<Ask> {
        match &ask.step {
            Step::Act(context) => {
                if self.context.as_deref() != Some(context) {
                    return None;
                }
                let said = reply["said"]
                    .as_str()
                    .or(reply["error"].as_str())
                    .unwrap_or_default();
                self.table.set_note(said.to_owned());
                Some(self.load())
            }
            Step::Details(id) => {
                let fmt = if self.yaml { "yaml" } else { "json" };
                if let Some(d) = self.details.as_mut().filter(|d| &d.key == id) {
                    d.text = Some(
                        reply["text"]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| {
                                format!("# {}\n", reply["error"].as_str().unwrap_or_default())
                            }),
                    );
                    d.file = reply["file"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("inspect.{fmt}"));
                }
                None
            }
            _ if ask.generation != self.generation => None,
            Step::Contexts => {
                let last = settings
                    .get("docker_context")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                self.got_contexts(reply, last.as_deref())
            }
            Step::List => {
                self.listed(reply, settings);
                None
            }
            Step::Connect | Step::Summary => None,
        }
    }

    fn side_rows(&self) -> Vec<SideRow> {
        let page = self.page();
        let mut out = vec![];
        for s in &self.sections {
            let row = |p: &Page, nested: bool, icon: Option<String>| SideRow::Page {
                key: p.key.clone(),
                title: p.title.clone(),
                nested,
                icon,
                enabled: true,
                tip: None,
                selected: p.key == page.key,
            };
            if s.single() {
                out.push(row(
                    &s.pages[0],
                    false,
                    Some(s.icon.clone()).filter(|i| !i.is_empty()),
                ));
                continue;
            }
            out.push(SideRow::Head {
                title: s.title.clone(),
                icon: s.icon.clone(),
                folded: None,
            });
            out.extend(s.pages.iter().map(|p| row(p, true, None)));
        }
        out
    }

    fn pick_page(&mut self, key: &str) -> Option<Ask> {
        let page = self
            .sections
            .iter()
            .flat_map(|s| &s.pages)
            .find(|p| p.key == key)
            .cloned()?;
        if self.page.as_ref() == Some(&page) {
            return None;
        }
        self.page = Some(page);
        self.details = None;
        self.table.selected = None;
        self.context.as_ref()?;
        Some(self.load())
    }

    fn screen(&self) -> Screen {
        self.screen.clone().unwrap_or(Screen::Reading)
    }

    fn table(&self) -> &Table {
        &self.table
    }

    fn table_mut(&mut self) -> &mut Table {
        &mut self.table
    }

    fn shown(&self) -> Vec<usize> {
        self.table.shown(|_| true)
    }

    fn choices(&self, column: usize) -> Vec<Choice> {
        self.table.choices(column, |_| true)
    }

    fn status(&self) -> String {
        match &self.screen {
            Some(Screen::Table) => self.table.status(
                self.shown().len(),
                self.table.rows.len(),
                &self.page().what,
                |c| c,
                "",
            ),
            _ => self.status_reading.clone(),
        }
    }

    fn details(&self) -> Option<&Details> {
        self.details.as_ref()
    }

    /// A row picked: inspected beside the table, as JSON or YAML.
    fn select(&mut self, row: usize) -> Option<Ask> {
        let row = self.table.rows.get(row)?.clone();
        let id = row.text("id").to_owned();
        self.table.selected = Some(id.clone());
        if self.details.as_ref().is_some_and(|d| d.key == id) {
            return None;
        }
        self.details = Some(Details {
            key: id,
            title: row.text("name").to_owned(),
            text: None,
            file: String::new(),
        });
        self.inspect_ask()
    }

    fn selected_row(&self) -> Option<usize> {
        let id = self.table.selected.as_ref()?;
        self.table.rows.iter().position(|r| r.text("id") == id)
    }

    fn hide_details(&mut self) {
        self.details = None;
        self.table.selected = None;
    }

    /// A row's last column: its log, a shell (a running container's), and ⋮ (what can be done to it as it is).
    fn row_buttons(&self, row: usize) -> RowButtons {
        let Some(row) = self.table.rows.get(row) else {
            return RowButtons::default();
        };
        RowButtons {
            logs: row.obj["logs"].as_bool() == Some(true),
            shell: row.obj["shell"].as_array().is_some_and(|s| !s.is_empty()),
            menu: row.obj["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|a| (a.to_owned(), action_label(a)))
                .collect(),
        }
    }

    /// Start, stop and restart go at once (what's done said in the status line); remove is asked first (what it
    /// is, its name, the context, what goes with it).
    fn act(&mut self, row: usize, action: &str) -> Act {
        if action == "logs" {
            return self
                .logs_request(row)
                .map_or(Act::Nothing, |(t, r)| Act::Logs(t, r));
        }
        let Some(r) = self.table.rows.get(row) else {
            return Act::Nothing;
        };
        let name = r.text("name").to_owned();
        if action == "shell" {
            let argv = r.obj["shell"].clone();
            return Act::Shell(
                format!("{name} · {}", self.context.clone().unwrap_or_default()),
                json!({"op": "terminal", "argv": argv}),
            );
        }
        let page = self.page().key;
        let context = self.context.clone().unwrap_or_default();
        let ask = Ask {
            generation: self.generation,
            step: Step::Act(context.clone()),
            request: json!({"op": "docker", "what": action, "context": context, "page": page, "id": r.text("id")}),
        };
        let doing = say(
            match action {
                "start" => "docker.starting",
                "stop" => "docker.stopping",
                "restart" => "docker.restarting",
                _ => "docker.removing",
            },
            &[("name", name.as_str().into())],
        );
        if action != "remove" {
            self.table.set_note(doing.clone());
            return Act::Send(ask, doing);
        }
        let heading = match page.as_str() {
            "images" => "docker.remove_image_heading",
            "volumes" => "docker.remove_volume_heading",
            "networks" => "docker.remove_network_heading",
            "compose" => "docker.remove_compose_heading",
            _ => "docker.remove_container_heading",
        };
        let body = match page.as_str() {
            "images" => "docker.remove_image_body",
            "volumes" => "docker.remove_volume_body",
            "networks" => "docker.remove_network_body",
            "compose" => "docker.remove_compose_body",
            _ if r.obj["running"].as_bool() == Some(true) => "docker.remove_running_body",
            _ => "docker.remove_container_body",
        };
        Act::Confirm(Confirm {
            heading: say(heading, &[("name", name.as_str().into())]),
            body: [
                say("docker.on_context", &[("context", context.as_str().into())]),
                say(body, &[]),
            ]
            .join("\n\n"),
            response: say("common.remove", &[]),
            ask,
            doing,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_container_is_asked_before_it_goes() {
        let mut d = Docker::new(&Map::new());
        let ask = d.read_contexts("local");
        let ask = d
            .answer(&ask, &json!({"contexts": [{"name": "default", "current": true}],
                "sections": [{"title": "Containers", "icon": "c", "pages": [
                    {"title": "Running", "key": "running", "what": "running containers"},
                    {"title": "All", "key": "containers", "what": "containers"}]},
                    {"title": "Images", "icon": "i", "pages": [{"title": "Images", "key": "images", "what": "images"}]}]}),
                &Map::new())
            .unwrap();
        assert_eq!(ask.request["page"], "running");
        d.answer(&ask, &json!({"columns": [{"title": "Name", "kind": "name"}, {"title": "Status", "kind": "status"}],
            "rows": [{"id": "abc", "name": "db", "cells": ["db", "Running (healthy)"], "keys": ["db", "running"],
                      "filters": ["", "Running"], "actions": ["stop", "restart", "remove"], "logs": true, "running": true,
                      "shell": ["docker", "exec", "-it", "abc", "sh"]}]}),
            &Map::new());
        assert_eq!(d.status(), "1 running containers");
        let Act::Confirm(c) = d.act(0, "remove") else {
            panic!()
        };
        assert_eq!(c.heading, "Remove container db?");
        assert!(c.body.starts_with("On default.") && c.body.contains("stopped, then removed"));
        assert_eq!(d.side_rows().len(), 4);
        assert_eq!(d.table.rows[0].filter_value(1), "Running");
        let b = d.row_buttons(0);
        assert!(b.logs && b.shell && b.menu.len() == 3);
    }
}
