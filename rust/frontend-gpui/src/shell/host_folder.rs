//! Open a folder on another host (windowremote.ask_host_folder; as GTK's #1338): a path typed, from the chat's folder
//! there (else the host's home), the host's folders listed under it as it's typed (list_dir: client_core::folder_browser);
//! one clicked is gone into; Open moves the chat there (a New session there starts there).

#[allow(unused_imports)]
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use client_core::{copy::say, folder_browser as fb};
use gpui::{prelude::FluentBuilder as _, AnyElement, AppContext, Context, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, px};
use gpui_kit::{ActiveTheme, input::{Input, InputEvent, InputState}};

use super::{Shell, area::Overlay, prefs_kit as kit, prefs_kit::Look};

impl Shell {
    /// A New session on another host: the folder picked there, else its home (the foot's folder says it).
    pub(super) fn new_folder_elsewhere(&self) -> Option<String> {
        if self.view.selected_chat.is_some() {
            return None;
        }
        let host = self.host_for_new()?;
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        if here.as_deref() == Some(host.as_str()) {
            return None;
        }
        self.remote_cwd.get(&host).cloned().or_else(|| self.network.read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone()))
    }

    pub(super) fn ask_host_folder(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_host_folder_for(host, false, window, cx)
    }

    /// The dialog; new_chat: its Open starts a new chat there (the left bar's Open folder…: windowremote's
    /// new_session_on), else the open chat (or New session) is moved there.
    pub(super) fn ask_host_folder_for(&mut self, host: String, new_chat: bool, window: &mut Window, cx: &mut Context<Self>) {
        // (one at a time)
        if self.area.overlays.iter().any(|o| matches!(o, Overlay::HostFolder { .. })) {
            return;
        }
        let item = if new_chat { None } else { self.view.selected_chat.clone() };
        let home = self.network.read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone()).unwrap_or_else(|| "/".into());
        let start = match &item {
            Some(_) => self.current().and_then(|c| c.cwd.clone().flatten()),
            None => self.remote_cwd.get(&host).cloned(),
        }
        .unwrap_or_else(|| home.clone());
        let text = format!("{}/", start.trim_end_matches('/'));
        let entry = cx.new(|cx| {
            let mut s = InputState::new(window, cx);
            s.set_value(text, window, cx);
            s
        });
        cx.subscribe(&entry, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.host_folder_list(cx);
            }
        })
        .detach();
        entry.update(cx, |s, cx| s.focus(window, cx));
        self.menu = None;
        self.area.overlays.push(Overlay::HostFolder {
            host,
            item,
            new_chat,
            entry,
            home,
            dir: String::new(),
            part: String::new(),
            rows: Vec::new(),
            picked: None,
            hidden: false,
            asked: 0,
        });
        self.host_folder_list(cx);
        cx.notify();
    }

    /// The open dialog's listing asked for anew, for what's typed now (an answer to an older one dropped).
    fn host_folder_list(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::HostFolder { host, entry, home, asked, hidden, .. }) = self.area.overlays.iter_mut().rev().find(|o| matches!(o, Overlay::HostFolder { .. })) else { return };
        let hidden = *hidden;
        let (dir, part) = fb::listing_for(entry.read(cx).value().as_ref(), home);
        *asked += 1;
        let (n, host) = (*asked, host.clone());
        let for_host = host.clone();
        let Some(client) = self.network.client(&host) else { return };
        let message = client_core::wire::types::ListDir { op: Default::default(), req: None, trace: None, path: Some(dir.clone()) };
        let task = self.runtime.spawn(async move { client.call_or_error::<_, client_core::wire::types::Dir>(&message).await.ok().and_then(Result::ok) });
        cx.spawn(async move |weak, cx| {
            let got = task.await.ok().flatten();
            let _ = weak.update(cx, |this, cx| {
                let Some(Overlay::HostFolder { host, asked, dir: shown_dir, part: shown_part, rows, picked, .. }) = this.area.overlays.iter_mut().rev().find(|o| matches!(o, Overlay::HostFolder { .. })) else { return };
                // (an answer to an older listing, or to another dialog's, dropped)
                if *asked != n || *host != for_host {
                    return;
                }
                // (none: nothing listed, as GTK's)
                *rows = match got {
                    Some(listed) => {
                        let entries: Vec<(String, bool)> =
                            listed.entries.iter().flatten().filter_map(|e| Some((e.name.clone()?, e.dir.unwrap_or(false)))).collect();
                        fb::shown(&dir, &part, &entries, hidden)
                    }
                    None => Vec::new(),
                };
                *picked = None;
                *shown_dir = dir;
                *shown_part = part;
                cx.notify();
            });
        })
        .detach();
    }

    /// Open: the chat moved there (it was asked for, still), or its New session's folder there kept.
    pub(super) fn host_folder_open(&mut self, i: usize, cx: &mut Context<Self>) {
        if !matches!(self.area.overlays.get(i), Some(Overlay::HostFolder { .. })) {
            return;
        }
        let Overlay::HostFolder { host, item, new_chat, entry, home, .. } = self.area.overlays.remove(i) else { return };
        let path = fb::opened(entry.read(cx).value().as_ref(), &home);
        // (a new chat there, on that host, the folder kept as the one last used there)
        if new_chat {
            self.remote_cwd.insert(host.clone(), path);
            self.new_host = Some(host);
            return self.start(None, None, cx);
        }
        if self.view.selected_chat != item {
            return cx.notify();
        }
        match item {
            Some(_) => self.move_to_folder(item, path, cx),
            None => {
                self.remote_cwd.insert(host, path);
                self.refresh(cx);
            }
        }
        cx.notify();
    }

    /// The path field's keys, as file choosers have them (windowremote.folder_keys): Tab completes it; Up and Down
    /// pick in the list and Enter goes into the one picked (else opens); Alt+Up (⌘↑) goes to the folder above,
    /// Alt+Down (⌘↓) into the one picked or the only one; Alt+Home (⌘⇧H) home; Ctrl+H, Alt+. (⌘⇧.) shows or hides
    /// hidden folders. True: taken.
    fn host_folder_key(&mut self, i: usize, key: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Overlay::HostFolder { entry, home, dir, part, rows, picked, hidden, .. }) = self.area.overlays.get_mut(i) else { return false };
        let m = key.modifiers;
        let plain = !m.shift && !m.control && !m.alt && !m.platform;
        let only = |alt: bool, ctrl: bool, cmd: bool, shift: bool| m.alt == alt && m.control == ctrl && m.platform == cmd && m.shift == shift;
        let went = |path: String, entry: &gpui::Entity<InputState>, window: &mut Window, cx: &mut Context<Self>| {
            entry.update(cx, |s, cx| {
                s.set_value(path, window, cx);
                s.focus(window, cx);
            });
        };
        // (the one picked, else the only folder listed)
        let target = picked.and_then(|p| rows.get(p)).or_else(|| {
            let real: Vec<&String> = rows.iter().filter(|n| *n != "..").collect();
            (real.len() == 1).then(|| real[0])
        });
        match key.key.as_str() {
            "tab" if plain => {
                let typed = entry.read(cx).value().to_string();
                // (only from the listing for what's typed now, not an older one still on its way)
                let current = fb::listing_for(&typed, home) == (dir.clone(), part.clone());
                if current && let Some(done) = fb::completion(&typed, part, rows) {
                    went(done, &entry.clone(), window, cx);
                }
                true
            }
            "up" | "down" if plain => {
                let n = rows.len();
                if n > 0 {
                    let down = key.key == "down";
                    *picked = Some(match *picked {
                        Some(p) if down => (p + 1).min(n - 1),
                        Some(p) => p.saturating_sub(1),
                        // (the first folder past "..", else the last)
                        None if down => usize::from(rows[0] == ".." && n > 1),
                        None => n - 1,
                    });
                    cx.notify();
                }
                true
            }
            "enter" if plain && picked.is_some() => {
                if let Some(name) = target {
                    went(fb::into(dir, name), &entry.clone(), window, cx);
                }
                true
            }
            "enter" if !m.shift => {
                self.host_folder_open(i, cx);
                true
            }
            "up" if only(true, false, false, false) || only(false, false, true, false) => {
                let above = fb::into(dir, "..");
                went(above, &entry.clone(), window, cx);
                true
            }
            "down" if only(true, false, false, false) || only(false, false, true, false) => {
                if let Some(name) = target {
                    went(fb::into(dir, name), &entry.clone(), window, cx);
                }
                true
            }
            "home" if only(true, false, false, false) => {
                went(format!("{}/", home.trim_end_matches('/')), &entry.clone(), window, cx);
                true
            }
            "h" if only(false, false, true, true) => {
                went(format!("{}/", home.trim_end_matches('/')), &entry.clone(), window, cx);
                true
            }
            "h" if only(false, true, false, false) => {
                *hidden = !*hidden;
                self.host_folder_list(cx);
                true
            }
            "." if only(true, false, false, false) || only(false, false, true, true) => {
                *hidden = !*hidden;
                self.host_folder_list(cx);
                true
            }
            _ => false,
        }
    }

    pub(super) fn host_folder_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(Overlay::HostFolder { host, entry, dir, rows, picked, .. }) = self.area.overlays.get(i) else { return div().into_any_element() };
        let theme = cx.theme().clone();
        let (entry, dir, rows, picked) = (entry.clone(), dir.clone(), rows.clone(), *picked);
        let heading = say("sidebar.open_folder_on", &[("host", self.res_host_name(host).as_str().into())]);
        let list = div()
            .id("host-folder-rows")
            .h(px(240.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(frontend_gpui::theme::token_or("baude.rule", theme.border, cx))
            .children(rows.into_iter().enumerate().map(|(n, name)| {
                let (entry, dir) = (entry.clone(), dir.clone());
                div()
                    .id(("host-folder-row", n))
                    .px(px(10.))
                    .py(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .when(picked == Some(n), |s| s.bg(theme.primary.opacity(0.18)))
                    .child(name.clone())
                    // (gone into: the path the folder's, a "/" to list what's in it)
                    .on_click(move |_, window, cx| {
                        let path = fb::into(&dir, &name);
                        // (typing goes on in the path's box)
                        entry.update(cx, |s, cx| {
                            s.set_value(path, window, cx);
                            s.focus(window, cx);
                        });
                    })
            }));
        let field = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .capture_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                if this.host_folder_key(i, &ev.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(Input::new(&entry))
            .child(list)
            .into_any_element();
        let responses = vec![
            kit::response(SharedString::from("host-folder-cancel"), say("common.cancel", &[]), kit::Response::Plain)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
            kit::response(SharedString::from("host-folder-open"), say("common.open", &[]), kit::Response::Suggested)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.host_folder_open(i, cx)))
                .into_any_element(),
        ];
        kit::alert("host-folder", heading, None, Some(field), responses, 480., look).into_any_element()
    }
}
