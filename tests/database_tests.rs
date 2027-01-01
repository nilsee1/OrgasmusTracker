use std::sync::Arc;

use orgasmus_tracker::database::{Database, DbError};
use orgasmus_tracker::models::{KeywordStatItem, NewEntry, RankedStatItem, ENTRIES_PAGE_SIZE};
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use tempfile::NamedTempFile;

async fn create_test_db() -> (Database, NamedTempFile) {
    let temp_file = NamedTempFile::new().unwrap();
    let db_path = temp_file.path().to_str().unwrap().to_string();
    let db = Database::connect(&db_path).await.unwrap();
    (db, temp_file)
}

#[tokio::test]
async fn test_init_db() {
    let (db, _tmp) = create_test_db().await;

    // Verify tables exist by inserting directly
    let res = db
        .add_entry(NewEntry {
            user_id: 123,
            entry_type: "simple",
            timestamp: "2026-10-19 18:30",
            ..Default::default()
        })
        .await;
    assert!(res.is_ok());
}

/// Close the database while connections are still on their way back to the
/// pool: after one write, and after several queries at the same time. Many
/// rounds, because whether a connection is missed depends on the timing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_close_leaves_a_single_complete_file() {
    for round in 0..60 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tracker.db");
        let db = Arc::new(Database::connect(path.to_str().unwrap()).await.unwrap());
        for day in 1..=3 {
            db.add_entry(NewEntry {
                user_id: 123,
                entry_type: "simple",
                timestamp: &format!("2026-10-{day:02} 18:30"),
                ..Default::default()
            })
            .await
            .unwrap();
        }
        if round % 2 == 0 {
            let queries: Vec<_> = (0..8)
                .map(|_| {
                    let db = Arc::clone(&db);
                    tokio::spawn(async move { db.get_all_entries(123).await.unwrap().len() })
                })
                .collect();
            for query in queries {
                assert_eq!(query.await.unwrap(), 3);
            }
        }
        assert!(dir.path().join("tracker.db-wal").exists());
        db.close().await;

        let files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|file| file.unwrap().file_name())
            .collect();
        assert_eq!(files, ["tracker.db"], "round {round}");
        let copy = dir.path().join("backup.db");
        std::fs::copy(&path, &copy).unwrap();
        let backup = Database::connect(copy.to_str().unwrap()).await.unwrap();
        assert_eq!(backup.get_all_entries(123).await.unwrap().len(), 3);
    }
}

#[tokio::test]
async fn test_add_simple_entry() {
    let (db, _tmp) = create_test_db().await;

    let id = db
        .add_entry(NewEntry {
            user_id: 100,
            entry_type: "simple",
            timestamp: "2026-10-19 18:30",
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(id > 0);

    let entry = db.get_entry_by_id(id, 100).await.unwrap().unwrap();
    assert_eq!(entry.id, id);
    assert_eq!(entry.user_id, 100);
    assert_eq!(entry.r#type, "simple");
    assert_eq!(entry.timestamp, "2026-10-19 18:30");
    assert!(entry.company.is_none());
    assert!(entry.partner_name.is_none());
    assert!(entry.location.is_none());
    assert!(entry.quality.is_none());
    assert!(entry.description.is_none());
}

#[tokio::test]
async fn test_add_detailed_entry() {
    let (db, _tmp) = create_test_db().await;

    let id = db
        .add_entry(NewEntry {
            user_id: 200,
            entry_type: "detailed",
            timestamp: "2026-10-19 20:00",
            company: Some("Mit anderer Person"),
            partners: &kws(&["Julia"]),
            location: Some("Nils"),
            quality: Some(9),
            description: Some("Traumhaft schön!"),
            created_at: Some("2026-10-19T20:01:00Z"),
            ..Default::default()
        })
        .await
        .unwrap();

    let entry = db.get_entry_by_id(id, 200).await.unwrap().unwrap();
    assert_eq!(entry.id, id);
    assert_eq!(entry.user_id, 200);
    assert_eq!(entry.r#type, "detailed");
    assert_eq!(entry.company.as_deref(), Some("Mit anderer Person"));
    assert_eq!(entry.partner_name.as_deref(), Some("Julia"));
    assert_eq!(entry.location.as_deref(), Some("Nils"));
    assert_eq!(entry.quality, Some(9));
    assert_eq!(entry.description.as_deref(), Some("Traumhaft schön!"));
    assert_eq!(entry.created_at, "2026-10-19T20:01:00Z");
}

#[tokio::test]
async fn test_invalid_type_raises_error() {
    let (db, _tmp) = create_test_db().await;

    let res = db
        .add_entry(NewEntry {
            user_id: 100,
            entry_type: "invalid_type",
            timestamp: "2026-10-19 12:00",
            ..Default::default()
        })
        .await;
    assert!(matches!(res, Err(DbError::InvalidType(_))));
}

#[tokio::test]
async fn test_invalid_quality_raises_error() {
    let (db, _tmp) = create_test_db().await;

    let res_low = db
        .add_entry(NewEntry {
            user_id: 100,
            entry_type: "detailed",
            timestamp: "2026-10-19 12:00",
            quality: Some(0),
            ..Default::default()
        })
        .await;
    assert!(matches!(res_low, Err(DbError::InvalidQuality(0))));

    let res_high = db
        .add_entry(NewEntry {
            user_id: 100,
            entry_type: "detailed",
            timestamp: "2026-10-19 12:00",
            quality: Some(11),
            ..Default::default()
        })
        .await;
    assert!(matches!(res_high, Err(DbError::InvalidQuality(11))));
}

#[tokio::test]
async fn test_get_entries_page_ordering() {
    let (db, _tmp) = create_test_db().await;

    for i in [2, 5, 1, 4, 3] {
        db.add_entry(NewEntry {
            user_id: 300,
            entry_type: "simple",
            timestamp: &format!("2026-10-19 1{}:00", i),
            ..Default::default()
        })
        .await
        .unwrap();
    }

    let page = db.get_entries_page(300, 0).await.unwrap();
    assert_eq!((page.page, page.total, page.page_count()), (0, 5, 1));
    let timestamps: Vec<&str> = page.entries.iter().map(|e| e.timestamp.as_str()).collect();
    assert_eq!(
        timestamps,
        [
            "2026-10-19 15:00",
            "2026-10-19 14:00",
            "2026-10-19 13:00",
            "2026-10-19 12:00",
            "2026-10-19 11:00"
        ]
    );
}

#[tokio::test]
async fn test_get_entries_page_contains_every_entry_exactly_once() {
    let (db, _tmp) = create_test_db().await;

    for (count, pages) in [(0, 1), (1, 1), (9, 1), (10, 1), (11, 2), (20, 2), (21, 3)] {
        let user_id = 3000 + count;
        for i in 0..count {
            // Groups of three entries in the same minute: the ID decides
            db.add_entry(NewEntry {
                user_id,
                entry_type: "simple",
                timestamp: &format!("2026-10-19 10:{:02}", i / 3),
                ..Default::default()
            })
            .await
            .unwrap();
            // Entries of another user in between never appear on a page
            db.add_entry(NewEntry {
                user_id: 9999,
                entry_type: "simple",
                timestamp: &format!("2026-10-19 10:{:02}", i / 3),
                ..Default::default()
            })
            .await
            .unwrap();
        }

        let mut ids = Vec::new();
        for page_index in 0..pages {
            let page = db.get_entries_page(user_id, page_index).await.unwrap();
            assert_eq!(page.page, page_index);
            assert_eq!(page.page_count(), pages);
            assert_eq!(page.total, count as usize);
            assert!(page.entries.len() <= ENTRIES_PAGE_SIZE);
            assert!(page.entries.iter().all(|e| e.user_id == user_id));
            ids.extend(page.entry_ids());
        }
        // The same entries as in the export, in reverse order
        let mut all: Vec<i64> = db
            .get_all_entries(user_id)
            .await
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect();
        all.reverse();
        assert_eq!(ids, all, "{count} entries");

        // A page after the last one is the last page
        let last = db.get_entries_page(user_id, pages - 1).await.unwrap();
        for page_index in [pages, pages + 7, usize::MAX] {
            let page = db.get_entries_page(user_id, page_index).await.unwrap();
            assert_eq!(page, last);
        }
    }
}

#[tokio::test]
async fn test_isolation_between_users() {
    let (db, _tmp) = create_test_db().await;

    let id_a = db
        .add_entry(NewEntry {
            user_id: 111,
            entry_type: "simple",
            timestamp: "2026-10-19 10:00",
            ..Default::default()
        })
        .await
        .unwrap();

    let id_b = db
        .add_entry(NewEntry {
            user_id: 222,
            entry_type: "simple",
            timestamp: "2026-10-19 11:00",
            ..Default::default()
        })
        .await
        .unwrap();

    // User A cannot fetch User B's entry
    assert!(db.get_entry_by_id(id_b, 111).await.unwrap().is_none());
    assert!(db.get_entry_by_id(id_a, 222).await.unwrap().is_none());

    let entries_a = db.get_entries_page(111, 0).await.unwrap().entries;
    assert_eq!(entries_a.len(), 1);
    assert_eq!(entries_a[0].id, id_a);
}

#[tokio::test]
async fn test_delete_entry() {
    let (db, _tmp) = create_test_db().await;

    let id = db
        .add_entry(NewEntry {
            user_id: 400,
            entry_type: "simple",
            timestamp: "2026-10-19 12:00",
            ..Default::default()
        })
        .await
        .unwrap();

    // Wrong user cannot delete
    let deleted_wrong = db.delete_entry(id, 999).await.unwrap();
    assert!(!deleted_wrong);
    assert!(db.get_entry_by_id(id, 400).await.unwrap().is_some());

    // Right user deletes
    let deleted = db.delete_entry(id, 400).await.unwrap();
    assert!(deleted);
    assert!(db.get_entry_by_id(id, 400).await.unwrap().is_none());
}

#[tokio::test]
async fn test_delete_entries_empty() {
    let (db, _tmp) = create_test_db().await;
    let count = db.delete_entries(&[], 500).await.unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn test_delete_entries_batch() {
    let (db, _tmp) = create_test_db().await;

    let id1 = db
        .add_entry(NewEntry {
            user_id: 600,
            entry_type: "simple",
            timestamp: "2026-10-19 10:00",
            ..Default::default()
        })
        .await
        .unwrap();
    let id2 = db
        .add_entry(NewEntry {
            user_id: 600,
            entry_type: "simple",
            timestamp: "2026-10-19 11:00",
            ..Default::default()
        })
        .await
        .unwrap();
    let id3 = db
        .add_entry(NewEntry {
            user_id: 600,
            entry_type: "simple",
            timestamp: "2026-10-19 12:00",
            ..Default::default()
        })
        .await
        .unwrap();

    let deleted = db.delete_entries(&[id1, id2], 600).await.unwrap();
    assert_eq!(deleted, 2);

    let remaining = db.get_entries_page(600, 0).await.unwrap().entries;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, id3);
}

#[tokio::test]
async fn test_delete_entries_isolation() {
    let (db, _tmp) = create_test_db().await;

    let id_a = db
        .add_entry(NewEntry {
            user_id: 700,
            entry_type: "simple",
            timestamp: "2026-10-19 10:00",
            ..Default::default()
        })
        .await
        .unwrap();
    let id_b = db
        .add_entry(NewEntry {
            user_id: 800,
            entry_type: "simple",
            timestamp: "2026-10-19 11:00",
            ..Default::default()
        })
        .await
        .unwrap();

    // User A attempts to batch delete both id_a and id_b
    let deleted = db.delete_entries(&[id_a, id_b], 700).await.unwrap();
    assert_eq!(deleted, 1);

    assert!(db.get_entry_by_id(id_a, 700).await.unwrap().is_none());
    assert!(db.get_entry_by_id(id_b, 800).await.unwrap().is_some());
}

#[tokio::test]
async fn test_get_all_entries() {
    let (db, _tmp) = create_test_db().await;

    // Initially empty
    let empty = db.get_all_entries(100).await.unwrap();
    assert!(empty.is_empty());

    // Insert entries out of chronological order
    db.add_entry(NewEntry {
        user_id: 100,
        entry_type: "simple",
        timestamp: "2026-10-19 12:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: 100,
        entry_type: "simple",
        timestamp: "2026-10-18 09:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: 100,
        entry_type: "simple",
        timestamp: "2026-10-20 15:30",
        ..Default::default()
    })
    .await
    .unwrap();

    // Another user's entry
    db.add_entry(NewEntry {
        user_id: 200,
        entry_type: "simple",
        timestamp: "2026-10-19 14:00",
        ..Default::default()
    })
    .await
    .unwrap();

    let entries = db.get_all_entries(100).await.unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].timestamp, "2026-10-18 09:00");
    assert_eq!(entries[1].timestamp, "2026-10-19 12:00");
    assert_eq!(entries[2].timestamp, "2026-10-20 15:30");

    let entries_other = db.get_all_entries(200).await.unwrap();
    assert_eq!(entries_other.len(), 1);
    assert_eq!(entries_other[0].timestamp, "2026-10-19 14:00");
}

#[tokio::test]
async fn test_get_statistics_empty() {
    let (db, _tmp) = create_test_db().await;
    let tz = chrono_tz::Europe::Berlin;
    let now = chrono::TimeZone::with_ymd_and_hms(&tz, 2026, 10, 20, 12, 0, 0).unwrap();

    let stats = db.get_statistics_at(999, now).await.unwrap();
    assert_eq!(stats.total_count, 0);
    assert_eq!(stats.count_last_7_days, 0);
    assert_eq!(stats.count_last_30_days, 0);
    assert_eq!(stats.count_current_year, 0);
    assert_eq!(stats.count_last_365_days, 0);
    assert_eq!(stats.count_previous_year, 0);
    assert_eq!(stats.count_alone, 0);
    assert_eq!(stats.count_partner, 0);
    assert_eq!(stats.avg_quality, None);
}

#[tokio::test]
async fn test_get_statistics_aggregation() {
    let (db, _tmp) = create_test_db().await;
    let tz = chrono_tz::Europe::Berlin;
    let now = chrono::TimeZone::with_ymd_and_hms(&tz, 2026, 10, 20, 12, 0, 0).unwrap();
    let user_id = 12345;

    // Entry 1: Today (within 7 days, 30 days, current year, last 365 days) - Alone, quality 8
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-20 10:00",
        company: Some("Alleine"),
        location: Some("Nils"),
        quality: Some(8),
        ..Default::default()
    })
    .await
    .unwrap();

    // Entry 2: 5 days ago (within 7 days, 30 days, current year, last 365 days) - Partner, quality 9
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-15 14:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Alex"]),
        location: Some("Mika"),
        quality: Some(9),
        ..Default::default()
    })
    .await
    .unwrap();

    // Entry 3: 15 days ago (within 30 days, current year, last 365 days; not 7 days) - Simple, no quality
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-05 08:30",
        ..Default::default()
    })
    .await
    .unwrap();

    // Entry 4: 60 days ago (current year, last 365 days; not 30 days) - Partner, quality 7
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-08-20 22:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Sam"]),
        location: Some("Hotel"),
        quality: Some(7),
        ..Default::default()
    })
    .await
    .unwrap();

    // Entry 5: Previous calendar year (2025-11-15, within last 365 days and previous_year) - Alone, quality 10
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2025-11-15 19:00",
        company: Some("Alleine"),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    // Entry 6: Previous year but > 365 days ago (2025-05-01, previous year; NOT last 365 days) - Simple
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2025-05-01 12:00",
        ..Default::default()
    })
    .await
    .unwrap();

    // Entry 7: 2024 (two years ago - only in total_count) - Partner, quality 6
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2024-06-01 12:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Sam"]),
        quality: Some(6),
        ..Default::default()
    })
    .await
    .unwrap();

    // Different user entry (must be completely ignored)
    db.add_entry(NewEntry {
        user_id: 99999,
        entry_type: "detailed",
        timestamp: "2026-10-20 11:00",
        company: Some("Alleine"),
        quality: Some(1),
        ..Default::default()
    })
    .await
    .unwrap();

    let stats = db.get_statistics_at(user_id, now).await.unwrap();

    assert_eq!(stats.total_count, 7);
    assert_eq!(stats.count_last_7_days, 2); // Entries 1, 2
    assert_eq!(stats.count_last_30_days, 3); // Entries 1, 2, 3
    assert_eq!(stats.count_current_year, 4); // Entries 1, 2, 3, 4
    assert_eq!(stats.count_last_365_days, 5); // Entries 1, 2, 3, 4, 5
    assert_eq!(stats.count_previous_year, 2); // Entries 5, 6
    assert_eq!(stats.count_alone, 2); // Entries 1, 5
    assert_eq!(stats.count_partner, 3); // Entries 2, 4, 7

    // Quality ratings for user_id: 8, 9, 7, 10, 6 -> sum = 40, count = 5 -> average = 8.0
    assert_eq!(stats.avg_quality, Some(8.0));
}

