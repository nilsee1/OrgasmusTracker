use orgasmus_tracker::models::{
    DraftEntry, EntriesPage, Entry, KeywordStatItem, RankedStatItem, StatsSummary,
    TimeOfDayDistribution, BEST_KEYWORD_MIN_COUNT, MAX_DESCRIPTION_LENGTH, MAX_LIST_TEXT_LENGTH,
    TOP_KEYWORDS_STATS_LIMIT,
};
use orgasmus_tracker::utils::{
    escape_csv_field, format_detailed_summary, format_entries_list_text, format_quality_delta,
    format_statistics_text, format_timestamp_display, generate_csv_export, join_keywords,
    parse_german_datetime, truncate_text, visible_message_length,
};

/// The `/liste` text if `entries` are all entries of the user.
fn list_text(entries: &[Entry]) -> String {
    format_entries_list_text(&EntriesPage {
        entries: entries.to_vec(),
        page: 0,
        total: entries.len(),
    })
}

#[test]
fn test_parse_german_datetime_valid() {
    let dt = parse_german_datetime("19.10.2026 18:30").unwrap();
    assert_eq!(dt.format("%d.%m.%Y %H:%M").to_string(), "19.10.2026 18:30");

    let dt_sec = parse_german_datetime("19.10.2026 18:30:45").unwrap();
    assert_eq!(dt_sec.format("%H:%M:%S").to_string(), "18:30:45");

    let dt_iso = parse_german_datetime("2026-10-19 18:30").unwrap();
    assert_eq!(dt_iso.format("%d.%m.%Y").to_string(), "19.10.2026");
}

#[test]
fn test_parse_german_datetime_invalid() {
    assert!(parse_german_datetime("invalid-date").is_none());
    assert!(parse_german_datetime("32.10.2026 18:30").is_none());
    assert!(parse_german_datetime("19.13.2026 18:30").is_none());
    assert!(parse_german_datetime("").is_none());
}

#[test]
fn test_format_timestamp_display() {
    assert_eq!(
        format_timestamp_display("2026-10-19 18:30"),
        "19.10.2026 um 18:30 Uhr"
    );
    assert_eq!(
        format_timestamp_display("19.10.2026 18:30"),
        "19.10.2026 um 18:30 Uhr"
    );
    assert_eq!(format_timestamp_display(""), "");
}

#[test]
fn test_format_detailed_summary() {
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-19 18:30".to_string()),
        company: Some("Mit anderer Person".to_string()),
        partners: vec!["Julia".to_string()],
        location: Some("Nils".to_string()),
        quality: Some(10),
        keywords: None,
        description: Some("Wunderbar!".to_string()),
    };

    let summary = format_detailed_summary(&draft);
    assert!(summary.contains("Ausführlicher Orgasmus erfolgreich gespeichert!"));
    assert!(summary.contains("19.10.2026 um 18:30 Uhr"));
    assert!(summary.contains("Mit anderer Person (Julia)"));
    assert!(summary.contains("Ort:</b> Nils"));
    assert!(summary.contains("10/10"));
    assert!(summary.contains("Wunderbar!"));
}

#[test]
fn test_format_detailed_summary_alone() {
    let draft = DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-19 18:30".to_string()),
        company: Some("Alleine".to_string()),
        partners: Vec::new(),
        location: None,
        quality: Some(8),
        keywords: None,
        description: None,
    };

    let summary = format_detailed_summary(&draft);
    assert!(summary.contains("Begleitung:</b> Alleine"));
    assert!(!summary.contains("Ort:"));
    assert!(summary.contains("8/10"));
    assert!(summary.contains("<i>Keine</i>"));
}

#[test]
fn test_format_entries_list_text_empty() {
    let text = list_text(&[]);
    assert!(text.contains("Bisher sind noch keine Einträge vorhanden"));
}

#[test]
fn test_format_entries_list_text_truncation() {
    let long_desc = "X".repeat(MAX_DESCRIPTION_LENGTH + 50);
    let entry = Entry {
        id: 1,
        user_id: 123,
        r#type: "detailed".to_string(),
        timestamp: "2026-10-19 18:30".to_string(),
        company: Some("Alleine".to_string()),
        partner_name: None,
        location: None,
        quality: Some(9),
        keywords: None,
        description: Some(long_desc.clone()),
        created_at: "2026-10-19T18:30:00Z".to_string(),
    };

    let text = list_text(&[entry]);
    let expected_truncated = format!("{}…", "X".repeat(MAX_DESCRIPTION_LENGTH));
    assert!(text.contains(&expected_truncated));
    assert!(!text.contains(&long_desc));
}

