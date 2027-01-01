//! Telegram Bot handlers, conversation state machine, and command dispatching.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::{Datelike, TimeZone};
use teloxide::prelude::*;
use teloxide::types::{
    CallbackQuery, Chat, ChatMemberUpdated, InlineKeyboardMarkup, InputFile, Me, MessageId,
    ParseMode, ReplyParameters,
};
use teloxide::utils::command::BotCommands;

use crate::access::Access;
use crate::config::Config;
use crate::database::Database;
use crate::keyboards::*;
use crate::models::{
    DraftEntry, Entry, NewEntry, MAX_CUSTOM_KEYWORDS, MAX_DEFAULT_KEYWORDS, MAX_DESCRIPTION_LENGTH,
    MAX_KEYWORD_LENGTH, MAX_LOCATION_LENGTH, MAX_PARTNER_NAME_LENGTH, MAX_SHOWN_KEYWORDS,
    MAX_SHOWN_PARTNERS,
};
use crate::telegram::RetryExt;
use crate::utils::{
    format_detailed_summary, format_entries_list_text, format_statistics_text, generate_csv_export,
    parse_german_datetime, truncate_text,
};

#[derive(BotCommands, Clone, Debug, PartialEq, Eq)]
#[command(rename_rule = "lowercase")]
pub enum Command {
    Start,
    Hilfe,
    Help,
    Orgasmus,
    Liste,
    Letzte,
    List,
    Statistik,
    Stats,
    Export,
    Abbrechen,
    Cancel,
    Admin,
}

#[derive(Clone, Default, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub enum State {
    #[default]
    Start,
    ChooseType {
        last_keyboard_msg_id: Option<i32>,
    },
    DateTime {
        draft: DraftEntry,
        last_keyboard_msg_id: Option<i32>,
    },
    Company {
        draft: DraftEntry,
        last_keyboard_msg_id: Option<i32>,
    },
    /// Partner selection. `partners` are the persons shown as buttons: the
    /// user's most frequent partners, then the names typed in during this
    /// step (see `add_typed_partners`); `selected` holds indices into them.
    Partners {
        draft: DraftEntry,
        partners: Vec<String>,
        selected: BTreeSet<usize>,
        last_keyboard_msg_id: Option<i32>,
    },
    Location {
        draft: DraftEntry,
        suggestions: Vec<String>,
        last_keyboard_msg_id: Option<i32>,
    },
    Quality {
        draft: DraftEntry,
        last_keyboard_msg_id: Option<i32>,
    },
    /// Keyword selection. The shown options are the default keywords from
    /// the configuration followed by `custom_keywords`, this user's own
    /// keywords (see `keyword_options`); `selected` holds indices into them.
    Keywords {
        draft: DraftEntry,
        custom_keywords: Vec<String>,
        selected: BTreeSet<usize>,
        last_keyboard_msg_id: Option<i32>,
    },
    Description {
        draft: DraftEntry,
        last_keyboard_msg_id: Option<i32>,
    },
    /// The deletion safety prompt of `/liste` is shown in message
    /// `last_keyboard_msg_id`; `ids` are exactly the entries listed there.
    /// Not an entry draft.
    DeleteConfirm {
        ids: Vec<i64>,
        last_keyboard_msg_id: Option<i32>,
    },
    /// The final confirmation for deleting all data of `target_user_id` is
    /// shown in message `last_keyboard_msg_id` of an admin. Only this exact
    /// message can execute the deletion. Not an entry draft.
    AdminDeleteConfirm {
        target_user_id: i64,
        last_keyboard_msg_id: Option<i32>,
    },
}

impl State {
    pub fn last_keyboard_msg_id(&self) -> Option<i32> {
        match self {
            State::ChooseType {
                last_keyboard_msg_id,
            }
            | State::DateTime {
                last_keyboard_msg_id,
                ..
            }
            | State::Company {
                last_keyboard_msg_id,
                ..
            }
            | State::Partners {
                last_keyboard_msg_id,
                ..
            }
            | State::Location {
                last_keyboard_msg_id,
                ..
            }
            | State::Quality {
                last_keyboard_msg_id,
                ..
            }
            | State::Keywords {
                last_keyboard_msg_id,
                ..
            }
            | State::Description {
                last_keyboard_msg_id,
                ..
            }
            | State::DeleteConfirm {
                last_keyboard_msg_id,
                ..
            }
            | State::AdminDeleteConfirm {
                last_keyboard_msg_id,
                ..
            } => *last_keyboard_msg_id,
            State::Start => None,
        }
    }
}

pub type MyDialogue = teloxide::dispatching::dialogue::Dialogue<
    State,
    teloxide::dispatching::dialogue::InMemStorage<State>,
>;
pub type HandlerResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

/// Helper to clear the previous inline keyboard from the chat if known. Only
/// cosmetic, so failures are ignored and not retried.
pub async fn clear_previous_keyboard(bot: &Bot, chat_id: ChatId, msg_id: Option<i32>) {
    if let Some(mid) = msg_id {
        let _ = bot
            .edit_message_reply_markup(chat_id, MessageId(mid))
            .reply_markup(InlineKeyboardMarkup::default())
            .await;
    }
}

/// Maximum number of top location suggestions shown in the location keyboard.
pub const TOP_SUGGESTIONS_LIMIT: i64 = 4;

/// Return the partner prompt text depending on whether persons are shown.
pub fn get_partners_prompt_text(partners: &[String]) -> &'static str {
    if partners.is_empty() {
        "👥 Mit wem? Schick den Namen als Nachricht (mehrere mit Komma getrennt). \
        Tippe dann auf Weiter:"
    } else {
        "👥 Mit wem? Wähle beliebig viele Personen aus oder schick einen neuen Namen \
        als Nachricht. Tippe dann auf Weiter:"
    }
}

/// Return the appropriate location prompt text depending on available suggestions.
pub fn get_location_prompt_text(locations: &[String]) -> &'static str {
    if locations.is_empty() {
        "📍 Wo fand es statt? Bitte gib den Ort als Text ein (oder klicke auf Fertigstellen):"
    } else {
        "📍 Wo fand es statt? Wähle einen Button oder gib den Ort als Text ein:"
    }
}

/// Fetch the persons offered to `user_id` in the partner step (this user's
/// `MAX_SHOWN_PARTNERS` most frequent partners, none selected) and build the
/// corresponding prompt and keyboard. Partners of other users are never read.
pub async fn prepare_partner_step(
    db: &Database,
    user_id: i64,
) -> Result<(Vec<String>, &'static str, InlineKeyboardMarkup), crate::database::DbError> {
    let top_partners = db.get_top_partners(user_id, MAX_SHOWN_PARTNERS).await?;
    let prompt = get_partners_prompt_text(&top_partners);
    let keyboard = get_partners_keyboard(&top_partners, &BTreeSet::new());
    Ok((top_partners, prompt, keyboard))
}

/// Fetch the user's top locations and build the corresponding prompt and keyboard.
pub async fn prepare_location_step(
    db: &Database,
    user_id: i64,
) -> Result<(Vec<String>, &'static str, InlineKeyboardMarkup), crate::database::DbError> {
    let top_locations = db.get_top_locations(user_id, TOP_SUGGESTIONS_LIMIT).await?;
    let prompt = get_location_prompt_text(&top_locations);
    let keyboard = get_location_keyboard(&top_locations);
    Ok((top_locations, prompt, keyboard))
}

/// Edit the current message to show the location prompt/keyboard and update dialogue state.
async fn edit_to_location_step(
    bot: &Bot,
    chat_id: ChatId,
    message_id: MessageId,
    dialogue: &MyDialogue,
    db: &Database,
    user_id: i64,
    draft: DraftEntry,
) -> HandlerResult {
    let (top_locations, prompt, keyboard) = prepare_location_step(db, user_id).await?;

    bot.edit_message_text(chat_id, message_id, prompt)
        .reply_markup(keyboard)
        .with_retry()
        .await?;

    dialogue
        .update(State::Location {
            draft,
            suggestions: top_locations,
            last_keyboard_msg_id: Some(message_id.0),
        })
        .await?;

    Ok(())
}

/// Prompt shown above the keyword selection keyboard.
pub const KEYWORDS_PROMPT_TEXT: &str = "🏷️ Welche Stichworte passen? Wähle beliebig viele aus \
    oder schick ein neues Stichwort als Nachricht. Tippe dann auf Weiter:";

/// Hint sent when a message in the keyword step contains no keyword (no text,
/// or only separators and whitespace).
pub const KEYWORDS_TEXT_HINT: &str = "⚠️ <b>Kein Stichwort erkannt!</b>\n\n\
    Schick ein neues Stichwort als Text (mehrere mit Komma getrennt) oder wähle \
    über die Buttons aus und tippe dann auf <b>➡️ Weiter</b>:";

/// Prompt below the feedback after keywords were typed in.
pub const KEYWORDS_FOLLOW_UP_PROMPT: &str = "🏷️ Wähle weitere Stichworte aus oder schick \
    noch eins. Tippe dann auf <b>➡️ Weiter</b>:";

/// Hint sent when a message in the partner step contains no name (no text, or
/// only separators and whitespace).
pub const PARTNERS_TEXT_HINT: &str = "⚠️ <b>Kein Name erkannt!</b>\n\n\
    Schick den Namen als Text (mehrere mit Komma getrennt) oder wähle über die \
    Buttons aus und tippe dann auf <b>➡️ Weiter</b>:";

/// Prompt below the feedback after names were typed in.
pub const PARTNERS_FOLLOW_UP_PROMPT: &str = "👥 Wähle weitere Personen aus oder schick \
    noch einen Namen. Tippe dann auf <b>➡️ Weiter</b>:";

