use std::collections::BTreeSet;

use chrono::{Duration, TimeZone, Utc};
use orgasmus_tracker::access::Access;
use orgasmus_tracker::bot::menu_commands;
use orgasmus_tracker::database::Database;
use orgasmus_tracker::handlers::{
    add_typed_keywords, add_typed_partners, draft_for_finish, format_typed_keywords_reply,
    format_typed_partners_reply, format_user_log_fields, format_user_log_identifier,
    get_location_prompt_text, get_partners_prompt_text, help_text, is_allowed_chat_type,
    is_bot_added_to_group, is_callback_from_allowed_chat, is_command_for_this_bot,
    is_current_keyboard, keyword_options, parse_keyword_toggle_index, parse_partner_toggle_index,
    prepare_keywords_step, prepare_location_step, prepare_partner_step, resolve_suggestion_index,
    selected_keywords, selected_partners, state_after_quality, Command, State, TypedSelection,
    ENTRY_INACTIVE_ALERT, GROUP_CHAT_NOTICE, KEYWORDS_FOLLOW_UP_PROMPT, KEYWORDS_PROMPT_TEXT,
    KEYWORDS_TEXT_HINT, PARTNERS_FOLLOW_UP_PROMPT, PARTNERS_TEXT_HINT, PAUSED_NOTICE,
    SELECTION_INACTIVE_ALERT, SELECTION_STALE_MESSAGE_ALERT, SUPPORT_CONTACT,
    TOP_SUGGESTIONS_LIMIT,
};
use orgasmus_tracker::keyboards::{
    get_keywords_keyboard, get_partners_keyboard, ACTION_CANCEL, ACTION_FINISH, KEYWORDS_DONE,
    KEYWORD_TOGGLE_PREFIX, LOCATION_MANUAL, LOCATION_PREFIX, PARTNERS_DONE, PARTNER_TOGGLE_PREFIX,
};
use orgasmus_tracker::list::{
    confirmed_delete_ids, restored_delete_selection, DELETE_CONFIRM_INACTIVE_ALERT,
};
use orgasmus_tracker::models::{
    DraftEntry, Entry, NewEntry, MAX_CUSTOM_KEYWORDS, MAX_DEFAULT_KEYWORDS, MAX_DESCRIPTION_LENGTH,
    MAX_KEYWORD_LENGTH, MAX_LOCATION_LENGTH, MAX_MESSAGE_LENGTH, MAX_PARTNER_NAME_LENGTH,
    MAX_SHOWN_KEYWORDS, MAX_SHOWN_PARTNERS,
};
use orgasmus_tracker::utils::{
    format_detailed_summary, parse_german_datetime, visible_message_length,
};
use serde_json::{json, Value};
use teloxide::types::{
    CallbackQuery, Chat, ChatMemberUpdated, InlineKeyboardButtonKind, InlineKeyboardMarkup,
};
use teloxide::utils::command::BotCommands;
use tempfile::NamedTempFile;

#[test]
fn test_command_parsing() {
    assert_eq!(Command::parse("/start", "bot").unwrap(), Command::Start);
    assert_eq!(
        Command::parse("/orgasmus", "bot").unwrap(),
        Command::Orgasmus
    );
    assert_eq!(Command::parse("/liste", "bot").unwrap(), Command::Liste);
    assert_eq!(Command::parse("/letzte", "bot").unwrap(), Command::Letzte);
    assert_eq!(Command::parse("/list", "bot").unwrap(), Command::List);
    assert_eq!(
        Command::parse("/statistik", "bot").unwrap(),
        Command::Statistik
    );
    assert_eq!(Command::parse("/stats", "bot").unwrap(), Command::Stats);
    assert_eq!(Command::parse("/export", "bot").unwrap(), Command::Export);
    assert_eq!(Command::parse("/hilfe", "bot").unwrap(), Command::Hilfe);
    assert_eq!(Command::parse("/help", "bot").unwrap(), Command::Help);
    assert_eq!(
        Command::parse("/abbrechen", "bot").unwrap(),
        Command::Abbrechen
    );
    assert_eq!(Command::parse("/cancel", "bot").unwrap(), Command::Cancel);
}

#[test]
fn test_state_last_keyboard_msg_id() {
    let state_start = State::Start;
    assert_eq!(state_start.last_keyboard_msg_id(), None);

    let state_choose = State::ChooseType {
        last_keyboard_msg_id: Some(123),
    };
    assert_eq!(state_choose.last_keyboard_msg_id(), Some(123));

    let state_dt = State::DateTime {
        draft: DraftEntry::default(),
        last_keyboard_msg_id: Some(456),
    };
    assert_eq!(state_dt.last_keyboard_msg_id(), Some(456));

    let state_company = State::Company {
        draft: DraftEntry::default(),
        last_keyboard_msg_id: Some(789),
    };
    assert_eq!(state_company.last_keyboard_msg_id(), Some(789));

    let state_partner = State::Partners {
        draft: DraftEntry::default(),
        partners: vec!["Julia".to_string()],
        selected: BTreeSet::from([0]),
        last_keyboard_msg_id: Some(101),
    };
    assert_eq!(state_partner.last_keyboard_msg_id(), Some(101));

    let state_location = State::Location {
        draft: DraftEntry::default(),
        suggestions: vec!["Zuhause".to_string()],
        last_keyboard_msg_id: Some(151),
    };
    assert_eq!(state_location.last_keyboard_msg_id(), Some(151));

    let state_quality = State::Quality {
        draft: DraftEntry::default(),
        last_keyboard_msg_id: Some(202),
    };
    assert_eq!(state_quality.last_keyboard_msg_id(), Some(202));

    let state_keywords = State::Keywords {
        draft: DraftEntry::default(),
        custom_keywords: vec!["Dusche".to_string()],
        selected: BTreeSet::from([1]),
        last_keyboard_msg_id: Some(252),
    };
    assert_eq!(state_keywords.last_keyboard_msg_id(), Some(252));

    let state_desc = State::Description {
        draft: DraftEntry::default(),
        last_keyboard_msg_id: Some(303),
    };
    assert_eq!(state_desc.last_keyboard_msg_id(), Some(303));

    let state_delete = State::DeleteConfirm {
        ids: vec![7, 8],
        last_keyboard_msg_id: Some(404),
    };
    assert_eq!(state_delete.last_keyboard_msg_id(), Some(404));
}

#[test]
fn test_future_datetime_validation_logic() {
    let tz = chrono_tz::Europe::Berlin;
    let now = Utc::now().with_timezone(&tz);

    // Past date
    let past = now - Duration::hours(2);
    let past_str = past.format("%d.%m.%Y %H:%M").to_string();
    let parsed_past = parse_german_datetime(&past_str).unwrap();
    let local_past = tz.from_local_datetime(&parsed_past).unwrap();
    assert!(local_past <= now);

    // Future date
    let future = now + Duration::days(2);
    let future_str = future.format("%d.%m.%Y %H:%M").to_string();
    let parsed_future = parse_german_datetime(&future_str).unwrap();
    let local_future = tz.from_local_datetime(&parsed_future).unwrap();
    assert!(local_future > now);
}

#[test]
fn test_partner_name_length_validation() {
    let valid_name = "A".repeat(MAX_PARTNER_NAME_LENGTH);
    assert!(valid_name.chars().count() <= MAX_PARTNER_NAME_LENGTH);

    let too_long_name = "A".repeat(MAX_PARTNER_NAME_LENGTH + 1);
    assert!(too_long_name.chars().count() > MAX_PARTNER_NAME_LENGTH);
}

#[test]
fn test_location_length_validation() {
    let valid_loc = "L".repeat(MAX_LOCATION_LENGTH);
    assert!(valid_loc.chars().count() <= MAX_LOCATION_LENGTH);

    let too_long_loc = "L".repeat(MAX_LOCATION_LENGTH + 1);
    assert!(too_long_loc.chars().count() > MAX_LOCATION_LENGTH);
}

#[test]
fn test_description_length_validation() {
    let valid_desc = "D".repeat(MAX_DESCRIPTION_LENGTH);
    assert!(valid_desc.chars().count() <= MAX_DESCRIPTION_LENGTH);

    let too_long_desc = "D".repeat(MAX_DESCRIPTION_LENGTH + 1);
    assert!(too_long_desc.chars().count() > MAX_DESCRIPTION_LENGTH);
}

#[test]
fn test_resolve_suggestion_index() {
    let suggestions = vec![
        "Zuhause".to_string(),
        "Hotel".to_string(),
        "Strand".to_string(),
    ];

    assert_eq!(
        resolve_suggestion_index("LOC_IDX_0", LOCATION_PREFIX, &suggestions),
        Some("Zuhause".to_string())
    );
    assert_eq!(
        resolve_suggestion_index("LOC_IDX_2", LOCATION_PREFIX, &suggestions),
        Some("Strand".to_string())
    );
    assert_eq!(
        resolve_suggestion_index("LOC_IDX_3", LOCATION_PREFIX, &suggestions),
        None
    );
    assert_eq!(
        resolve_suggestion_index(LOCATION_MANUAL, LOCATION_PREFIX, &suggestions),
        None
    );
    assert_eq!(
        resolve_suggestion_index("PARTNER_TOGGLE_0", LOCATION_PREFIX, &suggestions),
        None
    );
}

async fn create_test_db() -> (Database, NamedTempFile) {
    let temp_file = NamedTempFile::new().unwrap();
    let db_path = temp_file.path().to_str().unwrap().to_string();
    let db = Database::connect(&db_path).await.unwrap();
    (db, temp_file)
}