/// A detailed entry whose free-text fields are filled with `c`.
fn filled_entry(c: &str, partners: usize, location: usize, keywords: usize, notes: usize) -> Entry {
    let text = |n: usize| (n > 0).then(|| c.repeat(n));
    Entry {
        id: 1,
        user_id: 123,
        r#type: "detailed".to_string(),
        timestamp: "2026-10-19 18:30".to_string(),
        company: Some("Mit anderer Person".to_string()),
        partner_name: text(partners),
        location: text(location),
        quality: Some(10),
        keywords: text(keywords),
        description: text(notes),
        created_at: "2026-10-19T18:30:00Z".to_string(),
    }
}

#[test]
fn test_truncate_text() {
    assert_eq!(truncate_text("Grüße", 5), "Grüße");
    assert_eq!(truncate_text("Grüße", 3), "Grü…");
    assert_eq!(truncate_text("😀😀", 1), "😀…");
    assert_eq!(truncate_text("abc", 0), "…");
    assert_eq!(truncate_text("", 0), "");
}

#[test]
fn test_visible_message_length_counts_like_telegram() {
    assert_eq!(visible_message_length("<b>Grüße</b>"), 5);
    // Entities are one character, emojis two UTF-16 code units
    assert_eq!(visible_message_length("a &lt;b&gt; &amp; 😀"), 10);
    assert_eq!(visible_message_length("&amp;lt;"), 4);
}

#[test]
fn test_format_entries_list_text_fits_into_one_message() {
    // Ten notes of the maximum length used to exceed Telegram's limit
    let notes = vec![filled_entry("n", 0, 10, 10, MAX_DESCRIPTION_LENGTH); 10];
    // Every field at its maximum: 10 partners, location, 15 keywords, note
    let everything = vec![filled_entry("x", 1018, 100, 328, 300); 10];
    // Characters that are longer in HTML or in UTF-16
    let escaped = vec![filled_entry("&", 1018, 100, 328, 300); 10];
    let emojis = vec![filled_entry("😀", 1018, 100, 328, 300); 10];

    for entries in [notes, everything, escaped, emojis] {
        let text = list_text(&entries);
        let length = visible_message_length(&text);
        assert!(length <= MAX_LIST_TEXT_LENGTH, "{length}");
        // The available space is used
        assert!(length > MAX_LIST_TEXT_LENGTH - 100, "{length}");
        assert!(text.contains("<b>10.</b>"), "no entry is left out");
        assert!(text.contains("Lange Angaben sind gekürzt"));
        assert_eq!(text.matches("<b>").count(), text.matches("</b>").count());
        assert!(
            !text.contains("&…") && !text.contains("&amp…"),
            "cut escape"
        );
    }
}

#[test]
fn test_format_entries_list_text_shortens_only_long_fields() {
    let mut entries = vec![filled_entry("n", 0, 0, 0, MAX_DESCRIPTION_LENGTH); 10];
    entries[3] = filled_entry("k", 20, 20, 20, 50);
    let text = list_text(&entries);

    assert!(text.contains("Lange Angaben sind gekürzt"));
    assert!(!text.contains(&"n".repeat(MAX_DESCRIPTION_LENGTH)));
    assert!(text.contains(&format!("📝 Notiz: {}\n", "k".repeat(50))));
    assert!(text.contains(&format!("📍 Ort: {}\n", "k".repeat(20))));

    // Nothing is shortened and no hint is shown as long as the list fits
    let short = list_text(&entries[..5]);
    assert!(short.contains(&"n".repeat(MAX_DESCRIPTION_LENGTH)));
    assert!(!short.contains('…'));
    assert!(!short.contains("gekürzt"));
}

#[test]
fn test_format_entries_list_text_escaping() {
    let entry = Entry {
        id: 2,
        user_id: 123,
        r#type: "detailed".to_string(),
        timestamp: "2026-10-19 18:30".to_string(),
        company: Some("Mit anderer Person".to_string()),
        partner_name: Some("<script>bad()</script>".to_string()),
        location: Some("<b>Home</b>".to_string()),
        quality: Some(5),
        keywords: None,
        description: Some("<b>Note & \"Quotes\"</b>".to_string()),
        created_at: "2026-10-19T18:30:00Z".to_string(),
    };

    let text = list_text(&[entry]);
    assert!(!text.contains("<script>"));
    assert!(text.contains("&lt;script&gt;bad()&lt;/script&gt;"));
    assert!(!text.contains("<b>Home</b>"));
    assert!(text.contains("&lt;b&gt;Home&lt;/b&gt;"));
}