/// Alert shown when a keyword or partner button is pressed but that selection
/// is not active.
pub const SELECTION_INACTIVE_ALERT: &str =
    "⚠️ Diese Auswahl ist nicht mehr aktiv. Bitte starte mit /orgasmus neu.";

/// Alert shown when a keyword or partner button of an older message is
/// pressed while the selection is active in a newer message.
pub const SELECTION_STALE_MESSAGE_ALERT: &str =
    "⚠️ Diese Auswahl ist nicht mehr aktiv. Bitte nutze die aktuelle Nachricht.";

/// Alert shown when "Einfach" or "Fertigstellen" is pressed but no entry is in
/// progress, e.g. because the button was pressed twice or the confirmation of
/// the saved entry could not be shown.
pub const ENTRY_INACTIVE_ALERT: &str =
    "⚠️ Dieser Eintrag ist nicht mehr aktiv. Vielleicht wurde er schon gespeichert: \
    Schau mit /liste nach. Einen neuen startest du mit /orgasmus.";

/// Return true if a callback comes from the message that currently holds the
/// step's keyboard (`last_keyboard_msg_id` of the dialogue state).
pub fn is_current_keyboard(state_msg_id: Option<i32>, callback_msg_id: i32) -> bool {
    state_msg_id == Some(callback_msg_id)
}

/// Prompt shown above the description keyboard.
pub const DESCRIPTION_PROMPT_TEXT: &str = "📝 Möchtest du noch eine Beschreibung hinzufügen? Schicke einfach eine Nachricht oder klicke auf Fertigstellen:";

/// Parse a toggle callback (`prefix` followed by an index) into an index below
/// `option_count.min(max_shown)`; `None` for malformed data or other indices.
fn parse_toggle_index(
    data: &str,
    prefix: &str,
    option_count: usize,
    max_shown: usize,
) -> Option<usize> {
    let idx = data.strip_prefix(prefix)?.parse::<usize>().ok()?;
    (idx < option_count.min(max_shown)).then_some(idx)
}

/// Return the first `max_shown` options whose index is in `selected`, in
/// display order, ignoring unknown indices.
fn selected_options(
    options: &[String],
    selected: &BTreeSet<usize>,
    max_shown: usize,
) -> Vec<String> {
    options
        .iter()
        .take(max_shown)
        .enumerate()
        .filter(|(idx, _)| selected.contains(idx))
        .map(|(_, option)| option.clone())
        .collect()
}

/// Parse a keyword toggle callback (e.g. "KW_TOGGLE_3") into a valid index.
/// Returns `None` for malformed data or indices outside the `option_count`
/// shown keyword options.
pub fn parse_keyword_toggle_index(data: &str, option_count: usize) -> Option<usize> {
    parse_toggle_index(
        data,
        KEYWORD_TOGGLE_PREFIX,
        option_count,
        MAX_SHOWN_KEYWORDS,
    )
}

/// Return the selected keyword options in display order, ignoring unknown indices.
pub fn selected_keywords(options: &[String], selected: &BTreeSet<usize>) -> Vec<String> {
    selected_options(options, selected, MAX_SHOWN_KEYWORDS)
}

/// Parse a partner toggle callback (e.g. "PARTNER_TOGGLE_3") into a valid
/// index. Returns `None` for malformed data or indices outside the
/// `partner_count` shown persons.
pub fn parse_partner_toggle_index(data: &str, partner_count: usize) -> Option<usize> {
    parse_toggle_index(
        data,
        PARTNER_TOGGLE_PREFIX,
        partner_count,
        MAX_SHOWN_PARTNERS,
    )
}

/// Return the selected persons in display order, ignoring unknown indices.
pub fn selected_partners(partners: &[String], selected: &BTreeSet<usize>) -> Vec<String> {
    selected_options(partners, selected, MAX_SHOWN_PARTNERS)
}

/// The keyword options of the keyword step in button order: up to
/// `MAX_DEFAULT_KEYWORDS` default keywords from the configuration, then up to
/// `MAX_CUSTOM_KEYWORDS` custom keywords of the user. The indices of keyword
/// buttons and of `State::Keywords::selected` refer to this list.
pub fn keyword_options(default_keywords: &[String], custom_keywords: &[String]) -> Vec<String> {
    default_keywords
        .iter()
        .take(MAX_DEFAULT_KEYWORDS)
        .chain(custom_keywords.iter().take(MAX_CUSTOM_KEYWORDS))
        .cloned()
        .collect()
}

/// Load the custom keywords offered to `user_id` in the keyword step: the
/// keywords saved in this user's own entries that are not shown default
/// keywords, at most `MAX_CUSTOM_KEYWORDS`. Keywords of other users are never
/// read. Without default keywords the step is skipped, so nothing is loaded.
pub async fn prepare_keywords_step(
    db: &Database,
    user_id: i64,
    default_keywords: &[String],
) -> Result<Vec<String>, crate::database::DbError> {
    if default_keywords.is_empty() {
        return Ok(Vec::new());
    }
    let shown_defaults = &default_keywords[..default_keywords.len().min(MAX_DEFAULT_KEYWORDS)];
    db.get_custom_keywords(user_id, shown_defaults, MAX_CUSTOM_KEYWORDS)
        .await
}

/// Result of adding names typed in during a multi-select step (keywords or
/// persons), used for the reply to the typed message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypedSelection {
    /// New options, appended to the shown ones and selected.
    pub added: Vec<String>,
    /// Typed names that were already shown and are now selected.
    pub selected: Vec<String>,
    /// Number of typed names over the step's length limit.
    pub too_long: usize,
    /// New names that did not fit because all addable options are selected.
    pub no_room: Vec<String>,
}

impl TypedSelection {
    /// True if the message contained no name at all.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.selected.is_empty()
            && self.too_long == 0
            && self.no_room.is_empty()
    }
}

/// Add names typed in during a multi-select step to the selection.
///
/// The shown options are `fixed` followed by `addable`; indices in `selected`
/// refer to this order. `input` may contain several names separated by commas
/// or line breaks; each one is trimmed and empty items are skipped. A name
/// that matches a shown option case-insensitively selects that option. Any
/// other name with at most `max_length` characters is appended to `addable`
/// and selected.
///
/// If `max_addable` options are in `addable` already, the last one that is
/// not selected makes room. If all of them are selected, the new name is
/// rejected (`no_room`). Indices in `selected` keep pointing at the same names.
fn add_typed_options(
    input: &str,
    fixed: &[String],
    addable: &mut Vec<String>,
    max_addable: usize,
    max_length: usize,
    selected: &mut BTreeSet<usize>,
) -> TypedSelection {
    let fixed_count = fixed.len();
    addable.truncate(max_addable);
    let mut result = TypedSelection::default();

    for item in input.split([',', '\n']) {
        let name = item.trim();
        if name.is_empty() {
            continue;
        }
        if name.chars().count() > max_length {
            result.too_long += 1;
            continue;
        }

        let lowered = name.to_lowercase();
        let existing = fixed
            .iter()
            .chain(addable.iter())
            .enumerate()
            .find(|(_, option)| option.to_lowercase() == lowered)
            .map(|(idx, option)| (idx, option.clone()));
        if let Some((idx, option)) = existing {
            selected.insert(idx);
            if !result.added.contains(&option) && !result.selected.contains(&option) {
                result.selected.push(option);
            }
            continue;
        }

        if addable.len() >= max_addable {
            let unselected = (0..addable.len())
                .rev()
                .find(|i| !selected.contains(&(fixed_count + i)));
            let Some(free) = unselected else {
                if !result.no_room.iter().any(|n| n.to_lowercase() == lowered) {
                    result.no_room.push(name.to_string());
                }
                continue;
            };
            addable.remove(free);
            let removed = fixed_count + free;
            *selected = selected
                .iter()
                .filter(|&&idx| idx != removed)
                .map(|&idx| if idx > removed { idx - 1 } else { idx })
                .collect();
        }

        addable.push(name.to_string());
        selected.insert(fixed_count + addable.len() - 1);
        result.added.push(name.to_string());
    }

    result
}

/// Add keywords typed in during the keyword step to the selection.
///
/// `input` may contain several keywords separated by commas or line breaks;
/// each one is trimmed and empty items are skipped. A keyword that matches a
/// shown option case-insensitively selects that option. Any other keyword with
/// at most `MAX_KEYWORD_LENGTH` characters is appended to `custom_keywords` as
/// a new custom keyword and selected.
///
/// If `MAX_CUSTOM_KEYWORDS` custom keywords are shown already, the last one
/// that is not selected makes room (it stays in the user's saved entries). If
/// all of them are selected, the new keyword is rejected (`no_room`). Indices
/// in `selected` keep pointing at the same keywords.
pub fn add_typed_keywords(
    input: &str,
    default_keywords: &[String],
    custom_keywords: &mut Vec<String>,
    selected: &mut BTreeSet<usize>,
) -> TypedSelection {
    let shown_defaults = &default_keywords[..default_keywords.len().min(MAX_DEFAULT_KEYWORDS)];
    add_typed_options(
        input,
        shown_defaults,
        custom_keywords,
        MAX_CUSTOM_KEYWORDS,
        MAX_KEYWORD_LENGTH,
        selected,
    )
}

/// Add names typed in during the partner step to the selection.
///
/// Same rules as `add_typed_keywords`, with `partners` as the shown persons:
/// several names can be separated by commas or line breaks, a name matching a
/// shown person (ignoring case) selects that person, and any other name with
/// at most `MAX_PARTNER_NAME_LENGTH` characters is appended and selected. If
/// `MAX_SHOWN_PARTNERS` persons are shown already, the last one that is not
/// selected makes room; if all are selected, the new name is rejected.
pub fn add_typed_partners(
    input: &str,
    partners: &mut Vec<String>,
    selected: &mut BTreeSet<usize>,
) -> TypedSelection {
    add_typed_options(
        input,
        &[],
        partners,
        MAX_SHOWN_PARTNERS,
        MAX_PARTNER_NAME_LENGTH,
        selected,
    )
}

