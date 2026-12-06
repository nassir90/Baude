use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

macro_rules! assets {
    ($path:expr; $($group:ident / $name:literal),+ $(,)?) => {
        match $path {
            $(concat!(stringify!($group), "/", $name, ".svg") =>
                Some(include_bytes!(concat!("../../../schema/icons/", stringify!($group), "/", $name, ".svg")).as_slice()),)+
            _ => None,
        }
    };
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(assets!(path;
            adwaita/"document-new-symbolic", adwaita/"folder-open-symbolic",
            adwaita/"mail-unread-symbolic", adwaita/"x-office-document-symbolic",
            adwaita/"system-search-symbolic", adwaita/"folder-symbolic",
            adwaita/"network-server-symbolic", adwaita/"sidebar-show-right-symbolic",
            adwaita/"view-list-symbolic", adwaita/"mail-send-symbolic",
            adwaita/"go-down-symbolic", adwaita/"utilities-terminal-symbolic",
            baude/"baude-meta-symbolic", baude/"baude-fast-symbolic",
            baude/"baude-claude-symbolic", baude/"baude-dot-symbolic",
            baude/"baude-no-connection-symbolic",
        ).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