#[tokio::test]
async fn test_prepare_partner_step_dynamic_and_isolated() {
    let (db, _tmp) = create_test_db().await;
    let user_a = 1001;
    let user_b = 2002;

    assert_eq!(TOP_SUGGESTIONS_LIMIT, 4);

    // 0 entries -> text prompt, only "Weiter" and finish/cancel
    let (suggestions_empty, prompt_empty, kb_empty) =
        prepare_partner_step(&db, user_a).await.unwrap();
    assert!(suggestions_empty.is_empty());
    assert_eq!(prompt_empty, get_partners_prompt_text(&[]));
    assert_eq!(kb_empty.inline_keyboard.len(), 2);
    assert_eq!(kb_empty.inline_keyboard[0][0].text, "➡️ Weiter");
    assert_eq!(
        kb_empty.inline_keyboard[0][0].kind,
        InlineKeyboardButtonKind::CallbackData(PARTNERS_DONE.to_string())
    );
    assert_eq!(
        kb_empty.inline_keyboard[1][0].kind,
        InlineKeyboardButtonKind::CallbackData(ACTION_FINISH.to_string())
    );
    assert_eq!(
        kb_empty.inline_keyboard[1][1].kind,
        InlineKeyboardButtonKind::CallbackData(ACTION_CANCEL.to_string())
    );

    // Populate 5 partners for User A and high-frequency partners for User B
    for _ in 0..4 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-01 10:00",
            company: Some("Mit anderer Person"),
            partners: &strings(&["Julia"]),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    for _ in 0..3 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-02 10:00",
            company: Some("Mit anderer Person"),
            partners: &strings(&["Alex"]),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    for _ in 0..2 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-03 10:00",
            company: Some("Mit anderer Person"),
            partners: &strings(&["Sam"]),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    db.add_entry(NewEntry {
        user_id: user_a,
        entry_type: "detailed",
        timestamp: "2026-10-04 10:00",
        company: Some("Mit anderer Person"),
        partners: &strings(&["Mika"]),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_a,
        entry_type: "detailed",
        timestamp: "2026-10-05 10:00",
        company: Some("Mit anderer Person"),
        partners: &strings(&["Lukas"]),
        ..Default::default()
    })
    .await
    .unwrap();

    for _ in 0..10 {
        db.add_entry(NewEntry {
            user_id: user_b,
            entry_type: "detailed",
            timestamp: "2026-10-06 10:00",
            company: Some("Mit anderer Person"),
            partners: &strings(&["SecretUserB"]),
            ..Default::default()
        })
        .await
        .unwrap();
    }

    // All 5 partners are offered (up to MAX_SHOWN_PARTNERS), none selected:
    // most used first, ties by most recent ("Lukas" is newer than "Mika")
    let (suggestions_a, prompt_a, kb_a) = prepare_partner_step(&db, user_a).await.unwrap();
    assert_eq!(suggestions_a, vec!["Julia", "Alex", "Sam", "Lukas", "Mika"]);
    assert_eq!(prompt_a, get_partners_prompt_text(&suggestions_a));
    assert_eq!(
        partner_button_labels(&kb_a),
        strings(&["⬜ Julia", "⬜ Alex", "⬜ Sam", "⬜ Lukas", "⬜ Mika"])
    );
    // 3 rows of short names (2, 2, 1) + "Weiter" + finish/cancel
    assert_eq!(kb_a.inline_keyboard.len(), 5);
    assert_eq!(
        kb_a.inline_keyboard[0][1].kind,
        InlineKeyboardButtonKind::CallbackData(format!("{}1", PARTNER_TOGGLE_PREFIX))
    );
    assert_eq!(kb_a.inline_keyboard[3][0].text, "➡️ Weiter");

    // Ensure User B's partner is isolated from User A and vice versa
    let (suggestions_b, _, _) = prepare_partner_step(&db, user_b).await.unwrap();
    assert_eq!(suggestions_b, vec!["SecretUserB"]);
}

#[tokio::test]
async fn test_prepare_location_step_dynamic_and_isolated() {
    let (db, _tmp) = create_test_db().await;
    let user_a = 3003;
    let user_b = 4004;

    // 0 entries -> direct text prompt, finish/cancel only
    let (suggestions_empty, prompt_empty, kb_empty) =
        prepare_location_step(&db, user_a).await.unwrap();
    assert!(suggestions_empty.is_empty());
    assert_eq!(prompt_empty, get_location_prompt_text(&[]));
    assert_eq!(kb_empty.inline_keyboard.len(), 1);

    // Populate 5 locations for User A and separate locations for User B
    for _ in 0..4 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-01 10:00",
            company: Some("Alleine"),
            location: Some("Zuhause"),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    for _ in 0..3 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-02 10:00",
            company: Some("Alleine"),
            location: Some("Hotel"),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    for _ in 0..2 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-03 10:00",
            company: Some("Alleine"),
            location: Some("Strand"),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    db.add_entry(NewEntry {
        user_id: user_a,
        entry_type: "detailed",
        timestamp: "2026-10-04 10:00",
        company: Some("Alleine"),
        location: Some("Auto"),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_a,
        entry_type: "detailed",
        timestamp: "2026-10-05 10:00",
        company: Some("Alleine"),
        location: Some("Wald"),
        ..Default::default()
    })
    .await
    .unwrap();

    for _ in 0..8 {
        db.add_entry(NewEntry {
            user_id: user_b,
            entry_type: "detailed",
            timestamp: "2026-10-06 10:00",
            company: Some("Alleine"),
            location: Some("SecretLocB"),
            ..Default::default()
        })
        .await
        .unwrap();
    }

    let (suggestions_a, prompt_a, kb_a) = prepare_location_step(&db, user_a).await.unwrap();
    assert_eq!(suggestions_a, vec!["Zuhause", "Hotel", "Strand", "Wald"]);
    assert_eq!(prompt_a, get_location_prompt_text(&suggestions_a));
    assert_eq!(kb_a.inline_keyboard.len(), 4);
    assert_eq!(kb_a.inline_keyboard[0][0].text, "Zuhause");
    assert_eq!(kb_a.inline_keyboard[0][1].text, "Hotel");
    assert_eq!(kb_a.inline_keyboard[1][0].text, "Strand");
    assert_eq!(kb_a.inline_keyboard[1][1].text, "Wald");
    assert_eq!(
        kb_a.inline_keyboard[2][0].kind,
        InlineKeyboardButtonKind::CallbackData(LOCATION_MANUAL.to_string())
    );

    let (suggestions_b, _, _) = prepare_location_step(&db, user_b).await.unwrap();
    assert_eq!(suggestions_b, vec!["SecretLocB"]);
}

#[tokio::test]
async fn test_dynamic_dialogue_state_transitions() {
    let (db, _tmp) = create_test_db().await;
    let user_id = 5005;

    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-10 10:00",
        company: Some("Mit anderer Person"),
        partners: &strings(&["Julia"]),
        location: Some("Zuhause"),
        quality: Some(9),
        ..Default::default()
    })
    .await
    .unwrap();

    // 1. User chooses partner -> enters State::Partners with dynamic suggestions
    let (partner_suggestions, _, _) = prepare_partner_step(&db, user_id).await.unwrap();
    let mut draft = DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-20 18:00".to_string()),
        company: Some("Mit anderer Person".to_string()),
        ..Default::default()
    };
    let mut selected = BTreeSet::new();

    // 2. Toggling person 0 selects "Julia"; "Weiter" advances to State::Location
    let idx = parse_partner_toggle_index("PARTNER_TOGGLE_0", partner_suggestions.len()).unwrap();
    selected.insert(idx);
    draft.partners = selected_partners(&partner_suggestions, &selected);
    assert_eq!(draft.partners, strings(&["Julia"]));

    let (location_suggestions, _, _) = prepare_location_step(&db, user_id).await.unwrap();
    let location_state = State::Location {
        draft: draft.clone(),
        suggestions: location_suggestions.clone(),
        last_keyboard_msg_id: Some(10),
    };

    // 3. Selecting location index 0 resolves "Zuhause" and advances to State::Quality
    let chosen_location = match &location_state {
        State::Location { suggestions, .. } => {
            resolve_suggestion_index("LOC_IDX_0", LOCATION_PREFIX, suggestions)
        }
        _ => None,
    };
    assert_eq!(chosen_location.as_deref(), Some("Zuhause"));
    draft.location = chosen_location;

    let quality_state = State::Quality {
        draft: draft.clone(),
        last_keyboard_msg_id: Some(10),
    };
    assert_eq!(quality_state.last_keyboard_msg_id(), Some(10));
    assert_eq!(draft.partners, strings(&["Julia"]));
    assert_eq!(draft.location.as_deref(), Some("Zuhause"));
}

