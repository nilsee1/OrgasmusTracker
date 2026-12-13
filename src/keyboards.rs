//! Inline keyboard generators and callback constants for the bot.

use crate::models::{Entry, MAX_SHOWN_KEYWORDS, MAX_SHOWN_PARTNERS};
use std::collections::BTreeSet;
use teloxide::types::{InlineKeyboardButton, InlineKeyboardMarkup};

pub const TYPE_SIMPLE: &str = "TYPE_SIMPLE";
pub const TYPE_DETAILED: &str = "TYPE_DETAILED";

pub const TIME_NOW: &str = "TIME_NOW";

pub const COMPANY_ALONE: &str = "COMPANY_ALONE";
pub const COMPANY_PARTNER: &str = "COMPANY_PARTNER";

pub const LOCATION_PREFIX: &str = "LOC_IDX_";
pub const LOCATION_MANUAL: &str = "LOC_MANUAL";

/// Followed by the person's index in the shown partner options, never the name.
pub const PARTNER_TOGGLE_PREFIX: &str = "PARTNER_TOGGLE_";
pub const PARTNERS_DONE: &str = "PARTNER_DONE";

pub const QUALITY_PREFIX: &str = "QUALITY_";

/// Followed by the keyword's index in the shown keyword options (default
/// keywords, then the user's custom keywords), never the keyword text.
pub const KEYWORD_TOGGLE_PREFIX: &str = "KW_TOGGLE_";
pub const KEYWORDS_DONE: &str = "KW_DONE";

/// Keywords and partner names with at most this many characters count as
/// short in the multi-select keyboards and are placed two per row; longer ones
/// get a full-width row.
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

/// Build a multi-select keyboard: up to `max_shown` toggle buttons (☑️/⬜) for
/// `options` in the given order, a "Weiter" button (`done_callback`, with the
/// number of selected options) and the finish/cancel row. Toggle buttons send
/// `toggle_prefix` followed by the option's index.
///
/// Layout: an option longer than `KEYWORD_SHORT_LABEL_LENGTH` characters gets
/// its own full-width row, two consecutive short options share a row, and a
/// short option followed by a long one sits alone in its row.
fn build_multi_select_keyboard(
    options: &[String],
    selected: &BTreeSet<usize>,
    max_shown: usize,
    toggle_prefix: &str,
    done_callback: &str,
) -> InlineKeyboardMarkup {
    let capped = &options[..options.len().min(max_shown)];

    let mut rows: Vec<Vec<InlineKeyboardButton>> = Vec::new();
    // A short option waiting for a second short option to share its row
    let mut pending_short: Option<InlineKeyboardButton> = None;

    for (idx, option) in capped.iter().enumerate() {
        let icon = if selected.contains(&idx) {
            "☑️"
        } else {
            "⬜"
        };
        let button = InlineKeyboardButton::callback(
            format!("{} {}", icon, option),
            format!("{}{}", toggle_prefix, idx),
        );

        if option.chars().count() > KEYWORD_SHORT_LABEL_LENGTH {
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
        done_callback,
    )]);

    rows.push(vec![
        InlineKeyboardButton::callback("✅ Fertigstellen", ACTION_FINISH),
        InlineKeyboardButton::callback("❌ Abbruch", ACTION_CANCEL),
    ]);

    InlineKeyboardMarkup::new(rows)
}

/// Build the multi-select keyword keyboard: up to `MAX_SHOWN_KEYWORDS` toggle
/// buttons (☑️/⬜) for `keywords` in the given order (the default keywords,
/// then the user's custom keywords), a "Weiter" button and the finish/cancel
/// row. See `build_multi_select_keyboard` for the layout.
pub fn get_keywords_keyboard(
    keywords: &[String],
    selected: &BTreeSet<usize>,
) -> InlineKeyboardMarkup {
    build_multi_select_keyboard(
        keywords,
        selected,
        MAX_SHOWN_KEYWORDS,
        KEYWORD_TOGGLE_PREFIX,
        KEYWORDS_DONE,
    )
}

/// Build the multi-select partner keyboard: up to `MAX_SHOWN_PARTNERS` toggle
/// buttons (☑️/⬜) for `partners` in the given order (the user's most frequent
/// partners, then the names typed in during the step), a "Weiter" button and
/// the finish/cancel row. Same layout as the keyword keyboard.
pub fn get_partners_keyboard(
    partners: &[String],
    selected: &BTreeSet<usize>,
) -> InlineKeyboardMarkup {
    build_multi_select_keyboard(
        partners,
        selected,
        MAX_SHOWN_PARTNERS,
        PARTNER_TOGGLE_PREFIX,
        PARTNERS_DONE,
    )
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
