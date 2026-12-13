use orgasmus_tracker::config::{
    get_commit_sha, parse_keywords, resolve_commit_sha, Config, ConfigError,
};
use orgasmus_tracker::handlers::{get_location_prompt_text, get_partners_prompt_text};
use orgasmus_tracker::keyboards::*;
use orgasmus_tracker::models::{
    Entry, MAX_CUSTOM_KEYWORDS, MAX_DEFAULT_KEYWORDS, MAX_DESCRIPTION_LENGTH, MAX_KEYWORD_LENGTH,
    MAX_LOCATION_LENGTH, MAX_PARTNER_NAME_LENGTH, MAX_SHOWN_KEYWORDS, MAX_SHOWN_PARTNERS,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use teloxide::types::{InlineKeyboardButtonKind, InlineKeyboardMarkup};

static ENV_MUTEX: Mutex<()> = Mutex::new(());

#[test]
fn test_parse_allowed_user_ids() {
    let empty = Config::parse_allowed_user_ids("");
    assert!(empty.is_empty());

    let valid = Config::parse_allowed_user_ids("123, 456, 789");
    assert_eq!(valid.len(), 3);
    assert!(valid.contains(&123));
    assert!(valid.contains(&456));
    assert!(valid.contains(&789));

    let with_invalid = Config::parse_allowed_user_ids("123, abc, 456, -999, , ");
    assert_eq!(with_invalid.len(), 3);
    assert!(with_invalid.contains(&123));
    assert!(with_invalid.contains(&456));
    assert!(with_invalid.contains(&-999));
}

#[test]
fn test_is_user_allowed() {
    let allowed = Config::parse_allowed_user_ids("12345");
    let config = Config {
        bot_token: "test".to_string(),
        allowed_user_ids: allowed,
        db_path: ":memory:".to_string(),
        timezone: chrono_tz::Europe::Berlin,
        keywords: Vec::new(),
    };

    assert!(config.is_user_allowed(12345));
    assert!(!config.is_user_allowed(99999));
}

/// Variable lookup backed by a map, for `Config::from_lookup`.
fn lookup_from(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = vars
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    move |key| map.get(key).cloned()
}

#[test]
fn test_config_from_lookup_without_location_presets() {
    let cfg = Config::from_lookup(lookup_from(&[
        ("TELEGRAM_BOT_TOKEN", "123456:TEST_TOKEN"),
        ("ALLOWED_USER_IDS", "111,222"),
    ]))
    .expect("Config should load without LOCATION_PRESETS");
    assert_eq!(cfg.bot_token, "123456:TEST_TOKEN");
    assert!(cfg.is_user_allowed(111));
    assert!(cfg.is_user_allowed(222));

    // The removed LOCATION_PRESETS variable is ignored if it is still set
    let cfg_legacy = Config::from_lookup(lookup_from(&[
        ("TELEGRAM_BOT_TOKEN", "123456:TEST_TOKEN"),
        ("LOCATION_PRESETS", "Zuhause,Hotel"),
    ]))
    .expect("Config should load with a leftover LOCATION_PRESETS");
    assert_eq!(cfg_legacy.bot_token, "123456:TEST_TOKEN");
}

#[test]
fn test_config_from_lookup_requires_bot_token() {
    for vars in [
        vec![("ALLOWED_USER_IDS", "111")],
        vec![("TELEGRAM_BOT_TOKEN", ""), ("ALLOWED_USER_IDS", "111")],
        vec![("TELEGRAM_BOT_TOKEN", "   "), ("ALLOWED_USER_IDS", "111")],
    ] {
        let res = Config::from_lookup(lookup_from(&vars));
        assert!(
            matches!(res, Err(ConfigError::MissingBotToken)),
            "{:?}",
            vars
        );
    }
}

#[test]
fn test_config_from_lookup_defaults() {
    let cfg = Config::from_lookup(lookup_from(&[("TELEGRAM_BOT_TOKEN", "token")])).unwrap();
    assert_eq!(cfg.bot_token, "token");
    assert!(cfg.allowed_user_ids.is_empty());
    assert_eq!(cfg.db_path, "/app/data/tracker.db");
    assert_eq!(cfg.timezone, chrono_tz::Europe::Berlin);
    assert!(cfg.keywords.is_empty());
}

#[test]
fn test_config_from_lookup_trims_and_parses_values() {
    let cfg = Config::from_lookup(lookup_from(&[
        ("TELEGRAM_BOT_TOKEN", "  123456:TEST_TOKEN \n"),
        ("ALLOWED_USER_IDS", " 111 , abc, 222 "),
        ("DB_PATH", "  ./data/tracker.db "),
        ("TZ", " America/New_York "),
    ]))
    .unwrap();
    assert_eq!(cfg.bot_token, "123456:TEST_TOKEN");
    assert_eq!(cfg.allowed_user_ids.len(), 2);
    assert!(cfg.is_user_allowed(111));
    assert!(cfg.is_user_allowed(222));
    assert_eq!(cfg.db_path, "./data/tracker.db");
    assert_eq!(cfg.timezone, chrono_tz::America::New_York);

    // An unknown time zone falls back to Europe/Berlin
    let cfg_bad_tz = Config::from_lookup(lookup_from(&[
        ("TELEGRAM_BOT_TOKEN", "token"),
        ("TZ", "Mars/Olympus_Mons"),
    ]))
    .unwrap();
    assert_eq!(cfg_bad_tz.timezone, chrono_tz::Europe::Berlin);
}

#[test]
fn test_config_from_env_reads_process_environment() {
    // `from_env` is a thin wrapper around `from_lookup`: only check that it
    // reads the process environment. Variables that are set win over a
    // local .env file, so this does not depend on one being present.
    let _guard = ENV_MUTEX.lock().unwrap();
    let prev_token = std::env::var("TELEGRAM_BOT_TOKEN").ok();
    let prev_allowed = std::env::var("ALLOWED_USER_IDS").ok();

    std::env::set_var("TELEGRAM_BOT_TOKEN", "123456:ENV_TOKEN");
    std::env::set_var("ALLOWED_USER_IDS", "333");
    let cfg = Config::from_env();

    restore_env("TELEGRAM_BOT_TOKEN", prev_token);
    restore_env("ALLOWED_USER_IDS", prev_allowed);

    let cfg = cfg.expect("Config should load from the process environment");
    assert_eq!(cfg.bot_token, "123456:ENV_TOKEN");
    assert!(cfg.is_user_allowed(333));
}

#[test]
fn test_prompt_texts() {
    let empty: Vec<String> = vec![];
    assert_eq!(
        get_location_prompt_text(&empty),
        "📍 Wo fand es statt? Bitte gib den Ort als Text ein (oder klicke auf Fertigstellen):"
    );
    assert_eq!(
        get_partners_prompt_text(&empty),
        "👥 Mit wem? Schick den Namen als Nachricht (mehrere mit Komma getrennt). \
        Tippe dann auf Weiter:"
    );

    let populated = vec!["Home".to_string()];
    assert_eq!(
        get_location_prompt_text(&populated),
        "📍 Wo fand es statt? Wähle einen Button oder gib den Ort als Text ein:"
    );
    assert_eq!(
        get_partners_prompt_text(&populated),
        "👥 Mit wem? Wähle beliebig viele Personen aus oder schick einen neuen Namen \
        als Nachricht. Tippe dann auf Weiter:"
    );
}

#[test]
fn test_validation_constants() {
    assert_eq!(MAX_PARTNER_NAME_LENGTH, 100);
    assert_eq!(MAX_LOCATION_LENGTH, 100);
    assert_eq!(MAX_DESCRIPTION_LENGTH, 300);
}

#[test]
fn test_keyboards_structure() {
    // Choose type keyboard
    let choose_kb = get_choose_type_keyboard();
    assert_eq!(choose_kb.inline_keyboard.len(), 3);
    assert_eq!(choose_kb.inline_keyboard[0][0].text, "⚡ Einfach (Jetzt)");

    // DateTime keyboard
    let dt_kb = get_datetime_keyboard();
    assert_eq!(dt_kb.inline_keyboard.len(), 2);

    // Company keyboard
    let company_kb = get_company_keyboard();
    assert_eq!(company_kb.inline_keyboard.len(), 2);
    assert_eq!(company_kb.inline_keyboard[0].len(), 2);

    // Location keyboard - 0 items (empty)
    let location_kb_empty = get_location_keyboard(&[]);
    assert_eq!(location_kb_empty.inline_keyboard.len(), 1);
    assert_eq!(location_kb_empty.inline_keyboard[0].len(), 2);
    assert_eq!(
        location_kb_empty.inline_keyboard[0][0].text,
        "✅ Fertigstellen"
    );
    assert_eq!(location_kb_empty.inline_keyboard[0][1].text, "❌ Abbruch");

    // Location keyboard - 1..=4 items (plus manual entry + finish/cancel)
    for count in 1..=4usize {
        let items: Vec<String> = (0..count).map(|i| format!("Ort {}", i + 1)).collect();
        let kb = get_location_keyboard(&items);
        let expected_item_rows = count.div_ceil(2);
        assert_eq!(kb.inline_keyboard.len(), expected_item_rows + 2);

        let mut flat_buttons = Vec::new();
        for row in &kb.inline_keyboard[..expected_item_rows] {
            flat_buttons.extend(row.iter());
        }
        assert_eq!(flat_buttons.len(), count);
        for (i, btn) in flat_buttons.iter().enumerate() {
            assert_eq!(btn.text, items[i]);
            assert_eq!(
                btn.kind,
                InlineKeyboardButtonKind::CallbackData(format!("{}{}", LOCATION_PREFIX, i))
            );
        }

        let manual_row = &kb.inline_keyboard[expected_item_rows];
        assert_eq!(manual_row.len(), 1);
        assert_eq!(manual_row[0].text, "✏️ Neuen Ort eingeben");
        assert_eq!(
            manual_row[0].kind,
            InlineKeyboardButtonKind::CallbackData(LOCATION_MANUAL.to_string())
        );

        let action_row = &kb.inline_keyboard[expected_item_rows + 1];
        assert_eq!(action_row.len(), 2);
        assert_eq!(action_row[0].text, "✅ Fertigstellen");
        assert_eq!(action_row[1].text, "❌ Abbruch");
    }

    // Location keyboard caps at 4 suggestions even if >4 items are passed
    let five_locations: Vec<String> = (1..=5).map(|i| format!("Loc {}", i)).collect();
    let capped_loc_kb = get_location_keyboard(&five_locations);
    assert_eq!(capped_loc_kb.inline_keyboard.len(), 4); // 2 item rows + 1 manual row + 1 action row
    assert_eq!(capped_loc_kb.inline_keyboard[0].len(), 2);
    assert_eq!(capped_loc_kb.inline_keyboard[1].len(), 2);

    // Quality keyboard (10 items in 2 rows + actions row)
    let quality_kb = get_quality_keyboard();
    assert_eq!(quality_kb.inline_keyboard.len(), 3);
    assert_eq!(quality_kb.inline_keyboard[0].len(), 5);
    assert_eq!(quality_kb.inline_keyboard[1].len(), 5);

    // Delete mode keyboard
    let entries = vec![
        Entry {
            id: 10,
            user_id: 1,
            r#type: "simple".to_string(),
            timestamp: "2026-10-19 12:00".to_string(),
            company: None,
            partner_name: None,
            location: None,
            quality: None,
            keywords: None,
            description: None,
            created_at: "now".to_string(),
        },
        Entry {
            id: 20,
            user_id: 1,
            r#type: "simple".to_string(),
            timestamp: "2026-10-19 13:00".to_string(),
            company: None,
            partner_name: None,
            location: None,
            quality: None,
            keywords: None,
            description: None,
            created_at: "now".to_string(),
        },
    ];

    let mut selected = BTreeSet::new();
    let select_kb_empty = get_liste_delete_select_keyboard(&entries, &selected);
    // 2 entries in row 1, 1 cancel row -> 2 rows
    assert_eq!(select_kb_empty.inline_keyboard.len(), 2);
    assert!(select_kb_empty.inline_keyboard[0][0].text.contains("⬜ 1"));

    selected.insert(10);
    let select_kb_selected = get_liste_delete_select_keyboard(&entries, &selected);
    // 2 entries in row 1, 1 confirm row, 1 cancel row -> 3 rows
    assert_eq!(select_kb_selected.inline_keyboard.len(), 3);
    assert!(select_kb_selected.inline_keyboard[0][0]
        .text
        .contains("☑️ 1"));
    assert!(select_kb_selected.inline_keyboard[1][0]
        .text
        .contains("🗑️ Auswahl löschen (1)"));

    // Confirm dialog keyboard
    let confirm_kb = get_liste_delete_confirm_keyboard();
    assert_eq!(confirm_kb.inline_keyboard.len(), 2);
}

#[test]
fn test_resolve_commit_sha_precedence_and_fallbacks() {
    // Nothing provided -> "unknown"
    assert_eq!(resolve_commit_sha(None, None, None), "unknown");
    assert_eq!(
        resolve_commit_sha(Some("unknown"), Some(""), Some("  ")),
        "unknown"
    );

    // Compile-time SHA used when runtime env is unset or placeholder
    assert_eq!(resolve_commit_sha(Some("abc1234"), None, None), "abc1234");
    assert_eq!(
        resolve_commit_sha(Some("abc1234"), Some("unknown"), None),
        "abc1234"
    );

    // Runtime GIT_HASH overrides compile-time SHA
    assert_eq!(
        resolve_commit_sha(Some("abc1234"), Some("def5678"), None),
        "def5678"
    );

    // Runtime IMAGE_SHA takes precedence even if Dockerfile baked GIT_HASH=unknown or compile-time SHA
    assert_eq!(
        resolve_commit_sha(Some("unknown"), Some("unknown"), Some("img9999")),
        "img9999"
    );
    assert_eq!(
        resolve_commit_sha(Some("abc1234"), Some("def5678"), Some("img9999")),
        "img9999"
    );
}

#[test]
fn test_get_commit_sha_from_env() {
    let _guard = ENV_MUTEX.lock().unwrap();
    let prev_git_hash = std::env::var("GIT_HASH").ok();
    let prev_image_sha = std::env::var("IMAGE_SHA").ok();

    std::env::remove_var("GIT_HASH");
    std::env::remove_var("IMAGE_SHA");
    assert_eq!(get_commit_sha(None), "unknown");
    assert_eq!(get_commit_sha(Some("compiled-sha")), "compiled-sha");

    std::env::set_var("GIT_HASH", "runtime-git-sha");
    assert_eq!(get_commit_sha(Some("compiled-sha")), "runtime-git-sha");

    std::env::set_var("IMAGE_SHA", "runtime-image-sha");
    assert_eq!(get_commit_sha(Some("compiled-sha")), "runtime-image-sha");

    match prev_git_hash {
        Some(v) => std::env::set_var("GIT_HASH", v),
        None => std::env::remove_var("GIT_HASH"),
    }
    match prev_image_sha {
        Some(v) => std::env::set_var("IMAGE_SHA", v),
        None => std::env::remove_var("IMAGE_SHA"),
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn restore_env(key: &str, previous: Option<String>) {
    match previous {
        Some(v) => std::env::set_var(key, v),
        None => std::env::remove_var(key),
    }
}

#[test]
fn test_keyword_limit_constants() {
    // 5 default keywords from KEYWORDS plus up to 10 custom keywords: 15 shown
    assert_eq!(MAX_DEFAULT_KEYWORDS, 5);
    assert_eq!(MAX_CUSTOM_KEYWORDS, 10);
    assert_eq!(MAX_SHOWN_KEYWORDS, 15);
    assert_eq!(MAX_KEYWORD_LENGTH, 20);
    assert_eq!(KEYWORD_SHORT_LABEL_LENGTH, 12);
}

#[test]
fn test_parse_keywords_trims_and_drops_empty_items() {
    assert_eq!(
        parse_keywords("  Entspannt , Intensiv,,  ,Spontan  ,"),
        strings(&["Entspannt", "Intensiv", "Spontan"])
    );
    // Inner whitespace of a keyword is preserved
    assert_eq!(
        parse_keywords("Sehr entspannt,  Am Morgen "),
        strings(&["Sehr entspannt", "Am Morgen"])
    );
}

#[test]
fn test_parse_keywords_empty_or_missing_input() {
    assert!(parse_keywords("").is_empty());
    assert!(parse_keywords("   ").is_empty());
    assert!(parse_keywords(",, ,\t,").is_empty());
}

#[test]
fn test_parse_keywords_case_insensitive_dedup_keeps_first_and_order() {
    assert_eq!(
        parse_keywords("Intensiv, entspannt, INTENSIV, Spontan, Entspannt, intensiv"),
        strings(&["Intensiv", "entspannt", "Spontan"])
    );
    // Case folding also works for non-ASCII characters
    assert_eq!(
        parse_keywords("Übermütig, übermütig, ÜBERMÜTIG"),
        strings(&["Übermütig"])
    );
}

#[test]
fn test_parse_keywords_caps_at_max_default_keywords() {
    let raw = (1..=12)
        .map(|i| format!("KW{}", i))
        .collect::<Vec<_>>()
        .join(",");
    let expected: Vec<String> = (1..=5).map(|i| format!("KW{}", i)).collect();

    let parsed = parse_keywords(&raw);
    assert_eq!(parsed.len(), MAX_DEFAULT_KEYWORDS);
    assert_eq!(parsed, expected);
}

#[test]
fn test_parse_keywords_skips_too_long_items() {
    let max_len = "A".repeat(MAX_KEYWORD_LENGTH);
    let too_long = "B".repeat(MAX_KEYWORD_LENGTH + 1);
    // Length is counted in characters, not bytes
    let umlauts_max_len = "ä".repeat(MAX_KEYWORD_LENGTH);
    let umlauts_too_long = "ö".repeat(MAX_KEYWORD_LENGTH + 1);
    let raw = format!(
        "Kurz,{},{},{},{},Ende",
        max_len, too_long, umlauts_max_len, umlauts_too_long
    );

    assert_eq!(
        parse_keywords(&raw),
        vec![
            "Kurz".to_string(),
            max_len,
            umlauts_max_len,
            "Ende".to_string()
        ]
    );
}

#[test]
fn test_parse_keywords_skipped_items_do_not_count_towards_cap() {
    let mut items = vec![
        "KW1".to_string(),
        "kw1".to_string(),
        "X".repeat(MAX_KEYWORD_LENGTH + 1),
    ];
    items.extend((2..=6).map(|i| format!("KW{}", i)));
    let expected: Vec<String> = (1..=5).map(|i| format!("KW{}", i)).collect();

    assert_eq!(parse_keywords(&items.join(",")), expected);
}

#[test]
fn test_config_from_lookup_keywords() {
    let base = [
        ("TELEGRAM_BOT_TOKEN", "123456:TEST_TOKEN"),
        ("ALLOWED_USER_IDS", "111"),
    ];

    let with_keywords = [
        base[0],
        base[1],
        ("KEYWORDS", " Entspannt, intensiv ,ENTSPANNT,, Spontan"),
    ];
    let cfg =
        Config::from_lookup(lookup_from(&with_keywords)).expect("Config should load with KEYWORDS");
    assert_eq!(cfg.keywords, strings(&["Entspannt", "intensiv", "Spontan"]));

    // An empty KEYWORDS value is valid and yields no keywords
    let empty_keywords = [base[0], base[1], ("KEYWORDS", "")];
    let cfg_empty = Config::from_lookup(lookup_from(&empty_keywords))
        .expect("Config should load with empty KEYWORDS");
    assert!(cfg_empty.keywords.is_empty());

    // A missing KEYWORDS variable must not prevent the bot from starting
    let cfg_missing =
        Config::from_lookup(lookup_from(&base)).expect("Config should load without KEYWORDS");
    assert!(cfg_missing.keywords.is_empty());

    // Too long keywords are skipped, at most MAX_DEFAULT_KEYWORDS are kept
    let too_long = "X".repeat(MAX_KEYWORD_LENGTH + 1);
    let many = (1..=12)
        .map(|i| format!("KW{}", i))
        .chain(std::iter::once(too_long))
        .collect::<Vec<_>>()
        .join(",");
    let many_keywords = [base[0], base[1], ("KEYWORDS", many.as_str())];
    let cfg_many = Config::from_lookup(lookup_from(&many_keywords)).unwrap();
    assert_eq!(cfg_many.keywords.len(), MAX_DEFAULT_KEYWORDS);
    assert_eq!(cfg_many.keywords[0], "KW1");
}

fn numbered_keywords(count: usize) -> Vec<String> {
    (1..=count).map(|i| format!("Stichwort {}", i)).collect()
}

#[test]
fn test_keywords_keyboard_button_counts_and_layout() {
    for (count, expected_buttons) in [(0usize, 0usize), (3, 3), (15, 15), (17, 15)] {
        let keywords = numbered_keywords(count);
        // "Stichwort 1" .. "Stichwort 17" are all short labels
        assert!(keywords
            .iter()
            .all(|k| k.chars().count() <= KEYWORD_SHORT_LABEL_LENGTH));
        let kb = get_keywords_keyboard(&keywords, &BTreeSet::new());

        // Short keyword rows (2 per row) + "Weiter" row + finish/cancel row
        let keyword_row_count = expected_buttons.div_ceil(2);
        assert_eq!(kb.inline_keyboard.len(), keyword_row_count + 2);

        let keyword_rows = &kb.inline_keyboard[..keyword_row_count];
        for (i, row) in keyword_rows.iter().enumerate() {
            let is_last = i + 1 == keyword_rows.len();
            let expected_len = if is_last && expected_buttons % 2 == 1 {
                1
            } else {
                2
            };
            assert_eq!(row.len(), expected_len);
        }

        let buttons: Vec<_> = keyword_rows.iter().flatten().collect();
        assert_eq!(buttons.len(), expected_buttons);
        for (idx, btn) in buttons.iter().enumerate() {
            assert_eq!(btn.text, format!("⬜ {}", keywords[idx]));
            assert_eq!(
                btn.kind,
                InlineKeyboardButtonKind::CallbackData(format!("{}{}", KEYWORD_TOGGLE_PREFIX, idx))
            );
        }

        let weiter_row = &kb.inline_keyboard[keyword_row_count];
        assert_eq!(weiter_row.len(), 1);
        assert_eq!(weiter_row[0].text, "➡️ Weiter");
        assert_eq!(
            weiter_row[0].kind,
            InlineKeyboardButtonKind::CallbackData(KEYWORDS_DONE.to_string())
        );

        let action_row = kb.inline_keyboard.last().unwrap();
        assert_eq!(action_row.len(), 2);
        assert_eq!(action_row[0].text, "✅ Fertigstellen");
        assert_eq!(
            action_row[0].kind,
            InlineKeyboardButtonKind::CallbackData(ACTION_FINISH.to_string())
        );
        assert_eq!(action_row[1].text, "❌ Abbruch");
        assert_eq!(
            action_row[1].kind,
            InlineKeyboardButtonKind::CallbackData(ACTION_CANCEL.to_string())
        );
    }
}

#[test]
fn test_keywords_keyboard_selection_labels_and_weiter_count() {
    let keywords = numbered_keywords(5);
    let selected: BTreeSet<usize> = [0, 3].into_iter().collect();
    let kb = get_keywords_keyboard(&keywords, &selected);

    let buttons: Vec<_> = kb.inline_keyboard[..3].iter().flatten().collect();
    assert_eq!(buttons.len(), 5);
    for (idx, btn) in buttons.iter().enumerate() {
        let icon = if selected.contains(&idx) {
            "☑️"
        } else {
            "⬜"
        };
        assert_eq!(btn.text, format!("{} {}", icon, keywords[idx]));
    }

    assert_eq!(kb.inline_keyboard[3][0].text, "➡️ Weiter (2)");
    assert_eq!(
        kb.inline_keyboard[3][0].kind,
        InlineKeyboardButtonKind::CallbackData(KEYWORDS_DONE.to_string())
    );
    assert_eq!(kb.inline_keyboard[4][0].text, "✅ Fertigstellen");
    assert_eq!(kb.inline_keyboard[4][1].text, "❌ Abbruch");

    // Selected indices outside the shown keywords are not counted
    let stale: BTreeSet<usize> = [1, 7, 42].into_iter().collect();
    let kb_stale = get_keywords_keyboard(&keywords, &stale);
    assert_eq!(kb_stale.inline_keyboard[3][0].text, "➡️ Weiter (1)");
}

#[test]
fn test_keywords_keyboard_callback_data_within_telegram_limit() {
    // Max-length multi-byte keywords: callback data only carries the index
    let keywords: Vec<String> = (0..MAX_SHOWN_KEYWORDS + 2)
        .map(|i| format!("{:02}{}", i, "😀".repeat(MAX_KEYWORD_LENGTH - 2)))
        .collect();
    let all_selected: BTreeSet<usize> = (0..keywords.len()).collect();
    let kb = get_keywords_keyboard(&keywords, &all_selected);

    for btn in kb.inline_keyboard.iter().flatten() {
        match &btn.kind {
            InlineKeyboardButtonKind::CallbackData(data) => {
                assert!(data.len() <= 64, "callback data too long: {}", data);
                assert!(!data.contains('😀'));
            }
            other => panic!("unexpected button kind: {:?}", other),
        }
    }

    // Max-length keywords are long labels: 15 full-width rows, all selected
    assert_eq!(
        keyword_row_layout(&kb),
        (0..MAX_SHOWN_KEYWORDS)
            .map(|idx| vec![idx])
            .collect::<Vec<_>>()
    );
    assert_eq!(kb.inline_keyboard[15][0].text, "➡️ Weiter (15)");
}

/// Keyword indices per keyword row, read from the `KW_TOGGLE_<idx>` callback data.
fn keyword_row_layout(kb: &InlineKeyboardMarkup) -> Vec<Vec<usize>> {
    kb.inline_keyboard
        .iter()
        .filter_map(|row| {
            let indices: Vec<usize> = row
                .iter()
                .filter_map(|btn| match &btn.kind {
                    InlineKeyboardButtonKind::CallbackData(data) => {
                        data.strip_prefix(KEYWORD_TOGGLE_PREFIX)?.parse().ok()
                    }
                    _ => None,
                })
                .collect();
            (!indices.is_empty()).then_some(indices)
        })
        .collect()
}

/// Build the keyboard for `keywords` (none selected) and return its keyword row layout.
fn layout_for(keywords: &[String]) -> Vec<Vec<usize>> {
    let kb = get_keywords_keyboard(keywords, &BTreeSet::new());
    let layout = keyword_row_layout(&kb);
    // Keyword rows come first, followed by the "Weiter" row and the finish/cancel row
    assert_eq!(kb.inline_keyboard.len(), layout.len() + 2);
    assert_eq!(
        kb.inline_keyboard[layout.len()][0].kind,
        InlineKeyboardButtonKind::CallbackData(KEYWORDS_DONE.to_string())
    );
    layout
}

#[test]
fn test_keywords_keyboard_mixed_short_and_long_layout() {
    // short, long, short+short, long, trailing short
    let keywords = strings(&[
        "Kurz",
        "Sehr langes Wort",
        "Ruhig",
        "Wild",
        "Noch ein langes",
        "Ende",
    ]);
    assert_eq!(
        layout_for(&keywords),
        vec![vec![0], vec![1], vec![2, 3], vec![4], vec![5]]
    );

    // Long first, then pairs of short keywords
    let keywords = strings(&["Ganz langes Wort", "Eins", "Zwei", "Drei"]);
    assert_eq!(layout_for(&keywords), vec![vec![0], vec![1, 2], vec![3]]);

    // Consecutive long keywords each get their own row
    let keywords = strings(&["Erstes langes Wort", "Zweites langes Wort", "Kurz"]);
    assert_eq!(layout_for(&keywords), vec![vec![0], vec![1], vec![2]]);

    // Three short keywords before a long one: the pair stays, the third sits alone
    let keywords = strings(&["Eins", "Zwei", "Drei", "Ein langes Wort"]);
    assert_eq!(layout_for(&keywords), vec![vec![0, 1], vec![2], vec![3]]);
}

#[test]
fn test_keywords_keyboard_short_label_boundary_counts_characters() {
    let short_ascii = "A".repeat(KEYWORD_SHORT_LABEL_LENGTH);
    let long_ascii = "B".repeat(KEYWORD_SHORT_LABEL_LENGTH + 1);
    // Multi-byte characters: 12 umlauts are 24 bytes but still a short label
    let short_umlauts = "ä".repeat(KEYWORD_SHORT_LABEL_LENGTH);
    let long_umlauts = "ö".repeat(KEYWORD_SHORT_LABEL_LENGTH + 1);

    let keywords = vec![
        short_ascii.clone(),
        short_umlauts.clone(),
        long_ascii.clone(),
        long_umlauts.clone(),
    ];
    assert_eq!(layout_for(&keywords), vec![vec![0, 1], vec![2], vec![3]]);

    let keywords = vec![short_umlauts, long_umlauts, short_ascii, long_ascii];
    assert_eq!(
        layout_for(&keywords),
        vec![vec![0], vec![1], vec![2], vec![3]]
    );
}

#[test]
fn test_keywords_keyboard_mixed_layout_keeps_order_indices_and_labels() {
    let keywords = strings(&[
        "Entspannt",
        "Mit viel Vorspiel",
        "Spontan",
        "Intensiv",
        "Morgens",
        "Am Wochenende",
        "Laut",
        "Leise",
        "Zärtlich",
        "Draußen im Garten",
        "Dusche",
        "Abends",
        "Im Urlaub",
        "Nach dem Sport",
        "Kuschelig",
        "Überzählig 1",
        "Überzählig 2",
    ]);
    let selected: BTreeSet<usize> = [1, 4, 9, 14, 16].into_iter().collect();
    let kb = get_keywords_keyboard(&keywords, &selected);

    // Only the first MAX_SHOWN_KEYWORDS keywords are shown
    assert_eq!(
        keyword_row_layout(&kb),
        vec![
            vec![0],
            vec![1],
            vec![2, 3],
            vec![4],
            vec![5],
            vec![6, 7],
            vec![8],
            vec![9],
            vec![10, 11],
            vec![12],
            vec![13],
            vec![14],
        ]
    );

    // Labels and callback data still follow the option index
    let buttons: Vec<_> = kb.inline_keyboard[..12].iter().flatten().collect();
    assert_eq!(buttons.len(), MAX_SHOWN_KEYWORDS);
    for (idx, btn) in buttons.iter().enumerate() {
        let icon = if selected.contains(&idx) {
            "☑️"
        } else {
            "⬜"
        };
        assert_eq!(btn.text, format!("{} {}", icon, keywords[idx]));
        assert_eq!(
            btn.kind,
            InlineKeyboardButtonKind::CallbackData(format!("{}{}", KEYWORD_TOGGLE_PREFIX, idx))
        );
    }

    // Index 16 is not shown, so only 4 selections are counted
    assert_eq!(kb.inline_keyboard[12][0].text, "➡️ Weiter (4)");
}

#[test]
fn test_partners_keyboard_multi_select_layout() {
    // No persons yet: only "Weiter" and finish/cancel
    let empty = get_partners_keyboard(&[], &BTreeSet::new());
    assert_eq!(empty.inline_keyboard.len(), 2);
    assert_eq!(empty.inline_keyboard[0].len(), 1);
    assert_eq!(empty.inline_keyboard[0][0].text, "➡️ Weiter");
    assert_eq!(
        empty.inline_keyboard[0][0].kind,
        InlineKeyboardButtonKind::CallbackData(PARTNERS_DONE.to_string())
    );
    assert_eq!(empty.inline_keyboard[1][0].text, "✅ Fertigstellen");
    assert_eq!(empty.inline_keyboard[1][1].text, "❌ Abbruch");

    // Same layout as the keyword keyboard: short names two per row, long
    // names (more than KEYWORD_SHORT_LABEL_LENGTH characters) on their own row
    let partners: Vec<String> = ["Julia", "Alex", "Maximilian Mustermann", "Sam"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let selected = BTreeSet::from([0, 2]);
    let kb = get_partners_keyboard(&partners, &selected);

    let rows: Vec<Vec<(String, InlineKeyboardButtonKind)>> = kb
        .inline_keyboard
        .iter()
        .map(|row| {
            row.iter()
                .map(|btn| (btn.text.clone(), btn.kind.clone()))
                .collect()
        })
        .collect();
    let toggle = |idx: usize| {
        InlineKeyboardButtonKind::CallbackData(format!("{}{}", PARTNER_TOGGLE_PREFIX, idx))
    };
    assert_eq!(
        rows[0],
        vec![
            ("☑️ Julia".to_string(), toggle(0)),
            ("⬜ Alex".to_string(), toggle(1)),
        ]
    );
    assert_eq!(
        rows[1],
        vec![("☑️ Maximilian Mustermann".to_string(), toggle(2))]
    );
    assert_eq!(rows[2], vec![("⬜ Sam".to_string(), toggle(3))]);
    assert_eq!(
        rows[3],
        vec![(
            "➡️ Weiter (2)".to_string(),
            InlineKeyboardButtonKind::CallbackData(PARTNERS_DONE.to_string())
        )]
    );
    assert_eq!(rows.len(), 5);

    // Capped at MAX_SHOWN_PARTNERS buttons
    let many: Vec<String> = (1..=MAX_SHOWN_PARTNERS + 3)
        .map(|i| format!("P{}", i))
        .collect();
    let capped = get_partners_keyboard(&many, &BTreeSet::from([MAX_SHOWN_PARTNERS + 1]));
    let toggles = capped
        .inline_keyboard
        .iter()
        .flatten()
        .filter(|btn| {
            matches!(&btn.kind, InlineKeyboardButtonKind::CallbackData(data)
                if data.starts_with(PARTNER_TOGGLE_PREFIX))
        })
        .count();
    assert_eq!(toggles, MAX_SHOWN_PARTNERS);
    // A selected index beyond the shown persons is not counted
    assert!(capped
        .inline_keyboard
        .iter()
        .flatten()
        .any(|btn| btn.text == "➡️ Weiter"));

    // Partner and keyword callbacks never collide
    assert!(!PARTNER_TOGGLE_PREFIX.starts_with(KEYWORD_TOGGLE_PREFIX));
    assert_ne!(PARTNERS_DONE, KEYWORDS_DONE);
}
