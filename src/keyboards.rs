//! Inline keyboard generators and callback constants for the bot.

use crate::models::{Entry, MAX_SHOWN_KEYWORDS};
use std::collections::BTreeSet;
use teloxide::types::{InlineKeyboardButton, InlineKeyboardMarkup};

pub const TYPE_SIMPLE: &str = "TYPE_SIMPLE";
pub const TYPE_DETAILED: &str = "TYPE_DETAILED";

pub const TIME_NOW: &str = "TIME_NOW";

pub const COMPANY_ALONE: &str = "COMPANY_ALONE";
pub const COMPANY_PARTNER: &str = "COMPANY_PARTNER";

pub const LOCATION_PREFIX: &str = "LOC_IDX_";
pub const LOCATION_MANUAL: &str = "LOC_MANUAL";

pub const PARTNER_PREFIX: &str = "PARTNER_IDX_";
pub const PARTNER_MANUAL: &str = "PARTNER_MANUAL";

pub const QUALITY_PREFIX: &str = "QUALITY_";

/// Followed by the keyword's index in the shown keyword options (default
/// keywords, then the user's custom keywords), never the keyword text.
pub const KEYWORD_TOGGLE_PREFIX: &str = "KW_TOGGLE_";
pub const KEYWORDS_DONE: &str = "KW_DONE";

/// Keywords with at most this many characters count as short in the keyword
/// keyboard and are placed two per row; longer ones get a full-width row.
pub const KEYWORD_SHORT_LABEL_LENGTH: usize = 12;

pub const ACTION_FINISH: &str = "ACTION_FINISH";
pub const ACTION_CANCEL: &str = "ACTION_CANCEL";

pub const LIST_DELETE_MODE: &str = "LIST_DEL_MODE";
pub const LIST_TOGGLE_PREFIX: &str = "LIST_TOGGLE_";
pub const LIST_DELETE_CONFIRM: &str = "LIST_DEL_CONFIRM";
pub const LIST_DELETE_EXECUTE: &str = "LIST_DEL_EXEC";
pub const LIST_DELETE_CANCEL: &str = "LIST_DEL_CANCEL";

pub fn get_choose_type_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![
        vec![InlineKeyboardButton::callback(
            "⚡ Einfach (Jetzt)",
            TYPE_SIMPLE,
        )],
        vec![InlineKeyboardButton::callback(
            "📝 Ausführlich",
            TYPE_DETAILED,
        )],
        vec![InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL)],
    ])
}

pub fn get_datetime_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![
        vec![InlineKeyboardButton::callback(
            "🕒 Jetzt (Aktuelle Zeit)",
            TIME_NOW,
        )],
        vec![
            InlineKeyboardButton::callback("✅ Fertigstellen", ACTION_FINISH),
            InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL),
        ],
    ])
}

pub fn get_company_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![
        vec![
            InlineKeyboardButton::callback("👤 Alleine", COMPANY_ALONE),
            InlineKeyboardButton::callback("👥 Mit anderer Person", COMPANY_PARTNER),
        ],
        vec![
            InlineKeyboardButton::callback("✅ Fertigstellen", ACTION_FINISH),
            InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL),
        ],
    ])
}

fn build_suggestion_keyboard(
    items: &[String],
    prefix: &str,
    manual_label: &str,
    manual_callback: &str,
) -> InlineKeyboardMarkup {
    let mut rows = Vec::new();
    let capped = &items[..items.len().min(4)];

    if !capped.is_empty() {
        for (chunk_idx, chunk) in capped.chunks(2).enumerate() {
            let row = chunk
                .iter()
                .enumerate()
                .map(|(in_chunk_idx, name)| {
                    let global_idx = chunk_idx * 2 + in_chunk_idx;
                    InlineKeyboardButton::callback(name, format!("{}{}", prefix, global_idx))
                })
                .collect();
            rows.push(row);
        }

        rows.push(vec![InlineKeyboardButton::callback(
            manual_label,
            manual_callback,
        )]);
    }

    rows.push(vec![
        InlineKeyboardButton::callback("✅ Fertigstellen", ACTION_FINISH),
        InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL),
    ]);

    InlineKeyboardMarkup::new(rows)
}

/// Build the partner selection keyboard with up to 4 top partner suggestions and manual entry.
pub fn get_partner_name_keyboard(partners: &[String]) -> InlineKeyboardMarkup {
    build_suggestion_keyboard(
        partners,
        PARTNER_PREFIX,
        "✏️ Neue Person eingeben",
        PARTNER_MANUAL,
    )
}

/// Build the location selection keyboard with up to 4 top location suggestions and manual entry.
pub fn get_location_keyboard(locations: &[String]) -> InlineKeyboardMarkup {
    build_suggestion_keyboard(
        locations,
        LOCATION_PREFIX,
        "✏️ Neuen Ort eingeben",
        LOCATION_MANUAL,
    )
}

