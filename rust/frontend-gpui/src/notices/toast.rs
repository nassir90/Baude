//! Notifications through gpui's own (Windows' toasts): one per chat, a newer one taking its place, opened by a click on
//! it or on its Open.

use std::{collections::HashMap, rc::Rc};

use client_core::copy::say;
use gpui::{App, BorrowAppContext, Global, SharedString, SystemNotification, SystemNotificationAction};

/// What Windows knows the app by (its AppUserModelID), named so in its notifications and its settings: said as the app
/// starts, before any window. With none said, no notification is shown.
pub fn identify(by: &super::Sender, cx: &App) {
    cx.set_app_identity(by.id, by.name);
}

/// What a click on each notification does, by its tag: the whole app's, as gpui has one handler for all its windows.
#[derive(Default)]
struct Told(HashMap<SharedString, Rc<dyn Fn(&mut App)>>);

impl Global for Told {}

/// Said by the system. key: whose it is, one each; open: what a click on it does.
pub(super) fn post(title: String, body: String, key: String, cx: &mut App, open: impl Fn(&mut App) + 'static) {
    if !cx.has_global::<Told>() {
        cx.set_global(Told::default());
        cx.on_system_notification_response(|response, cx| {
            if let Some(open) = cx.global::<Told>().0.get(&response.tag).cloned() {
                open(cx);
            }
        });
    }
    let tag = SharedString::from(key);
    // (the older one taken back first: left to gpui, one already dismissed can fail the showing of the new one)
    if cx.update_global(|told: &mut Told, _| told.0.insert(tag.clone(), Rc::new(open))).is_some() {
        cx.dismiss_system_notification(&tag).detach();
    }
    cx.show_system_notification(SystemNotification {
        tag,
        title: title.into(),
        body: body.into(),
        actions: vec![SystemNotificationAction { id: "open".into(), label: say("common.open", &[]).into() }],
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::{notify, state::HostItem};
    use std::cell::RefCell;

    #[gpui::test]
    fn each_chat_has_one_and_a_click_opens_it_in_its_own_window(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| identify(&super::super::BAUDE, cx));
        let opened = Rc::new(RefCell::new(Vec::new()));
        for (window, id, body) in [(1, "a", "**done**: `cargo check`"), (2, "b", "[the PR](https://example.com)"), (1, "a", "2 * 3 in __init__.py")] {
            let opened = opened.clone();
            let key = notify::Watch::key(&HostItem { host: "h".into(), id: id.into() });
            cx.update(|cx| post(id.to_uppercase(), notify::from_markdown(body), key, cx, move |_| opened.borrow_mut().push((window, id))));
        }
        let shown = cx.shown_system_notifications();
        let said: Vec<_> = shown.iter().map(|n| (n.title.as_ref(), n.body.as_ref())).collect();
        assert_eq!(said, [("A", "done: cargo check"), ("B", "the PR"), ("A", "2 * 3 in __init__.py")]);
        assert_eq!(cx.delivered_system_notifications().len(), 2, "a newer one takes the older's place");
        assert_eq!(cx.dismissed_system_notifications(), [shown[0].tag.clone()]);
        assert_eq!(shown[0].actions[0].label.as_ref(), say("common.open", &[]));
        for (n, action_id) in [(2, None), (1, Some("open".into())), (0, None)] {
            cx.simulate_system_notification_response(gpui::SystemNotificationResponse { tag: shown[n].tag.clone(), action_id });
            cx.run_until_parked();
        }
        assert_eq!(*opened.borrow(), [(1, "a"), (2, "b"), (1, "a")]);
    }
}
