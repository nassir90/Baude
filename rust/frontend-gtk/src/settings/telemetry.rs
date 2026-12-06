//! Settings → Telemetry (telemetryview.Page).

use std::rc::Rc;

use client_core::copy::say;
use libadwaita as adw;

use super::wide_page;
use crate::app::Shell;

pub fn page(_shell: &Rc<Shell>, _dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    wide_page(&say("telemetry.title", &[]), "utilities-system-monitor-symbolic")
}