#[tokio::test]
async fn test_migration_adds_location_column() {
    let temp_file = NamedTempFile::new().unwrap();
    let db_path = temp_file.path().to_str().unwrap().to_string();

    // Simulate an older database schema without the location column
    {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .connect(&format!("sqlite://{}", db_path))
            .await
            .unwrap();

        sqlx::query(
            r#"
            CREATE TABLE entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL,
                type TEXT NOT NULL,
                timestamp TEXT NOT NULL,
                company TEXT NULL,
                partner_name TEXT NULL,
                quality INTEGER NULL,
                description TEXT NULL,
                created_at TEXT NOT NULL
            );
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        // Insert legacy row without location
        sqlx::query(
            r#"
            INSERT INTO entries (user_id, type, timestamp, company, partner_name, quality, description, created_at)
            VALUES (1, 'simple', '2026-10-19 12:00', NULL, NULL, NULL, NULL, '2026-10-19T12:00:00Z');
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        pool.close().await;
    }

    // Now connect with Database::connect which calls init_db()
    let db = Database::connect(&db_path).await.unwrap();

    // Check that legacy entry can be read and location is None
    let entries = db.get_entries_page(1, 0).await.unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].location, None);
    // The keywords column is migrated in the same run
    assert_eq!(entries[0].keywords, None);

    // Insert new entry with location
    let new_id = db
        .add_entry(NewEntry {
            user_id: 1,
            entry_type: "detailed",
            timestamp: "2026-10-20 10:00",
            company: Some("Alleine"),
            location: Some("Nils"),
            quality: Some(9),
            ..Default::default()
        })
        .await
        .unwrap();

    let fetched = db.get_entry_by_id(new_id, 1).await.unwrap().unwrap();
    assert_eq!(fetched.location.as_deref(), Some("Nils"));
}

#[tokio::test]
async fn test_statistics_streaks() {
    let (db, _tmp) = create_test_db().await;
    let tz = chrono_tz::Europe::Berlin;
    // Reference time: 2026-10-20 15:00:00 (Tuesday)
    let now = chrono::TimeZone::with_ymd_and_hms(&tz, 2026, 10, 20, 15, 0, 0).unwrap();

    // User 1: Active streak ending today (2026-10-18, 2026-10-19, 2026-10-20)
    // Multiple entries on 2026-10-19 and 2026-10-20 to ensure deduplication works
    let user_active_today = 101;
    db.add_entry(NewEntry {
        user_id: user_active_today,
        entry_type: "simple",
        timestamp: "2026-10-18 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_active_today,
        entry_type: "simple",
        timestamp: "2026-10-19 09:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_active_today,
        entry_type: "simple",
        timestamp: "2026-10-19 21:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_active_today,
        entry_type: "simple",
        timestamp: "2026-10-20 08:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_active_today,
        entry_type: "simple",
        timestamp: "2026-10-20 14:00",
        ..Default::default()
    })
    .await
    .unwrap();

    let stats1 = db.get_statistics_at(user_active_today, now).await.unwrap();
    assert_eq!(stats1.current_streak_days, 3);
    assert_eq!(stats1.longest_streak_days, 3);
    assert_eq!(stats1.days_since_last, Some(0)); // Today

    // User 2: Active streak ending yesterday (2026-10-18, 2026-10-19; none today)
    let user_active_yesterday = 102;
    db.add_entry(NewEntry {
        user_id: user_active_yesterday,
        entry_type: "simple",
        timestamp: "2026-10-18 12:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_active_yesterday,
        entry_type: "simple",
        timestamp: "2026-10-19 18:00",
        ..Default::default()
    })
    .await
    .unwrap();

    let stats2 = db
        .get_statistics_at(user_active_yesterday, now)
        .await
        .unwrap();
    assert_eq!(stats2.current_streak_days, 2);
    assert_eq!(stats2.longest_streak_days, 2);
    assert_eq!(stats2.days_since_last, Some(1)); // Yesterday

    // User 3: Broken streak (last entry 2 days ago: 2026-10-18; longer streak in past: 2026-10-10, 11, 12, 13 = 4 days)
    let user_broken = 103;
    db.add_entry(NewEntry {
        user_id: user_broken,
        entry_type: "simple",
        timestamp: "2026-10-10 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_broken,
        entry_type: "simple",
        timestamp: "2026-10-11 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_broken,
        entry_type: "simple",
        timestamp: "2026-10-12 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_broken,
        entry_type: "simple",
        timestamp: "2026-10-13 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_broken,
        entry_type: "simple",
        timestamp: "2026-10-17 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: user_broken,
        entry_type: "simple",
        timestamp: "2026-10-18 10:00",
        ..Default::default()
    })
    .await
    .unwrap();

    let stats3 = db.get_statistics_at(user_broken, now).await.unwrap();
    assert_eq!(stats3.current_streak_days, 0); // Broken (last was 2 days ago)
    assert_eq!(stats3.longest_streak_days, 4); // Oct 10-13
    assert_eq!(stats3.days_since_last, Some(2));
}