#[test]
fn test_format_user_log_fields_and_identifier() {
    // Prefer @username + ID
    assert_eq!(
        format_user_log_fields(Some("nils_bot"), Some("Nils"), 12345678),
        "@nils_bot (ID: 12345678)"
    );
    // Strip leading @ if already present
    assert_eq!(
        format_user_log_fields(Some("@nils_bot"), Some("Nils"), 12345678),
        "@nils_bot (ID: 12345678)"
    );
    // Fallback to first_name + ID when username is absent or blank
    assert_eq!(
        format_user_log_fields(None, Some("Nils"), 12345678),
        "Nils (ID: 12345678)"
    );
    assert_eq!(
        format_user_log_fields(Some("   "), Some("Nils"), 12345678),
        "Nils (ID: 12345678)"
    );
    // Fallback to ID only when neither username nor first_name is set
    assert_eq!(format_user_log_fields(None, None, 12345678), "ID: 12345678");
    assert_eq!(format_user_log_identifier(None, 987654), "ID: 987654");

    // Verify teloxide::types::User parsing with and without username
    let user_with_username: teloxide::types::User = serde_json::from_str(
        r#"{"id": 12345678, "is_bot": false, "first_name": "Nils", "username": "nils_dev"}"#,
    )
    .unwrap();
    assert_eq!(
        format_user_log_identifier(Some(&user_with_username), 12345678),
        "@nils_dev (ID: 12345678)"
    );

    let user_without_username: teloxide::types::User =
        serde_json::from_str(r#"{"id": 87654321, "is_bot": false, "first_name": "Max"}"#).unwrap();
    assert_eq!(
        format_user_log_identifier(Some(&user_without_username), 87654321),
        "Max (ID: 87654321)"
    );
}

fn config_keywords() -> Vec<String> {
    ["Entspannt", "Intensiv", "Spontan", "Romantisch"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

#[test]
fn test_keywords_prompt_text() {
    assert_eq!(
        KEYWORDS_PROMPT_TEXT,
        "🏷️ Welche Stichworte passen? Wähle beliebig viele aus oder schick ein neues \
        Stichwort als Nachricht. Tippe dann auf Weiter:"
    );
}

#[test]
fn test_selection_alert_texts() {
    assert_eq!(
        SELECTION_STALE_MESSAGE_ALERT,
        "⚠️ Diese Auswahl ist nicht mehr aktiv. Bitte nutze die aktuelle Nachricht."
    );
    // Telegram limits callback alert texts to 200 characters
    assert!(SELECTION_STALE_MESSAGE_ALERT.chars().count() <= 200);
    assert!(SELECTION_INACTIVE_ALERT.chars().count() <= 200);
}

#[test]
fn test_is_current_keyboard() {
    assert!(is_current_keyboard(Some(42), 42));
    assert!(!is_current_keyboard(Some(42), 41));
    assert!(!is_current_keyboard(Some(42), 43));
    // Without a known keyboard message no callback is accepted
    assert!(!is_current_keyboard(None, 42));
    assert!(!is_current_keyboard(None, 0));
}

#[test]
fn test_keyword_callbacks_only_accepted_from_current_message() {
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        quality: Some(7),
        ..Default::default()
    };

    // The quality message (id 10) is edited into the keyword selection
    let state = state_after_quality(draft, &config_keywords(), Vec::new(), Some(10));
    assert!(is_current_keyboard(state.last_keyboard_msg_id(), 10));
    assert!(!is_current_keyboard(state.last_keyboard_msg_id(), 9));

    // Typing text re-sends the keyboard in a new message (id 11): the old one is stale
    let State::Keywords {
        draft,
        custom_keywords,
        selected,
        ..
    } = state
    else {
        panic!("expected State::Keywords");
    };
    let resent = State::Keywords {
        draft,
        custom_keywords,
        selected,
        last_keyboard_msg_id: Some(11),
    };
    assert!(is_current_keyboard(resent.last_keyboard_msg_id(), 11));
    assert!(!is_current_keyboard(resent.last_keyboard_msg_id(), 10));
}

#[test]
fn test_parse_keyword_toggle_index() {
    assert_eq!(parse_keyword_toggle_index("KW_TOGGLE_0", 4), Some(0));
    assert_eq!(parse_keyword_toggle_index("KW_TOGGLE_3", 4), Some(3));

    // Out of bounds, malformed, or foreign callback data
    assert_eq!(parse_keyword_toggle_index("KW_TOGGLE_4", 4), None);
    assert_eq!(parse_keyword_toggle_index("KW_TOGGLE_0", 0), None);
    assert_eq!(parse_keyword_toggle_index("KW_TOGGLE_-1", 4), None);
    assert_eq!(parse_keyword_toggle_index("KW_TOGGLE_abc", 4), None);
    assert_eq!(parse_keyword_toggle_index("KW_TOGGLE_", 4), None);
    assert_eq!(parse_keyword_toggle_index(KEYWORDS_DONE, 4), None);
    assert_eq!(parse_keyword_toggle_index("LOC_IDX_0", 4), None);

    // The last shown option (default + custom keywords) is still valid
    let last = format!("{}{}", KEYWORD_TOGGLE_PREFIX, MAX_SHOWN_KEYWORDS - 1);
    assert_eq!(
        parse_keyword_toggle_index(&last, MAX_SHOWN_KEYWORDS),
        Some(MAX_SHOWN_KEYWORDS - 1)
    );
    // Indices beyond MAX_SHOWN_KEYWORDS are rejected even if more options were passed
    let data = format!("{}{}", KEYWORD_TOGGLE_PREFIX, MAX_SHOWN_KEYWORDS);
    assert_eq!(
        parse_keyword_toggle_index(&data, MAX_SHOWN_KEYWORDS + 5),
        None
    );
}

#[test]
fn test_selected_keywords_in_config_order() {
    let keywords = config_keywords();

    assert!(selected_keywords(&keywords, &BTreeSet::new()).is_empty());
    // Toggle order does not matter, config order is kept
    let selected: BTreeSet<usize> = [3, 0, 2].into_iter().collect();
    assert_eq!(
        selected_keywords(&keywords, &selected),
        vec!["Entspannt", "Spontan", "Romantisch"]
    );
    // Unknown indices are ignored
    let stale: BTreeSet<usize> = [1, 99].into_iter().collect();
    assert_eq!(selected_keywords(&keywords, &stale), vec!["Intensiv"]);
}

#[test]
fn test_state_after_quality_with_and_without_keywords() {
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        quality: Some(9),
        ..Default::default()
    };

    // Keywords configured -> keyword selection with empty selection
    assert_eq!(
        state_after_quality(draft.clone(), &config_keywords(), Vec::new(), Some(42)),
        State::Keywords {
            draft: draft.clone(),
            custom_keywords: Vec::new(),
            selected: BTreeSet::new(),
            last_keyboard_msg_id: Some(42),
        }
    );

    // The user's custom keywords are offered too, none of them preselected
    assert_eq!(
        state_after_quality(
            draft.clone(),
            &config_keywords(),
            vec!["Dusche".to_string()],
            Some(42)
        ),
        State::Keywords {
            draft: draft.clone(),
            custom_keywords: vec!["Dusche".to_string()],
            selected: BTreeSet::new(),
            last_keyboard_msg_id: Some(42),
        }
    );

    // No keywords configured -> step is skipped, straight to description
    assert_eq!(
        state_after_quality(draft.clone(), &[], vec!["Dusche".to_string()], Some(42)),
        State::Description {
            draft,
            last_keyboard_msg_id: Some(42),
        }
    );
}

#[test]
fn test_keyword_selection_flow() {
    let keywords = config_keywords();
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-20 18:00".to_string()),
        quality: Some(8),
        ..Default::default()
    };

    let State::Keywords {
        mut draft,
        mut selected,
        ..
    } = state_after_quality(draft, &keywords, Vec::new(), Some(7))
    else {
        panic!("expected State::Keywords");
    };

    // Toggle "Romantisch", "Entspannt", "Intensiv", then deselect "Intensiv"
    for data in ["KW_TOGGLE_3", "KW_TOGGLE_0", "KW_TOGGLE_1", "KW_TOGGLE_1"] {
        let idx = parse_keyword_toggle_index(data, keywords.len()).unwrap();
        if !selected.remove(&idx) {
            selected.insert(idx);
        }
    }
    assert_eq!(selected, BTreeSet::from([0, 3]));

    // "Weiter" copies the selection into the draft in config order
    draft.keywords = Some(selected_keywords(&keywords, &selected));
    assert_eq!(
        draft.keywords,
        Some(vec!["Entspannt".to_string(), "Romantisch".to_string()])
    );
    assert_eq!(draft.quality, Some(8));
}

fn draft_with_keywords(keywords: Option<Vec<String>>) -> DraftEntry {
    DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-20 18:00".to_string()),
        quality: Some(8),
        keywords,
        ..Default::default()
    }
}

#[test]
fn test_draft_for_finish_before_keyword_step_keeps_keywords_unset() {
    let keywords = config_keywords();
    let draft = draft_with_keywords(None);

    let states = [
        State::DateTime {
            draft: draft.clone(),
            last_keyboard_msg_id: Some(1),
        },
        State::Company {
            draft: draft.clone(),
            last_keyboard_msg_id: Some(1),
        },
        State::Partners {
            draft: draft.clone(),
            partners: vec!["Julia".to_string()],
            selected: BTreeSet::new(),
            last_keyboard_msg_id: Some(1),
        },
        State::Location {
            draft: draft.clone(),
            suggestions: Vec::new(),
            last_keyboard_msg_id: Some(1),
        },
        State::Quality {
            draft: draft.clone(),
            last_keyboard_msg_id: Some(1),
        },
    ];

    for state in states {
        let finished = draft_for_finish(state, &keywords).unwrap();
        assert_eq!(finished, draft);
        assert_eq!(finished.keywords, None);
        // The summary must not suggest a deliberate "no keywords" choice
        assert!(!format_detailed_summary(&finished).contains("Stichworte"));
    }
}

#[test]
fn test_draft_for_finish_without_an_entry_in_progress_yields_nothing() {
    // E.g. the entry was saved already or the bot was restarted
    for state in [
        State::Start,
        State::ChooseType {
            last_keyboard_msg_id: Some(1),
        },
        State::DeleteConfirm {
            ids: vec![1, 2],
            last_keyboard_msg_id: Some(1),
        },
        State::AdminDeleteConfirm {
            target_user_id: 1,
            last_keyboard_msg_id: Some(1),
        },
    ] {
        assert_eq!(draft_for_finish(state, &config_keywords()), None);
    }
    // Telegram's limit for alert texts
    assert!(ENTRY_INACTIVE_ALERT.chars().count() <= 200);
}

