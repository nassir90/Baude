//! Emission's profile menu, whole: the people's profiles, then the Bots', each
//! opened from it (a window of its own: each profile's store is one process's); New Profile…, Copy Sign-ins to a
//! Bot…, Rename Profile…, Remove Profile…; Prevent Cross-Site Tracking.

use client_core::copy::say;
use super::*;
use client_core::emission::{
    control::sites_of,
    profiles::{
        DEFAULT, Profile, forget_profile, hand_over, rename_profile,
    },
    protocol::{AddCookiesReply, AddCookiesRequest, Cookie},
};
use gpui::{PromptLevel, WeakEntity};
use gpui_kit::{WindowExt, checkbox::Checkbox, menu::PopupMenu};

/// The menu under the profile's name: standalone, the other profiles open from it, and the current one can go.
pub(super) fn profile_menu(menu: PopupMenu, me: WeakEntity<EmissionView>, standalone: bool, cx: &App) -> PopupMenu {
    let Some(view) = me.upgrade() else { return menu };
    let model = view.read(cx).model.clone();
    let pid = model.profile_id.borrow().clone();
    let listed = profiles::profiles();
    if let Some(p) = listed.iter().find(|p| p.id == pid) {
        *model.profile.borrow_mut() = p.name.clone(); // (renamed elsewhere)
    }
    let profile = model.profile.borrow().clone();
    let item = |menu: PopupMenu, p: &Profile| {
        if p.id == pid {
            menu.item(PopupMenuItem::new(p.name.clone()).checked(true))
        } else if standalone {
            let name = p.name.clone();
            menu.item(PopupMenuItem::new(p.name.clone()).on_click(move |_, _, _| open_profile(&name)))
        } else {
            menu
        }
    };
    let mut menu = menu;
    for p in listed.iter().filter(|p| p.bot.is_none()) {
        menu = item(menu, p);
    }
    let bots: Vec<&Profile> = listed.iter().filter(|p| p.bot.is_some() && (standalone || p.id == pid)).collect();
    if !bots.is_empty() {
        menu = menu.separator().label(say("common.bots", &[]));
        for p in bots {
            menu = item(menu, p);
        }
    }
    let mine_bot = listed.iter().any(|p| p.id == pid && p.bot.is_some());
    let other_bots = listed.iter().any(|p| p.bot.is_some() && p.id != pid);
    let act = |f: fn(&mut EmissionView, &mut Window, &mut Context<EmissionView>)| {
        let me = me.clone();
        move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            if let Some(me) = me.upgrade() {
                me.update(cx, |this, cx| f(this, window, cx));
            }
        }
    };
    menu = menu
        .separator()
        .item(PopupMenuItem::new(say("emission.new_profile_menu", &[])).on_click(act(EmissionView::ask_new_profile)))
        .item(
            PopupMenuItem::new(say("emission.copy_menu", &[]))
                .disabled(!(other_bots && !mine_bot))
                .on_click(act(EmissionView::ask_copy)),
        )
        .item(
            PopupMenuItem::new(say("emission.rename_profile_menu", &[]))
                .disabled(profile == DEFAULT || mine_bot)
                .on_click(act(EmissionView::ask_rename)),
        )
        // (the window's own profile removed, this window going with it: only Emission's own window, not one hosted)
        .item(
            PopupMenuItem::new(say("emission.remove_profile_menu", &[]))
                .disabled(profile == DEFAULT || !standalone)
                .on_click(act(EmissionView::ask_remove)),
        );
    #[cfg(target_os = "macos")]
    {
        use client_core::emission::profiles::{blocks_tracking, set_blocks_tracking};
        let blocked = blocks_tracking(&pid);
        let m = Rc::downgrade(&model);
        menu = menu.separator().item(
            PopupMenuItem::new(say("emission.no_tracking", &[])).checked(blocked).on_click(
                move |_, _, _| {
                    let Some(m) = m.upgrade() else { return };
                    let pid = m.profile_id.borrow().clone();
                    set_blocks_tracking(&pid, !blocked);
                    for tab in m.tabs.borrow().iter() {
                        if let Some(view) = tab.web.view() {
                            web::block_tracking(&view, !blocked);
                        }
                    }
                },
            ),
        );
    }
    menu
}

/// A profile opened in an Emission window of its own (each profile's store is one process's): this one's program if
/// it's Emission, else the installed command.
fn open_profile(name: &str) {
    let exe = std::env::current_exe()
        .ok()
        .filter(|e| e.file_stem().is_some_and(|s| s.to_string_lossy().starts_with("emission")))
        .or_else(|| client_core::app_list::companion("emission"))
        .unwrap_or_else(|| client_core::app_list::command("emission"));
    match std::process::Command::new(exe).args(["--frontend", "gpui", "--profile", name]).spawn() {
        Ok(child) => baude_children::leave(child),
        Err(error) => eprintln!("emission: opening profile: {error}"),
    }
}