#[tokio::test]
async fn test_statistics_intervals_and_gaps() {
    let (db, _tmp) = create_test_db().await;
    let tz = chrono_tz::Europe::Berlin;
    let now = chrono::TimeZone::with_ymd_and_hms(&tz, 2026, 10, 20, 12, 0, 0).unwrap();

    // 0 entries
    let stats0 = db.get_statistics_at(300, now).await.unwrap();
    assert_eq!(stats0.longest_gap_days, None);
    assert_eq!(stats0.avg_days_between, None);

    // 1 entry
    db.add_entry(NewEntry {
        user_id: 301,
        entry_type: "simple",
        timestamp: "2026-10-20 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    let stats1 = db.get_statistics_at(301, now).await.unwrap();
    assert_eq!(stats1.longest_gap_days, None);
    assert_eq!(stats1.avg_days_between, None);

    // 2 entries on the same day (gap is 0, avg_days_between is 8 hours / 24 hours = 0.3 days)
    db.add_entry(NewEntry {
        user_id: 302,
        entry_type: "simple",
        timestamp: "2026-10-20 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: 302,
        entry_type: "simple",
        timestamp: "2026-10-20 18:00",
        ..Default::default()
    })
    .await
    .unwrap();
    let stats2 = db.get_statistics_at(302, now).await.unwrap();
    assert_eq!(stats2.longest_gap_days, Some(0));
    assert_eq!(stats2.avg_days_between, Some(0.3));

    // Multiple entries across days:
    // 2026-10-01 12:00
    // 2026-10-05 12:00 (gap: 4 days)
    // 2026-10-06 12:00 (gap: 1 day)
    // Total duration: 5 days. (n - 1) = 2. avg = 2.5 days. Max gap = 4 days.
    db.add_entry(NewEntry {
        user_id: 303,
        entry_type: "simple",
        timestamp: "2026-10-01 12:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: 303,
        entry_type: "simple",
        timestamp: "2026-10-05 12:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id: 303,
        entry_type: "simple",
        timestamp: "2026-10-06 12:00",
        ..Default::default()
    })
    .await
    .unwrap();
    let stats3 = db.get_statistics_at(303, now).await.unwrap();
    assert_eq!(stats3.longest_gap_days, Some(4));
    assert_eq!(stats3.avg_days_between, Some(2.5));
}

#[tokio::test]
async fn test_statistics_top_locations_and_partners() {
    let (db, _tmp) = create_test_db().await;
    let tz = chrono_tz::Europe::Berlin;
    let now = chrono::TimeZone::with_ymd_and_hms(&tz, 2026, 10, 20, 12, 0, 0).unwrap();
    let user_id = 400;

    // Top Locations:
    // "Home": 3 entries, qualities: 8, 9, 10 -> avg = 9.0
    // "Hotel": 2 entries, qualities: 10, 10 -> avg = 10.0
    // "Beach": 2 entries, qualities: 7, 7 -> avg = 7.0
    // "Cabin": 1 entry, quality: 10 -> avg = 10.0 (should not be in top 3)
    // Empty & whitespace locations: should be ignored
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 10:00",
        location: Some("Home"),
        quality: Some(8),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-02 10:00",
        location: Some("Home"),
        quality: Some(9),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-03 10:00",
        location: Some("  Home  "),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-04 10:00",
        location: Some("Hotel"),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-05 10:00",
        location: Some("Hotel"),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-06 10:00",
        location: Some("Beach"),
        quality: Some(7),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-07 10:00",
        location: Some("Beach"),
        quality: Some(7),
        ..Default::default()
    })
    .await
    .unwrap();

    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-08 10:00",
        location: Some("Cabin"),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    // Ignored locations:
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-09 10:00",
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-10 10:00",
        location: Some(""),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-11 10:00",
        location: Some("   "),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    // Top Partners:
    // "Julia": 3 entries with company = 'Mit anderer Person', qualities: 9, 9, None -> avg = 9.0
    // "Sarah": 2 entries with company = 'Mit anderer Person', qualities: 10, 10 -> avg = 10.0
    // "Alex": 2 entries with company = 'Mit anderer Person', qualities: 8, 8 -> avg = 8.0
    // "Mika": 1 entry with company = 'Mit anderer Person' -> not in top 3
    // "Emma": company = 'Alleine' -> MUST NOT BE INCLUDED!
    // Empty partner name -> ignored
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Julia"]),
        quality: Some(9),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-02 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&[" Julia "]),
        quality: Some(9),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-03 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Julia"]),
        ..Default::default()
    })
    .await
    .unwrap();

    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-04 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Sarah"]),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-05 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Sarah"]),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-06 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Alex"]),
        quality: Some(8),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-07 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Alex"]),
        quality: Some(8),
        ..Default::default()
    })
    .await
    .unwrap();

    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-08 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Mika"]),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    // Ignored partner entries:
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-09 10:00",
        company: Some("Alleine"),
        partners: &kws(&["Emma"]),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-10 10:00",
        company: Some("Mit anderer Person"),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-11 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&[""]),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-12 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["   "]),
        quality: Some(10),
        ..Default::default()
    })
    .await
    .unwrap();

    let stats = db.get_statistics_at(user_id, now).await.unwrap();

    // Check Top Locations
    assert_eq!(stats.top_locations.len(), 3);
    assert_eq!(stats.top_locations[0].name, "Home");
    assert_eq!(stats.top_locations[0].count, 3);
    assert_eq!(stats.top_locations[0].avg_quality, Some(9.0));

    assert_eq!(stats.top_locations[1].name, "Hotel");
    assert_eq!(stats.top_locations[1].count, 2);
    assert_eq!(stats.top_locations[1].avg_quality, Some(10.0));

    assert_eq!(stats.top_locations[2].name, "Beach");
    assert_eq!(stats.top_locations[2].count, 2);
    assert_eq!(stats.top_locations[2].avg_quality, Some(7.0));

    // Check Top Partners
    assert_eq!(stats.top_partners.len(), 3);
    assert_eq!(stats.top_partners[0].name, "Julia");
    assert_eq!(stats.top_partners[0].count, 3);
    assert_eq!(stats.top_partners[0].avg_quality, Some(9.0));

    assert_eq!(stats.top_partners[1].name, "Sarah");
    assert_eq!(stats.top_partners[1].count, 2);
    assert_eq!(stats.top_partners[1].avg_quality, Some(10.0));

    assert_eq!(stats.top_partners[2].name, "Alex");
    assert_eq!(stats.top_partners[2].count, 2);
    assert_eq!(stats.top_partners[2].avg_quality, Some(8.0));
}

#[tokio::test]
async fn test_statistics_time_patterns_and_weekdays() {
    let (db, _tmp) = create_test_db().await;
    let tz = chrono_tz::Europe::Berlin;
    let now = chrono::TimeZone::with_ymd_and_hms(&tz, 2026, 10, 20, 12, 0, 0).unwrap();
    let user_id = 500;

    // 2026-10-19 is a Monday
    // 2026-10-21 is a Wednesday

    // Night: 00:00 - 05:59 -> 02:30 (Monday)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-19 02:30",
        ..Default::default()
    })
    .await
    .unwrap();

    // Morning: 06:00 - 11:59 -> 08:15 (Monday)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-19 08:15",
        ..Default::default()
    })
    .await
    .unwrap();

    // Afternoon: 12:00 - 17:59 -> 14:00 (Wednesday)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-21 14:00",
        ..Default::default()
    })
    .await
    .unwrap();

    // Evening: 18:00 - 23:59 -> 20:45 (Wednesday)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-21 20:45",
        ..Default::default()
    })
    .await
    .unwrap();

    // Test RFC3339 timestamp parsing fallback: 2026-10-19 19:00:00 UTC = 2026-10-19 21:00:00 CEST (Monday, Evening)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-19T19:00:00Z",
        ..Default::default()
    })
    .await
    .unwrap();

    let stats = db.get_statistics_at(user_id, now).await.unwrap();

    assert_eq!(stats.time_of_day.night, 1);
    assert_eq!(stats.time_of_day.morning, 1);
    assert_eq!(stats.time_of_day.afternoon, 1);
    assert_eq!(stats.time_of_day.evening, 2);

    // Monday has 3 entries (02:30, 08:15, 21:00 Berlin). Wednesday has 2 entries (14:00, 20:45).
    assert_eq!(stats.most_active_weekday, Some(("Montag".to_string(), 3)));
}

#[tokio::test]
async fn test_statistics_weekday_tie_breaking() {
    let (db, _tmp) = create_test_db().await;
    let tz = chrono_tz::Europe::Berlin;
    let now = chrono::TimeZone::with_ymd_and_hms(&tz, 2026, 10, 25, 12, 0, 0).unwrap();
    let user_id = 501;

    // Tie between Tuesday (2026-10-20) and Friday (2026-10-23): each 2 entries
    // Earlier day in the week (Dienstag) must win!
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-20 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-20 18:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-23 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-23 18:00",
        ..Default::default()
    })
    .await
    .unwrap();

    let stats = db.get_statistics_at(user_id, now).await.unwrap();
    assert_eq!(stats.most_active_weekday, Some(("Dienstag".to_string(), 2)));
}

#[tokio::test]
async fn test_get_top_locations_aggregation_tiebreaker_and_limit() {
    let (db, _tmp) = create_test_db().await;
    let user_id = 1001;

    // Empty database returns empty
    assert!(db.get_top_locations(user_id, 4).await.unwrap().is_empty());

    // Null, empty, whitespace-only locations must be ignored
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 10:00",
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 11:00",
        location: Some(""),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 12:00",
        location: Some("   "),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Zuhause": 3 entries (whitespace trimmed and grouped)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-02 10:00",
        location: Some("Zuhause"),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-03 10:00",
        location: Some("  Zuhause "),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-04 10:00",
        location: Some("Zuhause"),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Hotel": 2 entries (older max timestamp: 2026-10-06)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-05 10:00",
        location: Some("Hotel"),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-06 10:00",
        location: Some("Hotel"),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Strand": 2 entries (newer max timestamp: 2026-10-08 -> wins tiebreaker over Hotel)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-07 10:00",
        location: Some("Strand"),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-08 10:00",
        location: Some("Strand"),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Auto": 1 entry (2026-10-09)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-09 10:00",
        location: Some("Auto"),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Wald": 1 entry (2026-10-10 -> wins tiebreaker over Auto)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-10 10:00",
        location: Some("Wald"),
        ..Default::default()
    })
    .await
    .unwrap();

    let top4 = db.get_top_locations(user_id, 4).await.unwrap();
    assert_eq!(top4, vec!["Zuhause", "Strand", "Hotel", "Wald"]);

    let top2 = db.get_top_locations(user_id, 2).await.unwrap();
    assert_eq!(top2, vec!["Zuhause", "Strand"]);

    assert!(db.get_top_locations(user_id, 0).await.unwrap().is_empty());
    assert!(db.get_top_locations(user_id, -5).await.unwrap().is_empty());
}

