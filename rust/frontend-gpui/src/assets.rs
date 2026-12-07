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
    // (a model family's mark, asked for as Baude's own (baude/baude-model-…), kept with the families' in models/)
    let moved;
    let path = match path.strip_prefix("baude/baude-model-") {
        Some(rest) => {
            moved = format!("models/baude-model-{rest}");
            moved.as_str()
        }
        None => path,
    };
    icons!(path;
        adwaita/"document-new-symbolic", adwaita/"folder-open-symbolic", adwaita/"mail-unread-symbolic",
        adwaita/"x-office-document-symbolic", adwaita/"system-search-symbolic", adwaita/"folder-symbolic",
        adwaita/"utilities-terminal-symbolic", adwaita/"go-down-symbolic", adwaita/"pan-down-symbolic",
        adwaita/"document-open-recent-symbolic", adwaita/"dialog-warning-symbolic", adwaita/"insert-link-symbolic",
        adwaita/"system-users-symbolic", adwaita/"dialog-question-symbolic", adwaita/"media-playlist-shuffle-symbolic",
        adwaita/"list-add-symbolic", adwaita/"media-playback-stop-symbolic", adwaita/"edit-copy-symbolic",
        adwaita/"web-browser-symbolic", adwaita/"document-edit-symbolic", adwaita/"text-x-generic-symbolic",
        adwaita/"window-close-symbolic", adwaita/"mail-reply-sender-symbolic", adwaita/"window-maximize-symbolic",
        baude/"baude-meta-symbolic", baude/"baude-fast-symbolic", baude/"baude-claude-symbolic", baude/"baude-dot-symbolic",
        baude/"baude-no-connection-symbolic", baude/"baude-return-symbolic", baude/"baude-waiting-symbolic",
        baude/"baude-filter-symbolic",
        adwaita/"pan-end-symbolic", adwaita/"view-refresh-symbolic", adwaita/"go-previous-symbolic",
        adwaita/"go-next-symbolic", adwaita/"object-select-symbolic", adwaita/"process-stop-symbolic",
        adwaita/"edit-find-symbolic", baude/"baude-wrap-symbolic", adwaita/"go-bottom-symbolic", adwaita/"go-up-symbolic",
        adwaita/"media-playback-start-symbolic",
        models/"baude-model-ai2-symbolic", models/"baude-model-apple-symbolic", models/"baude-model-baichuan-symbolic", models/"baude-model-claude-symbolic", models/"baude-model-cohere-symbolic", models/"baude-model-deepseek-symbolic", models/"baude-model-gemini-symbolic", models/"baude-model-gemma-symbolic", models/"baude-model-huggingface-symbolic", models/"baude-model-ibm-symbolic", models/"baude-model-internlm-symbolic", models/"baude-model-kimi-symbolic", models/"baude-model-meta-symbolic", models/"baude-model-microsoft-symbolic", models/"baude-model-minimax-symbolic", models/"baude-model-mistral-symbolic", models/"baude-model-nvidia-symbolic", models/"baude-model-openai-symbolic", models/"baude-model-qwen-symbolic", models/"baude-model-stepfun-symbolic", models/"baude-model-yi-symbolic", models/"baude-model-zhipu-symbolic",
        links/"arango", links/"claude", links/"cli", links/"code", links/"config", links/"db", links/"env", links/"external", links/"file", links/"folder", links/"git", links/"issue", links/"k8s", links/"merge", links/"notebook", links/"package", links/"page", links/"route", links/"service",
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
