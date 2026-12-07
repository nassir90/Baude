//! Promote to Bot… and Bot Settings… (sidebarmenu.ask_bot, bot_set): a chat on a host given a name and a picture,
//! which its host then lists as a Bot, gives its agent its name and memory each time it starts, and keeps; Remove
//! Picture; the row's Access… (accessview.chat_dialog) is access_rules'.

use base64::Engine;
use serde_json::{Value, json};

use crate::copy::say;

/// The name the dialog starts with: the Bot's, else (a new one) the chat's title, spaces folded, 80 at most.
pub fn first_name(bot: Option<&Value>, title: &str) -> String {
    bot.and_then(|b| b["name"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            title
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect()
        })
}

/// The name as typed, spaces folded (Save is off while it's empty).
pub fn name_of(typed: &str) -> String {
    typed.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// (heading, body, the save button's label): Bot Settings for a Bot, Promote for a chat.
pub fn words(is_bot: bool) -> (String, Option<String>, String) {
    if is_bot {
        (
            say("bot_settings.settings", &[]),
            None,
            say("common.save", &[]),
        )
    } else {
        (
            say("bot_settings.promote", &[]),
            Some(say("bot_settings.body", &[])),
            say("bot_settings.promote", &[]),
        )
    }
}

/// The picture picked: None as it is, Some(empty) removed, Some(png) a new one.
pub fn bot_msg(session: &str, name: &str, picture: Option<&[u8]>) -> Value {
    let mut bot = json!({"name": name});
    if let Some(png) = picture {
        bot["picture"] = json!(if png.is_empty() {
            String::new()
        } else {
            base64::engine::general_purpose::STANDARD.encode(png)
        });
    }
    json!({"op": "bot", "session": session, "bot": bot})
}

pub fn picture_msg(session: &str) -> Value {
    json!({"op": "bot_picture", "session": session})
}

/// A bot_picture answer's picture bytes.
pub fn picture_of(reply: &Value) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(reply["picture"].as_str().filter(|p| !p.is_empty())?)
        .ok()
}

/// A picture file chosen, as the PNG a Bot keeps (fitted in 256 px), or why not.
pub fn picture_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let image = image::open(path)
        .map_err(|e| say("bot_settings.unreadable", &[("why", e.to_string().into())]))?;
    let fitted = image.thumbnail(256, 256);
    let mut out = std::io::Cursor::new(Vec::new());
    fitted
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| say("bot_settings.unreadable", &[("why", e.to_string().into())]))?;
    Ok(out.into_inner())
}

/// What a refused bot request says.
pub fn failed(reply: &Value) -> Option<String> {
    (reply["op"] == "error").then(|| {
        say(
            "bot_settings.failed",
            &[("why", crate::host_ask::said(reply).into())],
        )
    })
}

/// A name's initials, as an avatar draws them.
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}
