//! The entry list (`/liste`): turning pages and deleting entries.
//!
//! - The list shows `ENTRIES_PAGE_SIZE` entries per page, newest first, with
//!   continuous numbers (page 2 starts at 11).
//! - Deleting works on one page at a time: select entries of the shown page,
//!   confirm the safety prompt, done. The selection is kept in the buttons of
//!   the message, so it never contains entries of another page.
//!
//! What protects the data:
//! - Buttons carry entry IDs, never the shown numbers, and every query is
//!   limited to the entries of the user who pressed the button.
//! - If the page no longer shows the same entries as the message (e.g. a new
//!   entry moved all of them), the message is refreshed with an alert before
//!   anything can be confirmed.
//! - Only the active safety prompt can delete, and only the exact entry IDs
//!   listed in it (`State::DeleteConfirm`).

use std::collections::BTreeSet;
use std::sync::Arc;

use teloxide::prelude::*;
use teloxide::types::{
    CallbackQuery, InlineKeyboardButton, InlineKeyboardButtonKind, InlineKeyboardMarkup, MessageId,
};

use crate::access::Access;
use crate::database::Database;
use crate::handlers::{
    clear_previous_keyboard, edit_view, is_current_keyboard, HandlerResult, MyDialogue, State,
};
use crate::models::{EntriesPage, Entry};
use crate::telegram::RetryExt;
use crate::utils::{format_entries_list_text, format_timestamp_display, truncate_text};

// =============================================================================
// Callback data
// =============================================================================

/// Prefix of every list callback.
pub const LIST_PREFIX: &str = "LIST_";

/// A button of the list, parsed from its callback data. Pages count from 0. A
/// page that does not exist (anymore) stands for the last page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListAction {
    /// Show a page. Only reads data, so paused users may use it.
    Show(usize),
    /// Select entries of a page for deletion.
    Select(usize),
    /// Select or deselect an entry of a page.
    Toggle { page: usize, entry_id: i64 },
    /// Show the safety prompt for the selected entries of a page.
    Confirm(usize),
    /// Delete the entries of the active safety prompt, then show a page.
    Execute(usize),
}

impl ListAction {
    pub fn to_data(self) -> String {
        match self {
            ListAction::Show(page) => format!("LIST_PAGE_{}", page),
            ListAction::Select(page) => format!("LIST_DEL_MODE_{}", page),
            ListAction::Toggle { page, entry_id } => format!("LIST_TOGGLE_{}_{}", page, entry_id),
            ListAction::Confirm(page) => format!("LIST_DEL_CONFIRM_{}", page),
            ListAction::Execute(page) => format!("LIST_DEL_EXEC_{}", page),
        }
    }

    pub fn parse(data: &str) -> Option<Self> {
        // Lists sent before there were pages are still in the chats. Their
        // buttons have no page and belong to the first one.
        match data {
            "LIST_DEL_MODE" => return Some(ListAction::Select(0)),
            "LIST_DEL_CONFIRM" => return Some(ListAction::Confirm(0)),
            "LIST_DEL_EXEC" => return Some(ListAction::Execute(0)),
            "LIST_DEL_CANCEL" => return Some(ListAction::Show(0)),
            _ => {}
        }
        if let Some(rest) = data.strip_prefix("LIST_TOGGLE_") {
            let (page, entry_id) = rest.split_once('_').unwrap_or(("0", rest));
            return Some(ListAction::Toggle {
                page: page.parse().ok()?,
                entry_id: entry_id.parse().ok()?,
            });
        }

        let (kind, page) = data.rsplit_once('_')?;
        let page = page.parse().ok()?;
        match kind {
            "LIST_PAGE" => Some(ListAction::Show(page)),
            "LIST_DEL_MODE" => Some(ListAction::Select(page)),
            "LIST_DEL_CONFIRM" => Some(ListAction::Confirm(page)),
            "LIST_DEL_EXEC" => Some(ListAction::Execute(page)),
            _ => None,
        }
    }

    fn button(self, label: impl Into<String>) -> InlineKeyboardButton {
        InlineKeyboardButton::callback(label, self.to_data())
    }
}

/// Return true if a callback query only turns the pages of the list.
pub fn is_show_page_callback(q: &CallbackQuery) -> bool {
    matches!(
        q.data.as_deref().and_then(ListAction::parse),
        Some(ListAction::Show(_))
    )
}

// =============================================================================
// Texts and keyboards
// =============================================================================