pub fn get_quality_keyboard() -> InlineKeyboardMarkup {
    let row1 = (1..=5)
        .map(|i| {
            InlineKeyboardButton::callback(format!("⭐ {}", i), format!("{}{}", QUALITY_PREFIX, i))
        })
        .collect::<Vec<_>>();

    let row2 = (6..=10)
        .map(|i| {
            InlineKeyboardButton::callback(format!("⭐ {}", i), format!("{}{}", QUALITY_PREFIX, i))
        })
        .collect::<Vec<_>>();

    let row3 = vec![
        InlineKeyboardButton::callback("✅ Fertigstellen", ACTION_FINISH),
        InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL),
    ];

    InlineKeyboardMarkup::new(vec![row1, row2, row3])
}

/// Build the multi-select keyword keyboard: up to `MAX_SHOWN_KEYWORDS` toggle
/// buttons (☑️/⬜) for `keywords` in the given order (the default keywords,
/// then the user's custom keywords), a "Weiter" button and the finish/cancel row.
///
/// Layout: a keyword longer than `KEYWORD_SHORT_LABEL_LENGTH` characters gets
/// its own full-width row, two consecutive short keywords share a row, and a
/// short keyword followed by a long one sits alone in its row.
pub fn get_keywords_keyboard(
    keywords: &[String],
    selected: &BTreeSet<usize>,
) -> InlineKeyboardMarkup {
    let capped = &keywords[..keywords.len().min(MAX_SHOWN_KEYWORDS)];

    let mut rows: Vec<Vec<InlineKeyboardButton>> = Vec::new();
    // A short keyword waiting for a second short keyword to share its row
    let mut pending_short: Option<InlineKeyboardButton> = None;

    for (idx, keyword) in capped.iter().enumerate() {
        let icon = if selected.contains(&idx) {
            "☑️"
        } else {
            "⬜"
        };
        let button = InlineKeyboardButton::callback(
            format!("{} {}", icon, keyword),
            format!("{}{}", KEYWORD_TOGGLE_PREFIX, idx),
        );

        if keyword.chars().count() > KEYWORD_SHORT_LABEL_LENGTH {
            rows.extend(pending_short.take().map(|short| vec![short]));
            rows.push(vec![button]);
        } else if let Some(short) = pending_short.take() {
            rows.push(vec![short, button]);
        } else {
            pending_short = Some(button);
        }
    }
    rows.extend(pending_short.map(|short| vec![short]));

    let selected_count = selected.iter().filter(|&&idx| idx < capped.len()).count();
    let next_label = if selected_count > 0 {
        format!("➡️ Weiter ({})", selected_count)
    } else {
        "➡️ Weiter".to_string()
    };
    rows.push(vec![InlineKeyboardButton::callback(
        next_label,
        KEYWORDS_DONE,
    )]);

    rows.push(vec![
        InlineKeyboardButton::callback("✅ Fertigstellen", ACTION_FINISH),
        InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL),
    ]);

    InlineKeyboardMarkup::new(rows)
}

pub fn get_description_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![vec![
        InlineKeyboardButton::callback("✅ Fertigstellen", ACTION_FINISH),
        InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL),
    ]])
}

pub fn get_liste_main_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![vec![InlineKeyboardButton::callback(
        "🗑️ Einträge löschen",
        LIST_DELETE_MODE,
    )]])
}

pub fn get_liste_delete_select_keyboard(
    entries: &[Entry],
    selected_ids: &BTreeSet<i64>,
) -> InlineKeyboardMarkup {
    let mut buttons = Vec::new();

    for (idx, entry) in entries.iter().enumerate() {
        let is_selected = selected_ids.contains(&entry.id);
        let icon = if is_selected { "☑️" } else { "⬜" };
        let text = format!("{} {}", icon, idx + 1);
        buttons.push(InlineKeyboardButton::callback(
            text,
            format!("{}{}", LIST_TOGGLE_PREFIX, entry.id),
        ));
    }

    let mut rows: Vec<Vec<InlineKeyboardButton>> =
        buttons.chunks(5).map(|chunk| chunk.to_vec()).collect();

    if !selected_ids.is_empty() {
        rows.push(vec![InlineKeyboardButton::callback(
            format!("🗑️ Auswahl löschen ({})", selected_ids.len()),
            LIST_DELETE_CONFIRM,
        )]);
    }

    rows.push(vec![InlineKeyboardButton::callback(
        "❌ Abbrechen",
        LIST_DELETE_CANCEL,
    )]);

    InlineKeyboardMarkup::new(rows)
}

pub fn get_liste_delete_confirm_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![
        vec![InlineKeyboardButton::callback(
            "✅ Ja, endgültig löschen",
            LIST_DELETE_EXECUTE,
        )],
        vec![
            InlineKeyboardButton::callback("🔙 Zurück zur Auswahl", LIST_DELETE_MODE),
            InlineKeyboardButton::callback("❌ Abbrechen", LIST_DELETE_CANCEL),
        ],
    ])
}