/// The page out of sight while a dialog's over it (a native page is over everything the window draws); put back as it
/// was once the dialog's gone.
fn hide_page(model: &Rc<Model>) -> impl Fn() + 'static {
    let was_hidden = model.hidden.replace(true);
    if let Some(view) = model.current().and_then(|t| t.web.view()) {
        let _ = view.set_visible(false);
    }
    let m = Rc::downgrade(model);
    move || {
        if let Some(m) = m.upgrade() {
            m.hidden.set(was_hidden);
            if let Some(view) = m.current().and_then(|t| t.web.view()) {
                let _ = view.set_visible(!was_hidden);
            }
        }
    }
}

/// A message (heading, what's to say) in a dialog of the system's.
fn say_to(window: &mut Window, cx: &mut App, heading: &str, body: &str) {
    let ok = say("common.ok", &[]);
    let _ = window.prompt(PromptLevel::Info, heading, Some(body), &[ok.as_str()], cx);
}

impl EmissionView {
    /// A name asked for (heading, what it's for, the button's word, what's in the box to begin with); then given it,
    /// unless it's empty or another profile's.
    fn ask_name(
        &mut self,
        heading: String,
        body: String,
        verb: String,
        start: String,
        then: impl Fn(&mut EmissionView, String, &mut Window, &mut Context<EmissionView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(say("common.name", &[])).default_value(start));
        let restore = Rc::new(hide_page(&self.model));
        let (me, then) = (cx.entity().downgrade(), Rc::new(then));
        let focus = input.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (field, input, me, then, restore) = (input.clone(), input.clone(), me.clone(), then.clone(), restore.clone());
            dialog
                .title(heading.clone())
                .width(px(380.))
                .confirm()
                .button_props(gpui_kit::dialog::DialogButtonProps::default().ok_text(verb.clone()).cancel_text(say("common.cancel", &[])))
                .on_close(move |_, _, _| restore())
                .on_ok(move |_, window, cx| {
                    let name = input.read(cx).value().trim().to_string();
                    if name.is_empty() {
                        return false;
                    }
                    if profile_id(&name).is_some() {
                        say_to(window, cx, &say("emission.name_taken", &[]), &say("emission.name_taken_body", &[("name", name.to_string().into())]));
                        return false;
                    }
                    if let Some(me) = me.upgrade() {
                        let then = then.clone();
                        me.update(cx, |this, cx| then(this, name, window, cx));
                    }
                    true
                })
                .child(
                    gpui_kit::v_flex()
                        .gap(px(10.))
                        .child(body.clone())
                        .child(crate::fields::search_field(Input::new(&field), cx)),
                )
        });
        focus.update(cx, |i, cx| i.focus(window, cx));
    }

    fn ask_new_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_name(
            say("emission.new_profile", &[]),
            say("emission.new_profile_body", &[]),
            say("common.add", &[]),
            String::new(),
            |_, name, _, _| {
                add_profile(&name);
                open_profile(&name);
            },
            window,
            cx,
        );
    }

    fn ask_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.model.profile.borrow().clone();
        self.ask_name(
            say("emission.rename_profile", &[]),
            say("emission.rename_profile_body", &[]),
            say("common.rename", &[]),
            start,
            |this, name, _, cx| {
                let old = this.model.profile.borrow().clone();
                rename_profile(&old, &name);
                *this.model.profile.borrow_mut() = name;
                cx.notify();
            },
            window,
            cx,
        );
    }

    /// This window's profile removed, its cookies, logins and sites' data deleted: Default opened in its place, this
    /// window gone once it's done.
    fn ask_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.model.profile.borrow().clone();
        // (out of sight while it's asked: where the system's dialog is drawn in the window, the page would be over it)
        let restore = hide_page(&self.model);
        let (cancel, remove) = (say("common.cancel", &[]), say("common.remove", &[]));
        let asked = window.prompt(
            PromptLevel::Warning,
            &say("emission.remove_ask", &[("name", name.to_string().into())]),
            Some(&say("emission.remove_body", &[])),
            &[cancel.as_str(), remove.as_str()],
            cx,
        );
        let model = self.model.clone();
        cx.spawn_in(window, async move |_, cx| {
            let answer = asked.await;
            restore();
            if answer != Ok(1) {
                return;
            }
            let _ = cx.update(|_, cx| remove_profile(model, name, cx));
        })
        .detach();
    }

    /// Sign-ins (the cookies of the sites chosen) copied from this profile into a Bot's own: it's signed in there as
    /// this profile is.
    fn ask_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pid = self.model.profile_id.borrow().clone();
        let bots: Vec<Profile> = profiles::profiles().into_iter().filter(|p| p.bot.is_some() && p.id != pid).collect();
        if bots.is_empty() {
            return;
        }
        let read = Browser::cookies(&*self.model);
        let model = self.model.clone();
        cx.spawn_in(window, async move |_, cx| {
            let got = read.await;
            let _ = cx.update(|window, cx| match got {
                Err(why) => say_to(window, cx, &say("emission.copy_unread", &[]), &why),
                Ok(cookies) => {
                    let sites = sites_of(&cookies);
                    if sites.is_empty() {
                        return say_to(window, cx, &say("emission.copy_none", &[]), &say("emission.copy_none_body", &[]));
                    }
                    let profile = model.profile.borrow().clone();
                    let copy = cx.new(|_| CopyView { bots, bot: 0, sites, chosen: vec![], cookies });
                    let restore = Rc::new(hide_page(&model));
                    window.open_dialog(cx, move |dialog, _, _| {
                        let (copy, ok, restore) = (copy.clone(), copy.clone(), restore.clone());
                        dialog
                            .title(say("emission.copy_title", &[]))
                            .width(px(420.))
                            .confirm()
                            .button_props(
                                gpui_kit::dialog::DialogButtonProps::default()
                                    .ok_text(say("common.copy", &[]))
                                    .cancel_text(say("common.cancel", &[])),
                            )
                            .on_close(move |_, _, _| restore())
                            .on_ok(move |_, window, cx| {
                                let chosen = ok.read(cx).chosen.clone();
                                if chosen.is_empty() {
                                    return false;
                                }
                                CopyView::copy(&ok, window, cx);
                                true
                            })
                            .child(
                                gpui_kit::v_flex()
                                    .gap(px(10.))
                                    .child(say("emission.copy_body", &[("profile", profile.to_string().into())]))
                                    .child(copy),
                            )
                    });
                }
            });
        })
        .detach();
    }
}