/// Alert shown when "✅ Ja, endgültig löschen" is pressed but that message's
/// deletion prompt is not the active one (anymore).
pub const DELETE_CONFIRM_INACTIVE_ALERT: &str =
    "⚠️ Diese Löschanfrage ist nicht mehr aktiv. Bitte öffne /liste erneut.";

/// Alert shown when the entries of a page changed while the user was selecting.
pub const LIST_CHANGED_ALERT: &str = "⚠️ Die Liste hat sich inzwischen geändert und wurde \
    aktualisiert. Bitte prüfe deine Auswahl.";

pub const NOTHING_SELECTED_ALERT: &str = "Bitte wähle mindestens einen Eintrag aus.";

/// Maximum length (in characters) of an entry's partner names in the deletion
/// prompt, so that a prompt with a full page fits into one Telegram message.
const MAX_DELETE_PROMPT_PARTNER_LENGTH: usize = 200;

/// Mark of a selected entry; also used to read the selection back.
const SELECTED_ICON: &str = "☑️";

/// Number buttons per row in the selection.
const NUMBERS_PER_ROW: usize = 5;

/// Text and keyboard of a list page, with an optional `notice` on top. The
/// delete button is only offered with `can_delete`. Without any button the
/// keyboard is `None`.
pub fn render_list(
    page: &EntriesPage,
    can_delete: bool,
    notice: Option<&str>,
) -> (String, Option<InlineKeyboardMarkup>) {
    let mut text = format_entries_list_text(page);
    if let Some(notice) = notice {
        text = format!("{}\n\n{}", notice, text);
    }

    let mut rows = Vec::new();
    let mut navigation = Vec::new();
    if page.page > 0 {
        navigation.push(ListAction::Show(page.page - 1).button("◀️ Zurück"));
    }
    if page.page + 1 < page.page_count() {
        navigation.push(ListAction::Show(page.page + 1).button("Weiter ▶️"));
    }
    if !navigation.is_empty() {
        rows.push(navigation);
    }
    if can_delete && !page.entries.is_empty() {
        rows.push(vec![
            ListAction::Select(page.page).button("🗑️ Einträge löschen")
        ]);
    }

    let keyboard = (!rows.is_empty()).then(|| InlineKeyboardMarkup::new(rows));
    (text, keyboard)
}

/// Text and keyboard to select entries of a page for deletion. There are no
/// page buttons here, because the selection only applies to this page.
pub fn render_selection(
    page: &EntriesPage,
    selected: &BTreeSet<i64>,
) -> (String, InlineKeyboardMarkup) {
    let mut text = format!(
        "{}\n\n👇 <b>Wähle die Nummern der Einträge aus, die du löschen möchtest:</b>",
        format_entries_list_text(page)
    );
    if page.page_count() > 1 {
        text.push_str(
            "\n<i>Das gilt nur für diese Seite. Für andere Seiten erst abbrechen und blättern.</i>",
        );
    }

    let buttons: Vec<InlineKeyboardButton> = page
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let icon = if selected.contains(&entry.id) {
                SELECTED_ICON
            } else {
                "⬜"
            };
            ListAction::Toggle {
                page: page.page,
                entry_id: entry.id,
            }
            .button(format!("{} {}", icon, page.number(index)))
        })
        .collect();
    let mut rows: Vec<Vec<InlineKeyboardButton>> = buttons
        .chunks(NUMBERS_PER_ROW)
        .map(|chunk| chunk.to_vec())
        .collect();

    let selected_count = page
        .entries
        .iter()
        .filter(|entry| selected.contains(&entry.id))
        .count();
    if selected_count > 0 {
        rows.push(vec![ListAction::Confirm(page.page)
            .button(format!("🗑️ Auswahl löschen ({})", selected_count))]);
    }
    rows.push(vec![ListAction::Show(page.page).button("❌ Abbrechen")]);

    (text, InlineKeyboardMarkup::new(rows))
}