#[tokio::test]
async fn test_get_top_partners_aggregation_tiebreaker_and_limit() {
    let (db, _tmp) = create_test_db().await;
    let user_id = 1002;

    assert!(db.get_top_partners(user_id, 4).await.unwrap().is_empty());

    // Ignored: NULL, empty, whitespace, and company='Alleine'
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 10:00",
        company: Some("Mit anderer Person"),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 11:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&[""]),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 12:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["   "]),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-01 13:00",
        company: Some("Alleine"),
        partners: &kws(&["Ignoriert"]),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Julia": 3 entries
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-02 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Julia"]),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-03 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&[" Julia "]),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-04 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Julia"]),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Alex": 2 entries (2026-10-05)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-05 09:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Alex"]),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-05 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Alex"]),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Sam": 2 entries (2026-10-07 -> newer than Alex)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-06 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Sam"]),
        ..Default::default()
    })
    .await
    .unwrap();
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-07 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Sam"]),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Mika": 1 entry (2026-10-08)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-08 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Mika"]),
        ..Default::default()
    })
    .await
    .unwrap();

    // "Lukas": 1 entry (2026-10-09 -> newer than Mika)
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-09 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["Lukas"]),
        ..Default::default()
    })
    .await
    .unwrap();

    let top4 = db.get_top_partners(user_id, 4).await.unwrap();
    assert_eq!(top4, vec!["Julia", "Sam", "Alex", "Lukas"]);

    let top2 = db.get_top_partners(user_id, 2).await.unwrap();
    assert_eq!(top2, vec!["Julia", "Sam"]);

    assert!(db.get_top_partners(user_id, 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn test_top_suggestions_strict_multi_user_isolation() {
    let (db, _tmp) = create_test_db().await;
    let user_a = 11111;
    let user_b = 22222;
    let user_c = 33333;

    // User A records
    for _ in 0..3 {
        db.add_entry(NewEntry {
            user_id: user_a,
            entry_type: "detailed",
            timestamp: "2026-10-10 10:00",
            company: Some("Mit anderer Person"),
            partners: &kws(&["PartnerA1"]),
            location: Some("OrtA1"),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    db.add_entry(NewEntry {
        user_id: user_a,
        entry_type: "detailed",
        timestamp: "2026-10-11 10:00",
        company: Some("Mit anderer Person"),
        partners: &kws(&["PartnerA2"]),
        location: Some("OrtA2"),
        ..Default::default()
    })
    .await
    .unwrap();

    // User B records (higher frequency so any missing WHERE user_id = ? would leak User B's items first)
    for _ in 0..10 {
        db.add_entry(NewEntry {
            user_id: user_b,
            entry_type: "detailed",
            timestamp: "2026-10-12 10:00",
            company: Some("Mit anderer Person"),
            partners: &kws(&["PartnerB1"]),
            location: Some("OrtB1"),
            ..Default::default()
        })
        .await
        .unwrap();
    }
    for _ in 0..5 {
        db.add_entry(NewEntry {
            user_id: user_b,
            entry_type: "detailed",
            timestamp: "2026-10-13 10:00",
            company: Some("Mit anderer Person"),
            partners: &kws(&["PartnerB2"]),
            location: Some("OrtB2"),
            ..Default::default()
        })
        .await
        .unwrap();
    }

    let locs_a = db.get_top_locations(user_a, 4).await.unwrap();
    assert_eq!(locs_a, vec!["OrtA1", "OrtA2"]);
    assert!(!locs_a.iter().any(|l| l.contains('B')));

    let partners_a = db.get_top_partners(user_a, 4).await.unwrap();
    assert_eq!(partners_a, vec!["PartnerA1", "PartnerA2"]);
    assert!(!partners_a.iter().any(|p| p.contains('B')));

    let locs_b = db.get_top_locations(user_b, 4).await.unwrap();
    assert_eq!(locs_b, vec!["OrtB1", "OrtB2"]);

    let partners_b = db.get_top_partners(user_b, 4).await.unwrap();
    assert_eq!(partners_b, vec!["PartnerB1", "PartnerB2"]);

    // User C has no entries
    assert!(db.get_top_locations(user_c, 4).await.unwrap().is_empty());
    assert!(db.get_top_partners(user_c, 4).await.unwrap().is_empty());
}

#[tokio::test]
async fn test_non_destructive_migration_preserves_existing_records_and_creates_indices() {
    use sqlx::Row;

    let temp_file = NamedTempFile::new().unwrap();
    let db_path = temp_file.path().to_str().unwrap().to_string();

    // Pre-populate an existing database without the new location/partner indices
    {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .connect(&format!("sqlite://{}", db_path))
            .await
            .unwrap();

        sqlx::query(
            r#"
            CREATE TABLE entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL,
                type TEXT NOT NULL,
                timestamp TEXT NOT NULL,
                company TEXT NULL,
                partner_name TEXT NULL,
                location TEXT NULL,
                quality INTEGER NULL,
                description TEXT NULL,
                created_at TEXT NOT NULL
            );
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            r#"
            INSERT INTO entries (user_id, type, timestamp, company, partner_name, location, quality, description, created_at)
            VALUES
                (42, 'detailed', '2026-10-01 10:00', 'Mit anderer Person', 'Anna', 'Zuhause', 9, 'Alt 1', '2026-10-01T10:00:00Z'),
                (42, 'detailed', '2026-10-02 10:00', 'Mit anderer Person', 'Anna', 'Zuhause', 8, 'Alt 2', '2026-10-02T10:00:00Z'),
                (42, 'detailed', '2026-10-03 10:00', 'Alleine', NULL, 'Hotel', 7, 'Alt 3', '2026-10-03T10:00:00Z');
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        pool.close().await;
    }

    // Re-open with Database::connect() (calls init_db)
    let db = Database::connect(&db_path).await.unwrap();

    // Existing records must still be completely intact
    let all = db.get_all_entries(42).await.unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].description.as_deref(), Some("Alt 1"));
    assert_eq!(all[2].location.as_deref(), Some("Hotel"));

    // Suggestions work immediately on preserved records
    assert_eq!(
        db.get_top_locations(42, 4).await.unwrap(),
        vec!["Zuhause", "Hotel"]
    );
    assert_eq!(db.get_top_partners(42, 4).await.unwrap(), vec!["Anna"]);

    // Verify new indices were created non-destructively
    let idx_rows = sqlx::query(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'entries';",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    let idx_names: Vec<String> = idx_rows.into_iter().map(|r| r.get("name")).collect();
    assert!(idx_names.contains(&"idx_entries_user_ts".to_string()));
    assert!(idx_names.contains(&"idx_entries_user_location".to_string()));
    assert!(idx_names.contains(&"idx_entries_user_partner".to_string()));
}

/// In-memory SQLite pool. A single connection keeps all queries on the same database.
async fn memory_pool() -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect("sqlite::memory:")
        .await
        .unwrap()
}

async fn create_memory_db() -> Database {
    let db = Database::from_pool(memory_pool().await);
    db.init_db().await.unwrap();
    db
}

async fn entries_column_names(pool: &SqlitePool) -> Vec<String> {
    use sqlx::Row;

    sqlx::query("PRAGMA table_info(entries);")
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("name"))
        .collect()
}

#[tokio::test]
async fn test_add_entry_with_keywords_round_trip() {
    let db = create_memory_db().await;
    let keywords = vec!["Entspannt".to_string(), "Romantisch".to_string()];

    let id = db
        .add_entry(NewEntry {
            user_id: 900,
            entry_type: "detailed",
            timestamp: "2026-10-19 20:00",
            company: Some("Alleine"),
            quality: Some(8),
            keywords: &keywords,
            ..Default::default()
        })
        .await
        .unwrap();

    let entry = db.get_entry_by_id(id, 900).await.unwrap().unwrap();
    assert_eq!(entry.keywords.as_deref(), Some("Entspannt, Romantisch"));
    assert_eq!(entry.quality, Some(8));

    // get_entries_page and get_all_entries select the keywords column as well
    let last = db.get_entries_page(900, 0).await.unwrap().entries;
    assert_eq!(last[0].keywords.as_deref(), Some("Entspannt, Romantisch"));
    let all = db.get_all_entries(900).await.unwrap();
    assert_eq!(all[0].keywords.as_deref(), Some("Entspannt, Romantisch"));
}

#[tokio::test]
async fn test_add_entry_without_keywords_stores_null() {
    let db = create_memory_db().await;

    let id = db
        .add_entry(NewEntry {
            user_id: 901,
            entry_type: "detailed",
            timestamp: "2026-10-19 20:00",
            ..Default::default()
        })
        .await
        .unwrap();

    let entry = db.get_entry_by_id(id, 901).await.unwrap().unwrap();
    assert_eq!(entry.keywords, None);

    // Stored as SQL NULL, not as an empty string
    let is_null: i64 = sqlx::query_scalar("SELECT keywords IS NULL FROM entries WHERE id = ?;")
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(is_null, 1);

    // A selection containing only blank items is stored as NULL too
    let blank = vec!["   ".to_string()];
    let blank_id = db
        .add_entry(NewEntry {
            user_id: 901,
            entry_type: "detailed",
            timestamp: "2026-10-19 21:00",
            keywords: &blank,
            ..Default::default()
        })
        .await
        .unwrap();
    let blank_entry = db.get_entry_by_id(blank_id, 901).await.unwrap().unwrap();
    assert_eq!(blank_entry.keywords, None);
}

#[tokio::test]
async fn test_migration_adds_keywords_column_and_init_db_is_idempotent() {
    let pool = memory_pool().await;

    // Simulate a v1.1 database: location column present, keywords column missing
    sqlx::query(
        r#"
        CREATE TABLE entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id INTEGER NOT NULL,
            type TEXT NOT NULL,
            timestamp TEXT NOT NULL,
            company TEXT NULL,
            partner_name TEXT NULL,
            location TEXT NULL,
            quality INTEGER NULL,
            description TEXT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        r#"
        INSERT INTO entries (user_id, type, timestamp, company, partner_name, location, quality, description, created_at)
        VALUES (7, 'detailed', '2026-10-01 10:00', 'Alleine', NULL, 'Zuhause', 8, 'Alt', '2026-10-01T10:00:00Z');
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();

    assert!(!entries_column_names(&pool)
        .await
        .contains(&"keywords".to_string()));

    let db = Database::from_pool(pool);
    db.init_db().await.unwrap();

    let columns = entries_column_names(db.pool()).await;
    assert_eq!(columns.iter().filter(|c| *c == "keywords").count(), 1);

    // The existing row is intact and reads back with keywords == None
    let entries = db.get_all_entries(7).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].keywords, None);
    assert_eq!(entries[0].location.as_deref(), Some("Zuhause"));
    assert_eq!(entries[0].quality, Some(8));
    assert_eq!(entries[0].description.as_deref(), Some("Alt"));

    // Running init_db() a second time changes nothing
    db.init_db().await.unwrap();
    assert_eq!(entries_column_names(db.pool()).await, columns);
    assert_eq!(db.get_all_entries(7).await.unwrap(), entries);

    // New entries with keywords work on the migrated table
    let keywords = vec!["Spontan".to_string()];
    let new_id = db
        .add_entry(NewEntry {
            user_id: 7,
            entry_type: "detailed",
            timestamp: "2026-10-02 10:00",
            keywords: &keywords,
            ..Default::default()
        })
        .await
        .unwrap();
    let fetched = db.get_entry_by_id(new_id, 7).await.unwrap().unwrap();
    assert_eq!(fetched.keywords.as_deref(), Some("Spontan"));
}

#[tokio::test]
async fn test_init_db_idempotent_on_fresh_database() {
    let db = create_memory_db().await;
    db.init_db().await.unwrap();
    db.init_db().await.unwrap();

    let columns = entries_column_names(db.pool()).await;
    assert_eq!(columns.iter().filter(|c| *c == "keywords").count(), 1);
    assert_eq!(columns.iter().filter(|c| *c == "location").count(), 1);
}

// =============================================================================
// Normalised keyword storage (entry_keywords)
// =============================================================================

fn kws(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// `(keyword, position)` rows of one entry, ordered by position.
async fn keyword_rows(pool: &SqlitePool, entry_id: i64) -> Vec<(String, i64)> {
    sqlx::query_as::<_, (String, i64)>(
        "SELECT keyword, position FROM entry_keywords WHERE entry_id = ? ORDER BY position;",
    )
    .bind(entry_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn count_rows(pool: &SqlitePool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {};", table))
        .fetch_one(pool)
        .await
        .unwrap()
}

fn rows(items: &[(&str, i64)]) -> Vec<(String, i64)> {
    items.iter().map(|(k, p)| (k.to_string(), *p)).collect()
}

#[tokio::test]
async fn test_add_entry_writes_keyword_rows_with_positions() {
    let db = create_memory_db().await;

    // Selection order is kept (not alphabetical)
    let keywords = kws(&["Romantisch", "Entspannt", "Spontan"]);
    let id = db
        .add_entry(NewEntry {
            user_id: 910,
            entry_type: "detailed",
            timestamp: "2026-10-19 20:00",
            quality: Some(9),
            keywords: &keywords,
            ..Default::default()
        })
        .await
        .unwrap();

    assert_eq!(
        keyword_rows(db.pool(), id).await,
        rows(&[("Romantisch", 0), ("Entspannt", 1), ("Spontan", 2)])
    );
    // The joined column is still written (dual-write)
    let entry = db.get_entry_by_id(id, 910).await.unwrap().unwrap();
    assert_eq!(
        entry.keywords.as_deref(),
        Some("Romantisch, Entspannt, Spontan")
    );

    // Rows are trimmed, blank items dropped and duplicates stored once
    let messy = kws(&[" Intensiv ", "", "  ", "Morgens", "Intensiv"]);
    let messy_id = db
        .add_entry(NewEntry {
            user_id: 910,
            entry_type: "detailed",
            timestamp: "2026-10-19 21:00",
            keywords: &messy,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        keyword_rows(db.pool(), messy_id).await,
        rows(&[("Intensiv", 0), ("Morgens", 1)])
    );
}

#[tokio::test]
async fn test_add_entry_without_keywords_writes_no_keyword_rows() {
    let db = create_memory_db().await;

    let simple_id = db
        .add_entry(NewEntry {
            user_id: 911,
            entry_type: "simple",
            timestamp: "2026-10-19 20:00",
            ..Default::default()
        })
        .await
        .unwrap();

    let empty: Vec<String> = Vec::new();
    let empty_id = db
        .add_entry(NewEntry {
            user_id: 911,
            entry_type: "detailed",
            timestamp: "2026-10-19 21:00",
            keywords: &empty,
            ..Default::default()
        })
        .await
        .unwrap();

    let blank = kws(&["   ", ""]);
    let blank_id = db
        .add_entry(NewEntry {
            user_id: 911,
            entry_type: "detailed",
            timestamp: "2026-10-19 22:00",
            keywords: &blank,
            ..Default::default()
        })
        .await
        .unwrap();

    for id in [simple_id, empty_id, blank_id] {
        assert!(keyword_rows(db.pool(), id).await.is_empty());
        let entry = db.get_entry_by_id(id, 911).await.unwrap().unwrap();
        assert_eq!(entry.keywords, None);
    }
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 0);
}

/// Create a database file with the exact v1.2.0 schema (no `entry_keywords` table).
async fn create_v1_2_0_database(db_path: &str) {
    let pool = SqlitePoolOptions::new()
        .connect(&format!("sqlite://{}", db_path))
        .await
        .unwrap();

    for statement in [
        r#"
        CREATE TABLE entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id INTEGER NOT NULL,
            type TEXT NOT NULL,
            timestamp TEXT NOT NULL,
            company TEXT NULL,
            partner_name TEXT NULL,
            location TEXT NULL,
            quality INTEGER NULL,
            keywords TEXT NULL,
            description TEXT NULL,
            created_at TEXT NOT NULL
        );
        "#,
        "CREATE INDEX idx_entries_user_ts ON entries (user_id, timestamp DESC, id DESC);",
        "CREATE INDEX idx_entries_user_location ON entries (user_id, location);",
        "CREATE INDEX idx_entries_user_partner ON entries (user_id, partner_name);",
        r#"
        INSERT INTO entries (id, user_id, type, timestamp, company, quality, keywords, description, created_at)
        VALUES
            (1, 1, 'detailed', '2026-10-01 10:00', 'Alleine', 9, 'Entspannt, Romantisch', 'Alt 1', '2026-10-01T10:00:00Z'),
            (2, 1, 'detailed', '2026-10-02 10:00', 'Alleine', 7, NULL, 'Ohne', '2026-10-02T10:00:00Z'),
            (3, 1, 'simple', '2026-10-03 10:00', NULL, NULL, NULL, NULL, '2026-10-03T10:00:00Z'),
            (4, 1, 'detailed', '2026-10-04 10:00', 'Alleine', 8, '', NULL, '2026-10-04T10:00:00Z'),
            (5, 1, 'detailed', '2026-10-05 10:00', 'Alleine', 6, '   ', NULL, '2026-10-05T10:00:00Z'),
            (6, 2, 'detailed', '2026-10-06 10:00', 'Alleine', 10, ' Spontan ,  , Intensiv', NULL, '2026-10-06T10:00:00Z'),
            (7, 2, 'detailed', '2026-10-07 10:00', 'Alleine', 5, 'Altes Stichwort, Entspannt, Altes Stichwort', NULL, '2026-10-07T10:00:00Z');
        "#,
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }

    pool.close().await;
}

#[tokio::test]
async fn test_v1_2_0_database_migration_backfills_keyword_rows_idempotently() {
    use sqlx::Row;

    let temp_file = NamedTempFile::new().unwrap();
    let db_path = temp_file.path().to_str().unwrap().to_string();
    create_v1_2_0_database(&db_path).await;

    let expected = vec![
        (1, rows(&[("Entspannt", 0), ("Romantisch", 1)])),
        (2, vec![]),
        (3, vec![]),
        (4, vec![]),
        (5, vec![]),
        // Split on ", ", trimmed, blank items dropped
        (6, rows(&[("Spontan", 0), ("Intensiv", 1)])),
        // Duplicates are stored once
        (7, rows(&[("Altes Stichwort", 0), ("Entspannt", 1)])),
    ];

    // First start on the v1.2.0 file creates and fills the table
    let db = Database::connect(&db_path).await.unwrap();
    for (id, expected_rows) in &expected {
        assert_eq!(
            &keyword_rows(db.pool(), *id).await,
            expected_rows,
            "entry {}",
            id
        );
    }
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 6);

    let objects: Vec<String> = sqlx::query(
        "SELECT name FROM sqlite_master WHERE name IN ('entry_keywords', 'idx_entry_keywords_keyword');",
    )
    .fetch_all(db.pool())
    .await
    .unwrap()
    .into_iter()
    .map(|r| r.get("name"))
    .collect();
    assert_eq!(objects.len(), 2);

    // The legacy column is left untouched
    let legacy = db.get_entry_by_id(6, 2).await.unwrap().unwrap();
    assert_eq!(legacy.keywords.as_deref(), Some(" Spontan ,  , Intensiv"));
    db.pool().close().await;

    // Second start on the same file creates no duplicates
    let db = Database::connect(&db_path).await.unwrap();
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 6);
    for (id, expected_rows) in &expected {
        assert_eq!(
            &keyword_rows(db.pool(), *id).await,
            expected_rows,
            "entry {}",
            id
        );
    }
    // ... and neither does a third init on the open pool
    db.init_db().await.unwrap();
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 6);

    // An entry written by v1.2.0 after a rollback (keywords column only) is
    // picked up on the next start, without touching existing rows
    sqlx::query(
        r#"
        INSERT INTO entries (id, user_id, type, timestamp, company, quality, keywords, created_at)
        VALUES (8, 1, 'detailed', '2026-10-08 10:00', 'Alleine', 9, 'Morgens', '2026-10-08T10:00:00Z');
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.pool().close().await;

    let db = Database::connect(&db_path).await.unwrap();
    assert_eq!(keyword_rows(db.pool(), 8).await, rows(&[("Morgens", 0)]));
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 7);
    assert_eq!(
        keyword_rows(db.pool(), 1).await,
        rows(&[("Entspannt", 0), ("Romantisch", 1)])
    );
}

