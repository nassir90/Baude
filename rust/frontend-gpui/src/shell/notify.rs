//! Desktop notifications for chats that finish or ask while out of sight (windowsignal.WindowSignal.tell_desktop).
//! schema/ui ChatNotification.element.

use gpui::Context;

use super::Shell;

#[derive(Default)]
pub(super) struct NotifyState {}

impl Shell {
    /// Looks at the hosts' state after every change and posts or withdraws what it says.
    pub(super) fn notify_refresh(&mut self, _cx: &mut Context<Self>) {}
}
