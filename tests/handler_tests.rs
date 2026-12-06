use std::collections::BTreeSet;

use chrono::{Duration, TimeZone, Utc};
use orgasmus_tracker::database::Database;
use orgasmus_tracker::handlers::{
    confirmed_delete_ids, draft_for_finish, format_user_log_fields, format_user_log_identifier,
    get_location_prompt_text, get_partner_name_prompt_text, is_allowed_chat_type,
    is_bot_added_to_group, is_callback_from_allowed_chat, is_command_for_this_bot,
    is_current_keyboard, parse_keyword_toggle_index, prepare_location_step, prepare_partner_step,
    resolve_suggestion_index, restored_delete_selection, selected_keywords, state_after_quality,
    Command, State, DELETE_CONFIRM_INACTIVE_ALERT, GROUP_CHAT_NOTICE, KEYWORDS_INACTIVE_ALERT,
    KEYWORDS_PROMPT_TEXT, KEYWORDS_STALE_MESSAGE_ALERT, TOP_SUGGESTIONS_LIMIT,
};
use orgasmus_tracker::keyboards::{
    ACTION_CANCEL, ACTION_FINISH, KEYWORDS_DONE, KEYWORD_TOGGLE_PREFIX, LOCATION_MANUAL,
    LOCATION_PREFIX, PARTNER_MANUAL, PARTNER_PREFIX,
};
use orgasmus_tracker::models::{
    DraftEntry, Entry, NewEntry, MAX_DESCRIPTION_LENGTH, MAX_KEYWORDS, MAX_LOCATION_LENGTH,
    MAX_PARTNER_NAME_LENGTH,
};
use orgasmus_tracker::utils::{format_detailed_summary, parse_german_datetime};
use serde_json::{json, Value};
use teloxide::types::{CallbackQuery, Chat, ChatMemberUpdated, InlineKeyboardButtonKind};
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

    let state_partner = State::PartnerName {
        draft: DraftEntry::default(),
        suggestions: vec!["Julia".to_string()],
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
        resolve_suggestion_index("PARTNER_IDX_0", LOCATION_PREFIX, &suggestions),
        None
    );
    assert_eq!(
        resolve_suggestion_index("PARTNER_IDX_1", PARTNER_PREFIX, &suggestions),
        Some("Hotel".to_string())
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

    // 0 entries -> direct text prompt, finish/cancel only
    let (suggestions_empty, prompt_empty, kb_empty) =
        prepare_partner_step(&db, user_a).await.unwrap();
    assert!(suggestions_empty.is_empty());
    assert_eq!(prompt_empty, get_partner_name_prompt_text(&[]));
    assert_eq!(kb_empty.inline_keyboard.len(), 1);
    assert_eq!(
        kb_empty.inline_keyboard[0][0].kind,
        InlineKeyboardButtonKind::CallbackData(ACTION_FINISH.to_string())
    );
    assert_eq!(
        kb_empty.inline_keyboard[0][1].kind,
        InlineKeyboardButtonKind::CallbackData(ACTION_CANCEL.to_string())
    );

    // Populate 5 partners for User A and high-frequency partners for User B
    for _ in 0..4 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-01 10:00",
            company: Some("Mit anderer Person"),
            partner_name: Some("Julia"),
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
            partner_name: Some("Alex"),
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
            partner_name: Some("Sam"),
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
        partner_name: Some("Mika"),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_a,
        entry_type: "detailed",
        timestamp: "2026-10-05 10:00",
        company: Some("Mit anderer Person"),
        partner_name: Some("Lukas"),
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
            partner_name: Some("SecretUserB"),
            ..Default::default()
        })
        .await
        .unwrap();
    }

    let (suggestions_a, prompt_a, kb_a) = prepare_partner_step(&db, user_a).await.unwrap();
    assert_eq!(suggestions_a, vec!["Julia", "Alex", "Sam", "Lukas"]);
    assert_eq!(prompt_a, get_partner_name_prompt_text(&suggestions_a));
    // 2 rows of 2 partner buttons + 1 manual row + 1 finish/cancel row
    assert_eq!(kb_a.inline_keyboard.len(), 4);
    assert_eq!(kb_a.inline_keyboard[0][0].text, "Julia");
    assert_eq!(kb_a.inline_keyboard[0][1].text, "Alex");
    assert_eq!(kb_a.inline_keyboard[1][0].text, "Sam");
    assert_eq!(kb_a.inline_keyboard[1][1].text, "Lukas");
    assert_eq!(
        kb_a.inline_keyboard[2][0].kind,
        InlineKeyboardButtonKind::CallbackData(PARTNER_MANUAL.to_string())
    );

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
        partner_name: Some("Julia"),
        location: Some("Zuhause"),
        quality: Some(9),
        ..Default::default()
    })
    .await
    .unwrap();

    // 1. User chooses partner -> enters State::PartnerName with dynamic suggestions
    let (partner_suggestions, _, _) = prepare_partner_step(&db, user_id).await.unwrap();
    let mut draft = DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-20 18:00".to_string()),
        company: Some("Mit anderer Person".to_string()),
        ..Default::default()
    };
    let partner_state = State::PartnerName {
        draft: draft.clone(),
        suggestions: partner_suggestions.clone(),
        last_keyboard_msg_id: Some(10),
    };

    // 2. Selecting partner index 0 resolves "Julia" and advances to State::Location
    let chosen_partner = match &partner_state {
        State::PartnerName { suggestions, .. } => {
            resolve_suggestion_index("PARTNER_IDX_0", PARTNER_PREFIX, suggestions)
        }
        _ => None,
    };
    assert_eq!(chosen_partner.as_deref(), Some("Julia"));
    draft.partner_name = chosen_partner;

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
    assert_eq!(draft.partner_name.as_deref(), Some("Julia"));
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
        "🏷️ Welche Stichworte passen? Wähle beliebig viele aus und tippe dann auf Weiter:"
    );
}