/// Maximum number of rejected names named in the reply to typed keywords or
/// partners.
pub const TYPED_REPLY_NAME_LIMIT: usize = 5;

/// Format the HTML reply to names typed in during a multi-select step:
/// `hint` if the message held no name, otherwise one line each for added,
/// selected, too long (`too_long_line(count)`) and rejected names
/// (`no_room_line(names)`), followed by `follow_up`.
fn format_typed_reply(
    result: &TypedSelection,
    hint: &str,
    follow_up: &str,
    too_long_line: impl Fn(usize) -> String,
    no_room_line: impl Fn(&str) -> String,
) -> String {
    if result.is_empty() {
        return hint.to_string();
    }

    let names = |items: &[String]| {
        items
            .iter()
            .map(|item| format!("<b>{}</b>", html_escape::encode_text(item)))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut lines = Vec::new();
    if !result.added.is_empty() {
        lines.push(format!("✅ Neu hinzugefügt: {}", names(&result.added)));
    }
    if !result.selected.is_empty() {
        lines.push(format!("☑️ Ausgewählt: {}", names(&result.selected)));
    }
    if result.too_long > 0 {
        lines.push(too_long_line(result.too_long));
    }
    if !result.no_room.is_empty() {
        // A pasted list can be long: name only the first ones, so the reply
        // stays far below Telegram's message length limit
        let shown = result.no_room.len().min(TYPED_REPLY_NAME_LIMIT);
        let mut rejected = names(&result.no_room[..shown]);
        if result.no_room.len() > shown {
            rejected.push_str(&format!(" und {} weitere", result.no_room.len() - shown));
        }
        lines.push(no_room_line(&rejected));
    }

    format!("{}\n\n{}", lines.join("\n"), follow_up)
}

/// Format the HTML reply to keywords typed in during the keyword step.
pub fn format_typed_keywords_reply(result: &TypedSelection) -> String {
    format_typed_reply(
        result,
        KEYWORDS_TEXT_HINT,
        KEYWORDS_FOLLOW_UP_PROMPT,
        |count| match count {
            1 => format!(
                "⚠️ Ein Stichwort ist zu lang (max. {} Zeichen) und wurde nicht übernommen.",
                MAX_KEYWORD_LENGTH
            ),
            n => format!(
                "⚠️ {} Stichworte sind zu lang (max. {} Zeichen) und wurden nicht übernommen.",
                n, MAX_KEYWORD_LENGTH
            ),
        },
        |rejected| {
            format!(
                "⚠️ Kein Platz mehr für {}: Es passen höchstens {} eigene Stichworte in die \
                Auswahl, und alle sind ausgewählt. Wähle eines ab, um ein neues hinzuzufügen.",
                rejected, MAX_CUSTOM_KEYWORDS
            )
        },
    )
}

/// Format the HTML reply to names typed in during the partner step.
pub fn format_typed_partners_reply(result: &TypedSelection) -> String {
    format_typed_reply(
        result,
        PARTNERS_TEXT_HINT,
        PARTNERS_FOLLOW_UP_PROMPT,
        |count| match count {
            1 => format!(
                "⚠️ Ein Name ist zu lang (max. {} Zeichen) und wurde nicht übernommen.",
                MAX_PARTNER_NAME_LENGTH
            ),
            n => format!(
                "⚠️ {} Namen sind zu lang (max. {} Zeichen) und wurden nicht übernommen.",
                n, MAX_PARTNER_NAME_LENGTH
            ),
        },
        |rejected| {
            format!(
                "⚠️ Kein Platz mehr für {}: Es passen höchstens {} Personen in die \
                Auswahl, und alle sind ausgewählt. Wähle eine ab, um eine neue hinzuzufügen.",
                rejected, MAX_SHOWN_PARTNERS
            )
        },
    )
}

/// Build the draft to persist when "✅ Fertigstellen" is pressed in `state`.
///
/// In `State::Partners` the selected persons are taken over. In
/// `State::Keywords` the current selection counts as completing the keyword
/// step (`Some`, possibly empty); `default_keywords` and the state's custom
/// keywords form the options the selection refers to. Every other entry step
/// keeps the draft's keywords as they are, so they stay `None` if the keyword
/// step was never reached. States without a draft (including `State::DeleteConfirm`, whose
/// IDs are never used here) yield `None`: no entry is in progress, e.g. because it has
/// been saved already, so nothing may be saved.
pub fn draft_for_finish(state: State, default_keywords: &[String]) -> Option<DraftEntry> {
    let draft = match state {
        State::Keywords {
            mut draft,
            custom_keywords,
            selected,
            ..
        } => {
            let options = keyword_options(default_keywords, &custom_keywords);
            draft.keywords = Some(selected_keywords(&options, &selected));
            draft
        }
        State::Partners {
            mut draft,
            partners,
            selected,
            ..
        } => {
            draft.partners = selected_partners(&partners, &selected);
            draft
        }
        State::DateTime { draft, .. }
        | State::Company { draft, .. }
        | State::Location { draft, .. }
        | State::Quality { draft, .. }
        | State::Description { draft, .. } => draft,
        State::Start
        | State::ChooseType { .. }
        | State::DeleteConfirm { .. }
        | State::AdminDeleteConfirm { .. } => return None,
    };
    Some(draft)
}

/// Maximum length (in characters) of an entry's partner names in the deletion
/// prompt, so that a prompt with 10 entries fits into one Telegram message.
const MAX_DELETE_PROMPT_PARTNER_LENGTH: usize = 200;

/// Alert shown when "✅ Ja, endgültig löschen" is pressed but that message's
/// deletion prompt is not the active one (anymore).
pub const DELETE_CONFIRM_INACTIVE_ALERT: &str =
    "⚠️ Diese Löschanfrage ist nicht mehr aktiv. Bitte öffne /liste erneut.";

/// Return the entry IDs to delete if `state` is the active deletion prompt
/// shown in message `callback_msg_id`, otherwise `None`.
pub fn confirmed_delete_ids(state: &State, callback_msg_id: i32) -> Option<&[i64]> {
    match state {
        State::DeleteConfirm {
            ids,
            last_keyboard_msg_id,
        } if is_current_keyboard(*last_keyboard_msg_id, callback_msg_id) => Some(ids),
        _ => None,
    }
}

/// Selection to preselect when going back from the deletion prompt in message
/// `callback_msg_id` to the selection: the prompt's IDs that are still among
/// the shown `entries`. Empty for any other state or message.
pub fn restored_delete_selection(
    state: &State,
    callback_msg_id: i32,
    entries: &[Entry],
) -> BTreeSet<i64> {
    let ids = confirmed_delete_ids(state, callback_msg_id).unwrap_or_default();
    entries
        .iter()
        .map(|e| e.id)
        .filter(|id| ids.contains(id))
        .collect()
}

/// Determine the step after the quality rating: the keyword selection if
/// default keywords are configured, otherwise directly the description step.
/// The keyword selection offers the default keywords and `custom_keywords`
/// (this user's own, from `prepare_keywords_step`), none of them selected.
pub fn state_after_quality(
    draft: DraftEntry,
    default_keywords: &[String],
    mut custom_keywords: Vec<String>,
    last_keyboard_msg_id: Option<i32>,
) -> State {
    if default_keywords.is_empty() {
        State::Description {
            draft,
            last_keyboard_msg_id,
        }
    } else {
        custom_keywords.truncate(MAX_CUSTOM_KEYWORDS);
        State::Keywords {
            draft,
            custom_keywords,
            selected: BTreeSet::new(),
            last_keyboard_msg_id,
        }
    }
}

/// Edit the current message to show the description prompt/keyboard and update dialogue state.
async fn edit_to_description_step(
    bot: &Bot,
    chat_id: ChatId,
    message_id: MessageId,
    dialogue: &MyDialogue,
    draft: DraftEntry,
) -> HandlerResult {
    bot.edit_message_text(chat_id, message_id, DESCRIPTION_PROMPT_TEXT)
        .reply_markup(get_description_keyboard())
        .with_retry()
        .await?;

    dialogue
        .update(State::Description {
            draft,
            last_keyboard_msg_id: Some(message_id.0),
        })
        .await?;

    Ok(())
}

/// Resolve an indexed suggestion button callback (e.g. "LOC_IDX_0") against cached suggestions.
pub fn resolve_suggestion_index(
    data: &str,
    prefix: &str,
    suggestions: &[String],
) -> Option<String> {
    let idx_str = data.strip_prefix(prefix)?;
    let idx = idx_str.parse::<usize>().ok()?;
    suggestions.get(idx).cloned()
}

/// Overview of the available commands, shown on /start and after an access
/// request was approved. Admins additionally see /admin.
pub fn commands_overview_text(is_admin: bool) -> String {
    let mut text = String::from(
        "<b>Verfügbare Befehle:</b>\n\
        • /orgasmus – Neuen Orgasmus erfassen (Einfach oder Ausführlich)\n\
        • /liste – Die letzten 10 Einträge anzeigen\n\
        • /statistik – Persönliche Auswertungen &amp; Kennzahlen anzeigen\n\
        • /export – Alle Einträge als CSV-Datei exportieren\n\
        • /hilfe – Befehlsübersicht &amp; Hilfe anzeigen\n\
        • /abbrechen – Laufenden Vorgang abbrechen",
    );
    if is_admin {
        text.push_str("\n• /admin – Adminbereich: Nutzer, Anfragen, Pausieren, Löschen");
    }
    text
}

/// Telegram account that runs the bot and its database, named in `/hilfe`.
pub const SUPPORT_CONTACT: &str = "@nilsee";

/// Help text for `/hilfe`: every command `access` can use, the steps of a
/// detailed entry, where the data is stored and whom to ask for help.
///
/// Commands and `SUPPORT_CONTACT` are never put in `<code>`: Telegram only
/// makes them tappable in normal text. Paused users cannot save entries, so
/// `/orgasmus` and the steps are replaced by `PAUSED_NOTICE`. The keyword step
/// is only described if it exists (`has_keywords`).
pub fn help_text(access: Access, has_keywords: bool) -> String {
    let can_write = access.can_write();
    let mut sections = vec![
        "ℹ️ <b>Orgasmus-Tracker – Hilfe</b>".to_string(),
        "📋 <b>Deine Befehle</b>\n<i>Tippe einen Befehl an, um ihn direkt zu senden.</i>"
            .to_string(),
    ];

    if can_write {
        sections.push(
            "➕ /orgasmus\n\
            Neuen Orgasmus eintragen:\n\
            • <b>⚡ Einfach</b> speichert sofort mit aktuellem Datum und Uhrzeit.\n\
            • <b>📝 Ausführlich</b> fragt dich Schritt für Schritt nach Details (siehe unten)."
                .to_string(),
        );
    }
    sections.push(format!(
        "📖 /liste\nZeigt deine letzten 10 Einträge.{}",
        if can_write {
            " Dort kannst du Einträge auch löschen."
        } else {
            ""
        }
    ));
    sections.push(
        "📊 /statistik\n\
        Zeigt deine Auswertung: Anzahl, Serien und Pausen, Qualität, Zeit-Muster sowie \
        deine Top-Orte, -Personen und -Stichworte."
            .to_string(),
    );
    sections.push(
        "📄 /export\nSchickt dir alle deine Einträge als CSV-Datei, z.B. für Excel.".to_string(),
    );
    sections.push(
        "❌ /abbrechen\nBricht die laufende Eingabe ab, ohne etwas zu speichern.".to_string(),
    );
    sections.push("👋 /start\nZeigt die Begrüßung mit einer kurzen Übersicht.".to_string());
    sections.push("ℹ️ /hilfe\nZeigt diese Hilfe.".to_string());
    if access.is_admin() {
        sections.push(
            "🛠️ /admin\nÖffnet den Adminbereich: Nutzer, Anfragen, Pausieren, Löschen.".to_string(),
        );
    }
    sections.push(
        "<i>Geht auch:</i> /letzte und /list für die Liste, /stats für die Statistik, \
        /help für die Hilfe, /cancel zum Abbrechen."
            .to_string(),
    );

    if can_write {
        sections.push(detailed_steps_help_text(has_keywords));
    } else {
        sections.push(PAUSED_NOTICE.to_string());
    }

    sections.push(format!(
        "🔒 <i>Deine Daten werden in einer SQLite-Datenbank bei {0} gespeichert. \
        Für weitere Hilfe schreib {0}.</i>",
        SUPPORT_CONTACT
    ));
    sections.join("\n\n")
}

/// The part of `help_text` that explains the steps of a detailed entry.
fn detailed_steps_help_text(has_keywords: bool) -> String {
    let mut steps = vec![
        (
            "📅 Datum &amp; Uhrzeit",
            "Tippe auf „Jetzt“ oder schick den Zeitpunkt als <code>TT.MM.JJJJ HH:MM</code>."
                .to_string(),
        ),
        (
            "👥 Begleitung",
            "Warst du alleine oder mit anderen? Du kannst mehrere Personen auswählen und neue \
            Namen als Nachricht schicken (mehrere mit Komma getrennt)."
                .to_string(),
        ),
        (
            "📍 Ort",
            "Wähle einen deiner bisherigen Orte oder schick einen neuen als Nachricht.".to_string(),
        ),
        (
            "⭐ Qualität",
            "Bewerte von 1 bis 10 (10 = das Beste).".to_string(),
        ),
    ];
    if has_keywords {
        steps.push((
            "🏷️ Stichworte",
            "Wähle beliebig viele aus oder schick eigene als Nachricht (mehrere mit Komma \
            getrennt)."
                .to_string(),
        ));
    }
    steps.push((
        "📝 Beschreibung",
        format!(
            "Schick eine Notiz mit bis zu {} Zeichen. Danach ist der Eintrag gespeichert.",
            MAX_DESCRIPTION_LENGTH
        ),
    ));

    let steps = steps
        .iter()
        .enumerate()
        .map(|(idx, (title, text))| format!("<b>{}. {}</b>\n{}", idx + 1, title, text))
        .collect::<Vec<_>>()
        .join("\n\n");
    let (selections, suggested) = if has_keywords {
        ("Personen und Stichworte", "Neue Namen, Orte und Stichworte")
    } else {
        ("Personen", "Neue Namen und Orte")
    };

    format!(
        "📝 <b>So läuft ein ausführlicher Eintrag ab</b>\n\
        <blockquote>{steps}</blockquote>\n\
        • {selections} bestätigst du mit <b>➡️ Weiter</b>.\n\
        • {suggested} schlägt dir der Bot bei späteren Einträgen wieder vor.\n\
        • <b>✅ Fertigstellen</b> speichert in jedem Schritt sofort, was du bis dahin angegeben hast.\n\
        • <b>❌ Abbruch</b> verwirft den Eintrag."
    )
}

/// Notice for paused users who try to save or delete something.
pub const PAUSED_NOTICE: &str = "⏸️ <b>Dein Profil ist pausiert.</b>\n\n\
    Du kannst deine Daten weiterhin mit /liste, /statistik und /export ansehen, \
    aber keine neuen Einträge speichern oder löschen.";

/// Short version of `PAUSED_NOTICE` for button alerts (no HTML).
pub const PAUSED_ALERT: &str = "⏸️ Dein Profil ist pausiert. Du kannst deine Daten ansehen \
    (/liste, /statistik, /export), aber nichts Neues speichern oder löschen.";

/// Handle top-level bot commands (/start, /orgasmus, /liste, /hilfe, /abbrechen, /admin).
///
/// Only users with read access reach this handler (see `crate::bot`). Paused
/// users can read but not start a new entry, and `/liste` offers them no
/// delete button. `/admin` is only answered for admins.
pub async fn handle_command(
    bot: Bot,
    msg: Message,
    cmd: Command,
    dialogue: MyDialogue,
    access: Access,
    config: Arc<Config>,
    db: Arc<Database>,
) -> HandlerResult {
    let user_id = msg.from.as_ref().map(|u| u.id.0 as i64).unwrap_or(0);
    let state = dialogue.get().await?.unwrap_or_default();
    clear_previous_keyboard(&bot, msg.chat.id, state.last_keyboard_msg_id()).await;

    match cmd {
        Command::Start => {
            dialogue.exit().await?;
            let first_name = msg
                .from
                .as_ref()
                .map(|u| u.first_name.as_str())
                .unwrap_or("Hallo");
            let mut text = format!(
                "👋 <b>Willkommen {}!</b>\n\n\
                Dies ist dein persönlicher, privater Orgasmus-Tracker.\n\n{}",
                html_escape::encode_text(first_name),
                commands_overview_text(access.is_admin())
            );
            if !access.can_write() {
                text.push_str("\n\n");
                text.push_str(PAUSED_NOTICE);
            }
            bot.send_message(msg.chat.id, text)
                .parse_mode(ParseMode::Html)
                .with_retry()
                .await?;
        }
        Command::Hilfe | Command::Help => {
            let text = help_text(access, !config.keywords.is_empty());
            bot.send_message(msg.chat.id, text)
                .parse_mode(ParseMode::Html)
                .with_retry()
                .await?;
        }
        Command::Orgasmus => {
            if !access.can_write() {
                dialogue.exit().await?;
                bot.send_message(msg.chat.id, PAUSED_NOTICE)
                    .parse_mode(ParseMode::Html)
                    .with_retry()
                    .await?;
                return Ok(());
            }
            let sent = bot
                .send_message(
                    msg.chat.id,
                    "Möchtest du einen einfachen oder ausführlichen Orgasmus eintragen?",
                )
                .reply_markup(get_choose_type_keyboard())
                .with_retry()
                .await?;
            dialogue
                .update(State::ChooseType {
                    last_keyboard_msg_id: Some(sent.id.0),
                })
                .await?;
        }
        Command::Liste | Command::Letzte | Command::List => {
            dialogue.exit().await?;
            let entries = db.get_last_entries(user_id, 10).await?;
            let text = format_entries_list_text(&entries);
            if entries.is_empty() || !access.can_write() {
                bot.send_message(msg.chat.id, text)
                    .parse_mode(ParseMode::Html)
                    .with_retry()
                    .await?;
            } else {
                bot.send_message(msg.chat.id, text)
                    .parse_mode(ParseMode::Html)
                    .reply_markup(get_liste_main_keyboard())
                    .with_retry()
                    .await?;
            }
        }
        Command::Statistik | Command::Stats => {
            dialogue.exit().await?;
            let stats = db.get_statistics(user_id).await?;
            let now = chrono::Utc::now().with_timezone(&config.timezone);
            let text = format_statistics_text(&stats, now.year());
            bot.send_message(msg.chat.id, text)
                .parse_mode(ParseMode::Html)
                .with_retry()
                .await?;
        }
        Command::Export => {
            dialogue.exit().await?;
            let entries = db.get_all_entries(user_id).await?;
            if entries.is_empty() {
                bot.send_message(
                    msg.chat.id,
                    "ℹ️ <b>Keine Daten vorhanden.</b>\n\nEs wurden noch keine Einträge zum Exportieren gefunden.",
                )
                .parse_mode(ParseMode::Html)
                .with_retry().await?;
            } else {
                let csv_bytes = generate_csv_export(&entries);
                let now = chrono::Utc::now().with_timezone(&config.timezone);
                let filename = format!("orgasmus_tracker_export_{}.csv", now.format("%Y-%m-%d"));
                let caption = format!(
                    "📄 <b>Daten-Export</b>\n\nHier ist deine CSV-Datei mit allen {} erfassten Einträgen.",
                    entries.len()
                );
                bot.send_document(
                    msg.chat.id,
                    InputFile::memory(csv_bytes).file_name(filename),
                )
                .caption(caption)
                .parse_mode(ParseMode::Html)
                .with_retry()
                .await?;
            }
        }
        Command::Abbrechen | Command::Cancel => {
            dialogue.exit().await?;
            bot.send_message(msg.chat.id, "❌ Vorgang abgebrochen.")
                .with_retry()
                .await?;
        }
        Command::Admin => {
            dialogue.exit().await?;
            if access.is_admin() {
                crate::admin::send_admin_menu(&bot, msg.chat.id, &db).await?;
            } else {
                bot.send_message(
                    msg.chat.id,
                    "⛔ Dieser Befehl ist nur für Admins verfügbar.",
                )
                .with_retry()
                .await?;
            }
        }
    }

    Ok(())
}

/// Format raw user fields into a privacy-safe log identifier, preferring
/// `@username`, falling back to `first_name`, and including the Telegram user ID.
pub fn format_user_log_fields(
    username: Option<&str>,
    first_name: Option<&str>,
    user_id: i64,
) -> String {
    if let Some(uname) = username.map(str::trim).filter(|s| !s.is_empty()) {
        let clean = uname.trim_start_matches('@');
        if !clean.is_empty() {
            return format!("@{} (ID: {})", clean, user_id);
        }
    }

    if let Some(fname) = first_name.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("{} (ID: {})", fname, user_id);
    }

    format!("ID: {}", user_id)
}