/// Safety prompt for the `selected` entries of a page: the IDs to delete, the
/// text that lists exactly these entries, and the keyboard.
pub fn render_delete_prompt(
    page: &EntriesPage,
    selected: &BTreeSet<i64>,
) -> (Vec<i64>, String, InlineKeyboardMarkup) {
    let mut ids = Vec::new();
    let mut entry_lines = Vec::new();
    for (index, entry) in page.entries.iter().enumerate() {
        if selected.contains(&entry.id) {
            ids.push(entry.id);
            entry_lines.push(format_delete_prompt_entry(page.number(index), entry));
        }
    }

    let text = format!(
        "⚠️ <b>Sicherheitsabfrage</b>\n\n\
        Möchtest du folgende(n) <b>{}</b> Eintrag/Einträge wirklich unwiderruflich löschen?\n\n{}",
        ids.len(),
        entry_lines.join("\n")
    );
    let keyboard = InlineKeyboardMarkup::new(vec![
        vec![ListAction::Execute(page.page).button("✅ Ja, endgültig löschen")],
        vec![
            ListAction::Select(page.page).button("🔙 Zurück zur Auswahl"),
            ListAction::Show(page.page).button("❌ Abbrechen"),
        ],
    ]);
    (ids, text, keyboard)
}

fn format_delete_prompt_entry(number: usize, entry: &Entry) -> String {
    let entry_type = if entry.r#type == "detailed" {
        "Ausführlich"
    } else {
        "Einfach"
    };
    let company = if let Some(partner) = &entry.partner_name {
        let partner = truncate_text(partner, MAX_DELETE_PROMPT_PARTNER_LENGTH);
        format!(" (mit {})", html_escape::encode_text(&partner))
    } else if let Some(company) = &entry.company {
        format!(" ({})", html_escape::encode_text(company))
    } else {
        String::new()
    };
    format!(
        "<b>{}.</b> 📅 <b>{}</b> – <i>{}</i>{}",
        number,
        html_escape::encode_text(&format_timestamp_display(&entry.timestamp)),
        entry_type,
        company
    )
}

// =============================================================================
// Selection and safety prompt
// =============================================================================

/// The entry IDs shown as number buttons in a selection keyboard, in order,
/// and the selected ones among them.
pub fn shown_selection(markup: Option<&InlineKeyboardMarkup>) -> (Vec<i64>, BTreeSet<i64>) {
    let mut shown = Vec::new();
    let mut selected = BTreeSet::new();
    for button in markup
        .iter()
        .flat_map(|m| m.inline_keyboard.iter().flatten())
    {
        let InlineKeyboardButtonKind::CallbackData(data) = &button.kind else {
            continue;
        };
        if let Some(ListAction::Toggle { entry_id, .. }) = ListAction::parse(data) {
            shown.push(entry_id);
            if button.text.starts_with(SELECTED_ICON) {
                selected.insert(entry_id);
            }
        }
    }
    (shown, selected)
}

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

// =============================================================================
// Handlers
// =============================================================================

/// Send the first page of the list as a new message.
pub async fn send_list(
    bot: &Bot,
    chat_id: ChatId,
    db: &Database,
    user_id: i64,
    access: Access,
) -> HandlerResult {
    let page = db.get_entries_page(user_id, 0).await?;
    let (text, keyboard) = render_list(&page, access.can_write(), None);
    let mut request = bot
        .send_message(chat_id, text)
        .parse_mode(teloxide::types::ParseMode::Html);
    if let Some(keyboard) = keyboard {
        request = request.reply_markup(keyboard);
    }
    request.with_retry().await?;
    Ok(())
}

