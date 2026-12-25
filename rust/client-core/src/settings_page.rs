//! Settings' pages as every app's dialog lists them: their order, icons and names.

use crate::copy::say;

/// Settings' pages, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Subscriptions,
    Dependencies,
    Telemetry,
    Access,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::General,
        Page::Subscriptions,
        Page::Dependencies,
        Page::Telemetry,
        Page::Access,
    ];

    pub fn of(name: &str) -> Page {
        match name {
            "subscriptions" => Page::Subscriptions,
            "dependencies" => Page::Dependencies,
            "telemetry" => Page::Telemetry,
            "access" => Page::Access,
            _ => Page::General,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::General => "emblem-system-symbolic",
            Page::Subscriptions => "system-users-symbolic",
            Page::Dependencies => "package-x-generic-symbolic",
            Page::Telemetry => "document-open-recent-symbolic",
            Page::Access => "dialog-password-symbolic",
        }
    }

    pub fn title(self) -> String {
        say(
            match self {
                Page::General => "subscriptions.general",
                Page::Subscriptions => "subscriptions.title",
                Page::Dependencies => "deps.title",
                Page::Telemetry => "telemetry.title",
                Page::Access => "access.title",
            },
            &[],
        )
    }
}