/// Format a Telegram user into a privacy-safe identifier for runtime event logs.
pub fn format_user_log_identifier(user: Option<&teloxide::types::User>, user_id: i64) -> String {
    match user {
        Some(u) => format_user_log_fields(
            u.username.as_deref(),
            Some(u.first_name.as_str()),
            u.id.0 as i64,
        ),
        None => format_user_log_fields(None, None, user_id),
    }
}

/// Persist an entry (simple or detailed) to SQLite and emit a privacy-safe
/// confirmation log without any entry payload details.
async fn persist_entry_and_log(
    db: &Database,
    config: &Config,
    user: Option<&teloxide::types::User>,
    user_id: i64,
    entry_type: &str,
    draft: Option<&DraftEntry>,
) -> Result<String, crate::database::DbError> {
    let now = chrono::Utc::now().with_timezone(&config.timezone);
    let default_ts = now.format("%Y-%m-%d %H:%M").to_string();
    let timestamp = draft
        .and_then(|d| d.timestamp.as_deref())
        .unwrap_or(&default_ts)
        .to_string();
    let created_at = now.to_rfc3339();

    db.add_entry(NewEntry {
        user_id,
        entry_type,
        timestamp: &timestamp,
        company: draft.and_then(|d| d.company.as_deref()),
        partners: draft.map(|d| d.partners.as_slice()).unwrap_or_default(),
        location: draft.and_then(|d| d.location.as_deref()),
        quality: draft.and_then(|d| d.quality),
        keywords: draft
            .and_then(|d| d.keywords.as_deref())
            .unwrap_or_default(),
        description: draft.and_then(|d| d.description.as_deref()),
        created_at: Some(&created_at),
    })
    .await?;

    let user_identifier = format_user_log_identifier(user, user_id);
    log::info!("New entry recorded for user {}", user_identifier);

    Ok(timestamp)
}

