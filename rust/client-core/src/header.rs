//! The chat header's pickers (chatview's header: the model palette, Effort, Mode, Fast), read from the network and
//! what the chat's agent said, and what a pick does (on_model_changed, on_effort_changed, the mode and Fast). Each
//! frontend draws them.

use serde_json::Value;

use crate::{
    chat::{ChatOptions, ChatSetting, ChatSettings},
    desktop,
    model_menus::{
        EffortMenu, HostModels, ModeMenu, ModelChange, ModelMenu, effort_note, mode_note,
        model_change, model_name, model_note,
    },
    models::ModelChoices,
    state::{AppState, HostItem},
};

/// What a picker picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Model(String),
    /// A provider's copy of the chat's model (its value).
    Provider(String),
    Effort(String),
    Mode(String),
    Fast(bool),
}

/// The header as the chat is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    /// The chat's title (None: a new chat).
    pub title: Option<String>,
    pub menu: ModelMenu,
    pub efforts: EffortMenu,
    pub modes: ModeMenu,
    /// The Fast toggle, for a model that has it: on or off.
    pub fast: Option<bool>,
}

/// The header for the open chat (None: a new one) on host; options: the window's picks; pending: a model picked
/// mid-turn, waiting for the turn's end.
pub fn read(
    app: &AppState,
    item: Option<&HostItem>,
    host: Option<&str>,
    said: &ChatSettings,
    options: &ChatOptions,
    pending: Option<&str>,
) -> Header {
    let title = item
        .and_then(|item| app.session(item))
        .map(desktop::chat_title);
    let models = host
        .map(|host| HostModels::read(app, host))
        .unwrap_or_default();
    let menu = ModelMenu::build(&models.input(&said.models, options.model.as_deref(), pending));
    let value = menu
        .pick
        .clone()
        .or_else(|| options.model.clone())
        .unwrap_or_else(|| "default".into());
    let name = menu
        .picked()
        .map(|row| row.name.clone())
        .unwrap_or_default();
    let info = menu.picked_info().cloned();
    let effort = options.effort.clone().or_else(|| said.effort.clone());
    let efforts = EffortMenu::new(info.as_ref(), effort.as_deref(), &name, &value);
    let mode = options
        .mode
        .clone()
        .or_else(|| said.mode.clone())
        .unwrap_or_else(|| "default".into());
    let modes = ModeMenu::new(&value, Some(&mode), models.takes_modes);
    let fast = ModelChoices::new(&said.models)
        .shown(Some(&value))
        .is_some_and(|s| s.fast)
        .then_some(options.fast);
    Header {
        title,
        menu,
        efforts,
        modes,
        fast,
    }
}

/// What the window does for a pick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picked {
    /// Asked of the chat's agent (and kept in the window's options).
    pub setting: Option<ChatSetting>,
    /// The quiet note it leaves in the chat.
    pub note: Option<String>,
    /// A model kept till the turn's end, when it's asked for.
    pub after_turn: Option<String>,
}

/// A pick (was: the model the chat has; busy: a turn's running; listed: the models its agent listed, for names).
pub fn pick(pick: Pick, was: Option<&str>, busy: bool, listed: &[Value]) -> Picked {
    match pick {
        Pick::Model(value) | Pick::Provider(value) => {
            match model_change(was, &value, busy, false) {
                ModelChange::Same => Picked::default(),
                ModelChange::AfterTurn => Picked {
                    after_turn: Some(value),
                    ..Default::default()
                },
                change => Picked {
                    note: Some(model_note(
                        &model_name(&value, listed),
                        change == ModelChange::NewConversation,
                    )),
                    setting: Some(ChatSetting::Model(value)),
                    after_turn: None,
                },
            }
        }
        Pick::Effort(level) => Picked {
            note: Some(effort_note(&level)),
            setting: Some(ChatSetting::Effort(level)),
            after_turn: None,
        },
        Pick::Mode(mode) => {
            let label = crate::chat::permission_modes(was)
                .into_iter()
                .find(|(v, _)| *v == mode)
                .map_or_else(|| mode.clone(), |(_, l)| l);
            Picked {
                note: Some(mode_note(&label)),
                setting: Some(ChatSetting::Mode(mode)),
                after_turn: None,
            }
        }
        Pick::Fast(on) => Picked {
            setting: Some(ChatSetting::Fast(on)),
            ..Default::default()
        },
    }
}