/// Copy Sign-ins' choices: which Bot, which of the sites signed in to.
struct CopyView {
    bots: Vec<Profile>,
    bot: usize,
    sites: Vec<String>,
    chosen: Vec<String>,
    cookies: Vec<Cookie>,
}

impl CopyView {
    /// The chosen sites' cookies given to the Bot's own Emission (started for it, out of sight, if it isn't running:
    /// its store's open in one process only, its own); said once it's done.
    fn copy(this: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let me = this.read(cx);
        let Some(bot) = me.bots.get(me.bot).cloned() else { return };
        let picked: Vec<Cookie> = me
            .cookies
            .iter()
            .filter(|c| sites_of(std::slice::from_ref(c)).iter().any(|s| me.chosen.contains(s)))
            .cloned()
            .collect();
        let sites = me.chosen.join(", ");
        let (pid, bot_id) = (bot.id.clone(), bot.bot.clone().unwrap_or_default());
        let task = cx.background_spawn(async move { add_cookies(&pid, &bot_id, picked) });
        let name = bot.name.clone();
        window
            .spawn(cx, async move |cx| {
                let got = task.await;
                let _ = cx.update(|window, cx| match got {
                    Ok(_) => say_to(window, cx, &say("emission.copied", &[]), &say("emission.copied_body", &[("name", name.to_string().into()), ("sites", sites.to_string().into())])),
                    Err(why) => say_to(window, cx, &say("emission.not_copied", &[]), &why),
                });
            })
            .detach();
    }
}

impl Render for CopyView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut bots = gpui_kit::v_flex().gap(px(2.));
        for (i, bot) in self.bots.iter().enumerate() {
            bots = bots.child(
                div()
                    .id(("copy-bot", i))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(i == self.bot, |el| el.bg(theme.accent))
                    .hover(|el| el.bg(theme.accent.opacity(0.6)))
                    .child(bot.name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bot = i;
                        cx.notify();
                    })),
            );
        }
        let mut sites = gpui_kit::v_flex().gap(px(6.));
        for (i, site) in self.sites.iter().enumerate() {
            let s = site.clone();
            let me = cx.entity().downgrade();
            sites = sites.child(
                Checkbox::new(("copy-site", i)).label(site.clone()).checked(self.chosen.contains(site)).on_click(
                    move |on: &bool, _, cx| {
                        let _ = me.update(cx, |this, cx| {
                            this.chosen.retain(|c| *c != s);
                            if *on {
                                this.chosen.push(s.clone());
                            }
                            cx.notify();
                        });
                    },
                ),
            );
        }
        gpui_kit::v_flex()
            .gap(px(10.))
            .child(bots)
            .child(div().id("copy-sites").max_h(px(240.)).overflow_y_scroll().child(sites))
    }
}