/// Handle text message in State::DateTime.
pub async fn handle_datetime_message(
    bot: Bot,
    msg: Message,
    dialogue: MyDialogue,
    config: Arc<Config>,
    (draft, last_msg_id): (DraftEntry, Option<i32>),
) -> HandlerResult {
    clear_previous_keyboard(&bot, msg.chat.id, last_msg_id).await;
    let text = msg.text().unwrap_or("").trim();
    let parsed_dt = parse_german_datetime(text);
    let now = chrono::Utc::now().with_timezone(&config.timezone);

    if parsed_dt.is_none() {
        let sent = bot
            .send_message(
                msg.chat.id,
                format!(
                    "⚠️ <b>Ungültiges Datumsformat!</b>\n\n\
                    Bitte gib Datum und Uhrzeit im Format <code>TT.MM.JJJJ HH:MM</code> ein \
                    (z.B. <code>{}</code>) oder wähle 'Jetzt':",
                    now.format("%d.%m.%Y %H:%M")
                ),
            )
            .parse_mode(ParseMode::Html)
            .reply_markup(get_datetime_keyboard())
            .with_retry()
            .await?;

        dialogue
            .update(State::DateTime {
                draft,
                last_keyboard_msg_id: Some(sent.id.0),
            })
            .await?;
        return Ok(());
    }

    let dt = parsed_dt.unwrap();
    // Validate that the date is not in the future
    let dt_local = match config.timezone.from_local_datetime(&dt).single() {
        Some(local_dt) => local_dt,
        None => {
            // In case of daylight savings transition ambiguity, fallback to earliest
            config
                .timezone
                .from_local_datetime(&dt)
                .earliest()
                .unwrap_or(now)
        }
    };

    if dt_local > now {
        let sent = bot
            .send_message(
                msg.chat.id,
                "⚠️ <b>Ungültiges Datum!</b>\n\n\
                Das Datum darf nicht in der Zukunft liegen. Bitte gib ein vergangenes Datum ein oder wähle 'Jetzt':",
            )
            .parse_mode(ParseMode::Html)
            .reply_markup(get_datetime_keyboard())
            .with_retry().await?;

        dialogue
            .update(State::DateTime {
                draft,
                last_keyboard_msg_id: Some(sent.id.0),
            })
            .await?;
        return Ok(());
    }

    let mut updated_draft = draft;
    updated_draft.timestamp = Some(dt.format("%Y-%m-%d %H:%M").to_string());

    let sent = bot
        .send_message(
            msg.chat.id,
            "👥 Warst du alleine oder mit einer anderen Person?",
        )
        .reply_markup(get_company_keyboard())
        .with_retry()
        .await?;

    dialogue
        .update(State::Company {
            draft: updated_draft,
            last_keyboard_msg_id: Some(sent.id.0),
        })
        .await?;

    Ok(())
}

/// Handle text message in State::Partners: the text adds new persons
/// (several separated by commas), which are shown and preselected in a new
/// partner keyboard. Only this chat's dialogue state is read and changed; the
/// step is left only with "➡️ Weiter", "✅ Fertigstellen" or "❌ Abbruch".
pub async fn handle_partners_message(
    bot: Bot,
    msg: Message,
    dialogue: MyDialogue,
    (draft, mut partners, mut selected, last_msg_id): (
        DraftEntry,
        Vec<String>,
        BTreeSet<usize>,
        Option<i32>,
    ),
) -> HandlerResult {
    clear_previous_keyboard(&bot, msg.chat.id, last_msg_id).await;

    let typed = add_typed_partners(msg.text().unwrap_or(""), &mut partners, &mut selected);

    let sent = bot
        .send_message(msg.chat.id, format_typed_partners_reply(&typed))
        .parse_mode(ParseMode::Html)
        .reply_markup(get_partners_keyboard(&partners, &selected))
        .with_retry()
        .await?;

    dialogue
        .update(State::Partners {
            draft,
            partners,
            selected,
            last_keyboard_msg_id: Some(sent.id.0),
        })
        .await?;

    Ok(())
}

/// Handle text message in State::Location.
pub async fn handle_location_message(
    bot: Bot,
    msg: Message,
    dialogue: MyDialogue,
    (draft, suggestions, last_msg_id): (DraftEntry, Vec<String>, Option<i32>),
) -> HandlerResult {
    clear_previous_keyboard(&bot, msg.chat.id, last_msg_id).await;
    let location_text = msg.text().unwrap_or("").trim().to_string();

    if location_text.chars().count() > MAX_LOCATION_LENGTH {
        let sent = bot
            .send_message(
                msg.chat.id,
                format!(
                    "⚠️ <b>Ort zu lang!</b>\n\n\
                    Der Ort darf maximal {} Zeichen lang sein (aktuell: {}). Bitte gib einen kürzeren Ort ein:",
                    MAX_LOCATION_LENGTH,
                    location_text.chars().count()
                ),
            )
            .parse_mode(ParseMode::Html)
            .reply_markup(get_location_keyboard(&suggestions))
            .with_retry().await?;

        dialogue
            .update(State::Location {
                draft,
                suggestions,
                last_keyboard_msg_id: Some(sent.id.0),
            })
            .await?;
        return Ok(());
    }

    let mut updated_draft = draft;
    if !location_text.is_empty() {
        updated_draft.location = Some(location_text);
    }

    let sent = bot
        .send_message(
            msg.chat.id,
            "⭐ Wie war die Qualität auf einer Skala von 1 bis 10 (10 = das Beste)?",
        )
        .reply_markup(get_quality_keyboard())
        .with_retry()
        .await?;

    dialogue
        .update(State::Quality {
            draft: updated_draft,
            last_keyboard_msg_id: Some(sent.id.0),
        })
        .await?;

    Ok(())
}