#[tokio::test]
async fn test_backfill_on_in_memory_legacy_table_without_keyword_table() {
    // Older schema (pre-keywords): the column is added and nothing is backfilled
    let pool = memory_pool().await;
    sqlx::query(
        r#"
        CREATE TABLE entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id INTEGER NOT NULL,
            type TEXT NOT NULL,
            timestamp TEXT NOT NULL,
            company TEXT NULL,
            partner_name TEXT NULL,
            quality INTEGER NULL,
            description TEXT NULL,
            created_at TEXT NOT NULL
        );
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO entries (user_id, type, timestamp, created_at) VALUES (1, 'simple', '2026-10-01 10:00', 'x');",
    )
    .execute(&pool)
    .await
    .unwrap();

    let db = Database::from_pool(pool);
    db.init_db().await.unwrap();
    db.init_db().await.unwrap();
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 0);
}

/// Insert a detailed entry with keywords and return its ID.
async fn add_keyword_entry(db: &Database, user_id: i64, keywords: &[&str]) -> i64 {
    let keywords = kws(keywords);
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: "2026-10-19 20:00",
        keywords: &keywords,
        ..Default::default()
    })
    .await
    .unwrap()
}

/// In-memory database with foreign keys turned off, so only explicit deletes
/// can remove keyword rows (the cascade cannot hide a missing delete).
async fn create_memory_db_without_foreign_keys() -> Database {
    let db = create_memory_db().await;
    sqlx::query("PRAGMA foreign_keys = OFF;")
        .execute(db.pool())
        .await
        .unwrap();
    let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys;")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(enabled, 0);
    db
}

#[tokio::test]
async fn test_delete_entry_removes_its_keyword_rows() {
    let db = create_memory_db_without_foreign_keys().await;
    let a1 = add_keyword_entry(&db, 920, &["Entspannt", "Spontan"]).await;
    let a2 = add_keyword_entry(&db, 920, &["Entspannt"]).await;

    // Wrong user: nothing is deleted, keyword rows stay
    assert!(!db.delete_entry(a1, 999).await.unwrap());
    assert_eq!(keyword_rows(db.pool(), a1).await.len(), 2);

    assert!(db.delete_entry(a1, 920).await.unwrap());
    assert!(keyword_rows(db.pool(), a1).await.is_empty());
    assert_eq!(keyword_rows(db.pool(), a2).await, rows(&[("Entspannt", 0)]));
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 1);
}

#[tokio::test]
async fn test_delete_entries_removes_their_keyword_rows() {
    let db = create_memory_db_without_foreign_keys().await;
    let a1 = add_keyword_entry(&db, 930, &["Entspannt"]).await;
    let a2 = add_keyword_entry(&db, 930, &["Intensiv", "Spontan"]).await;
    let a3 = add_keyword_entry(&db, 930, &["Morgens"]).await;
    let b1 = add_keyword_entry(&db, 931, &["Entspannt", "Romantisch"]).await;

    // User 930 tries to delete b1 as well: only its own entries are affected
    let deleted = db.delete_entries(&[a2, a3, b1], 930).await.unwrap();
    assert_eq!(deleted, 2);

    assert!(keyword_rows(db.pool(), a2).await.is_empty());
    assert!(keyword_rows(db.pool(), a3).await.is_empty());
    assert_eq!(keyword_rows(db.pool(), a1).await, rows(&[("Entspannt", 0)]));
    assert_eq!(
        keyword_rows(db.pool(), b1).await,
        rows(&[("Entspannt", 0), ("Romantisch", 1)])
    );
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 3);
    assert!(db.get_entry_by_id(b1, 931).await.unwrap().is_some());
}

#[tokio::test]
async fn test_delete_entries_same_timestamp_deletes_only_given_id() {
    let db = create_memory_db_without_foreign_keys().await;
    let timestamp = "2026-10-19 20:00";
    let keep_keywords = kws(&["Entspannt", "Spontan"]);
    let delete_keywords = kws(&["Intensiv"]);

    let keep = db
        .add_entry(NewEntry {
            user_id: 940,
            entry_type: "detailed",
            timestamp,
            keywords: &keep_keywords,
            ..Default::default()
        })
        .await
        .unwrap();
    let delete = db
        .add_entry(NewEntry {
            user_id: 940,
            entry_type: "detailed",
            timestamp,
            keywords: &delete_keywords,
            ..Default::default()
        })
        .await
        .unwrap();

    let deleted = db.delete_entries(&[delete], 940).await.unwrap();
    assert_eq!(deleted, 1);

    assert!(db.get_entry_by_id(delete, 940).await.unwrap().is_none());
    assert!(keyword_rows(db.pool(), delete).await.is_empty());

    let remaining = db.get_entries_page(940, 0).await.unwrap().entries;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, keep);
    assert_eq!(remaining[0].timestamp, timestamp);
    assert_eq!(
        keyword_rows(db.pool(), keep).await,
        rows(&[("Entspannt", 0), ("Spontan", 1)])
    );
    assert_eq!(count_rows(db.pool(), "entries").await, 1);
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 2);
}

#[tokio::test]
async fn test_connect_enables_foreign_keys_on_every_pooled_connection() {
    let (db, _tmp) = create_test_db().await;

    // Hold several connections at once so the pool has to open new ones
    let mut connections = Vec::new();
    for _ in 0..3 {
        connections.push(db.pool().acquire().await.unwrap());
    }
    for conn in connections.iter_mut() {
        let enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys;")
            .fetch_one(&mut **conn)
            .await
            .unwrap();
        assert_eq!(enabled, 1);
    }
    drop(connections);

    // The cascade also cleans up when an entry is removed directly
    let id = add_keyword_entry(&db, 940, &["Entspannt"]).await;
    sqlx::query("DELETE FROM entries WHERE id = ?;")
        .bind(id)
        .execute(db.pool())
        .await
        .unwrap();
    assert!(keyword_rows(db.pool(), id).await.is_empty());
}

#[tokio::test]
async fn test_failed_insert_leaves_no_orphan_keyword_rows() {
    let db = create_memory_db().await;
    let keywords = kws(&["Entspannt", "Intensiv"]);

    // Validation errors happen before anything is written
    let invalid_quality = db
        .add_entry(NewEntry {
            user_id: 950,
            entry_type: "detailed",
            timestamp: "2026-10-19 20:00",
            quality: Some(11),
            keywords: &keywords,
            ..Default::default()
        })
        .await;
    assert!(matches!(invalid_quality, Err(DbError::InvalidQuality(11))));

    let invalid_type = db
        .add_entry(NewEntry {
            user_id: 950,
            entry_type: "kaputt",
            timestamp: "2026-10-19 20:00",
            keywords: &keywords,
            ..Default::default()
        })
        .await;
    assert!(matches!(invalid_type, Err(DbError::InvalidType(_))));

    assert_eq!(count_rows(db.pool(), "entries").await, 0);
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 0);

    // A failure while writing the keyword rows rolls back the whole entry
    sqlx::query(
        r#"
        CREATE TRIGGER fail_on_keyword BEFORE INSERT ON entry_keywords
        WHEN NEW.keyword = 'Kaputt'
        BEGIN
            SELECT RAISE(ABORT, 'simulated failure');
        END;
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();

    let failing = kws(&["Entspannt", "Kaputt"]);
    let res = db
        .add_entry(NewEntry {
            user_id: 950,
            entry_type: "detailed",
            timestamp: "2026-10-19 21:00",
            keywords: &failing,
            ..Default::default()
        })
        .await;
    assert!(matches!(res, Err(DbError::Sqlx(_))));
    assert_eq!(count_rows(db.pool(), "entries").await, 0);
    assert_eq!(count_rows(db.pool(), "entry_keywords").await, 0);

    // The database is still usable afterwards
    let ok_id = db
        .add_entry(NewEntry {
            user_id: 950,
            entry_type: "detailed",
            timestamp: "2026-10-19 22:00",
            keywords: &keywords,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(keyword_rows(db.pool(), ok_id).await.len(), 2);
    assert_eq!(count_rows(db.pool(), "entries").await, 1);
}

// =============================================================================
// Keyword statistics (/statistik)
// =============================================================================

fn stats_reference_time() -> chrono::DateTime<chrono_tz::Tz> {
    chrono::TimeZone::with_ymd_and_hms(&chrono_tz::Europe::Berlin, 2026, 10, 20, 12, 0, 0).unwrap()
}

/// Insert `times` detailed entries with the given quality and keywords.
async fn add_stat_entries(
    db: &Database,
    user_id: i64,
    times: usize,
    quality: Option<i64>,
    keywords: &[&str],
) {
    let keywords = kws(keywords);
    for _ in 0..times {
        db.add_entry(NewEntry {
            user_id,
            entry_type: "detailed",
            timestamp: "2026-10-10 10:00",
            quality,
            keywords: &keywords,
            ..Default::default()
        })
        .await
        .unwrap();
    }
}

fn kw_item(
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

#[tokio::test]
async fn test_keyword_statistics_ordering_tie_breaking_and_limit() {
    let db = create_memory_db().await;
    let user_id = 1200;

    add_stat_entries(&db, user_id, 4, None, &["Epsilon"]).await;
    add_stat_entries(&db, user_id, 3, Some(5), &["Alpha"]).await;
    add_stat_entries(&db, user_id, 3, Some(8), &["Beta"]).await;
    add_stat_entries(&db, user_id, 2, Some(7), &["Gamma"]).await;
    add_stat_entries(&db, user_id, 2, Some(7), &["Delta"]).await;
    add_stat_entries(&db, user_id, 1, Some(10), &["Zeta"]).await;

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();

    // Overall: (3*5 + 3*8 + 2*7 + 2*7 + 10) / 11 = 77 / 11 = 7.0
    assert_eq!(stats.avg_quality, Some(7.0));
    assert_eq!(stats.keyword_entry_count, 15);
    // count DESC, then avg quality DESC, then name ASC; limited to 5 ("Zeta" is 6th)
    assert_eq!(
        stats.top_keywords,
        vec![
            kw_item("Epsilon", 4, 27, None, None),
            kw_item("Beta", 3, 20, Some(8.0), Some(1.0)),
            kw_item("Alpha", 3, 20, Some(5.0), Some(-2.0)),
            kw_item("Delta", 2, 13, Some(7.0), Some(0.0)),
            kw_item("Gamma", 2, 13, Some(7.0), Some(0.0)),
        ]
    );

    // Same count: a keyword without quality ranks after one with quality,
    // even if its name sorts first
    let other_user = 1201;
    add_stat_entries(&db, other_user, 2, None, &["Aaa"]).await;
    add_stat_entries(&db, other_user, 2, Some(3), &["Zzz"]).await;
    let names: Vec<String> = db
        .get_statistics_at(other_user, stats_reference_time())
        .await
        .unwrap()
        .top_keywords
        .into_iter()
        .map(|item| item.name)
        .collect();
    assert_eq!(names, vec!["Zzz", "Aaa"]);
}

#[tokio::test]
async fn test_keyword_statistics_share_percentages_with_multiple_keywords() {
    let db = create_memory_db().await;
    let user_id = 1210;

    add_stat_entries(&db, user_id, 1, None, &["A", "B"]).await;
    add_stat_entries(&db, user_id, 1, None, &["A"]).await;
    add_stat_entries(&db, user_id, 1, None, &["C", "B"]).await;
    // Entries without keywords do not count towards the share
    add_stat_entries(&db, user_id, 1, Some(5), &[]).await;
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-11 10:00",
        ..Default::default()
    })
    .await
    .unwrap();

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats.total_count, 5);
    assert_eq!(stats.keyword_entry_count, 3);
    // Shares refer to entries with keywords and may add up to more than 100 %
    assert_eq!(
        stats.top_keywords,
        vec![
            kw_item("A", 2, 67, None, None),
            kw_item("B", 2, 67, None, None),
            kw_item("C", 1, 33, None, None),
        ]
    );

    // Rounding: 1/8 = 12.5 % -> 13 %, 7/8 = 87.5 % -> 88 %
    let rounding_user = 1211;
    add_stat_entries(&db, rounding_user, 7, None, &["Häufig"]).await;
    add_stat_entries(&db, rounding_user, 1, None, &["Selten"]).await;
    let shares: Vec<(String, i64)> = db
        .get_statistics_at(rounding_user, stats_reference_time())
        .await
        .unwrap()
        .top_keywords
        .into_iter()
        .map(|item| (item.name, item.share_percent))
        .collect();
    assert_eq!(
        shares,
        vec![("Häufig".to_string(), 88), ("Selten".to_string(), 13)]
    );
}