#[test]
fn test_keywords_alert_texts() {
    assert_eq!(
        KEYWORDS_STALE_MESSAGE_ALERT,
        "⚠️ Diese Auswahl ist nicht mehr aktiv. Bitte nutze die aktuelle Nachricht."
    );
    // Telegram limits callback alert texts to 200 characters
    assert!(KEYWORDS_STALE_MESSAGE_ALERT.chars().count() <= 200);
    assert!(KEYWORDS_INACTIVE_ALERT.chars().count() <= 200);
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
    let state = state_after_quality(draft, &config_keywords(), Some(10));
    assert!(is_current_keyboard(state.last_keyboard_msg_id(), 10));
    assert!(!is_current_keyboard(state.last_keyboard_msg_id(), 9));

    // Typing text re-sends the keyboard in a new message (id 11): the old one is stale
    let State::Keywords {
        draft, selected, ..
    } = state
    else {
        panic!("expected State::Keywords");
    };
    let resent = State::Keywords {
        draft,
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

    // Indices beyond MAX_KEYWORDS are rejected even if more keywords were passed
    let data = format!("{}{}", KEYWORD_TOGGLE_PREFIX, MAX_KEYWORDS);
    assert_eq!(parse_keyword_toggle_index(&data, MAX_KEYWORDS + 5), None);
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
        state_after_quality(draft.clone(), &config_keywords(), Some(42)),
        State::Keywords {
            draft: draft.clone(),
            selected: BTreeSet::new(),
            last_keyboard_msg_id: Some(42),
        }
    );

    // No keywords configured -> step is skipped, straight to description
    assert_eq!(
        state_after_quality(draft.clone(), &[], Some(42)),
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
    } = state_after_quality(draft, &keywords, Some(7))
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
        State::PartnerName {
            draft: draft.clone(),
            suggestions: vec!["Julia".to_string()],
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
        let finished = draft_for_finish(state, &keywords);
        assert_eq!(finished, draft);
        assert_eq!(finished.keywords, None);
        // The summary must not suggest a deliberate "no keywords" choice
        assert!(!format_detailed_summary(&finished).contains("Stichworte"));
    }

    // Finishing from the type selection starts from an empty detailed draft
    for state in [
        State::Start,
        State::ChooseType {
            last_keyboard_msg_id: Some(1),
        },
    ] {
        let finished = draft_for_finish(state, &keywords);
        assert_eq!(finished.r#type, "detailed");
        assert_eq!(finished.keywords, None);
    }
}

#[test]
fn test_draft_for_finish_in_keyword_step_completes_selection() {
    let keywords = config_keywords();

    // Finishing without a selection is a deliberate "Keine"
    let empty = draft_for_finish(
        State::Keywords {
            draft: draft_with_keywords(None),
            selected: BTreeSet::new(),
            last_keyboard_msg_id: Some(1),
        },
        &keywords,
    );
    assert_eq!(empty.keywords, Some(Vec::new()));
    assert!(format_detailed_summary(&empty).contains("🏷️ <b>Stichworte:</b> <i>Keine</i>"));

    // Finishing with a selection stores it in config order
    let selected = draft_for_finish(
        State::Keywords {
            draft: draft_with_keywords(None),
            selected: BTreeSet::from([2, 0]),
            last_keyboard_msg_id: Some(1),
        },
        &keywords,
    );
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
        );
        assert_eq!(finished.keywords, result);
    }

    // No keywords configured: the step was skipped and stays unset
    let skipped = draft_for_finish(
        State::Description {
            draft: draft_with_keywords(None),
            last_keyboard_msg_id: Some(1),
        },
        &[],
    );
    assert_eq!(skipped.keywords, None);
}

#[test]
fn test_draft_entry_serde_round_trip_with_keywords() {
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-20 18:00".to_string()),
        company: Some("Alleine".to_string()),
        partner_name: None,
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
}

#[test]
fn test_state_keywords_serde_round_trip() {
    let state = State::Keywords {
        draft: DraftEntry {
            r#type: "detailed".to_string(),
            keywords: Some(vec!["Spontan".to_string()]),
            ..Default::default()
        },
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