#[test]
fn test_escape_csv_field() {
    assert_eq!(escape_csv_field("Hello World"), "Hello World");
    assert_eq!(escape_csv_field("Hello;World"), "\"Hello;World\"");
    assert_eq!(
        escape_csv_field("Hello \"World\""),
        "\"Hello \"\"World\"\"\""
    );
    assert_eq!(escape_csv_field("Line1\nLine2"), "\"Line1\nLine2\"");
    assert_eq!(escape_csv_field("Line1\r\nLine2"), "\"Line1\r\nLine2\"");
    assert_eq!(escape_csv_field("A;\"B\"\nC"), "\"A;\"\"B\"\"\nC\"");
}

#[test]
fn test_generate_csv_export_empty() {
    let bytes = generate_csv_export(&[]);
    let content = String::from_utf8(bytes).unwrap();
    // Verify UTF-8 BOM
    assert!(content.starts_with('\u{FEFF}'));
    // Verify header line
    assert!(content.contains(
        "ID;Typ;Datum_Uhrzeit;Begleitung;Partner;Ort;Qualitaet;Stichworte;Notiz;Erstellt_Am\r\n"
    ));
    let lines: Vec<&str> = content.split("\r\n").filter(|s| !s.is_empty()).collect();
    assert_eq!(lines.len(), 1); // Header only
}

#[test]
fn test_generate_csv_export_records() {
    let entries = vec![
        Entry {
            id: 1,
            user_id: 100,
            r#type: "simple".to_string(),
            timestamp: "2026-10-19 12:00".to_string(),
            company: None,
            partner_name: None,
            location: None,
            quality: None,
            keywords: None,
            description: None,
            created_at: "2026-10-19T12:00:00Z".to_string(),
        },
        Entry {
            id: 2,
            user_id: 100,
            r#type: "detailed".to_string(),
            timestamp: "2026-10-20 18:30".to_string(),
            company: Some("Mit anderer Person".to_string()),
            partner_name: Some("Julia; Sarah".to_string()),
            location: Some("Mika; Nils".to_string()),
            quality: Some(9),
            keywords: None,
            description: Some("Toll & \"wundervoll\"\nZweite Zeile".to_string()),
            created_at: "2026-10-20T18:35:00Z".to_string(),
        },
    ];

    let bytes = generate_csv_export(&entries);
    let content = String::from_utf8(bytes).unwrap();

    assert!(content.starts_with('\u{FEFF}'));
    assert!(content.contains("1;simple;2026-10-19 12:00;;;;;;;2026-10-19T12:00:00Z\r\n"));
    assert!(content.contains("2;detailed;2026-10-20 18:30;Mit anderer Person;\"Julia; Sarah\";\"Mika; Nils\";9;;\"Toll & \"\"wundervoll\"\"\nZweite Zeile\";2026-10-20T18:35:00Z\r\n"));
}

#[test]
fn test_format_statistics_text_empty() {
    let stats = StatsSummary::default();
    let text = format_statistics_text(&stats, 2026);
    assert!(text.contains("Bisher sind noch keine Einträge vorhanden"));
}

#[test]
fn test_format_statistics_text_populated() {
    let stats = StatsSummary {
        total_count: 42,
        count_last_7_days: 5,
        count_last_30_days: 18,
        count_current_year: 35,
        count_last_365_days: 40,
        count_previous_year: 7,
        count_alone: 25,
        count_partner: 17,
        avg_quality: Some(8.7),
        ..Default::default()
    };

    let text = format_statistics_text(&stats, 2026);
    assert!(text.contains("📊 <b>Persönliche Statistiken</b>"));
    assert!(text.contains("Gesamt: <b>42</b>"));
    assert!(text.contains("Letzte 7 Tage: <b>5</b>"));
    assert!(text.contains("Letzte 30 Tage: <b>18</b>"));
    assert!(text.contains("Laufendes Jahr (2026): <b>35</b>"));
    assert!(text.contains("Letzte 365 Tage: <b>40</b>"));
    assert!(text.contains("Vorjahr (2025): <b>7</b>"));
    assert!(text.contains("👤 Alleine: <b>25</b>"));
    assert!(text.contains("👥 Mit anderer Person: <b>17</b>"));
    assert!(text.contains("⭐ <b>8.7 / 10</b>"));
}