#[tokio::test]
async fn test_keyword_statistics_avg_quality_ignores_missing_quality() {
    let db = create_memory_db().await;
    let user_id = 1220;

    add_stat_entries(&db, user_id, 1, Some(10), &["Gut"]).await;
    add_stat_entries(&db, user_id, 1, None, &["Gut"]).await;
    add_stat_entries(&db, user_id, 1, Some(8), &["Gut"]).await;
    add_stat_entries(&db, user_id, 1, None, &["Leer"]).await;
    add_stat_entries(&db, user_id, 1, Some(4), &["Mau"]).await;
    add_stat_entries(&db, user_id, 1, Some(7), &["Mitte"]).await;
    add_stat_entries(&db, user_id, 1, Some(6), &[]).await;

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();

    // Overall: (10 + 8 + 4 + 7 + 6) / 5 = 7.0
    assert_eq!(stats.avg_quality, Some(7.0));
    assert_eq!(stats.keyword_entry_count, 6);
    assert_eq!(
        stats.top_keywords,
        vec![
            // (10 + 8) / 2: the entry without quality is ignored
            kw_item("Gut", 3, 50, Some(9.0), Some(2.0)),
            kw_item("Mitte", 1, 17, Some(7.0), Some(0.0)),
            kw_item("Mau", 1, 17, Some(4.0), Some(-3.0)),
            // No entry with this keyword has a quality
            kw_item("Leer", 1, 17, None, None),
        ]
    );
}

#[tokio::test]
async fn test_keyword_statistics_delta_uses_displayed_averages() {
    let db = create_memory_db().await;
    let user_id = 1221;

    // Keyword: (9 + 8 + 8) / 3 = 8.33 -> shown as 8.3
    add_stat_entries(&db, user_id, 1, Some(9), &["K"]).await;
    add_stat_entries(&db, user_id, 2, Some(8), &["K"]).await;
    // Overall: (25 + 7*7 + 6) / 11 = 80 / 11 = 7.27 -> shown as 7.3
    add_stat_entries(&db, user_id, 7, Some(7), &[]).await;
    add_stat_entries(&db, user_id, 1, Some(6), &[]).await;

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats.avg_quality, Some(7.3));
    // 8.3 - 7.3 = 1.0, matching the shown values (unrounded it would be 1.06 -> 1.1)
    assert_eq!(
        stats.top_keywords,
        vec![kw_item("K", 3, 100, Some(8.3), Some(1.0))]
    );
}

#[tokio::test]
async fn test_best_quality_keyword_respects_minimum_count() {
    let db = create_memory_db().await;
    let user_id = 1230;

    // Highest average, but used only twice
    add_stat_entries(&db, user_id, 2, Some(10), &["Selten"]).await;
    // (9 + 9 + 8) / 3 = 8.67
    add_stat_entries(&db, user_id, 2, Some(9), &["Oft"]).await;
    add_stat_entries(&db, user_id, 1, Some(8), &["Oft"]).await;
    // (9 + 9 + 8 + 8) / 4 = 8.5
    add_stat_entries(&db, user_id, 2, Some(9), &["Häufig"]).await;
    add_stat_entries(&db, user_id, 2, Some(8), &["Häufig"]).await;
    // Used most often, but never rated
    add_stat_entries(&db, user_id, 5, None, &["Ohne"]).await;

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();
    let best = stats.best_quality_keyword.expect("a keyword qualifies");
    assert_eq!(best.name, "Oft");
    assert_eq!(best.count, 3);
    assert_eq!(best.avg_quality, Some(8.7));
    assert_eq!(best.share_percent, 21); // 3 / 14 entries with keywords

    // The best keyword may lie outside the top list
    let outside_user = 1232;
    for name in ["A", "B", "C", "D", "E"] {
        add_stat_entries(&db, outside_user, 4, Some(5), &[name]).await;
    }
    add_stat_entries(&db, outside_user, 3, Some(10), &["Top"]).await;
    let outside = db
        .get_statistics_at(outside_user, stats_reference_time())
        .await
        .unwrap();
    assert!(!outside.top_keywords.iter().any(|item| item.name == "Top"));
    assert_eq!(
        outside
            .best_quality_keyword
            .map(|item| item.name)
            .as_deref(),
        Some("Top")
    );

    // Ties on the average: higher count wins ...
    let tie_count_user = 1231;
    add_stat_entries(&db, tie_count_user, 3, Some(8), &["Bravo"]).await;
    add_stat_entries(&db, tie_count_user, 3, Some(8), &["Charlie"]).await;
    add_stat_entries(&db, tie_count_user, 4, Some(8), &["Alpha"]).await;
    let tie_count = db
        .get_statistics_at(tie_count_user, stats_reference_time())
        .await
        .unwrap()
        .best_quality_keyword
        .unwrap();
    assert_eq!((tie_count.name.as_str(), tie_count.count), ("Alpha", 4));

    // ... then the name in ascending order
    let tie_name_user = 1233;
    add_stat_entries(&db, tie_name_user, 3, Some(8), &["Charlie"]).await;
    add_stat_entries(&db, tie_name_user, 3, Some(8), &["Bravo"]).await;
    let tie_name = db
        .get_statistics_at(tie_name_user, stats_reference_time())
        .await
        .unwrap()
        .best_quality_keyword
        .unwrap();
    assert_eq!(tie_name.name, "Bravo");

    // No keyword used often enough (or only without quality) -> None
    let none_user = 1234;
    add_stat_entries(&db, none_user, 2, Some(9), &["Zwei"]).await;
    add_stat_entries(&db, none_user, 4, None, &["Unbewertet"]).await;
    let none_stats = db
        .get_statistics_at(none_user, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(none_stats.top_keywords.len(), 2);
    assert_eq!(none_stats.best_quality_keyword, None);
}

#[tokio::test]
async fn test_keyword_statistics_without_keyword_data() {
    let db = create_memory_db().await;
    let user_id = 1240;

    // No entries at all
    let empty = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(empty.keyword_entry_count, 0);
    assert!(empty.top_keywords.is_empty());
    assert_eq!(empty.best_quality_keyword, None);

    // Only entries without keywords
    add_stat_entries(&db, user_id, 3, Some(8), &[]).await;
    db.add_entry(NewEntry {
        user_id,
        entry_type: "simple",
        timestamp: "2026-10-12 10:00",
        ..Default::default()
    })
    .await
    .unwrap();

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats.total_count, 4);
    assert_eq!(stats.keyword_entry_count, 0);
    assert!(stats.top_keywords.is_empty());
    assert_eq!(stats.best_quality_keyword, None);

    let text = orgasmus_tracker::utils::format_statistics_text(&stats, 2026);
    assert!(!text.contains("Stichworte"));
    assert!(!text.contains("🏆"));
}

#[tokio::test]
async fn test_keyword_statistics_exclude_other_users() {
    let db = create_memory_db().await;
    let user_a = 1250;
    let user_b = 1251;

    add_stat_entries(&db, user_a, 1, Some(5), &["Entspannt"]).await;
    add_stat_entries(&db, user_a, 1, Some(9), &[]).await;
    // Much more frequent keywords and better qualities of another user
    add_stat_entries(&db, user_b, 5, Some(10), &["Entspannt", "Geheim"]).await;

    let stats_a = db
        .get_statistics_at(user_a, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats_a.avg_quality, Some(7.0));
    assert_eq!(stats_a.keyword_entry_count, 1);
    assert_eq!(
        stats_a.top_keywords,
        vec![kw_item("Entspannt", 1, 100, Some(5.0), Some(-2.0))]
    );
    assert_eq!(stats_a.best_quality_keyword, None);

    let stats_b = db
        .get_statistics_at(user_b, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats_b.keyword_entry_count, 5);
    assert_eq!(
        stats_b.top_keywords,
        vec![
            kw_item("Entspannt", 5, 100, Some(10.0), Some(0.0)),
            kw_item("Geheim", 5, 100, Some(10.0), Some(0.0)),
        ]
    );
}

#[tokio::test]
async fn test_keyword_statistics_include_keywords_no_longer_configured() {
    let db = create_memory_db().await;
    let user_id = 1260;
    let current_config = orgasmus_tracker::config::parse_keywords("Entspannt,Spontan");

    // Saved while "Altes Stichwort" was still configured (legacy column only,
    // picked up by the backfill) and via the current code path
    sqlx::query(
        r#"
        INSERT INTO entries (user_id, type, timestamp, quality, keywords, created_at)
        VALUES
            (?, 'detailed', '2026-09-01 10:00', 9, 'Altes Stichwort, Entspannt', '2026-09-01T10:00:00Z'),
            (?, 'detailed', '2026-09-02 10:00', 7, 'Altes Stichwort', '2026-09-02T10:00:00Z');
        "#,
    )
    .bind(user_id)
    .bind(user_id)
    .execute(db.pool())
    .await
    .unwrap();
    db.init_db().await.unwrap();
    add_stat_entries(&db, user_id, 1, Some(8), &["Entspannt", "Gelöscht"]).await;

    assert!(!current_config.contains(&"Altes Stichwort".to_string()));
    assert!(!current_config.contains(&"Gelöscht".to_string()));

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats.keyword_entry_count, 3);
    assert_eq!(
        stats.top_keywords,
        vec![
            kw_item("Entspannt", 2, 67, Some(8.5), Some(0.5)),
            kw_item("Altes Stichwort", 2, 67, Some(8.0), Some(0.0)),
            kw_item("Gelöscht", 1, 33, Some(8.0), Some(0.0)),
        ]
    );
}

