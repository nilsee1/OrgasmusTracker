//! Descriptions for the log that never contain what users wrote.
//!
//! Updates and some errors of teloxide contain complete messages including
//! the sender. They must not be logged with `{:?}`; use these functions.

use serde_json::Value;
use teloxide::types::Update;
use teloxide::RequestError;

use crate::bot::HandlerError;

/// Fields of a Bot API message that tell what kind of message it is.
const MESSAGE_CONTENT_FIELDS: [&str; 19] = [
    "text",
    "photo",
    "video",
    "animation", // before "document", which Telegram sets as well
    "document",
    "audio",
    "voice",
    "video_note",
    "sticker",
    "story",
    "paid_media",
    "contact",
    "location",
    "venue",
    "poll",
    "dice",
    "game",
    "invoice",
    "checklist",
];

/// Kind of an update without any of its content, e.g. "message (text)".
pub fn describe_update(update: &Update) -> String {
    serde_json::to_value(update).map_or_else(
        |_| "unknown".to_string(),
        |update| describe_raw_update(&update),
    )
}

/// Like `describe_update`, for the JSON of an update. Only uses names of Bot
/// API fields, never their values.
pub fn describe_raw_update(update: &Value) -> String {
    let Some((kind, content)) = update
        .as_object()
        .and_then(|fields| fields.iter().find(|(name, _)| *name != "update_id"))
    else {
        return "unknown".to_string();
    };
    match MESSAGE_CONTENT_FIELDS
        .iter()
        .find(|&&field| content.get(field).is_some())
    {
        Some(field) => format!("{} ({})", kind, field),
        None => kind.clone(),
    }
}

/// An error of a Bot API request. If Telegram's answer could not be parsed,
/// the error contains the whole answer, which is left out.
pub fn describe_request_error(error: &RequestError) -> String {
    match error {
        // The text of `source` can quote a value of the answer
        RequestError::InvalidJson { source, raw } => format!(
            "InvalidJson({:?} error, {} bytes)",
            source.classify(),
            raw.len()
        ),
        other => format!("{:?}", other),
    }
}

/// An error returned by an update handler.
pub fn describe_handler_error(error: &HandlerError) -> String {
    match error.downcast_ref::<RequestError>() {
        Some(error) => describe_request_error(error),
        None => format!("{:?}", error),
    }
}