#[test]
fn test_draft_for_finish_in_keyword_step_completes_selection() {
    let keywords = config_keywords();

    // Finishing without a selection is a deliberate "Keine"
    let empty = draft_for_finish(
        State::Keywords {
            draft: draft_with_keywords(None),
            custom_keywords: Vec::new(),
            selected: BTreeSet::new(),
            last_keyboard_msg_id: Some(1),
        },
        &keywords,
    )
    .unwrap();
    assert_eq!(empty.keywords, Some(Vec::new()));
    assert!(format_detailed_summary(&empty).contains("🏷️ <b>Stichworte:</b> <i>Keine</i>"));

    // Finishing with a selection stores it in config order
    let selected = draft_for_finish(
        State::Keywords {
            draft: draft_with_keywords(None),
            custom_keywords: Vec::new(),
            selected: BTreeSet::from([2, 0]),
            last_keyboard_msg_id: Some(1),
        },
        &keywords,
    )
    .unwrap();
    assert_eq!(
        selected.keywords,
        Some(vec!["Entspannt".to_string(), "Spontan".to_string()])
    );
    assert!(format_detailed_summary(&selected).contains("🏷️ <b>Stichworte:</b> Entspannt, Spontan"));
}

#[test]
fn test_draft_for_finish_in_description_keeps_keyword_step_result() {
    let keywords = config_keywords();

    // Keyword step completed via "Weiter" (with or without selection)
    for result in [Some(Vec::new()), Some(vec!["Intensiv".to_string()])] {
        let finished = draft_for_finish(
            State::Description {
                draft: draft_with_keywords(result.clone()),
                last_keyboard_msg_id: Some(1),
            },
            &keywords,
        )
        .unwrap();
        assert_eq!(finished.keywords, result);
    }

    // No keywords configured: the step was skipped and stays unset
    let skipped = draft_for_finish(
        State::Description {
            draft: draft_with_keywords(None),
            last_keyboard_msg_id: Some(1),
        },
        &[],
    )
    .unwrap();
    assert_eq!(skipped.keywords, None);
}