#[test]
fn test_format_statistics_text_no_quality_and_no_prev_year() {
    let stats = StatsSummary {
        total_count: 1,
        count_last_7_days: 1,
        count_last_30_days: 1,
        count_current_year: 1,
        count_last_365_days: 1,
        count_previous_year: 0,
        count_alone: 0,
        count_partner: 0,
        avg_quality: None,
        ..Default::default()
    };

    let text = format_statistics_text(&stats, 2026);
    assert!(!text.contains("Vorjahr"));
    assert!(text.contains("<i>Keine Angabe</i>"));
}

#[test]
fn test_format_statistics_text_extended_sections() {
    let stats = StatsSummary {
        total_count: 50,
        count_last_7_days: 7,
        count_last_30_days: 20,
        count_current_year: 45,
        count_last_365_days: 48,
        count_previous_year: 10,
        count_alone: 30,
        count_partner: 20,
        avg_quality: Some(8.5),
        top_locations: vec![
            RankedStatItem {
                name: "Home & Garden <3".to_string(),
                count: 15,
                avg_quality: Some(9.2),
            },
            RankedStatItem {
                name: "Office".to_string(),
                count: 5,
                avg_quality: None,
            },
        ],
        top_partners: vec![RankedStatItem {
            name: "Julia & Sarah".to_string(),
            count: 10,
            avg_quality: Some(8.9),
        }],
        current_streak_days: 3,
        longest_streak_days: 7,
        days_since_last: Some(0), // Heute
        longest_gap_days: Some(5),
        avg_days_between: Some(2.1),
        most_active_weekday: Some(("Samstag".to_string(), 12)),
        time_of_day: TimeOfDayDistribution {
            morning: 10,
            afternoon: 15,
            evening: 20,
            night: 5,
        },
        keyword_entry_count: 0,
        top_keywords: vec![],
        best_quality_keyword: None,
    };

    let text = format_statistics_text(&stats, 2026);

    // Verify Serien & Abstände
    assert!(text.contains("🔥 <b>Serien &amp; Abstände:</b>"));
    assert!(text.contains("• Aktuelle Serie: <b>3 Tag(e)</b>"));
    assert!(text.contains("• Längste Serie: <b>7 Tag(e)</b>"));
    assert!(text.contains("• Letzter Eintrag: <b>Heute</b>"));
    assert!(text.contains("• Ø Abstand: <b>2.1 Tage</b>"));
    assert!(text.contains("• Längste Pause: <b>5 Tag(e)</b>"));

    // Verify Zeit-Muster
    assert!(text.contains("🕒 <b>Zeit-Muster:</b>"));
    assert!(text.contains("• Beliebtester Tag: <b>Samstag</b> (12x)"));
    assert!(text.contains("• Tageszeit: 🌅 Morgens: <b>10</b> | ☀️ Mittags: <b>15</b> | 🌆 Abends: <b>20</b> | 🌙 Nachts: <b>5</b>"));

    // Verify Top Orte with HTML escaping and quality
    assert!(text.contains("📍 <b>Top Orte:</b>"));
    assert!(text.contains("• 1. <b>Home &amp; Garden &lt;3</b>: 15x (⭐ 9.2)"));
    assert!(text.contains("• 2. <b>Office</b>: 5x"));
    assert!(!text.contains("• 2. <b>Office</b>: 5x (⭐"));

    // Verify Top Partner with HTML escaping
    assert!(text.contains("💖 <b>Top Partner:</b>"));
    assert!(text.contains("• 1. <b>Julia &amp; Sarah</b>: 10x (⭐ 8.9)"));
}

#[test]
fn test_format_statistics_text_days_since_last_variations() {
    let mut stats = StatsSummary {
        total_count: 5,
        days_since_last: Some(1), // Gestern
        ..Default::default()
    };
    let text_gestern = format_statistics_text(&stats, 2026);
    assert!(text_gestern.contains("• Letzter Eintrag: <b>Gestern</b>"));

    stats.days_since_last = Some(4); // vor 4 Tagen
    let text_vor_4 = format_statistics_text(&stats, 2026);
    assert!(text_vor_4.contains("• Letzter Eintrag: <b>vor 4 Tagen</b>"));
}