/// Handle text message in State::Keywords: the text adds new custom keywords
/// (several separated by commas), which are shown and preselected in a new
/// keyword keyboard. Only this chat's dialogue state is read and changed.
pub async fn handle_keywords_message(
    bot: Bot,
    msg: Message,
    dialogue: MyDialogue,
    config: Arc<Config>,
    (draft, mut custom_keywords, mut selected, last_msg_id): (
        DraftEntry,
        Vec<String>,
        BTreeSet<usize>,
        Option<i32>,
    ),
) -> HandlerResult {
    clear_previous_keyboard(&bot, msg.chat.id, last_msg_id).await;

    let typed = add_typed_keywords(
        msg.text().unwrap_or(""),
        &config.keywords,
        &mut custom_keywords,
        &mut selected,
    );
    let options = keyword_options(&config.keywords, &custom_keywords);

    let sent = bot
        .send_message(msg.chat.id, format_typed_keywords_reply(&typed))
        .parse_mode(ParseMode::Html)
        .reply_markup(get_keywords_keyboard(&options, &selected))
        .with_retry()
        .await?;

    dialogue
        .update(State::Keywords {
            draft,
            custom_keywords,
            selected,
            last_keyboard_msg_id: Some(sent.id.0),
        })
        .await?;

    Ok(())
}

/// Handle text message in State::Description.
pub async fn handle_description_message(
    bot: Bot,
    msg: Message,
    dialogue: MyDialogue,
    config: Arc<Config>,
    db: Arc<Database>,
    (draft, last_msg_id): (DraftEntry, Option<i32>),
) -> HandlerResult {
    clear_previous_keyboard(&bot, msg.chat.id, last_msg_id).await;
    let description = msg.text().unwrap_or("").trim().to_string();

    if description.chars().count() > MAX_DESCRIPTION_LENGTH {
        let sent = bot
            .send_message(
                msg.chat.id,
                format!(
                    "⚠️ <b>Beschreibung zu lang!</b>\n\n\
                    Die Beschreibung darf maximal {} Zeichen lang sein (aktuell: {}). Bitte fasse dich etwas kürzer:",
                    MAX_DESCRIPTION_LENGTH,
                    description.chars().count()
                ),
            )
            .parse_mode(ParseMode::Html)
            .reply_markup(get_description_keyboard())
            .with_retry().await?;

        dialogue
            .update(State::Description {
                draft,
                last_keyboard_msg_id: Some(sent.id.0),
            })
            .await?;
        return Ok(());
    }

    let mut updated_draft = draft;
    updated_draft.description = Some(description);

    let user = msg.from.as_ref();
    let user_id = user.map(|u| u.id.0 as i64).unwrap_or(0);
    persist_entry_and_log(
        &db,
        &config,
        user,
        user_id,
        "detailed",
        Some(&updated_draft),
    )
    .await?;
    // Leave the dialogue before confirming: if the confirmation fails, the
    // next message must not save the entry again.
    dialogue.exit().await?;

    bot.send_message(msg.chat.id, format_detailed_summary(&updated_draft))
        .parse_mode(ParseMode::Html)
        .with_retry()
        .await?;

    Ok(())
}

/// Answer "Einfach" or "Fertigstellen" pressed while no entry is in progress
/// with `ENTRY_INACTIVE_ALERT`.
async fn answer_inactive_entry(bot: &Bot, q: &CallbackQuery) -> HandlerResult {
    bot.answer_callback_query(q.id.clone())
        .text(ENTRY_INACTIVE_ALERT)
        .show_alert(true)
        .with_retry()
        .await?;
    Ok(())
}

/// Answer a keyword or partner button pressed while that selection is not
/// active with `SELECTION_INACTIVE_ALERT`.
async fn answer_inactive_selection(bot: &Bot, q: &CallbackQuery) -> HandlerResult {
    bot.answer_callback_query(q.id.clone())
        .text(SELECTION_INACTIVE_ALERT)
        .show_alert(true)
        .with_retry()
        .await?;
    Ok(())
}

/// If a selection callback does not come from the message holding the active
/// selection (`state_msg_id`), answer it with
/// `SELECTION_STALE_MESSAGE_ALERT` and return true; the caller then ignores it.
async fn reject_stale_selection(
    bot: &Bot,
    q: &CallbackQuery,
    data: &str,
    state_msg_id: Option<i32>,
    callback_msg_id: i32,
) -> Result<bool, teloxide::RequestError> {
    if is_current_keyboard(state_msg_id, callback_msg_id) {
        return Ok(false);
    }
    log::debug!(
        "Ignoring selection callback {} from stale message {} (current: {:?})",
        data,
        callback_msg_id,
        state_msg_id
    );
    bot.answer_callback_query(q.id.clone())
        .text(SELECTION_STALE_MESSAGE_ALERT)
        .show_alert(true)
        .with_retry()
        .await?;
    Ok(true)
}