#[test]
fn test_draft_entry_serde_round_trip_with_keywords() {
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-20 18:00".to_string()),
        company: Some("Alleine".to_string()),
        partners: Vec::new(),
        location: Some("Zuhause".to_string()),
        quality: Some(9),
        keywords: Some(vec!["Entspannt".to_string(), "Romantisch".to_string()]),
        description: Some("Schön".to_string()),
    };

    let json = serde_json::to_string(&draft).unwrap();
    assert!(json.contains(r#""keywords":["Entspannt","Romantisch"]"#));
    let restored: DraftEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, draft);

    // "Step completed, nothing selected" and "step not reached" stay distinct
    let completed_empty = DraftEntry {
        keywords: Some(Vec::new()),
        ..draft.clone()
    };
    let json_empty = serde_json::to_string(&completed_empty).unwrap();
    assert!(json_empty.contains(r#""keywords":[]"#));
    let restored_empty: DraftEntry = serde_json::from_str(&json_empty).unwrap();
    assert_eq!(restored_empty.keywords, Some(Vec::new()));

    let not_reached = DraftEntry {
        keywords: None,
        ..draft
    };
    let json_none = serde_json::to_string(&not_reached).unwrap();
    assert!(json_none.contains(r#""keywords":null"#));
    let restored_none: DraftEntry = serde_json::from_str(&json_none).unwrap();
    assert_eq!(restored_none.keywords, None);

    // Drafts serialized before keywords existed deserialize as "step not reached"
    let legacy = r#"{"type":"detailed","timestamp":null,"company":null,"partner_name":null,"location":null,"quality":5,"description":null}"#;
    let legacy_draft: DraftEntry = serde_json::from_str(legacy).unwrap();
    assert_eq!(legacy_draft.keywords, None);
    assert_eq!(legacy_draft.quality, Some(5));
    // ... and without partners (the old single "partner_name" field is ignored)
    assert!(legacy_draft.partners.is_empty());
}

#[test]
fn test_state_keywords_serde_round_trip() {
    let state = State::Keywords {
        draft: DraftEntry {
            r#type: "detailed".to_string(),
            keywords: Some(vec!["Spontan".to_string()]),
            ..Default::default()
        },
        custom_keywords: vec!["Dusche".to_string(), "Abends".to_string()],
        selected: BTreeSet::from([0, 2]),
        last_keyboard_msg_id: Some(99),
    };

    let json = serde_json::to_string(&state).unwrap();
    let restored: State = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, state);
}

#[tokio::test]
async fn test_add_entry_from_draft_keywords() {
    let (db, _tmp) = create_test_db().await;
    let draft_keywords = selected_keywords(&config_keywords(), &BTreeSet::from([1, 2]));

    let id = db
        .add_entry(NewEntry {
            user_id: 6006,
            entry_type: "detailed",
            timestamp: "2026-10-20 18:00",
            keywords: &draft_keywords,
            ..Default::default()
        })
        .await
        .unwrap();

    let entry = db.get_entry_by_id(id, 6006).await.unwrap().unwrap();
    assert_eq!(entry.keywords.as_deref(), Some("Intensiv, Spontan"));
}

// =============================================================================
// Custom keywords in the keyword step
// =============================================================================

/// Button labels of the keyword buttons, without the ☑️/⬜ icon.
fn keyword_button_labels(kb: &InlineKeyboardMarkup) -> Vec<String> {
    kb.inline_keyboard
        .iter()
        .flatten()
        .filter(|btn| {
            matches!(&btn.kind, InlineKeyboardButtonKind::CallbackData(data)
                if data.starts_with(KEYWORD_TOGGLE_PREFIX))
        })
        .map(|btn| btn.text.split_once(' ').unwrap().1.to_string())
        .collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Custom keywords "C1" .. "C<count>".
fn numbered_custom_keywords(count: usize) -> Vec<String> {
    (1..=count).map(|i| format!("C{}", i)).collect()
}

#[test]
fn test_keyword_options_defaults_first_then_custom_with_limits() {
    assert_eq!(
        keyword_options(&config_keywords(), &strings(&["Dusche", "Abends"])),
        strings(&[
            "Entspannt",
            "Intensiv",
            "Spontan",
            "Romantisch",
            "Dusche",
            "Abends"
        ])
    );
    assert!(keyword_options(&[], &[]).is_empty());

    // At most 5 default and 10 custom keywords: 15 options
    let defaults: Vec<String> = (1..=7).map(|i| format!("D{}", i)).collect();
    let options = keyword_options(&defaults, &numbered_custom_keywords(12));
    assert_eq!(options.len(), MAX_SHOWN_KEYWORDS);
    assert_eq!(options[..MAX_DEFAULT_KEYWORDS], defaults[..5]);
    assert_eq!(
        options[MAX_DEFAULT_KEYWORDS..],
        numbered_custom_keywords(MAX_CUSTOM_KEYWORDS)[..]
    );
}

#[tokio::test]
async fn test_prepare_keywords_step_dynamic_and_isolated() {
    let (db, _tmp) = create_test_db().await;
    let user_a = 7001;
    let user_b = 7002;
    let user_c = 7003;

    for (user_id, keywords) in [
        (user_a, strings(&["Dusche", "Entspannt"])),
        (user_a, strings(&["Dusche", "Abends"])),
        (user_b, strings(&["Geheim B", "Intensiv"])),
        (user_b, strings(&["Geheim B", "Dusche"])),
        (user_b, strings(&["Geheim B"])),
    ] {
        db.add_entry(NewEntry {
            user_id,
            entry_type: "detailed",
            timestamp: "2026-10-10 10:00",
            keywords: &keywords,
            ..Default::default()
        })
        .await
        .unwrap();
    }

    let custom_a = prepare_keywords_step(&db, user_a, &config_keywords())
        .await
        .unwrap();
    assert_eq!(custom_a, strings(&["Dusche", "Abends"]));
    let custom_b = prepare_keywords_step(&db, user_b, &config_keywords())
        .await
        .unwrap();
    assert_eq!(custom_b, strings(&["Geheim B", "Dusche"]));
    assert!(prepare_keywords_step(&db, user_c, &config_keywords())
        .await
        .unwrap()
        .is_empty());

    // Without default keywords the step is skipped and nothing is loaded
    assert!(prepare_keywords_step(&db, user_a, &[])
        .await
        .unwrap()
        .is_empty());

    // User A's keyboard shows the defaults and only user A's own keywords
    let State::Keywords {
        custom_keywords,
        selected,
        ..
    } = state_after_quality(DraftEntry::default(), &config_keywords(), custom_a, Some(1))
    else {
        panic!("expected State::Keywords");
    };
    let kb_a = get_keywords_keyboard(
        &keyword_options(&config_keywords(), &custom_keywords),
        &selected,
    );
    assert_eq!(
        keyword_button_labels(&kb_a),
        strings(&[
            "Entspannt",
            "Intensiv",
            "Spontan",
            "Romantisch",
            "Dusche",
            "Abends"
        ])
    );
    assert!(kb_a
        .inline_keyboard
        .iter()
        .flatten()
        .all(|btn| !btn.text.contains("Geheim")));
}

#[test]
fn test_add_typed_keywords_adds_and_preselects_new_keyword() {
    let defaults = config_keywords();
    let mut custom = strings(&["Dusche"]);
    let mut selected = BTreeSet::from([0]);

    let result = add_typed_keywords("  Abends ", &defaults, &mut custom, &mut selected);

    assert_eq!(
        result,
        TypedSelection {
            added: strings(&["Abends"]),
            ..Default::default()
        }
    );
    assert_eq!(custom, strings(&["Dusche", "Abends"]));
    // "Abends" is option 5 (4 defaults, then "Dusche") and preselected
    assert_eq!(selected, BTreeSet::from([0, 5]));
    let options = keyword_options(&defaults, &custom);
    assert_eq!(
        selected_keywords(&options, &selected),
        strings(&["Entspannt", "Abends"])
    );

    // Its button can be toggled off again like any other keyword
    let idx = parse_keyword_toggle_index("KW_TOGGLE_5", options.len()).unwrap();
    assert!(selected.remove(&idx));
    assert_eq!(
        selected_keywords(&options, &selected),
        strings(&["Entspannt"])
    );
}

#[test]
fn test_add_typed_keywords_selects_existing_options_case_insensitively() {
    let defaults = config_keywords();
    let mut custom = strings(&["Dusche"]);
    let mut selected = BTreeSet::from([1]);

    let result = add_typed_keywords(
        "entspannt, DUSCHE, Intensiv",
        &defaults,
        &mut custom,
        &mut selected,
    );

    // Nothing new: the shown options keep their spelling and get selected
    assert_eq!(
        result,
        TypedSelection {
            selected: strings(&["Entspannt", "Dusche", "Intensiv"]),
            ..Default::default()
        }
    );
    assert_eq!(custom, strings(&["Dusche"]));
    assert_eq!(selected, BTreeSet::from([0, 1, 4]));
}

#[test]
fn test_add_typed_keywords_splits_trims_and_validates() {
    let defaults = config_keywords();
    let mut custom = Vec::new();
    let mut selected = BTreeSet::new();
    let too_long = "X".repeat(MAX_KEYWORD_LENGTH + 1);
    // Length is counted in characters: 20 umlauts are fine
    let max_len_umlauts = "ä".repeat(MAX_KEYWORD_LENGTH);
    let input = format!(
        " Abends ,, \n Im Urlaub\n<b>&</b>,{},{}, abends ,",
        too_long, max_len_umlauts
    );

    let result = add_typed_keywords(&input, &defaults, &mut custom, &mut selected);

    let expected_custom = vec![
        "Abends".to_string(),
        "Im Urlaub".to_string(),
        "<b>&</b>".to_string(),
        max_len_umlauts,
    ];
    assert_eq!(result.added, expected_custom);
    // "abends" matches the keyword just added and is not reported twice
    assert!(result.selected.is_empty());
    assert_eq!(result.too_long, 1);
    assert!(result.no_room.is_empty());
    assert_eq!(custom, expected_custom);
    assert_eq!(selected, BTreeSet::from([4, 5, 6, 7]));

    // Messages without any keyword change nothing
    for input in ["", "   ", " , ,\n ,"] {
        let mut custom = strings(&["Dusche"]);
        let mut selected = BTreeSet::from([4]);
        let result = add_typed_keywords(input, &defaults, &mut custom, &mut selected);
        assert!(result.is_empty(), "{:?}", input);
        assert_eq!(custom, strings(&["Dusche"]));
        assert_eq!(selected, BTreeSet::from([4]));
    }
}

#[test]
fn test_add_typed_keywords_replaces_last_unselected_custom_keyword_when_full() {
    let defaults = config_keywords();
    let mut custom = numbered_custom_keywords(MAX_CUSTOM_KEYWORDS);
    // Options: 0-3 defaults, 4 = C1 .. 13 = C10; "Intensiv", C1 and C10 are selected
    let mut selected = BTreeSet::from([1, 4, 13]);

    let result = add_typed_keywords("Neu", &defaults, &mut custom, &mut selected);

    assert_eq!(result.added, strings(&["Neu"]));
    // C9, the last custom keyword that is not selected, makes room
    assert_eq!(
        custom,
        strings(&["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8", "C10", "Neu"])
    );
    assert_eq!(custom.len(), MAX_CUSTOM_KEYWORDS);
    // The selection still refers to the same keywords
    let options = keyword_options(&defaults, &custom);
    assert_eq!(
        selected_keywords(&options, &selected),
        strings(&["Intensiv", "C1", "C10", "Neu"])
    );
}

#[test]
fn test_add_typed_keywords_rejects_new_keyword_when_all_custom_selected() {
    let defaults = config_keywords();
    let mut custom = numbered_custom_keywords(MAX_CUSTOM_KEYWORDS);
    let mut selected: BTreeSet<usize> = (4..4 + MAX_CUSTOM_KEYWORDS).collect();
    let selected_before = selected.clone();

    let result = add_typed_keywords("Neu, neu, Entspannt", &defaults, &mut custom, &mut selected);

    // The new keyword is rejected once; selecting a shown option still works
    assert_eq!(result.no_room, strings(&["Neu"]));
    assert!(result.added.is_empty());
    assert_eq!(result.selected, strings(&["Entspannt"]));
    assert_eq!(custom, numbered_custom_keywords(MAX_CUSTOM_KEYWORDS));
    let mut expected = selected_before;
    expected.insert(0);
    assert_eq!(selected, expected);
}

#[test]
fn test_format_typed_keywords_reply() {
    // No keyword at all: the hint
    assert_eq!(
        format_typed_keywords_reply(&TypedSelection::default()),
        KEYWORDS_TEXT_HINT
    );

    let reply = format_typed_keywords_reply(&TypedSelection {
        added: strings(&["Abends", "<b>&"]),
        selected: strings(&["Entspannt"]),
        too_long: 1,
        no_room: Vec::new(),
    });
    assert_eq!(
        reply,
        format!(
            "✅ Neu hinzugefügt: <b>Abends</b>, <b>&lt;b&gt;&amp;</b>\n\
             ☑️ Ausgewählt: <b>Entspannt</b>\n\
             ⚠️ Ein Stichwort ist zu lang (max. 20 Zeichen) und wurde nicht übernommen.\n\n{}",
            KEYWORDS_FOLLOW_UP_PROMPT
        )
    );

    let reply = format_typed_keywords_reply(&TypedSelection {
        too_long: 2,
        no_room: strings(&["Neu"]),
        ..Default::default()
    });
    assert!(reply
        .contains("⚠️ 2 Stichworte sind zu lang (max. 20 Zeichen) und wurden nicht übernommen."));
    assert!(reply.contains("⚠️ Kein Platz mehr für <b>Neu</b>: Es passen höchstens 10 eigene"));
    assert!(reply.ends_with(KEYWORDS_FOLLOW_UP_PROMPT));
}

#[test]
fn test_typed_keywords_reply_stays_short_for_long_pasted_lists() {
    let defaults = config_keywords();
    let mut custom = numbered_custom_keywords(MAX_CUSTOM_KEYWORDS);
    let mut selected: BTreeSet<usize> = (4..4 + MAX_CUSTOM_KEYWORDS).collect();
    let pasted = (1..=1000)
        .map(|i| format!("Wort{}", i))
        .collect::<Vec<_>>()
        .join(",");

    let result = add_typed_keywords(&pasted, &defaults, &mut custom, &mut selected);
    assert_eq!(result.no_room.len(), 1000);

    let reply = format_typed_keywords_reply(&result);
    // Telegram rejects messages longer than 4096 characters
    assert!(reply.chars().count() < 1000, "{}", reply.chars().count());
    assert!(reply.contains(
        "Kein Platz mehr für <b>Wort1</b>, <b>Wort2</b>, <b>Wort3</b>, <b>Wort4</b>, \
         <b>Wort5</b> und 995 weitere:"
    ));
}

#[test]
fn test_draft_for_finish_in_keyword_step_includes_custom_keywords() {
    let finished = draft_for_finish(
        State::Keywords {
            draft: draft_with_keywords(None),
            custom_keywords: strings(&["Dusche", "Abends"]),
            selected: BTreeSet::from([5, 1]),
            last_keyboard_msg_id: Some(1),
        },
        &config_keywords(),
    )
    .unwrap();
    // Stored in button order: default keywords first, then custom keywords
    assert_eq!(finished.keywords, Some(strings(&["Intensiv", "Abends"])));
    assert!(format_detailed_summary(&finished).contains("🏷️ <b>Stichworte:</b> Intensiv, Abends"));
}

#[tokio::test]
async fn test_typed_custom_keyword_is_offered_again_only_to_its_user() {
    let (db, _tmp) = create_test_db().await;
    let user_a = 7101;
    let user_b = 7102;
    let defaults = config_keywords();

    // User A types a custom keyword in the keyword step and saves the entry
    let custom = prepare_keywords_step(&db, user_a, &defaults).await.unwrap();
    let State::Keywords {
        mut draft,
        mut custom_keywords,
        mut selected,
        ..
    } = state_after_quality(draft_with_keywords(None), &defaults, custom, Some(1))
    else {
        panic!("expected State::Keywords");
    };
    add_typed_keywords("Dusche", &defaults, &mut custom_keywords, &mut selected);
    draft.keywords = Some(selected_keywords(
        &keyword_options(&defaults, &custom_keywords),
        &selected,
    ));
    db.add_entry(NewEntry {
        user_id: user_a,
        entry_type: "detailed",
        timestamp: draft.timestamp.as_deref().unwrap(),
        keywords: draft.keywords.as_deref().unwrap(),
        ..Default::default()
    })
    .await
    .unwrap();

    // The next entry of user A offers it again, user B never sees it
    assert_eq!(
        prepare_keywords_step(&db, user_a, &defaults).await.unwrap(),
        strings(&["Dusche"])
    );
    let custom_b = prepare_keywords_step(&db, user_b, &defaults).await.unwrap();
    assert!(custom_b.is_empty());

    // User B typing the same word creates user B's own keyword, not a link to A's
    let mut custom_b = custom_b;
    let mut selected_b = BTreeSet::new();
    let result = add_typed_keywords("dusche", &defaults, &mut custom_b, &mut selected_b);
    assert_eq!(result.added, strings(&["dusche"]));
    db.add_entry(NewEntry {
        user_id: user_b,
        entry_type: "detailed",
        timestamp: "2026-10-21 18:00",
        keywords: &selected_keywords(&keyword_options(&defaults, &custom_b), &selected_b),
        ..Default::default()
    })
    .await
    .unwrap();

    assert_eq!(
        prepare_keywords_step(&db, user_a, &defaults).await.unwrap(),
        strings(&["Dusche"])
    );
    assert_eq!(
        prepare_keywords_step(&db, user_b, &defaults).await.unwrap(),
        strings(&["dusche"])
    );
}

// =============================================================================
// Partner selection (several persons per entry)
// =============================================================================

/// Labels of the partner toggle buttons, with their ☑️/⬜ icon.
fn partner_button_labels(kb: &InlineKeyboardMarkup) -> Vec<String> {
    kb.inline_keyboard
        .iter()
        .flatten()
        .filter(|btn| {
            matches!(&btn.kind, InlineKeyboardButtonKind::CallbackData(data)
                if data.starts_with(PARTNER_TOGGLE_PREFIX))
        })
        .map(|btn| btn.text.clone())
        .collect()
}

/// Persons "P1" .. "P<count>".
fn numbered_partners(count: usize) -> Vec<String> {
    (1..=count).map(|i| format!("P{}", i)).collect()
}

fn partner_draft() -> DraftEntry {
    DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-20 18:00".to_string()),
        company: Some("Mit anderer Person".to_string()),
        ..Default::default()
    }
}

#[test]
fn test_partners_prompt_and_hint_texts() {
    assert_eq!(
        get_partners_prompt_text(&[]),
        "👥 Mit wem? Schick den Namen als Nachricht (mehrere mit Komma getrennt). \
        Tippe dann auf Weiter:"
    );
    assert_eq!(
        get_partners_prompt_text(&strings(&["Julia"])),
        "👥 Mit wem? Wähle beliebig viele Personen aus oder schick einen neuen Namen \
        als Nachricht. Tippe dann auf Weiter:"
    );
    assert!(PARTNERS_TEXT_HINT.contains("Kein Name erkannt"));
    assert!(PARTNERS_FOLLOW_UP_PROMPT.contains("➡️ Weiter"));
}

#[test]
fn test_parse_partner_toggle_index() {
    assert_eq!(parse_partner_toggle_index("PARTNER_TOGGLE_0", 3), Some(0));
    assert_eq!(parse_partner_toggle_index("PARTNER_TOGGLE_2", 3), Some(2));

    // Out of bounds, malformed, or foreign callback data
    assert_eq!(parse_partner_toggle_index("PARTNER_TOGGLE_3", 3), None);
    assert_eq!(parse_partner_toggle_index("PARTNER_TOGGLE_0", 0), None);
    assert_eq!(parse_partner_toggle_index("PARTNER_TOGGLE_-1", 3), None);
    assert_eq!(parse_partner_toggle_index("PARTNER_TOGGLE_x", 3), None);
    assert_eq!(parse_partner_toggle_index("KW_TOGGLE_0", 3), None);
    assert_eq!(parse_partner_toggle_index(PARTNERS_DONE, 3), None);

    // Never beyond the shown persons, even if more are passed
    let last = format!("{}{}", PARTNER_TOGGLE_PREFIX, MAX_SHOWN_PARTNERS - 1);
    let beyond = format!("{}{}", PARTNER_TOGGLE_PREFIX, MAX_SHOWN_PARTNERS);
    assert_eq!(
        parse_partner_toggle_index(&last, 50),
        Some(MAX_SHOWN_PARTNERS - 1)
    );
    assert_eq!(parse_partner_toggle_index(&beyond, 50), None);
}

#[test]
fn test_add_typed_partners_adds_several_names_preselected() {
    let mut partners = strings(&["Julia", "Alex"]);
    let mut selected = BTreeSet::from([1]);

    // A threesome: two new names at once, separated by a comma and a line break
    let result = add_typed_partners(" Sam ,\nMika", &mut partners, &mut selected);

    assert_eq!(
        result,
        TypedSelection {
            added: strings(&["Sam", "Mika"]),
            ..Default::default()
        }
    );
    assert_eq!(partners, strings(&["Julia", "Alex", "Sam", "Mika"]));
    assert_eq!(selected, BTreeSet::from([1, 2, 3]));
    assert_eq!(
        selected_partners(&partners, &selected),
        strings(&["Alex", "Sam", "Mika"])
    );

    // The keyboard shows them right away as selected buttons
    let kb = get_partners_keyboard(&partners, &selected);
    assert_eq!(
        partner_button_labels(&kb),
        strings(&["⬜ Julia", "☑️ Alex", "☑️ Sam", "☑️ Mika"])
    );
    assert!(kb
        .inline_keyboard
        .iter()
        .flatten()
        .any(|btn| btn.text == "➡️ Weiter (3)"));

    // A new person's button can be toggled off again like any other
    let idx = parse_partner_toggle_index("PARTNER_TOGGLE_2", partners.len()).unwrap();
    assert!(selected.remove(&idx));
    assert_eq!(
        selected_partners(&partners, &selected),
        strings(&["Alex", "Mika"])
    );
}

#[test]
fn test_add_typed_partners_selects_shown_person_case_insensitively() {
    let mut partners = strings(&["Julia", "Alex"]);
    let mut selected = BTreeSet::new();

    let result = add_typed_partners("julia, ALEX, Julia", &mut partners, &mut selected);

    // Nothing new: the shown persons keep their spelling and get selected once
    assert_eq!(
        result,
        TypedSelection {
            selected: strings(&["Julia", "Alex"]),
            ..Default::default()
        }
    );
    assert_eq!(partners, strings(&["Julia", "Alex"]));
    assert_eq!(selected, BTreeSet::from([0, 1]));
}

#[test]
fn test_add_typed_partners_validates_length_in_characters() {
    let mut partners = Vec::new();
    let mut selected = BTreeSet::new();
    let max_len_umlauts = "ä".repeat(MAX_PARTNER_NAME_LENGTH);
    let too_long = "X".repeat(MAX_PARTNER_NAME_LENGTH + 1);

    let result = add_typed_partners(
        &format!("{}, {}, {}", too_long, max_len_umlauts, too_long),
        &mut partners,
        &mut selected,
    );

    assert_eq!(result.added, vec![max_len_umlauts.clone()]);
    assert_eq!(result.too_long, 2);
    assert_eq!(partners, vec![max_len_umlauts]);
    assert_eq!(selected, BTreeSet::from([0]));

    // Messages without any name change nothing
    for input in ["", "   ", " , ,\n ,"] {
        let mut partners = strings(&["Julia"]);
        let mut selected = BTreeSet::from([0]);
        let result = add_typed_partners(input, &mut partners, &mut selected);
        assert!(result.is_empty(), "{:?}", input);
        assert_eq!(partners, strings(&["Julia"]));
        assert_eq!(selected, BTreeSet::from([0]));
    }
}

#[test]
fn test_add_typed_partners_replaces_last_unselected_person_when_full() {
    let mut partners = numbered_partners(MAX_SHOWN_PARTNERS);
    // P1 and P10 are selected, P9 is the last unselected one
    let mut selected = BTreeSet::from([0, 9]);

    let result = add_typed_partners("Neu", &mut partners, &mut selected);

    assert_eq!(result.added, strings(&["Neu"]));
    assert_eq!(
        partners,
        strings(&["P1", "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P10", "Neu"])
    );
    assert_eq!(partners.len(), MAX_SHOWN_PARTNERS);
    // The selection still refers to the same persons
    assert_eq!(
        selected_partners(&partners, &selected),
        strings(&["P1", "P10", "Neu"])
    );
}

#[test]
fn test_add_typed_partners_rejects_new_name_when_all_selected() {
    let mut partners = numbered_partners(MAX_SHOWN_PARTNERS);
    let mut selected: BTreeSet<usize> = (0..MAX_SHOWN_PARTNERS).collect();

    let result = add_typed_partners("Neu, neu, p3", &mut partners, &mut selected);

    assert_eq!(result.no_room, strings(&["Neu"]));
    assert!(result.added.is_empty());
    assert_eq!(result.selected, strings(&["P3"]));
    assert_eq!(partners, numbered_partners(MAX_SHOWN_PARTNERS));
    assert_eq!(selected, (0..MAX_SHOWN_PARTNERS).collect());
}

#[test]
fn test_format_typed_partners_reply() {
    // No name at all: the hint
    assert_eq!(
        format_typed_partners_reply(&TypedSelection::default()),
        PARTNERS_TEXT_HINT
    );

    let reply = format_typed_partners_reply(&TypedSelection {
        added: strings(&["Sam", "<b>&"]),
        selected: strings(&["Julia"]),
        too_long: 1,
        no_room: Vec::new(),
    });
    assert_eq!(
        reply,
        format!(
            "✅ Neu hinzugefügt: <b>Sam</b>, <b>&lt;b&gt;&amp;</b>\n\
             ☑️ Ausgewählt: <b>Julia</b>\n\
             ⚠️ Ein Name ist zu lang (max. 100 Zeichen) und wurde nicht übernommen.\n\n{}",
            PARTNERS_FOLLOW_UP_PROMPT
        )
    );

    let reply = format_typed_partners_reply(&TypedSelection {
        too_long: 2,
        no_room: numbered_partners(7),
        ..Default::default()
    });
    assert!(
        reply.contains("⚠️ 2 Namen sind zu lang (max. 100 Zeichen) und wurden nicht übernommen.")
    );
    assert!(reply.contains(
        "⚠️ Kein Platz mehr für <b>P1</b>, <b>P2</b>, <b>P3</b>, <b>P4</b>, <b>P5</b> \
         und 2 weitere: Es passen höchstens 10 Personen in die Auswahl"
    ));
    assert!(reply.ends_with(PARTNERS_FOLLOW_UP_PROMPT));
}

#[test]
fn test_draft_for_finish_in_partner_step_takes_selected_persons() {
    // "Fertigstellen" in the partner step saves the selected persons
    let finished = draft_for_finish(
        State::Partners {
            draft: partner_draft(),
            partners: strings(&["Julia", "Alex", "Sam"]),
            selected: BTreeSet::from([2, 0]),
            last_keyboard_msg_id: Some(1),
        },
        &config_keywords(),
    )
    .unwrap();
    // Stored in button order, not in click order; the keyword step was not reached
    assert_eq!(finished.partners, strings(&["Julia", "Sam"]));
    assert_eq!(finished.keywords, None);
    assert!(format_detailed_summary(&finished)
        .contains("👥 <b>Begleitung:</b> Mit anderen Personen (Julia, Sam)"));

    // Without a selection no person is saved
    let none = draft_for_finish(
        State::Partners {
            draft: partner_draft(),
            partners: strings(&["Julia"]),
            selected: BTreeSet::new(),
            last_keyboard_msg_id: Some(1),
        },
        &config_keywords(),
    )
    .unwrap();
    assert!(none.partners.is_empty());
    assert!(format_detailed_summary(&none).contains("👥 <b>Begleitung:</b> Mit anderer Person\n"));

    // Later steps keep the persons chosen with "Weiter"
    let mut draft = partner_draft();
    draft.partners = strings(&["Julia", "Alex"]);
    let later = draft_for_finish(
        State::Quality {
            draft: draft.clone(),
            last_keyboard_msg_id: Some(1),
        },
        &config_keywords(),
    )
    .unwrap();
    assert_eq!(later.partners, draft.partners);
}

#[test]
fn test_partner_callbacks_only_accepted_from_current_message() {
    // The company message (id 10) is edited into the partner selection
    let state = State::Partners {
        draft: partner_draft(),
        partners: strings(&["Julia"]),
        selected: BTreeSet::new(),
        last_keyboard_msg_id: Some(10),
    };
    assert!(is_current_keyboard(state.last_keyboard_msg_id(), 10));
    assert!(!is_current_keyboard(state.last_keyboard_msg_id(), 9));
}

#[test]
fn test_state_partners_serde_round_trip() {
    let state = State::Partners {
        draft: DraftEntry {
            partners: strings(&["Julia"]),
            ..partner_draft()
        },
        partners: strings(&["Julia", "Alex", "Sam"]),
        selected: BTreeSet::from([0, 2]),
        last_keyboard_msg_id: Some(99),
    };

    let json = serde_json::to_string(&state).unwrap();
    let restored: State = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, state);
}

#[tokio::test]
async fn test_several_partners_are_saved_and_offered_again_only_to_their_user() {
    let (db, _tmp) = create_test_db().await;
    let user_a = 7201;
    let user_b = 7202;

    // User A: no partners yet, types two names and saves the entry
    let (mut partners, _, _) = prepare_partner_step(&db, user_a).await.unwrap();
    assert!(partners.is_empty());
    let mut selected = BTreeSet::new();
    add_typed_partners("Julia, Alex", &mut partners, &mut selected);
    let mut draft = partner_draft();
    draft.partners = selected_partners(&partners, &selected);

    let id = db
        .add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: draft.timestamp.as_deref().unwrap(),
            company: draft.company.as_deref(),
            partners: &draft.partners,
            ..Default::default()
        })
        .await
        .unwrap();
    let entry = db.get_entry_by_id(id, user_a).await.unwrap().unwrap();
    assert_eq!(entry.partner_name.as_deref(), Some("Julia, Alex"));

    // The next entry of user A offers both persons separately, user B none
    let (partners_a, _, kb_a) = prepare_partner_step(&db, user_a).await.unwrap();
    assert_eq!(partners_a, strings(&["Alex", "Julia"]));
    assert_eq!(
        partner_button_labels(&kb_a),
        strings(&["⬜ Alex", "⬜ Julia"])
    );
    let (partners_b, _, _) = prepare_partner_step(&db, user_b).await.unwrap();
    assert!(partners_b.is_empty());

    // User B typing the same name creates user B's own person, not a link to A's
    let mut partners_b = partners_b;
    let mut selected_b = BTreeSet::new();
    let result = add_typed_partners("julia", &mut partners_b, &mut selected_b);
    assert_eq!(result.added, strings(&["julia"]));
    db.add_entry(NewEntry {
        user_id: user_b,
        entry_type: "detailed",
        timestamp: "2026-10-21 18:00",
        company: Some("Mit anderer Person"),
        partners: &selected_partners(&partners_b, &selected_b),
        ..Default::default()
    })
    .await
    .unwrap();

    assert_eq!(
        prepare_partner_step(&db, user_a).await.unwrap().0,
        strings(&["Alex", "Julia"])
    );
    assert_eq!(
        prepare_partner_step(&db, user_b).await.unwrap().0,
        strings(&["julia"])
    );
}