#[test]
fn test_format_statistics_text_omits_empty_top_sections() {
    let stats = StatsSummary {
        total_count: 5,
        top_locations: vec![],
        top_partners: vec![],
        ..Default::default()
    };
    let text = format_statistics_text(&stats, 2026);
    assert!(!text.contains("📍 <b>Top Orte:</b>"));
    assert!(!text.contains("💖 <b>Top Partner:</b>"));
}

/// Draft with the given keyword step result (`None` = step never completed).
fn keyword_draft(keywords: Option<&[&str]>) -> DraftEntry {
    DraftEntry {
        r#type: "detailed".to_string(),
        timestamp: Some("2026-10-19 18:30".to_string()),
        company: Some("Alleine".to_string()),
        quality: Some(7),
        keywords: keywords.map(|list| list.iter().map(|k| k.to_string()).collect()),
        description: Some("Notiz".to_string()),
        ..Default::default()
    }
}

fn detailed_entry(keywords: Option<&str>) -> Entry {
    Entry {
        id: 3,
        user_id: 123,
        r#type: "detailed".to_string(),
        timestamp: "2026-10-19 18:30".to_string(),
        company: Some("Alleine".to_string()),
        partner_name: None,
        location: None,
        quality: Some(9),
        keywords: keywords.map(str::to_string),
        description: Some("Notiz".to_string()),
        created_at: "2026-10-19T18:30:00Z".to_string(),
    }
}

#[test]
fn test_join_keywords() {
    assert_eq!(join_keywords(&[]), None);
    assert_eq!(join_keywords(&["  ".to_string(), String::new()]), None);
    assert_eq!(
        join_keywords(&["Entspannt".to_string()]),
        Some("Entspannt".to_string())
    );
    assert_eq!(
        join_keywords(&[
            "Entspannt".to_string(),
            " Intensiv ".to_string(),
            "".to_string()
        ]),
        Some("Entspannt, Intensiv".to_string())
    );
}

#[test]
fn test_format_detailed_summary_with_keywords() {
    let summary = format_detailed_summary(&keyword_draft(Some(&["Entspannt", "Intensiv"])));
    assert!(summary.contains("🏷️ <b>Stichworte:</b> Entspannt, Intensiv\n"));

    // Keywords line sits between quality and description
    let quality_pos = summary.find("⭐ <b>Qualität:</b> 7/10").unwrap();
    let keywords_pos = summary.find("🏷️ <b>Stichworte:</b>").unwrap();
    let description_pos = summary.find("📝 <b>Beschreibung:</b>").unwrap();
    assert!(quality_pos < keywords_pos && keywords_pos < description_pos);
}

#[test]
fn test_format_detailed_summary_keyword_step_completed_without_selection() {
    let summary = format_detailed_summary(&keyword_draft(Some(&[])));
    assert!(summary.contains("⭐ <b>Qualität:</b> 7/10\n🏷️ <b>Stichworte:</b> <i>Keine</i>\n"));

    // A selection of blank items is stored as NULL, so it reads as "Keine" too
    let blank = format_detailed_summary(&keyword_draft(Some(&["  "])));
    assert!(blank.contains("🏷️ <b>Stichworte:</b> <i>Keine</i>"));
}

#[test]
fn test_format_detailed_summary_omits_keywords_when_step_not_reached() {
    let summary = format_detailed_summary(&keyword_draft(None));
    assert!(!summary.contains("Stichworte"));
    assert!(!summary.contains("🏷️"));
    assert!(summary.contains("⭐ <b>Qualität:</b> 7/10\n📝 <b>Beschreibung:</b> Notiz"));
}

#[test]
fn test_format_detailed_summary_keywords_html_escaping() {
    let summary = format_detailed_summary(&keyword_draft(Some(&["<b>&", "Ruhig"])));
    assert!(summary.contains("🏷️ <b>Stichworte:</b> &lt;b&gt;&amp;, Ruhig"));
    assert!(!summary.contains("<b>&"));
}

#[test]
fn test_format_entries_list_text_with_keywords() {
    let text = list_text(&[detailed_entry(Some("Entspannt, Intensiv"))]);
    assert!(text.contains("   ⭐ Qualität: 9/10\n   🏷️ Stichworte: Entspannt, Intensiv\n"));
}