/// cookies added to the Bot's own browser, by its profile's socket; none listening there, it's started for the Bot
/// (out of sight) and asked again as it comes up. Off the main thread.
fn add_cookies(pid: &str, bot_id: &str, cookies: Vec<Cookie>) -> Result<usize, String> {
    let ask = AddCookiesRequest { op: "add_cookies".into(), cookies };
    let call = || profiles::call::<_, AddCookiesReply>(pid, &ask, Duration::from_secs(30)).map(|r| r.added);
    // (started only if none's listening on its socket: a running one's errors said as they are)
    #[cfg(unix)]
    let listening = profile_socket(pid).is_ok_and(|p| std::os::unix::net::UnixStream::connect(p).is_ok());
    #[cfg(not(unix))]
    let listening = true;
    let mut got = call();
    if got.is_ok() || listening {
        return got;
    }
    let log = data_home().join(format!("agent-{}.log", &pid[..pid.len().min(8)]));
    let exe = std::env::current_exe()
        .ok()
        .filter(|e| e.file_stem().is_some_and(|s| s.to_string_lossy().starts_with("emission")))
        .or_else(|| client_core::app_list::companion("emission"))
        .unwrap_or_else(|| client_core::app_list::command("emission"));
    let mut command = std::process::Command::new(exe);
    command.args(["--frontend", "gpui", "--bot", bot_id, "--agent"]).stdin(std::process::Stdio::null());
    if let Ok(out) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
        if let Ok(err) = out.try_clone() {
            command.stderr(err);
        }
        command.stdout(out);
    }
    // (its own session: the Bot's browser outlives this window, as the host's are)
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().map_err(|e| say("emission.bot_not_started", &[("why", e.to_string().into())]))?;
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(300));
        got = call();
        if got.is_ok() {
            break;
        }
        if let Ok(Some(status)) = child.try_wait()
            && !status.success()
        {
            got = Err(say("emission.bot_start_failed", &[("log", log.display().to_string().into())]));
            break;
        }
    }
    baude_children::leave(child);
    got
}

/// name's profile (this window's) gone: its pages written down and closed (its store let go of) and its socket let
/// go of, its data deleted (asked again while its closed pages let go of it, as GTK's), then forgotten, Default
/// opened, and this window gone. Its data not deleted: kept (said why), the window still going (its pages back as
/// it's opened again). Till then the profile's lock is this process's: it can't be opened elsewhere meanwhile.
fn remove_profile(model: Rc<Model>, name: String, cx: &mut App) {
    let pid = model.profile_id.borrow().clone();
    model.keep(true);
    model.done.set(true);
    model.listener.take();
    for tab in model.tabs.take() {
        tab.web.close();
    }
    let handle = *model.handle.borrow();
    drop(model);
    cx.spawn(async move |cx| {
        let why = forget_data(&pid, cx).await;
        if let Some(why) = why {
            let shown = handle.and_then(|h| {
                h.update(cx, |_, window, cx| {
                    let ok = say("common.ok", &[]);
                    window.prompt(
                        PromptLevel::Warning,
                        &say("emission.not_removed", &[("name", name.to_string().into())]),
                        Some(&say("emission.not_removed_body", &[("why", why.to_string().into())])),
                        &[ok.as_str()],
                        cx,
                    )
                })
                .ok()
            });
            if let Some(shown) = shown {
                let _ = shown.await;
            }
        } else {
            passwords::forget(&pid);
            forget_profile(&name);
            keep_pages(&pid, &[], 0, None);
            client_core::emission::history::forget(&data_home(), &pid);
            let _ = std::fs::remove_file(data_home().join("profiles").join(format!("{pid}.lock")));
            profiles::unlock_profile(&pid);
            // (Default in its place: in the Emission that has it, else a window of its own; off the main thread, a
            // socket asked)
            cx.background_executor()
                .spawn(async move {
                    if let Some(default) = profile_id(DEFAULT)
                        && !hand_over(&default, &[])
                    {
                        open_profile(DEFAULT);
                    }
                })
                .await;
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// The profile's data deleted: why not, if it wasn't. On macOS its WebKit store (asked again, for a while, till its
/// closed pages have let go of it); elsewhere its folder.
async fn forget_data(pid: &str, cx: &mut AsyncApp) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut why = None;
        for _ in 0..20 {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let (tx, rx) = tokio::sync::oneshot::channel();
            web::forget_store(pid, move |why| {
                let _ = tx.send(why);
            });
            why = rx.await.unwrap_or(None);
            if why.is_none() {
                break;
            }
        }
        why
    }
    #[cfg(not(target_os = "macos"))]
    {
        let folder = data_home().join("profiles").join(pid);
        cx.background_executor()
            .spawn(async move {
                std::fs::remove_dir_all(folder).err().filter(|e| e.kind() != std::io::ErrorKind::NotFound).map(|e| e.to_string())
            })
            .await
    }
}