#[tokio::test]
async fn test_keyword_statistics_html_escaping_end_to_end() {
    let db = create_memory_db().await;
    let user_id = 1270;
    add_stat_entries(&db, user_id, 3, Some(9), &["<b>&"]).await;

    let stats = db
        .get_statistics_at(user_id, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats.top_keywords[0].name, "<b>&");

    let text = orgasmus_tracker::utils::format_statistics_text(&stats, 2026);
    assert!(text.contains("• 1. <b>&lt;b&gt;&amp;</b>: 3x · 100 % (⭐ 9.0, ±0.0)"));
    assert!(text.contains("🏆 Beste Qualität: <b>&lt;b&gt;&amp;</b> (⭐ 9.0 bei 3x)"));
    assert!(!text.contains("<b><b>&"));
}

// =============================================================================
// Custom keywords (offered in the keyword step)
// =============================================================================

/// Insert a detailed entry of `user_id` at `timestamp` with the given keywords.
async fn add_keywords_at(db: &Database, user_id: i64, timestamp: &str, keywords: &[&str]) -> i64 {
    let keywords = kws(keywords);
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp,
        keywords: &keywords,
        ..Default::default()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn test_custom_keywords_exclude_defaults_and_rank_by_count_then_recency() {
    let db = create_memory_db().await;
    let user_id = 1300;
    let defaults = kws(&["Entspannt", "Spontan"]);

    add_keywords_at(&db, user_id, "2026-10-01 10:00", &["Dusche", "Entspannt"]).await;
    add_keywords_at(&db, user_id, "2026-10-02 10:00", &["Dusche", "Abends"]).await;
    add_keywords_at(&db, user_id, "2026-10-03 10:00", &["Bett"]).await;
    add_keywords_at(&db, user_id, "2026-09-01 10:00", &["Spontan", "Alt"]).await;
    // Entries without keywords do not matter
    add_keywords_at(&db, user_id, "2026-10-04 10:00", &[]).await;

    // Most used first, then most recently used, then by name
    assert_eq!(
        db.get_custom_keywords(user_id, &defaults, 10)
            .await
            .unwrap(),
        kws(&["Dusche", "Bett", "Abends", "Alt"])
    );
    assert_eq!(
        db.get_custom_keywords(user_id, &defaults, 2).await.unwrap(),
        kws(&["Dusche", "Bett"])
    );
    assert!(db
        .get_custom_keywords(user_id, &defaults, 0)
        .await
        .unwrap()
        .is_empty());

    // Without default keywords every saved keyword is a custom keyword
    assert_eq!(
        db.get_custom_keywords(user_id, &[], 10).await.unwrap(),
        kws(&["Dusche", "Bett", "Abends", "Entspannt", "Alt", "Spontan"])
    );
}

#[tokio::test]
async fn test_custom_keywords_ignore_case_variants_of_defaults_and_each_other() {
    let db = create_memory_db().await;
    let user_id = 1310;
    let defaults = kws(&["Entspannt", "Übermütig"]);

    add_keywords_at(
        &db,
        user_id,
        "2026-10-01 10:00",
        &["entspannt", "ÜBERMÜTIG", "dusche"],
    )
    .await;
    add_keywords_at(&db, user_id, "2026-10-02 10:00", &["Dusche"]).await;
    add_keywords_at(&db, user_id, "2026-10-03 10:00", &["Dusche"]).await;

    // "Dusche" (2x) ranks above its case variant "dusche" (1x), which is left
    // out; the case variants of the default keywords are left out as well
    assert_eq!(
        db.get_custom_keywords(user_id, &defaults, 10)
            .await
            .unwrap(),
        kws(&["Dusche"])
    );
}

#[tokio::test]
async fn test_custom_keywords_never_include_other_users_keywords() {
    let db = create_memory_db().await;
    let user_a = 1320;
    let user_b = 1321;
    let user_without_entries = 1322;
    let defaults = kws(&["Entspannt"]);

    add_keywords_at(&db, user_a, "2026-10-01 10:00", &["Dusche", "Entspannt"]).await;
    // Another user's keywords: more frequent, more recent, one with the same name
    for day in 2..=9 {
        add_keywords_at(
            &db,
            user_b,
            &format!("2026-10-0{} 10:00", day),
            &["Geheim B", "Dusche", "Hotel B"],
        )
        .await;
    }

    assert_eq!(
        db.get_custom_keywords(user_a, &defaults, 10).await.unwrap(),
        kws(&["Dusche"])
    );
    assert_eq!(
        db.get_custom_keywords(user_b, &defaults, 10).await.unwrap(),
        kws(&["Dusche", "Geheim B", "Hotel B"])
    );
    // A user without entries gets nothing, however large the limit
    assert!(db
        .get_custom_keywords(user_without_entries, &defaults, 100)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn test_custom_keyword_ranking_ignores_other_users() {
    let db = create_memory_db().await;
    let user_a = 1330;
    let user_b = 1331;

    add_keywords_at(&db, user_a, "2026-10-01 10:00", &["Bad"]).await;
    add_keywords_at(&db, user_a, "2026-10-02 10:00", &["Bad"]).await;
    add_keywords_at(&db, user_a, "2026-10-03 10:00", &["Dusche"]).await;
    // Another user's uses of "Dusche" must not move it above "Bad" for user A
    for _ in 0..10 {
        add_keywords_at(&db, user_b, "2026-10-05 10:00", &["Dusche"]).await;
    }

    assert_eq!(
        db.get_custom_keywords(user_a, &[], 10).await.unwrap(),
        kws(&["Bad", "Dusche"])
    );
    // Only one of user A's keywords fits: it is user A's most used one
    assert_eq!(
        db.get_custom_keywords(user_a, &[], 1).await.unwrap(),
        kws(&["Bad"])
    );
}

#[tokio::test]
async fn test_custom_keywords_ignore_deleted_entries_and_orphan_rows() {
    // Without the foreign key cascade, only the explicit deletes and the join
    // keep removed or orphaned keyword rows out of the result
    let db = create_memory_db_without_foreign_keys().await;
    let user_a = 1340;
    let user_b = 1341;

    let a1 = add_keywords_at(&db, user_a, "2026-10-01 10:00", &["Dusche"]).await;
    let a2 = add_keywords_at(&db, user_a, "2026-10-02 10:00", &["Bad"]).await;
    add_keywords_at(&db, user_b, "2026-10-03 10:00", &["Geheim B"]).await;

    // A keyword row whose entry does not exist (e.g. left behind by an older version)
    sqlx::query(
        "INSERT INTO entry_keywords (entry_id, keyword, position) VALUES (9999, 'Verwaist', 0);",
    )
    .execute(db.pool())
    .await
    .unwrap();

    assert_eq!(
        db.get_custom_keywords(user_a, &[], 10).await.unwrap(),
        kws(&["Bad", "Dusche"])
    );

    // Another user cannot delete user A's entry
    assert!(!db.delete_entry(a1, user_b).await.unwrap());
    assert_eq!(db.delete_entries(&[a2], user_a).await.unwrap(), 1);

    assert_eq!(
        db.get_custom_keywords(user_a, &[], 10).await.unwrap(),
        kws(&["Dusche"])
    );
    assert_eq!(
        db.get_custom_keywords(user_b, &[], 10).await.unwrap(),
        kws(&["Geheim B"])
    );
    for user_id in [user_a, user_b, 0, 9999] {
        let custom = db.get_custom_keywords(user_id, &[], 100).await.unwrap();
        assert!(!custom.contains(&"Verwaist".to_string()), "{}", user_id);
    }
}

#[tokio::test]
async fn test_custom_keywords_from_backfilled_legacy_entries_stay_per_user() {
    let db = create_memory_db().await;
    let user_a = 1350;
    let user_b = 1351;

    // Entries saved by v1.2.0 only have the legacy keywords column; the
    // backfill in init_db links each keyword row to its own entry
    sqlx::query(
        r#"
        INSERT INTO entries (user_id, type, timestamp, keywords, created_at)
        VALUES
            (?, 'detailed', '2026-09-01 10:00', 'Alt A, Entspannt', '2026-09-01T10:00:00Z'),
            (?, 'detailed', '2026-09-02 10:00', 'Alt B', '2026-09-02T10:00:00Z');
        "#,
    )
    .bind(user_a)
    .bind(user_b)
    .execute(db.pool())
    .await
    .unwrap();
    db.init_db().await.unwrap();

    let defaults = kws(&["Entspannt"]);
    assert_eq!(
        db.get_custom_keywords(user_a, &defaults, 10).await.unwrap(),
        kws(&["Alt A"])
    );
    assert_eq!(
        db.get_custom_keywords(user_b, &defaults, 10).await.unwrap(),
        kws(&["Alt B"])
    );
}

// =============================================================================
// Several partners per entry (entry_partners)
// =============================================================================

/// `(name, position)` partner rows of one entry, ordered by position.
async fn partner_rows(pool: &SqlitePool, entry_id: i64) -> Vec<(String, i64)> {
    sqlx::query_as::<_, (String, i64)>(
        "SELECT name, position FROM entry_partners WHERE entry_id = ? ORDER BY position;",
    )
    .bind(entry_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

/// Insert a detailed entry "Mit anderer Person" with `partners` and return its ID.
async fn add_partner_entry(
    db: &Database,
    user_id: i64,
    timestamp: &str,
    partners: &[&str],
    quality: Option<i64>,
) -> i64 {
    let partners = kws(partners);
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp,
        company: Some("Mit anderer Person"),
        partners: &partners,
        quality,
        ..Default::default()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn test_add_entry_with_several_partners_writes_joined_column_and_rows() {
    let db = create_memory_db().await;

    // Selection order is kept; rows are trimmed, blanks dropped, duplicates stored once
    let id = add_partner_entry(
        &db,
        960,
        "2026-10-19 20:00",
        &["Julia", " Alex ", "", "   ", "Julia", "Sam"],
        Some(9),
    )
    .await;

    assert_eq!(
        partner_rows(db.pool(), id).await,
        rows(&[("Julia", 0), ("Alex", 1), ("Sam", 2)])
    );
    let entry = db.get_entry_by_id(id, 960).await.unwrap().unwrap();
    assert_eq!(entry.partner_name.as_deref(), Some("Julia, Alex, Sam"));

    // One person: the column holds just the name, as before
    let single = add_partner_entry(&db, 960, "2026-10-19 21:00", &["Julia"], None).await;
    let entry = db.get_entry_by_id(single, 960).await.unwrap().unwrap();
    assert_eq!(entry.partner_name.as_deref(), Some("Julia"));
    assert_eq!(partner_rows(db.pool(), single).await, rows(&[("Julia", 0)]));

    // /liste and the CSV export show all persons
    let all = db.get_all_entries(960).await.unwrap();
    let page = db.get_entries_page(960, 0).await.unwrap();
    let list = orgasmus_tracker::utils::format_entries_list_text(&page);
    assert!(list.contains("👥 Begleitung: Mit Julia, Alex, Sam"));
    let csv = String::from_utf8(orgasmus_tracker::utils::generate_csv_export(&all)).unwrap();
    assert!(csv.contains(";Mit anderer Person;Julia, Alex, Sam;"));
}

#[tokio::test]
async fn test_add_entry_without_partners_writes_null_and_no_rows() {
    let db = create_memory_db().await;

    let simple_id = db
        .add_entry(NewEntry {
            user_id: 961,
            entry_type: "simple",
            timestamp: "2026-10-19 20:00",
            ..Default::default()
        })
        .await
        .unwrap();
    let empty_id = add_partner_entry(&db, 961, "2026-10-19 21:00", &[], None).await;
    let blank_id = add_partner_entry(&db, 961, "2026-10-19 22:00", &["  ", ""], None).await;

    for id in [simple_id, empty_id, blank_id] {
        assert!(partner_rows(db.pool(), id).await.is_empty());
        let entry = db.get_entry_by_id(id, 961).await.unwrap().unwrap();
        assert_eq!(entry.partner_name, None);
    }
    assert_eq!(count_rows(db.pool(), "entry_partners").await, 0);
}

#[tokio::test]
async fn test_top_partners_count_every_person_of_an_entry() {
    let db = create_memory_db().await;
    let user = 962;

    // A threesome counts for both persons
    add_partner_entry(&db, user, "2026-10-01 10:00", &["Julia", "Alex"], None).await;
    add_partner_entry(&db, user, "2026-10-02 10:00", &["Alex"], None).await;
    add_partner_entry(
        &db,
        user,
        "2026-10-03 10:00",
        &["Sam", "Alex", "Julia"],
        None,
    )
    .await;
    add_partner_entry(&db, user, "2026-10-04 10:00", &["Mika"], None).await;
    // A case variant is not offered as a second person
    add_partner_entry(&db, user, "2026-10-05 10:00", &["julia"], None).await;

    // Alex 3, Julia 2, then by recency: julia (dropped), Mika, Sam
    assert_eq!(
        db.get_top_partners(user, 10).await.unwrap(),
        kws(&["Alex", "Julia", "Mika", "Sam"])
    );
    assert_eq!(
        db.get_top_partners(user, 2).await.unwrap(),
        kws(&["Alex", "Julia"])
    );
    assert!(db.get_top_partners(user, 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn test_top_partners_never_include_or_rank_by_other_users() {
    let db = create_memory_db().await;
    let user_a = 963;
    let user_b = 964;

    // User A: Julia (older), Alex (newer), once each
    add_partner_entry(&db, user_a, "2026-10-01 10:00", &["Julia"], None).await;
    add_partner_entry(&db, user_a, "2026-10-02 10:00", &["Alex"], None).await;

    // User B uses Julia much more often, together with a person A never had
    for day in 3..8 {
        let ts = format!("2026-10-0{} 10:00", day);
        add_partner_entry(&db, user_b, &ts, &["Julia", "NurB"], None).await;
    }

    // Without the user filter, Julia would rank first and NurB would show up
    assert_eq!(
        db.get_top_partners(user_a, 10).await.unwrap(),
        kws(&["Alex", "Julia"])
    );
    assert_eq!(
        db.get_top_partners(user_b, 10).await.unwrap(),
        kws(&["Julia", "NurB"])
    );
    assert!(db.get_top_partners(965, 10).await.unwrap().is_empty());

    // Statistics are per user as well
    let stats_a = db
        .get_statistics_at(user_a, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(
        stats_a
            .top_partners
            .iter()
            .map(|p| (p.name.as_str(), p.count))
            .collect::<Vec<_>>(),
        vec![("Alex", 1), ("Julia", 1)]
    );
}

#[tokio::test]
async fn test_top_partners_ignore_alone_entries_deleted_entries_and_orphan_rows() {
    let db = create_memory_db_without_foreign_keys().await;
    let user = 966;

    add_partner_entry(&db, user, "2026-10-01 10:00", &["Julia"], None).await;
    let deleted = add_partner_entry(&db, user, "2026-10-02 10:00", &["Gelöscht"], None).await;
    assert!(db.delete_entry(deleted, user).await.unwrap());

    // Entries marked "Alleine" never offer a person
    let alone = kws(&["Emma"]);
    db.add_entry(NewEntry {
        user_id: user,
        entry_type: "detailed",
        timestamp: "2026-10-03 10:00",
        company: Some("Alleine"),
        partners: &alone,
        ..Default::default()
    })
    .await
    .unwrap();

    // A leftover row without an entry is never read
    sqlx::query(
        "INSERT INTO entry_partners (entry_id, name, position) VALUES (9999, 'Verwaist', 0);",
    )
    .execute(db.pool())
    .await
    .unwrap();

    assert_eq!(
        db.get_top_partners(user, 10).await.unwrap(),
        kws(&["Julia"])
    );
}

#[tokio::test]
async fn test_statistics_top_partners_count_every_person_with_quality() {
    let db = create_memory_db().await;
    let user = 967;

    add_partner_entry(&db, user, "2026-10-01 10:00", &["Julia", "Alex"], Some(10)).await;
    add_partner_entry(&db, user, "2026-10-02 10:00", &["Julia"], Some(6)).await;
    add_partner_entry(
        &db,
        user,
        "2026-10-03 10:00",
        &["Sam", "Alex", "Julia"],
        Some(8),
    )
    .await;
    add_partner_entry(&db, user, "2026-10-04 10:00", &["Mika"], Some(9)).await;

    let stats = db
        .get_statistics_at(user, stats_reference_time())
        .await
        .unwrap();

    // Each entry still counts once as "Mit anderer Person"
    assert_eq!(stats.count_partner, 4);
    // Julia: 10, 6, 8 -> 8.0; Alex: 10, 8 -> 9.0; then Mika (9.0) before Sam (8.0)
    assert_eq!(
        stats.top_partners,
        vec![
            RankedStatItem {
                name: "Julia".to_string(),
                count: 3,
                avg_quality: Some(8.0),
            },
            RankedStatItem {
                name: "Alex".to_string(),
                count: 2,
                avg_quality: Some(9.0),
            },
            RankedStatItem {
                name: "Mika".to_string(),
                count: 1,
                avg_quality: Some(9.0),
            },
        ]
    );
}

#[tokio::test]
async fn test_delete_entries_removes_their_partner_rows() {
    let db = create_memory_db_without_foreign_keys().await;
    let a1 = add_partner_entry(&db, 968, "2026-10-01 10:00", &["Julia", "Alex"], None).await;
    let a2 = add_partner_entry(&db, 968, "2026-10-02 10:00", &["Sam"], None).await;
    let a3 = add_partner_entry(&db, 968, "2026-10-03 10:00", &["Julia"], None).await;
    let b1 = add_partner_entry(&db, 969, "2026-10-04 10:00", &["Julia", "Mika"], None).await;

    // Wrong user: nothing is deleted, partner rows stay
    assert!(!db.delete_entry(a1, 999).await.unwrap());
    assert_eq!(partner_rows(db.pool(), a1).await.len(), 2);

    assert!(db.delete_entry(a1, 968).await.unwrap());
    assert!(partner_rows(db.pool(), a1).await.is_empty());

    // User 968 tries to delete b1 as well: only its own entries are affected
    assert_eq!(db.delete_entries(&[a2, b1], 968).await.unwrap(), 1);
    assert!(partner_rows(db.pool(), a2).await.is_empty());
    assert_eq!(partner_rows(db.pool(), a3).await, rows(&[("Julia", 0)]));
    assert_eq!(
        partner_rows(db.pool(), b1).await,
        rows(&[("Julia", 0), ("Mika", 1)])
    );
    assert_eq!(count_rows(db.pool(), "entry_partners").await, 3);
}

#[tokio::test]
async fn test_failed_partner_insert_rolls_back_the_entry() {
    let db = create_memory_db().await;
    sqlx::query(
        r#"
        CREATE TRIGGER fail_on_partner BEFORE INSERT ON entry_partners
        WHEN NEW.name = 'Kaputt'
        BEGIN
            SELECT RAISE(ABORT, 'simulated failure');
        END;
        "#,
    )
    .execute(db.pool())
    .await
    .unwrap();

    let failing = kws(&["Julia", "Kaputt"]);
    let res = db
        .add_entry(NewEntry {
            user_id: 970,
            entry_type: "detailed",
            timestamp: "2026-10-19 21:00",
            company: Some("Mit anderer Person"),
            partners: &failing,
            ..Default::default()
        })
        .await;
    assert!(matches!(res, Err(DbError::Sqlx(_))));
    assert_eq!(count_rows(db.pool(), "entries").await, 0);
    assert_eq!(count_rows(db.pool(), "entry_partners").await, 0);
}

/// Create a database file with the v1.3.0 schema (no `entry_partners` table)
/// and entries saved by that version: one free-text partner name each.
async fn create_v1_3_0_database(db_path: &str) {
    let pool = SqlitePoolOptions::new()
        .connect(&format!("sqlite://{}", db_path))
        .await
        .unwrap();

    for statement in [
        r#"
        CREATE TABLE entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id INTEGER NOT NULL,
            type TEXT NOT NULL,
            timestamp TEXT NOT NULL,
            company TEXT NULL,
            partner_name TEXT NULL,
            location TEXT NULL,
            quality INTEGER NULL,
            keywords TEXT NULL,
            description TEXT NULL,
            created_at TEXT NOT NULL
        );
        "#,
        r#"
        CREATE TABLE entry_keywords (
            entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
            keyword  TEXT NOT NULL,
            position INTEGER NOT NULL,
            PRIMARY KEY (entry_id, keyword)
        );
        "#,
        r#"
        INSERT INTO entries (id, user_id, type, timestamp, company, partner_name, quality, created_at)
        VALUES
            (1, 1, 'detailed', '2026-10-01 10:00', 'Mit anderer Person', 'Julia', 9, 'x'),
            (2, 1, 'detailed', '2026-10-02 10:00', 'Mit anderer Person', ' Julia ', 7, 'x'),
            (3, 1, 'detailed', '2026-10-03 10:00', 'Mit anderer Person', 'Julia, Alex', 8, 'x'),
            (4, 1, 'detailed', '2026-10-04 10:00', 'Mit anderer Person', '', NULL, 'x'),
            (5, 1, 'detailed', '2026-10-05 10:00', 'Mit anderer Person', '   ', NULL, 'x'),
            (6, 1, 'detailed', '2026-10-06 10:00', 'Mit anderer Person', NULL, NULL, 'x'),
            (7, 1, 'detailed', '2026-10-07 10:00', 'Alleine', 'Emma', NULL, 'x'),
            (8, 2, 'detailed', '2026-10-08 10:00', 'Mit anderer Person', 'Sam', 10, 'x'),
            (9, 1, 'simple', '2026-10-09 10:00', NULL, NULL, NULL, 'x');
        "#,
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }

    pool.close().await;
}

#[tokio::test]
async fn test_v1_3_0_database_migration_backfills_partner_rows_idempotently() {
    let temp_file = NamedTempFile::new().unwrap();
    let db_path = temp_file.path().to_str().unwrap().to_string();
    create_v1_3_0_database(&db_path).await;

    let db = Database::connect(&db_path).await.unwrap();

    // One row per entry with a name, trimmed. A legacy name with a comma was
    // typed as one person and stays one person.
    assert_eq!(partner_rows(db.pool(), 1).await, rows(&[("Julia", 0)]));
    assert_eq!(partner_rows(db.pool(), 2).await, rows(&[("Julia", 0)]));
    assert_eq!(
        partner_rows(db.pool(), 3).await,
        rows(&[("Julia, Alex", 0)])
    );
    for id in [4, 5, 6, 9] {
        assert!(partner_rows(db.pool(), id).await.is_empty(), "entry {}", id);
    }
    assert_eq!(partner_rows(db.pool(), 7).await, rows(&[("Emma", 0)]));
    assert_eq!(partner_rows(db.pool(), 8).await, rows(&[("Sam", 0)]));
    assert_eq!(count_rows(db.pool(), "entry_partners").await, 5);

    // The stored entries are unchanged
    let entry = db.get_entry_by_id(2, 1).await.unwrap().unwrap();
    assert_eq!(entry.partner_name.as_deref(), Some(" Julia "));

    // Suggestions and statistics work right away, per user, without "Alleine"
    assert_eq!(
        db.get_top_partners(1, 10).await.unwrap(),
        kws(&["Julia", "Julia, Alex"])
    );
    assert_eq!(db.get_top_partners(2, 10).await.unwrap(), kws(&["Sam"]));
    let stats = db
        .get_statistics_at(1, stats_reference_time())
        .await
        .unwrap();
    assert_eq!(stats.top_partners[0].name, "Julia");
    assert_eq!(stats.top_partners[0].count, 2);
    assert_eq!(stats.top_partners[0].avg_quality, Some(8.0));

    // Running the migration again adds nothing
    db.pool().close().await;
    let db = Database::connect(&db_path).await.unwrap();
    assert_eq!(count_rows(db.pool(), "entry_partners").await, 5);

    // A new entry with several persons, and an entry written by an older
    // version after a rollback (only the column): only the latter is backfilled
    let new_id = add_partner_entry(&db, 1, "2026-10-10 10:00", &["Alex", "Mika"], None).await;
    sqlx::query(
        "INSERT INTO entries (id, user_id, type, timestamp, company, partner_name, created_at) \
         VALUES (20, 1, 'detailed', '2026-10-11 10:00', 'Mit anderer Person', 'Lena', 'x');",
    )
    .execute(db.pool())
    .await
    .unwrap();
    db.pool().close().await;

    let db = Database::connect(&db_path).await.unwrap();
    assert_eq!(
        partner_rows(db.pool(), new_id).await,
        rows(&[("Alex", 0), ("Mika", 1)])
    );
    assert_eq!(partner_rows(db.pool(), 20).await, rows(&[("Lena", 0)]));
    assert_eq!(count_rows(db.pool(), "entry_partners").await, 8);
}