#[test]
fn test_format_entries_list_text_without_keywords() {
    let text = list_text(&[detailed_entry(None)]);
    assert!(text.contains("   ⭐ Qualität: 9/10"));
    assert!(!text.contains("Stichworte"));

    // Simple entries never show a keywords line
    let mut simple = detailed_entry(Some("Entspannt"));
    simple.r#type = "simple".to_string();
    let simple_text = list_text(&[simple]);
    assert!(!simple_text.contains("Stichworte"));
}

#[test]
fn test_format_entries_list_text_keywords_html_escaping() {
    let text = list_text(&[detailed_entry(Some("<b>&, Ruhig"))]);
    assert!(text.contains("   🏷️ Stichworte: &lt;b&gt;&amp;, Ruhig"));
    assert!(!text.contains("<b>&"));
}

#[test]
fn test_generate_csv_export_keywords_column() {
    let mut with_special = detailed_entry(Some("Laut; \"wild\", Ruhig"));
    with_special.id = 4;
    let entries = vec![
        detailed_entry(Some("Entspannt, Intensiv")),
        detailed_entry(None),
        with_special,
    ];

    let content = String::from_utf8(generate_csv_export(&entries)).unwrap();
    let lines: Vec<&str> = content.split("\r\n").filter(|s| !s.is_empty()).collect();
    assert_eq!(
        lines[0],
        "\u{FEFF}ID;Typ;Datum_Uhrzeit;Begleitung;Partner;Ort;Qualitaet;Stichworte;Notiz;Erstellt_Am"
    );
    assert_eq!(
        lines[1],
        "3;detailed;2026-10-19 18:30;Alleine;;;9;Entspannt, Intensiv;Notiz;2026-10-19T18:30:00Z"
    );
    assert_eq!(
        lines[2],
        "3;detailed;2026-10-19 18:30;Alleine;;;9;;Notiz;2026-10-19T18:30:00Z"
    );
    // Keywords containing ';' or '"' are quoted and escaped
    assert_eq!(
        lines[3],
        "4;detailed;2026-10-19 18:30;Alleine;;;9;\"Laut; \"\"wild\"\", Ruhig\";Notiz;2026-10-19T18:30:00Z"
    );
}

// =============================================================================
// Keyword statistics section
// =============================================================================

fn keyword_stat(
    name: &str,
    count: i64,
    share_percent: i64,
    avg_quality: Option<f64>,
    quality_delta: Option<f64>,
) -> KeywordStatItem {
    KeywordStatItem {
        name: name.to_string(),
        count,
        share_percent,
        avg_quality,
        quality_delta,
    }
}

fn stats_with_keywords(
    keyword_entry_count: i64,
    top_keywords: Vec<KeywordStatItem>,
    best_quality_keyword: Option<KeywordStatItem>,
) -> StatsSummary {
    StatsSummary {
        total_count: 20,
        avg_quality: Some(7.6),
        top_partners: vec![RankedStatItem {
            name: "Julia".to_string(),
            count: 4,
            avg_quality: Some(8.0),
        }],
        keyword_entry_count,
        top_keywords,
        best_quality_keyword,
        ..Default::default()
    }
}

#[test]
fn test_keyword_stats_constants() {
    assert_eq!(TOP_KEYWORDS_STATS_LIMIT, 5);
    assert_eq!(BEST_KEYWORD_MIN_COUNT, 3);
}

#[test]
fn test_format_statistics_text_keyword_section() {
    let stats = stats_with_keywords(
        18,
        vec![
            keyword_stat("Entspannt", 12, 67, Some(8.2), Some(0.6)),
            keyword_stat("Spontan", 5, 28, Some(7.1), Some(-0.5)),
            keyword_stat("Morgens", 3, 17, Some(7.6), Some(0.0)),
            keyword_stat("Ohne Wertung", 2, 11, None, None),
            keyword_stat("Ruhig", 1, 6, Some(9.0), None),
        ],
        Some(keyword_stat("Romantisch", 4, 22, Some(9.1), Some(1.5))),
    );

    let text = format_statistics_text(&stats, 2026);
    let expected = "🏷️ <b>Top Stichworte</b> (<i>18 Einträge mit Stichworten</i>):\n\
        • 1. <b>Entspannt</b>: 12x · 67 % (⭐ 8.2, +0.6)\n\
        • 2. <b>Spontan</b>: 5x · 28 % (⭐ 7.1, \u{2212}0.5)\n\
        • 3. <b>Morgens</b>: 3x · 17 % (⭐ 7.6, ±0.0)\n\
        • 4. <b>Ohne Wertung</b>: 2x · 11 %\n\
        • 5. <b>Ruhig</b>: 1x · 6 % (⭐ 9.0)\n\
        🏆 Beste Qualität: <b>Romantisch</b> (⭐ 9.1 bei 4x)";

    // The keyword section is the last section, right after "Top Partner"
    assert!(text.ends_with(&format!("\n\n{}", expected)), "{}", text);
    let partners_pos = text.find("💖 <b>Top Partner:</b>").unwrap();
    let keywords_pos = text.find("🏷️ <b>Top Stichworte</b>").unwrap();
    assert!(partners_pos < keywords_pos);
}