// =============================================================================
// Deletion confirmation (State::DeleteConfirm)
// =============================================================================

/// An entry of user 42 with the given ID and timestamp.
fn entry_at(id: i64, timestamp: &str) -> Entry {
    Entry {
        id,
        user_id: 42,
        r#type: "simple".to_string(),
        timestamp: timestamp.to_string(),
        company: None,
        partner_name: None,
        location: None,
        quality: None,
        keywords: None,
        description: None,
        created_at: "2026-10-20T18:00:00Z".to_string(),
    }
}

#[test]
fn test_delete_confirm_inactive_alert_text() {
    assert_eq!(
        DELETE_CONFIRM_INACTIVE_ALERT,
        "⚠️ Diese Löschanfrage ist nicht mehr aktiv. Bitte öffne /liste erneut."
    );
}

#[test]
fn test_confirmed_delete_ids_only_from_the_prompt_message() {
    let state = State::DeleteConfirm {
        ids: vec![5, 7],
        last_keyboard_msg_id: Some(42),
    };

    assert_eq!(confirmed_delete_ids(&state, 42), Some(&[5, 7][..]));
    // Another (older or newer) message never executes this prompt
    assert_eq!(confirmed_delete_ids(&state, 41), None);
    assert_eq!(confirmed_delete_ids(&state, 43), None);

    let without_message = State::DeleteConfirm {
        ids: vec![5],
        last_keyboard_msg_id: None,
    };
    assert_eq!(confirmed_delete_ids(&without_message, 42), None);
}

