//! Desktop notifications for chats that finish or ask while out of sight (windowsignal.WindowSignal.tell_desktop).
//! schema/ui ChatNotification.element.

use std::rc::Rc;

use crate::app::Shell;

#[derive(Default)]
pub struct Notifier {}

impl Notifier {
    /// Looks at the hosts' state after every change and posts or withdraws what it says.
    pub fn refresh(&self, _shell: &Rc<Shell>) {}
}