/// Handle every list button (`LIST_…`).
///
/// Paused users only reach this handler with `ListAction::Show` (see
/// `crate::bot`).
pub async fn handle_list_callback(
    bot: Bot,
    q: CallbackQuery,
    dialogue: MyDialogue,
    access: Access,
    db: Arc<Database>,
) -> HandlerResult {
    let Some((msg, action)) = q
        .regular_message()
        .zip(q.data.as_deref().and_then(ListAction::parse))
    else {
        bot.answer_callback_query(q.id).with_retry().await?;
        return Ok(());
    };
    let (chat_id, message_id) = (msg.chat.id, msg.id);
    let user_id = q.from.id.0 as i64;
    let state = dialogue.get().await?.unwrap_or_default();

    // "🗑️ Auswahl löschen" pressed twice: the prompt is shown already
    if matches!(action, ListAction::Confirm(_))
        && confirmed_delete_ids(&state, message_id.0).is_some()
    {
        bot.answer_callback_query(q.id).with_retry().await?;
        return Ok(());
    }

    // Any other list button leaves a pending deletion prompt, so that it can
    // never be executed later by accident. An entry draft is left alone.
    if !matches!(action, ListAction::Execute(_)) && matches!(state, State::DeleteConfirm { .. }) {
        dialogue.exit().await?;
    }

    match action {
        ListAction::Show(page) => {
            bot.answer_callback_query(q.id).with_retry().await?;
            let page = db.get_entries_page(user_id, page).await?;
            let (text, keyboard) = render_list(&page, access.can_write(), None);
            edit_view(&bot, chat_id, message_id, text, keyboard).await
        }
        ListAction::Select(page) => {
            bot.answer_callback_query(q.id).with_retry().await?;
            let page = db.get_entries_page(user_id, page).await?;
            // "🔙 Zurück zur Auswahl" keeps the selection of this message's prompt
            let selected = restored_delete_selection(&state, message_id.0, &page.entries);
            show_selection(&bot, chat_id, message_id, &page, &selected).await
        }
        ListAction::Toggle { page, entry_id } => {
            let page = db.get_entries_page(user_id, page).await?;
            let (shown, mut selected) = shown_selection(msg.reply_markup());
            if !selected.remove(&entry_id) {
                selected.insert(entry_id);
            }
            if page.entry_ids() == shown {
                bot.answer_callback_query(q.id).with_retry().await?;
            } else {
                answer_with_alert(&bot, &q, LIST_CHANGED_ALERT).await?;
            }
            show_selection(&bot, chat_id, message_id, &page, &selected).await
        }
        ListAction::Confirm(page) => {
            let page = db.get_entries_page(user_id, page).await?;
            let (shown, selected) = shown_selection(msg.reply_markup());
            if page.entry_ids() != shown {
                answer_with_alert(&bot, &q, LIST_CHANGED_ALERT).await?;
                return show_selection(&bot, chat_id, message_id, &page, &selected).await;
            }
            if selected.is_empty() {
                return answer_with_alert(&bot, &q, NOTHING_SELECTED_ALERT).await;
            }
            bot.answer_callback_query(q.id).with_retry().await?;

            // The prompt replaces the previous dialogue state (an entry step or
            // an older prompt): remove that state's keyboard in another
            // message, which would no longer act on it.
            let previous = state
                .last_keyboard_msg_id()
                .filter(|&id| id != message_id.0);
            clear_previous_keyboard(&bot, chat_id, previous).await;

            let (ids, text, keyboard) = render_delete_prompt(&page, &selected);
            edit_view(&bot, chat_id, message_id, text, Some(keyboard)).await?;
            dialogue
                .update(State::DeleteConfirm {
                    ids,
                    last_keyboard_msg_id: Some(message_id.0),
                })
                .await?;
            Ok(())
        }
        ListAction::Execute(page) => {
            // Delete exactly the entries of this message's prompt as stored in
            // the dialogue state; neither text nor buttons are parsed.
            let Some(ids) = confirmed_delete_ids(&state, message_id.0) else {
                log::debug!(
                    "Ignoring delete confirmation from inactive message {} (current: {:?})",
                    message_id.0,
                    state.last_keyboard_msg_id()
                );
                return answer_with_alert(&bot, &q, DELETE_CONFIRM_INACTIVE_ALERT).await;
            };
            bot.answer_callback_query(q.id).with_retry().await?;
            let deleted = db.delete_entries(ids, user_id).await?;
            dialogue.exit().await?;

            // Stay on this page, or on the last one if the page is gone
            let page = db.get_entries_page(user_id, page).await?;
            let notice = format!(
                "✅ <b>{} Eintrag/Einträge erfolgreich gelöscht.</b>",
                deleted
            );
            let (text, keyboard) = render_list(&page, access.can_write(), Some(&notice));
            edit_view(&bot, chat_id, message_id, text, keyboard).await
        }
    }
}

/// Show the selection of a page, or the empty list if no entry is left.
async fn show_selection(
    bot: &Bot,
    chat_id: ChatId,
    message_id: MessageId,
    page: &EntriesPage,
    selected: &BTreeSet<i64>,
) -> HandlerResult {
    let (text, keyboard) = if page.entries.is_empty() {
        render_list(page, false, None)
    } else {
        let (text, keyboard) = render_selection(page, selected);
        (text, Some(keyboard))
    };
    edit_view(bot, chat_id, message_id, text, keyboard).await
}

async fn answer_with_alert(bot: &Bot, q: &CallbackQuery, text: &str) -> HandlerResult {
    bot.answer_callback_query(q.id.clone())
        .text(text)
        .show_alert(true)
        .with_retry()
        .await?;
    Ok(())
}