#[test]
fn test_confirmed_delete_ids_none_without_active_prompt() {
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        ..Default::default()
    };
    let states = [
        State::Start,
        State::ChooseType {
            last_keyboard_msg_id: Some(42),
        },
        State::Quality {
            draft: draft.clone(),
            last_keyboard_msg_id: Some(42),
        },
        State::Keywords {
            draft: draft.clone(),
            custom_keywords: Vec::new(),
            selected: BTreeSet::from([0]),
            last_keyboard_msg_id: Some(42),
        },
        State::Description {
            draft,
            last_keyboard_msg_id: Some(42),
        },
    ];

    for state in states {
        assert_eq!(confirmed_delete_ids(&state, 42), None, "{:?}", state);
    }
}

#[test]
fn test_confirmed_delete_ids_independent_of_timestamps() {
    // Two entries in the same minute: only the stored ID is confirmed
    let entries = [
        entry_at(10, "2026-10-20 18:00"),
        entry_at(11, "2026-10-20 18:00"),
    ];
    let state = State::DeleteConfirm {
        ids: vec![entries[1].id],
        last_keyboard_msg_id: Some(7),
    };

    assert_eq!(confirmed_delete_ids(&state, 7), Some(&[11][..]));
}

#[test]
fn test_restored_delete_selection() {
    let entries = [
        entry_at(1, "2026-10-20 18:00"),
        entry_at(2, "2026-10-20 18:00"),
        entry_at(3, "2026-10-19 07:30"),
    ];
    // 99 is no longer among the shown entries (e.g. deleted meanwhile)
    let state = State::DeleteConfirm {
        ids: vec![2, 3, 99],
        last_keyboard_msg_id: Some(10),
    };

    assert_eq!(
        restored_delete_selection(&state, 10, &entries),
        BTreeSet::from([2, 3])
    );
    // The prompt of another message is not restored
    assert!(restored_delete_selection(&state, 11, &entries).is_empty());
    assert!(restored_delete_selection(&State::Start, 10, &entries).is_empty());
    assert!(restored_delete_selection(&state, 10, &[]).is_empty());
}

#[test]
fn test_draft_for_finish_ignores_delete_confirmation() {
    let state = State::DeleteConfirm {
        ids: vec![1, 2],
        last_keyboard_msg_id: Some(1),
    };

    // Same empty draft as without any state: the IDs are never an entry draft
    assert_eq!(
        draft_for_finish(state, &config_keywords()),
        draft_for_finish(State::Start, &config_keywords())
    );
}