/// Handle all callback queries from inline buttons.
pub async fn handle_callback_query(
    bot: Bot,
    q: CallbackQuery,
    dialogue: MyDialogue,
    config: Arc<Config>,
    db: Arc<Database>,
) -> HandlerResult {
    let data = match q.data.as_deref() {
        Some(d) => d,
        None => return Ok(()),
    };

    let user_id = q.from.id.0 as i64;
    let reg_msg = match q.regular_message() {
        Some(m) => m,
        None => return Ok(()),
    };
    let chat_id = reg_msg.chat.id;
    let message_id = reg_msg.id;

    // 1. Navigation Cancel
    if data == ACTION_CANCEL {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        dialogue.exit().await?;
        bot.edit_message_text(chat_id, message_id, "❌ Eintrag abgebrochen.")
            .with_retry()
            .await?;
        return Ok(());
    }

    // 2. Navigation Finish
    if data == ACTION_FINISH {
        let current_state = dialogue.get().await?.unwrap_or_default();
        let Some(draft) = draft_for_finish(current_state, &config.keywords) else {
            return answer_inactive_entry(&bot, &q).await;
        };
        bot.answer_callback_query(q.id.clone()).with_retry().await?;

        persist_entry_and_log(
            &db,
            &config,
            Some(&q.from),
            user_id,
            "detailed",
            Some(&draft),
        )
        .await?;

        let summary = format_detailed_summary(&draft);
        dialogue.exit().await?;
        bot.edit_message_text(chat_id, message_id, summary)
            .parse_mode(ParseMode::Html)
            .with_retry()
            .await?;
        return Ok(());
    }

    // 3. Choose Type: Simple
    if data == TYPE_SIMPLE {
        let State::ChooseType {
            last_keyboard_msg_id,
        } = dialogue.get().await?.unwrap_or_default()
        else {
            return answer_inactive_entry(&bot, &q).await;
        };
        if reject_stale_selection(&bot, &q, data, last_keyboard_msg_id, message_id.0).await? {
            return Ok(());
        }
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let timestamp =
            persist_entry_and_log(&db, &config, Some(&q.from), user_id, "simple", None).await?;

        dialogue.exit().await?;
        let text = format!(
            "✅ <b>Einfacher Orgasmus erfolgreich gespeichert!</b>\n\n\
            📅 <b>Datum &amp; Uhrzeit:</b> {}",
            html_escape::encode_text(&crate::utils::format_timestamp_display(&timestamp))
        );
        bot.edit_message_text(chat_id, message_id, text)
            .parse_mode(ParseMode::Html)
            .with_retry()
            .await?;
        return Ok(());
    }

    // 4. Choose Type: Detailed
    if data == TYPE_DETAILED {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let now = chrono::Utc::now().with_timezone(&config.timezone);
        let draft = DraftEntry {
            r#type: "detailed".to_string(),
            timestamp: Some(now.format("%Y-%m-%d %H:%M").to_string()),
            ..Default::default()
        };

        let text = format!(
            "📅 Bitte gib Datum und Uhrzeit ein (Format: <code>TT.MM.JJJJ HH:MM</code>, \
            z.B. <code>{}</code>) oder wähle 'Jetzt':",
            now.format("%d.%m.%Y %H:%M")
        );

        bot.edit_message_text(chat_id, message_id, text)
            .parse_mode(ParseMode::Html)
            .reply_markup(get_datetime_keyboard())
            .with_retry()
            .await?;

        dialogue
            .update(State::DateTime {
                draft,
                last_keyboard_msg_id: Some(message_id.0),
            })
            .await?;
        return Ok(());
    }

    // 5. DateTime: Now
    if data == TIME_NOW {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let current_state = dialogue.get().await?.unwrap_or_default();
        let mut draft = match current_state {
            State::DateTime { draft, .. } => draft,
            _ => DraftEntry {
                r#type: "detailed".to_string(),
                ..Default::default()
            },
        };

        let now = chrono::Utc::now().with_timezone(&config.timezone);
        draft.timestamp = Some(now.format("%Y-%m-%d %H:%M").to_string());

        bot.edit_message_text(
            chat_id,
            message_id,
            "👥 Warst du alleine oder mit einer anderen Person?",
        )
        .reply_markup(get_company_keyboard())
        .with_retry()
        .await?;

        dialogue
            .update(State::Company {
                draft,
                last_keyboard_msg_id: Some(message_id.0),
            })
            .await?;
        return Ok(());
    }

    // 6. Company: Alone
    if data == COMPANY_ALONE {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let current_state = dialogue.get().await?.unwrap_or_default();
        let mut draft = match current_state {
            State::Company { draft, .. } => draft,
            _ => DraftEntry {
                r#type: "detailed".to_string(),
                ..Default::default()
            },
        };

        draft.company = Some("Alleine".to_string());
        draft.partners.clear();

        return edit_to_location_step(&bot, chat_id, message_id, &dialogue, &db, user_id, draft)
            .await;
    }

    // 7. Location: Manual free-text entry requested
    if data == LOCATION_MANUAL {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let current_state = dialogue.get().await?.unwrap_or_default();
        let draft = match current_state {
            State::Location { draft, .. } => draft,
            _ => DraftEntry {
                r#type: "detailed".to_string(),
                ..Default::default()
            },
        };

        bot.edit_message_text(chat_id, message_id, get_location_prompt_text(&[]))
            .reply_markup(get_location_keyboard(&[]))
            .with_retry()
            .await?;

        dialogue
            .update(State::Location {
                draft,
                suggestions: Vec::new(),
                last_keyboard_msg_id: Some(message_id.0),
            })
            .await?;
        return Ok(());
    }

    // 8. Location suggestion selected
    if data.starts_with(LOCATION_PREFIX) {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let current_state = dialogue.get().await?.unwrap_or_default();
        let (mut draft, suggestions) = match current_state {
            State::Location {
                draft, suggestions, ..
            } => (draft, suggestions),
            _ => (
                DraftEntry {
                    r#type: "detailed".to_string(),
                    ..Default::default()
                },
                db.get_top_locations(user_id, TOP_SUGGESTIONS_LIMIT).await?,
            ),
        };

        if let Some(location_name) = resolve_suggestion_index(data, LOCATION_PREFIX, &suggestions) {
            draft.location = Some(location_name);

            bot.edit_message_text(
                chat_id,
                message_id,
                "⭐ Wie war die Qualität auf einer Skala von 1 bis 10 (10 = das Beste)?",
            )
            .reply_markup(get_quality_keyboard())
            .with_retry()
            .await?;

            dialogue
                .update(State::Quality {
                    draft,
                    last_keyboard_msg_id: Some(message_id.0),
                })
                .await?;
        } else {
            log::warn!("Location suggestion callback out of bounds: {}", data);
        }
        return Ok(());
    }

    // 9. Company: Partner -> multi-select of persons
    if data == COMPANY_PARTNER {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let current_state = dialogue.get().await?.unwrap_or_default();
        let mut draft = match current_state {
            State::Company { draft, .. } => draft,
            _ => DraftEntry {
                r#type: "detailed".to_string(),
                ..Default::default()
            },
        };

        draft.company = Some("Mit anderer Person".to_string());
        draft.partners.clear();

        let (top_partners, prompt, keyboard) = prepare_partner_step(&db, user_id).await?;

        bot.edit_message_text(chat_id, message_id, prompt)
            .reply_markup(keyboard)
            .with_retry()
            .await?;

        dialogue
            .update(State::Partners {
                draft,
                partners: top_partners,
                selected: BTreeSet::new(),
                last_keyboard_msg_id: Some(message_id.0),
            })
            .await?;
        return Ok(());
    }

    // 10. Partners: toggle a person
    if data.starts_with(PARTNER_TOGGLE_PREFIX) {
        let current_state = dialogue.get().await?.unwrap_or_default();
        let State::Partners {
            draft,
            partners,
            mut selected,
            last_keyboard_msg_id,
        } = current_state
        else {
            return answer_inactive_selection(&bot, &q).await;
        };
        if reject_stale_selection(&bot, &q, data, last_keyboard_msg_id, message_id.0).await? {
            return Ok(());
        }

        bot.answer_callback_query(q.id.clone()).with_retry().await?;

        let Some(idx) = parse_partner_toggle_index(data, partners.len()) else {
            log::warn!("Partner toggle callback out of bounds: {}", data);
            return Ok(());
        };

        if !selected.remove(&idx) {
            selected.insert(idx);
        }

        bot.edit_message_reply_markup(chat_id, message_id)
            .reply_markup(get_partners_keyboard(&partners, &selected))
            .with_retry()
            .await?;

        dialogue
            .update(State::Partners {
                draft,
                partners,
                selected,
                last_keyboard_msg_id: Some(message_id.0),
            })
            .await?;
        return Ok(());
    }

    // 11. Partners: selection finished, continue with the location
    if data == PARTNERS_DONE {
        let current_state = dialogue.get().await?.unwrap_or_default();
        let State::Partners {
            mut draft,
            partners,
            selected,
            last_keyboard_msg_id,
        } = current_state
        else {
            return answer_inactive_selection(&bot, &q).await;
        };
        if reject_stale_selection(&bot, &q, data, last_keyboard_msg_id, message_id.0).await? {
            return Ok(());
        }

        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        draft.partners = selected_partners(&partners, &selected);

        return edit_to_location_step(&bot, chat_id, message_id, &dialogue, &db, user_id, draft)
            .await;
    }

    // 12. Quality Rating
    if let Some(quality_str) = data.strip_prefix(QUALITY_PREFIX) {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        if let Ok(quality_val) = quality_str.parse::<i64>() {
            let current_state = dialogue.get().await?.unwrap_or_default();
            let mut draft = match current_state {
                State::Quality { draft, .. } => draft,
                _ => DraftEntry {
                    r#type: "detailed".to_string(),
                    ..Default::default()
                },
            };

            draft.quality = Some(quality_val);

            // Keyword selection follows only if keywords are configured. It
            // offers the default keywords and this user's own custom keywords.
            let custom_keywords = prepare_keywords_step(&db, user_id, &config.keywords).await?;
            let next_state =
                state_after_quality(draft, &config.keywords, custom_keywords, Some(message_id.0));
            let (prompt, keyboard) = match &next_state {
                State::Keywords {
                    custom_keywords,
                    selected,
                    ..
                } => (
                    KEYWORDS_PROMPT_TEXT,
                    get_keywords_keyboard(
                        &keyword_options(&config.keywords, custom_keywords),
                        selected,
                    ),
                ),
                _ => (DESCRIPTION_PROMPT_TEXT, get_description_keyboard()),
            };

            bot.edit_message_text(chat_id, message_id, prompt)
                .reply_markup(keyboard)
                .with_retry()
                .await?;

            dialogue.update(next_state).await?;
        }
        return Ok(());
    }

    // 13. Keywords: toggle a keyword selection
    if data.starts_with(KEYWORD_TOGGLE_PREFIX) {
        let current_state = dialogue.get().await?.unwrap_or_default();
        let State::Keywords {
            draft,
            custom_keywords,
            mut selected,
            last_keyboard_msg_id,
        } = current_state
        else {
            return answer_inactive_selection(&bot, &q).await;
        };
        if reject_stale_selection(&bot, &q, data, last_keyboard_msg_id, message_id.0).await? {
            return Ok(());
        }

        bot.answer_callback_query(q.id.clone()).with_retry().await?;

        let options = keyword_options(&config.keywords, &custom_keywords);
        let Some(idx) = parse_keyword_toggle_index(data, options.len()) else {
            log::warn!("Keyword toggle callback out of bounds: {}", data);
            return Ok(());
        };

        if !selected.remove(&idx) {
            selected.insert(idx);
        }

        bot.edit_message_reply_markup(chat_id, message_id)
            .reply_markup(get_keywords_keyboard(&options, &selected))
            .with_retry()
            .await?;

        dialogue
            .update(State::Keywords {
                draft,
                custom_keywords,
                selected,
                last_keyboard_msg_id: Some(message_id.0),
            })
            .await?;
        return Ok(());
    }

    // 14. Keywords: selection finished, continue with the description
    if data == KEYWORDS_DONE {
        let current_state = dialogue.get().await?.unwrap_or_default();
        let State::Keywords {
            mut draft,
            custom_keywords,
            selected,
            last_keyboard_msg_id,
        } = current_state
        else {
            return answer_inactive_selection(&bot, &q).await;
        };
        if reject_stale_selection(&bot, &q, data, last_keyboard_msg_id, message_id.0).await? {
            return Ok(());
        }

        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let options = keyword_options(&config.keywords, &custom_keywords);
        draft.keywords = Some(selected_keywords(&options, &selected));

        return edit_to_description_step(&bot, chat_id, message_id, &dialogue, draft).await;
    }

    // =========================================================================
    // List & Deletion Handlers
    // =========================================================================
    if data == LIST_DELETE_MODE {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let current_state = dialogue.get().await?.unwrap_or_default();
        let entries = db.get_last_entries(user_id, 10).await?;

        // "🔙 Zurück zur Auswahl" keeps the selection of this message's prompt
        let selected = restored_delete_selection(&current_state, message_id.0, &entries);
        // Leaving a deletion prompt must not leave it executable
        if matches!(current_state, State::DeleteConfirm { .. }) {
            dialogue.exit().await?;
        }

        if entries.is_empty() {
            bot.edit_message_text(chat_id, message_id, format_entries_list_text(&[]))
                .parse_mode(ParseMode::Html)
                .with_retry()
                .await?;
            return Ok(());
        }

        let prompt = format!(
            "{}\n\n👇 <b>Wähle die Nummern der Einträge aus, die du löschen möchtest:</b>",
            format_entries_list_text(&entries)
        );

        bot.edit_message_text(chat_id, message_id, prompt)
            .parse_mode(ParseMode::Html)
            .reply_markup(get_liste_delete_select_keyboard(&entries, &selected))
            .with_retry()
            .await?;
        return Ok(());
    }

    if let Some(entry_id_str) = data.strip_prefix(LIST_TOGGLE_PREFIX) {
        if let Ok(entry_id) = entry_id_str.parse::<i64>() {
            bot.answer_callback_query(q.id.clone()).with_retry().await?;
            let entries = db.get_last_entries(user_id, 10).await?;

            // Extract currently selected from the keyboard markup
            let mut selected = BTreeSet::new();
            if let Some(markup) = reg_msg.reply_markup() {
                for row in &markup.inline_keyboard {
                    for btn in row {
                        if btn.text.starts_with("☑️") {
                            if let teloxide::types::InlineKeyboardButtonKind::CallbackData(
                                ref callback,
                            ) = btn.kind
                            {
                                if let Some(id_str) = callback.strip_prefix(LIST_TOGGLE_PREFIX) {
                                    if let Ok(id) = id_str.parse::<i64>() {
                                        selected.insert(id);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Toggle
            if selected.contains(&entry_id) {
                selected.remove(&entry_id);
            } else {
                selected.insert(entry_id);
            }

            // Keep only IDs that actually exist in entries
            let valid_ids: BTreeSet<i64> = entries.iter().map(|e| e.id).collect();
            selected = selected.intersection(&valid_ids).copied().collect();

            bot.edit_message_reply_markup(chat_id, message_id)
                .reply_markup(get_liste_delete_select_keyboard(&entries, &selected))
                .with_retry()
                .await?;
        }
        return Ok(());
    }

    if data == LIST_DELETE_CONFIRM {
        let entries = db.get_last_entries(user_id, 10).await?;
        let mut selected = BTreeSet::new();
        if let Some(markup) = reg_msg.reply_markup() {
            for row in &markup.inline_keyboard {
                for btn in row {
                    if btn.text.starts_with("☑️") {
                        if let teloxide::types::InlineKeyboardButtonKind::CallbackData(
                            ref callback,
                        ) = btn.kind
                        {
                            if let Some(id_str) = callback.strip_prefix(LIST_TOGGLE_PREFIX) {
                                if let Ok(id) = id_str.parse::<i64>() {
                                    selected.insert(id);
                                }
                            }
                        }
                    }
                }
            }
        }

        if selected.is_empty() {
            bot.answer_callback_query(q.id.clone())
                .text("Bitte wähle mindestens einen Eintrag aus.")
                .show_alert(true)
                .with_retry()
                .await?;
            return Ok(());
        }

        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let to_delete: Vec<&Entry> = entries
            .iter()
            .filter(|e| selected.contains(&e.id))
            .collect();

        if to_delete.is_empty() {
            bot.edit_message_text(chat_id, message_id, format_entries_list_text(&entries))
                .parse_mode(ParseMode::Html)
                .reply_markup(get_liste_main_keyboard())
                .with_retry()
                .await?;
            return Ok(());
        }

        let ids: Vec<i64> = to_delete.iter().map(|e| e.id).collect();
        let mut lines = vec![
            "⚠️ <b>Sicherheitsabfrage</b>\n".to_string(),
            format!(
                "Möchtest du folgende(n) <b>{}</b> Eintrag/Einträge wirklich unwiderruflich löschen?\n",
                to_delete.len()
            ),
        ];

        for e in to_delete {
            let ts_fmt = crate::utils::format_timestamp_display(&e.timestamp);
            let etype = if e.r#type == "detailed" {
                "Ausführlich"
            } else {
                "Einfach"
            };
            let mut extra = String::new();
            if let Some(partner) = &e.partner_name {
                let partner = truncate_text(partner, MAX_DELETE_PROMPT_PARTNER_LENGTH);
                extra = format!(" (mit {})", html_escape::encode_text(&partner));
            } else if let Some(company) = &e.company {
                extra = format!(" ({})", html_escape::encode_text(company));
            }
            lines.push(format!(
                "• 📅 <b>{}</b> – <i>{}</i>{}",
                html_escape::encode_text(&ts_fmt),
                etype,
                extra
            ));
        }

        // The prompt replaces the previous dialogue state (an entry step or an
        // older prompt): remove that state's keyboard in another message, which
        // would no longer act on it.
        let current_state = dialogue.get().await?.unwrap_or_default();
        if let Some(prev_msg_id) = current_state
            .last_keyboard_msg_id()
            .filter(|&id| id != message_id.0)
        {
            clear_previous_keyboard(&bot, chat_id, Some(prev_msg_id)).await;
        }

        bot.edit_message_text(chat_id, message_id, lines.join("\n"))
            .parse_mode(ParseMode::Html)
            .reply_markup(get_liste_delete_confirm_keyboard())
            .with_retry()
            .await?;

        dialogue
            .update(State::DeleteConfirm {
                ids,
                last_keyboard_msg_id: Some(message_id.0),
            })
            .await?;
        return Ok(());
    }

    if data == LIST_DELETE_EXECUTE {
        // Delete exactly the entries of this message's prompt as stored in the
        // dialogue state; the message text is never parsed.
        let current_state = dialogue.get().await?.unwrap_or_default();
        let Some(ids) = confirmed_delete_ids(&current_state, message_id.0) else {
            log::debug!(
                "Ignoring delete confirmation from inactive message {} (current: {:?})",
                message_id.0,
                current_state.last_keyboard_msg_id()
            );
            bot.answer_callback_query(q.id.clone())
                .text(DELETE_CONFIRM_INACTIVE_ALERT)
                .show_alert(true)
                .with_retry()
                .await?;
            return Ok(());
        };

        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        let deleted_count = db.delete_entries(ids, user_id).await?;
        dialogue.exit().await?;

        let remaining_entries = db.get_last_entries(user_id, 10).await?;
        if remaining_entries.is_empty() {
            bot.edit_message_text(chat_id, message_id, format_entries_list_text(&[]))
                .parse_mode(ParseMode::Html)
                .with_retry()
                .await?;
        } else {
            let new_text = format!(
                "✅ <b>{} Eintrag/Einträge erfolgreich gelöscht.</b>\n\n{}",
                deleted_count,
                format_entries_list_text(&remaining_entries)
            );
            bot.edit_message_text(chat_id, message_id, new_text)
                .parse_mode(ParseMode::Html)
                .reply_markup(get_liste_main_keyboard())
                .with_retry()
                .await?;
        }
        return Ok(());
    }

    if data == LIST_DELETE_CANCEL {
        bot.answer_callback_query(q.id.clone()).with_retry().await?;
        // A cancelled deletion prompt must not stay executable; an entry draft
        // in progress is left alone.
        if matches!(
            dialogue.get().await?.unwrap_or_default(),
            State::DeleteConfirm { .. }
        ) {
            dialogue.exit().await?;
        }
        let entries = db.get_last_entries(user_id, 10).await?;
        if entries.is_empty() {
            bot.edit_message_text(chat_id, message_id, format_entries_list_text(&[]))
                .parse_mode(ParseMode::Html)
                .with_retry()
                .await?;
        } else {
            bot.edit_message_text(chat_id, message_id, format_entries_list_text(&entries))
                .parse_mode(ParseMode::Html)
                .reply_markup(get_liste_main_keyboard())
                .with_retry()
                .await?;
        }
        return Ok(());
    }

    bot.answer_callback_query(q.id).with_retry().await?;
    Ok(())
}

// =============================================================================
// Private-chat guard
// =============================================================================

/// Notice for non-private chats: the bot only works in private chats, so that
/// entries, statistics and exports are never posted to a group.
pub const GROUP_CHAT_NOTICE: &str =
    "ℹ️ Dieser Bot funktioniert nicht in Gruppen. Bitte schreib mir in einem privaten Chat.";

/// Return true if updates from `chat` may reach the dialogue, the
/// authorization filter and the regular handlers (private chats only).
pub fn is_allowed_chat_type(chat: &Chat) -> bool {
    chat.is_private()
}

/// Return true if a callback query comes from a regular message in an allowed
/// (private) chat. Callbacks without a regular message never qualify.
pub fn is_callback_from_allowed_chat(q: &CallbackQuery) -> bool {
    q.regular_message()
        .is_some_and(|m| is_allowed_chat_type(&m.chat))
}

/// Return true if `text` is a bot command this bot should answer in a group:
/// it starts with "/" and is not addressed to another bot (`/start@OtherBot`).
pub fn is_command_for_this_bot(text: Option<&str>, bot_username: Option<&str>) -> bool {
    let Some(rest) = text.and_then(|t| t.strip_prefix('/')) else {
        return false;
    };
    let command = rest.split_whitespace().next().unwrap_or_default();
    match (command.split_once('@'), bot_username) {
        (Some((_, addressee)), Some(username)) => addressee.eq_ignore_ascii_case(username),
        _ => true,
    }
}

/// Return true if a `my_chat_member` update means the bot has just been added
/// to a group or supergroup: it was not present before and is now a member or
/// an administrator. Promotions within the group do not count.
pub fn is_bot_added_to_group(update: &ChatMemberUpdated) -> bool {
    let chat = &update.chat;
    let old = &update.old_chat_member.kind;
    let new = &update.new_chat_member.kind;
    (chat.is_group() || chat.is_supergroup())
        && !old.is_present()
        && (new.is_member() || new.is_administrator())
}

/// Handle a message from a non-private chat: answer a command for this bot
/// with `GROUP_CHAT_NOTICE`, ignore everything else silently.
pub async fn handle_non_private_message(bot: Bot, msg: Message, me: Me) -> HandlerResult {
    if is_command_for_this_bot(msg.text(), me.user.username.as_deref()) {
        bot.send_message(msg.chat.id, GROUP_CHAT_NOTICE)
            .reply_parameters(ReplyParameters::new(msg.id).allow_sending_without_reply())
            .await?;
    }
    Ok(())
}

/// Handle a callback query that is not from a regular message in a private
/// chat: answer it with `GROUP_CHAT_NOTICE` as an alert and do nothing else.
pub async fn handle_non_private_callback(bot: Bot, q: CallbackQuery) -> HandlerResult {
    bot.answer_callback_query(q.id)
        .text(GROUP_CHAT_NOTICE)
        .show_alert(true)
        .await?;
    Ok(())
}

/// Handle a change of the bot's own membership: send `GROUP_CHAT_NOTICE` once
/// when the bot is added to a group. Every other change is ignored.
pub async fn handle_my_chat_member(bot: Bot, update: ChatMemberUpdated) -> HandlerResult {
    if is_bot_added_to_group(&update) {
        bot.send_message(update.chat.id, GROUP_CHAT_NOTICE).await?;
    }
    Ok(())
}
