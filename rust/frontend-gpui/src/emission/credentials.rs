use super::*;
use client_core::emission::credentials::{self, Profile};
use gpui_kit::{WindowExt, switch::Switch};

pub(super) fn open(model: Rc<Model>, window: &mut Window, cx: &mut App) {
    let was_hidden = model.hidden.replace(true);
    if let Some(view) = model.current().and_then(|t| t.web.view()) {
        let _ = view.set_visible(false);
    }
    let restore = model.clone();
    let view = cx.new(|cx| {
        cx.spawn(async move |this, cx| {
            let profiles = cx.background_spawn(async { credentials::discover() }).await;
            let _ = this.update(cx, |this: &mut ImportView, cx| {
                this.profiles = profiles;
                this.scanning = false;
                cx.notify();
            });
        })
        .detach();
        ImportView {
            model,
            was_hidden,
            profiles: vec![],
            selected: None,
            include_passwords: false,
            scanning: true,
            busy: false,
            result: None,
        }
    });
    window.open_dialog(cx, move |dialog, _, _cx| {
        let restore = restore.clone();
        let cancel_view = view.clone();
        dialog
            .title("Import Credentials")
            .width(px(430.))
            .close_button(false)
            .overlay_closable(false)
            .on_cancel(move |_, _, cx| !cancel_view.read(cx).busy)
            .on_close(move |_, _, _| {
                restore.hidden.set(was_hidden);
                if let Some(web) = restore.current().and_then(|t| t.web.view()) {
                    let _ = web.set_visible(!was_hidden);
                }
            })
            .child(view.clone())
    });
}
struct ImportView {
    model: Rc<Model>,
    was_hidden: bool,
    profiles: Vec<Profile>,
    selected: Option<usize>,
    include_passwords: bool,
    scanning: bool,
    busy: bool,
    result: Option<(String, bool)>,
}
impl ImportView {
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(profile) = self.selected.and_then(|i| self.profiles.get(i)).cloned() else {
            return;
        };
        self.busy = true;
        self.result = None;
        cx.notify();
        let passwords = self.include_passwords;
        let model = self.model.clone();
        let pid = model.profile_id.borrow().clone();
        cx.spawn(async move |this,cx| {
            let prepared=cx.background_spawn(async move {credentials::prepare(&profile,passwords)}).await;
            let result=match prepared {
                Err(error)=>(error,false),
                Ok(mut prepared)=>{
                    let skipped=prepared.cookies.skipped;
                    let cookies=std::mem::take(&mut prepared.cookies.cookies);
                    match Browser::add_cookies(&*model,cookies).await {
                        Err(error)=>(error,false),
                        Ok(count)=>{
                            let saved=cx.background_spawn(async move {prepared.save_passwords(&pid)}).await;
                            match saved {
                                Ok(saved)=>(format!("Imported {count} sign-in cookies. {}{skipped} partitioned or container cookies skipped.",saved.map(|n|format!("Imported {n} passwords. ")).unwrap_or_else(||"Passwords were not imported. ".into())),true),
                                Err(error)=>(format!("Imported {count} sign-in cookies. Passwords could not be saved: {error}"),false),
                            }
                        }
                    }
                }
            };
            let _=this.update(cx,|this,cx|{this.busy=false;this.result=Some(result);cx.notify();});
        }).detach();
    }
}
impl Render for ImportView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap(px(14.)).w_full();
        if let Some((message, success)) = &self.result {
            content = content
                .child(div().text_size(px(14.)).child(if *success {
                    "Import complete"
                } else {
                    "Import needs attention"
                }))
                .child(div().child(message.clone()));
            if !success {
                content = content.child(Button::new("import-retry").label("Try again").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.result = None;
                        cx.notify();
                    }),
                ));
            }
        } else if let Some(index) = self.selected {
            let profile = &self.profiles[index];
            content=content.child(div().text_color(theme.muted_foreground).child(format!("From {}",profile.label())))
                .child(div().child(format!("Import into {}",self.model.profile.borrow())))
                .child(div().child("Sign-ins are included. Saved passwords are optional."))
                .child(div().flex().items_center().justify_between().p(px(12.)).rounded(px(8.)).bg(theme.list)
                    .child("Include passwords")
                    .child(Switch::new("include-passwords").checked(self.include_passwords).disabled(self.busy)
                        .on_click(cx.listener(|this,on:&bool,_,cx|{this.include_passwords=*on;cx.notify();}))))
                .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(if self.include_passwords {"Your system may ask to unlock saved passwords. Only HTTPS passwords are imported."}else{"Saved passwords stay in your browser."}))
                .child(Button::new("import-start").primary().label(if self.busy{"Importing…"}else{"Import"}).disabled(self.busy)
                    .on_click(cx.listener(|this,_,_,cx|this.start(cx))))
                .child(Button::new("import-back").label("Back").disabled(self.busy).on_click(cx.listener(|this,_,_,cx|{this.selected=None;this.include_passwords=false;cx.notify();})));
        } else {
            content = content.child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("Choose a browser profile on this device."),
            );
            let mut rows = div()
                .id("import-profiles")
                .max_h(px(260.))
                .overflow_y_scroll()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border);
            if self.scanning {
                rows = rows.child(div().p(px(12.)).child("Finding profiles…"));
            } else if self.profiles.is_empty() {
                rows=rows.child(div().p(px(12.)).child("No supported profiles found. Open Chrome, Chromium, Brave, Edge or Firefox on this device first."));
            }
            for (i, profile) in self.profiles.iter().enumerate() {
                rows = rows.child(
                    div()
                        .id(("import-profile", i))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .p(px(12.))
                        .bg(theme.list)
                        .border_b_1()
                        .border_color(theme.border)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.accent))
                        .child(gpui_kit::Icon::empty().path("adwaita/web-browser-symbolic.svg"))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(profile.browser.clone())
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme.muted_foreground)
                                        .child(profile.name.clone()),
                                ),
                        )
                        .child(gpui_kit::Icon::empty().path("adwaita/go-next-symbolic.svg"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected = Some(i);
                            this.include_passwords = false;
                            cx.notify();
                        })),
                );
            }
            content = content.child(rows);
        }
        content.child(
            Button::new("import-cancel")
                .label(if self.result.is_some() {
                    "Done"
                } else {
                    "Cancel"
                })
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.model.hidden.set(this.was_hidden);
                    if let Some(web) = this.model.current().and_then(|t| t.web.view()) {
                        let _ = web.set_visible(!this.was_hidden);
                    }
                    window.close_dialog(cx);
                })),
        )
    }
}
