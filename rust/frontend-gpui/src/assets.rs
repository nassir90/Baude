//! Icons: Baude's own (schema/icons, the Python app's Adwaita and Baude symbolics), then gpui-component's Lucide set
//! for those Adwaita has no copy of here (the window controls, the sidebar toggles, the main menu).

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

macro_rules! icons {
    ($path:expr; $($group:ident / $name:literal),+ $(,)?) => {
        match $path {
            $(concat!(stringify!($group), "/", $name, ".svg") =>
                Some(include_bytes!(concat!("../../../schema/icons/", stringify!($group), "/", $name, ".svg")).as_slice()),)+
            _ => None,
        }
    };
}

fn baude(path: &str) -> Option<&'static [u8]> {
    icons!(path;
        adwaita/"document-new-symbolic", adwaita/"folder-open-symbolic", adwaita/"mail-unread-symbolic",
        adwaita/"x-office-document-symbolic", adwaita/"system-search-symbolic", adwaita/"folder-symbolic",
        adwaita/"utilities-terminal-symbolic", adwaita/"go-down-symbolic", adwaita/"pan-down-symbolic",
        adwaita/"document-open-recent-symbolic", adwaita/"dialog-warning-symbolic", adwaita/"insert-link-symbolic",
        adwaita/"system-users-symbolic", adwaita/"dialog-question-symbolic", adwaita/"media-playlist-shuffle-symbolic",
        adwaita/"list-add-symbolic", adwaita/"media-playback-stop-symbolic", adwaita/"edit-copy-symbolic",
        adwaita/"web-browser-symbolic", adwaita/"document-edit-symbolic", adwaita/"text-x-generic-symbolic",
        adwaita/"window-close-symbolic", adwaita/"window-maximize-symbolic", adwaita/"window-new-symbolic",
        baude/"baude-meta-symbolic", baude/"baude-fast-symbolic", baude/"baude-claude-symbolic", baude/"baude-dot-symbolic",
        baude/"baude-no-connection-symbolic", baude/"baude-return-symbolic", baude/"baude-waiting-symbolic",
        baude/"baude-filter-symbolic", baude/"baude-logs-symbolic",
        adwaita/"view-refresh-symbolic", adwaita/"zoom-in-symbolic", adwaita/"zoom-out-symbolic",
        adwaita/"zoom-fit-best-symbolic", adwaita/"view-more-symbolic", adwaita/"pan-end-symbolic",
        adwaita/"drive-harddisk-symbolic", adwaita/"object-select-symbolic", adwaita/"package-x-generic-symbolic",
        adwaita/"view-grid-symbolic",
        kube/"baude-kube-certificates-symbolic", kube/"baude-kube-config-symbolic", kube/"baude-kube-crds-symbolic", kube/"baude-kube-events-symbolic", kube/"baude-kube-helm-symbolic", kube/"baude-kube-home-symbolic", kube/"baude-kube-monitoring-symbolic", kube/"baude-kube-namespaces-symbolic", kube/"baude-kube-network-symbolic", kube/"baude-kube-nodes-symbolic", kube/"baude-kube-scaling-symbolic", kube/"baude-kube-storage-symbolic", kube/"baude-kube-users-symbolic", kube/"baude-kube-workloads-symbolic",
    )
}

/// One of Baude's own icons by its asset path (adwaita/… or baude/…), if it's one of them.
pub fn icon(path: &str) -> Option<&'static [u8]> {
    baude(path)
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match baude(path) {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
            // (the rest of Baude's icons, from the checkout's schema/icons as the Python app reads them)
            None if ["adwaita/", "baude/", "models/", "apps/", "kube/", "links/"]
                .iter()
                .any(|g| path.starts_with(g)) =>
            {
                match std::fs::read(
                    client_core::prefs::checkout()
                        .join("schema/icons")
                        .join(path),
                ) {
                    Ok(bytes) => Ok(Some(Cow::Owned(bytes))),
                    Err(_) => gpui_component_assets::Assets.load(path),
                }
            }
            None => gpui_component_assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
}