#[test]
fn test_state_delete_confirm_serde_round_trip() {
    let state = State::DeleteConfirm {
        ids: vec![3, 1, 2],
        last_keyboard_msg_id: Some(55),
    };

    let json = serde_json::to_string(&state).unwrap();
    let restored: State = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, state);
}

// =============================================================================
// Private-chat guard
// =============================================================================

fn private_chat() -> Value {
    json!({"id": 4242, "type": "private", "first_name": "Nutzer"})
}

fn group_chat() -> Value {
    json!({"id": -4711, "type": "group", "title": "Gruppe"})
}

fn supergroup_chat() -> Value {
    json!({"id": -1001234567890_i64, "type": "supergroup", "title": "Supergruppe"})
}

fn channel_chat() -> Value {
    json!({"id": -1009876543210_i64, "type": "channel", "title": "Kanal"})
}

fn chat(value: Value) -> Chat {
    serde_json::from_value(value).unwrap()
}

fn user_json(id: i64, is_bot: bool) -> Value {
    json!({"id": id, "is_bot": is_bot, "first_name": "Name"})
}

/// Callback query of an inline button in a regular message of `chat`.
fn callback_in(chat: Value) -> CallbackQuery {
    serde_json::from_value(json!({
        "id": "cb1",
        "from": user_json(4242, false),
        "chat_instance": "1",
        "data": "LIST_DEL_EXEC",
        "message": {
            "message_id": 7,
            "date": 1_760_000_000,
            "chat": chat,
            "from": user_json(999, true),
            "text": "Liste"
        }
    }))
    .unwrap()
}

#[test]
fn test_group_chat_notice_text() {
    assert_eq!(
        GROUP_CHAT_NOTICE,
        "ℹ️ Dieser Bot funktioniert nicht in Gruppen. Bitte schreib mir in einem privaten Chat."
    );
}

#[test]
fn test_is_allowed_chat_type_only_private() {
    assert!(is_allowed_chat_type(&chat(private_chat())));
    assert!(!is_allowed_chat_type(&chat(group_chat())));
    assert!(!is_allowed_chat_type(&chat(supergroup_chat())));
    assert!(!is_allowed_chat_type(&chat(channel_chat())));
}

#[test]
fn test_is_callback_from_allowed_chat() {
    assert!(is_callback_from_allowed_chat(&callback_in(private_chat())));
    assert!(!is_callback_from_allowed_chat(&callback_in(group_chat())));
    assert!(!is_callback_from_allowed_chat(&callback_in(
        supergroup_chat()
    )));
}

#[test]
fn test_is_callback_from_allowed_chat_requires_regular_message() {
    // Inline message: no message at all
    let inline: CallbackQuery = serde_json::from_value(json!({
        "id": "cb2",
        "from": user_json(4242, false),
        "chat_instance": "1",
        "inline_message_id": "abc",
        "data": "LIST_DEL_EXEC"
    }))
    .unwrap();
    assert!(inline.message.is_none());
    assert!(!is_callback_from_allowed_chat(&inline));

    // Inaccessible message (date 0), even in a private chat
    let inaccessible: CallbackQuery = serde_json::from_value(json!({
        "id": "cb3",
        "from": user_json(4242, false),
        "chat_instance": "1",
        "data": "LIST_DEL_EXEC",
        "message": {"message_id": 7, "date": 0, "chat": private_chat()}
    }))
    .unwrap();
    assert!(inaccessible.message.is_some());
    assert!(inaccessible.regular_message().is_none());
    assert!(!is_callback_from_allowed_chat(&inaccessible));
}

#[test]
fn test_is_command_for_this_bot() {
    let me = Some("OrgasmusTrackerBot");

    assert!(is_command_for_this_bot(Some("/liste"), me));
    assert!(is_command_for_this_bot(Some("/start"), me));
    assert!(is_command_for_this_bot(Some("/statistik bitte"), me));
    assert!(is_command_for_this_bot(
        Some("/export@OrgasmusTrackerBot"),
        me
    ));
    assert!(is_command_for_this_bot(
        Some("/liste@orgasmustrackerbot"),
        me
    ));
    assert!(is_command_for_this_bot(Some("/"), me));

    // Commands for other bots and plain messages are ignored
    assert!(!is_command_for_this_bot(Some("/start@OtherBot"), me));
    assert!(!is_command_for_this_bot(Some("Hallo zusammen"), me));
    assert!(!is_command_for_this_bot(Some(" /liste"), me));
    assert!(!is_command_for_this_bot(Some(""), me));
    assert!(!is_command_for_this_bot(None, me));

    // Without a known username every command gets the notice
    assert!(is_command_for_this_bot(Some("/start@OtherBot"), None));
}

fn member(status: &str) -> Value {
    let mut value = json!({"user": user_json(999, true), "status": status});
    match status {
        "kicked" => value["until_date"] = json!(0),
        "administrator" => {
            for flag in [
                "can_be_edited",
                "is_anonymous",
                "can_manage_chat",
                "can_change_info",
                "can_delete_messages",
                "can_manage_video_chats",
                "can_invite_users",
                "can_restrict_members",
                "can_promote_members",
            ] {
                value[flag] = json!(false);
            }
        }
        _ => {}
    }
    value
}

fn membership_update(chat: Value, old: &str, new: &str) -> ChatMemberUpdated {
    serde_json::from_value(json!({
        "chat": chat,
        "from": user_json(4242, false),
        "date": 1_760_000_000,
        "old_chat_member": member(old),
        "new_chat_member": member(new)
    }))
    .unwrap()
}

#[test]
fn test_is_bot_added_to_group() {
    for chat in [group_chat(), supergroup_chat()] {
        assert!(is_bot_added_to_group(&membership_update(
            chat.clone(),
            "left",
            "member"
        )));
        assert!(is_bot_added_to_group(&membership_update(
            chat.clone(),
            "left",
            "administrator"
        )));
        assert!(is_bot_added_to_group(&membership_update(
            chat.clone(),
            "kicked",
            "member"
        )));

        // Already present: a promotion or demotion sends no second notice
        assert!(!is_bot_added_to_group(&membership_update(
            chat.clone(),
            "member",
            "administrator"
        )));
        assert!(!is_bot_added_to_group(&membership_update(
            chat.clone(),
            "administrator",
            "member"
        )));
        // Removed from the group
        assert!(!is_bot_added_to_group(&membership_update(
            chat.clone(),
            "member",
            "left"
        )));
        assert!(!is_bot_added_to_group(&membership_update(
            chat, "member", "kicked"
        )));
    }

    // Unblocking the bot in a private chat is not a group join
    assert!(!is_bot_added_to_group(&membership_update(
        private_chat(),
        "kicked",
        "member"
    )));
    // Channels are not groups
    assert!(!is_bot_added_to_group(&membership_update(
        channel_chat(),
        "left",
        "administrator"
    )));
}

// =============================================================================
// Help text
// =============================================================================

/// All "/command" words in `text`.
fn commands_in(text: &str) -> BTreeSet<String> {
    text.split_whitespace()
        .filter_map(|word| word.strip_prefix('/'))
        .map(|word| {
            word.chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect()
        })
        .collect()
}

#[test]
fn help_lists_every_available_command_as_tappable_text() {
    for access in [Access::Approved, Access::Admin] {
        let text = help_text(access, true);
        let listed = commands_in(&text);
        for command in menu_commands() {
            assert!(listed.contains(&command.command), "{}", command.command);
            // The menu is the same for everyone, so it must not offer /admin
            assert_ne!(command.command, "admin");
        }
        assert!(listed.contains("start"));
        for command in &listed {
            assert!(
                Command::parse(&format!("/{command}"), "bot").is_ok(),
                "unknown command /{command}"
            );
        }
        assert_eq!(listed.contains("admin"), access == Access::Admin);
        // Telegram does not make commands in <code> tappable
        assert!(!text.contains("<code>/"));
        assert!(visible_message_length(&text) <= MAX_MESSAGE_LENGTH);
    }
}

#[test]
fn help_describes_the_detailed_steps() {
    let text = help_text(Access::Approved, true);
    for step in [
        "1. 📅 Datum &amp; Uhrzeit",
        "2. 👥 Begleitung",
        "3. 📍 Ort",
        "4. ⭐ Qualität",
        "5. 🏷️ Stichworte",
        "6. 📝 Beschreibung",
        "✅ Fertigstellen",
        "❌ Abbruch",
    ] {
        assert!(text.contains(step), "{step}");
    }

    // Without configured keywords the bot skips that step
    let text = help_text(Access::Approved, false);
    assert!(text.contains("5. 📝 Beschreibung"));
    assert!(!text.contains("🏷️"));
}

#[test]
fn help_for_paused_users_offers_nothing_they_cannot_do() {
    let text = help_text(Access::Paused, true);
    assert!(text.contains(PAUSED_NOTICE));
    let listed = commands_in(&text);
    for command in ["liste", "statistik", "export", "hilfe"] {
        assert!(listed.contains(command), "{command}");
    }
    assert!(!listed.contains("orgasmus"));
    assert!(!listed.contains("admin"));
    assert!(!text.contains("Dort kannst du Einträge auch löschen"));
    assert!(!text.contains("ausführlicher Eintrag"));
}

#[test]
fn help_ends_with_storage_and_support_contact() {
    assert_eq!(SUPPORT_CONTACT, "@nilsee");
    for access in [Access::Admin, Access::Approved, Access::Paused] {
        let text = help_text(access, true);
        assert_eq!(
            text.lines().last().unwrap(),
            "🔒 <i>Deine Daten werden in einer SQLite-Datenbank bei @nilsee gespeichert. \
            Für weitere Hilfe schreib @nilsee.</i>"
        );
    }
}