#[test]
fn test_format_statistics_text_keyword_section_without_partners_and_best() {
    let mut stats = stats_with_keywords(
        1,
        vec![keyword_stat("Entspannt", 1, 100, Some(8.0), Some(0.4))],
        None,
    );
    stats.top_partners.clear();

    let text = format_statistics_text(&stats, 2026);
    // Singular for a single entry, no 🏆 line without a qualifying keyword
    assert!(text.ends_with(
        "\n\n🏷️ <b>Top Stichworte</b> (<i>1 Eintrag mit Stichworten</i>):\n\
         • 1. <b>Entspannt</b>: 1x · 100 % (⭐ 8.0, +0.4)"
    ));
    assert!(!text.contains("🏆"));
    assert!(!text.contains("Top Partner"));
}

#[test]
fn test_format_statistics_text_omits_keyword_section_without_data() {
    let text = format_statistics_text(&stats_with_keywords(0, vec![], None), 2026);
    assert!(!text.contains("Stichworte"));
    assert!(!text.contains("🏷️"));
    assert!(!text.contains("🏆"));
    assert!(text.ends_with("• 1. <b>Julia</b>: 4x (⭐ 8.0)"));

    // A best keyword alone does not produce a section
    let text_best_only = format_statistics_text(
        &stats_with_keywords(0, vec![], Some(keyword_stat("X", 3, 100, Some(9.0), None))),
        2026,
    );
    assert!(!text_best_only.contains("🏆"));

    // No entries at all: the empty-state message only
    let empty = format_statistics_text(&StatsSummary::default(), 2026);
    assert!(!empty.contains("Stichworte"));
}

#[test]
fn test_format_statistics_text_keyword_html_escaping() {
    let stats = stats_with_keywords(
        3,
        vec![keyword_stat("<b>&", 3, 100, Some(8.0), Some(0.4))],
        Some(keyword_stat("<i>Böse</i>", 3, 100, Some(8.0), Some(0.4))),
    );

    let text = format_statistics_text(&stats, 2026);
    assert!(text.contains("• 1. <b>&lt;b&gt;&amp;</b>: 3x · 100 % (⭐ 8.0, +0.4)"));
    assert!(text.contains("🏆 Beste Qualität: <b>&lt;i&gt;Böse&lt;/i&gt;</b> (⭐ 8.0 bei 3x)"));
    assert!(!text.contains("<b>&</b>"));
    assert!(!text.contains("<b>&amp;</b>"));
    assert!(!text.contains("<i>Böse</i>"));
}

#[test]
fn test_format_quality_delta_signs() {
    assert_eq!(format_quality_delta(0.6), "+0.6");
    assert_eq!(format_quality_delta(2.0), "+2.0");
    assert_eq!(format_quality_delta(0.05), "+0.1");
    // Negative values use the Unicode minus sign, not a hyphen
    assert_eq!(format_quality_delta(-0.5), "\u{2212}0.5");
    assert_eq!(format_quality_delta(-3.0), "\u{2212}3.0");
    assert!(!format_quality_delta(-0.5).contains('-'));
    // Zero (including values that round to zero) is shown as ±0.0
    assert_eq!(format_quality_delta(0.0), "±0.0");
    assert_eq!(format_quality_delta(-0.0), "±0.0");
    assert_eq!(format_quality_delta(0.04), "±0.0");
    assert_eq!(format_quality_delta(-0.04), "±0.0");
    // Floating point noise from subtracting rounded averages is rounded away
    assert_eq!(format_quality_delta(8.2 - 7.6), "+0.6");
    assert_eq!(format_quality_delta(7.1 - 7.6), "\u{2212}0.5");
}
