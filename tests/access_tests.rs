//! Unit tests of the user management (database) and the admin views.

use orgasmus_tracker::access::{
    Access, RequestOutcome, StatusChange, UserCounts, UserOverview, UserProfile, UserStatus,
};
use orgasmus_tracker::admin::{
    confirmed_admin_delete_target, format_admin_menu, format_request_notification, page_count,
    render_delete_step1, render_delete_step2, render_user_detail, render_user_list,
    user_button_label, AdminAction, UserListKind, ADMIN_PAGE_SIZE,
};
use orgasmus_tracker::database::Database;
use orgasmus_tracker::handlers::{Command, State};
use orgasmus_tracker::models::NewEntry;
use teloxide::types::{InlineKeyboardButtonKind, InlineKeyboardMarkup};
use teloxide::utils::command::BotCommands;
use tempfile::NamedTempFile;

async fn create_db() -> (Database, NamedTempFile) {
    let file = NamedTempFile::new().unwrap();
    let db = Database::connect(file.path().to_str().unwrap())
        .await
        .unwrap();
    (db, file)
}

fn profile(first: &str, username: Option<&str>) -> UserProfile {
    UserProfile {
        first_name: Some(first.to_string()),
        last_name: None,
        username: username.map(str::to_string),
    }
}

async fn add_entry(db: &Database, user_id: i64, ts: &str) -> i64 {
    db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: ts,
        location: Some("Geheim"),
        keywords: &["Wort".to_string()],
        partners: &["Person".to_string()],
        description: Some("Notiz"),
        quality: Some(8),
        ..Default::default()
    })
    .await
    .unwrap()
}

fn buttons(markup: &InlineKeyboardMarkup) -> Vec<(String, String)> {
    markup
        .inline_keyboard
        .iter()
        .flatten()
        .map(|b| match &b.kind {
            InlineKeyboardButtonKind::CallbackData(d) => (b.text.clone(), d.clone()),
            _ => (b.text.clone(), String::new()),
        })
        .collect()
}

// =============================================================================
// Access levels
// =============================================================================

#[test]
fn access_resolution_matrix() {
    use UserStatus::*;
    // Admins from the configuration always have full access
    for status in [
        None,
        Some(Pending),
        Some(Approved),
        Some(Paused),
        Some(Rejected),
    ] {
        assert_eq!(Access::resolve(true, status), Access::Admin);
    }
    assert_eq!(Access::resolve(false, None), Access::Unknown);
    assert_eq!(Access::resolve(false, Some(Pending)), Access::Pending);
    assert_eq!(Access::resolve(false, Some(Approved)), Access::Approved);
    assert_eq!(Access::resolve(false, Some(Paused)), Access::Paused);
    assert_eq!(Access::resolve(false, Some(Rejected)), Access::Rejected);

    let can_read: Vec<Access> = [
        Access::Admin,
        Access::Approved,
        Access::Paused,
        Access::Pending,
        Access::Rejected,
        Access::Unknown,
    ]
    .into_iter()
    .filter(|a| a.can_read())
    .collect();
    assert_eq!(
        can_read,
        vec![Access::Admin, Access::Approved, Access::Paused]
    );
    assert!(Access::Admin.can_write());
    assert!(Access::Approved.can_write());
    assert!(!Access::Paused.can_write());
    assert!(!Access::Unknown.can_write());
    assert!(Access::Admin.is_admin());
    assert!(!Access::Approved.is_admin());
}

#[test]
fn user_status_roundtrip() {
    for s in [
        UserStatus::Pending,
        UserStatus::Approved,
        UserStatus::Paused,
        UserStatus::Rejected,
    ] {
        assert_eq!(UserStatus::parse(s.as_str()), Some(s));
    }
    assert_eq!(UserStatus::parse("admin"), None);
}

#[test]
fn profile_display() {
    let p = UserProfile {
        first_name: Some("Max".into()),
        last_name: Some("Muster".into()),
        username: Some("max".into()),
    };
    assert_eq!(p.display_name(), "Max Muster");
    assert_eq!(p.display_username(), "@max");
    let empty = UserProfile::default();
    assert_eq!(empty.display_name(), "Unbekannt");
    assert_eq!(empty.display_username(), "–");
}

#[test]
fn admin_command_is_parsed() {
    assert_eq!(Command::parse("/admin", "bot").unwrap(), Command::Admin);
}

// =============================================================================
// Database
// =============================================================================

#[tokio::test]
async fn access_request_lifecycle() {
    let (db, _f) = create_db().await;
    let p = profile("Alice", Some("alice"));

    assert_eq!(db.get_user(1).await.unwrap(), None);
    assert_eq!(
        db.create_access_request(1, &p).await.unwrap(),
        RequestOutcome::Created
    );
    let user = db.get_user(1).await.unwrap().unwrap();
    assert_eq!(user.status, UserStatus::Pending);
    assert_eq!(user.profile, p);

    // A second request changes nothing
    assert_eq!(
        db.create_access_request(1, &profile("Other", None))
            .await
            .unwrap(),
        RequestOutcome::Existing(UserStatus::Pending)
    );
    assert_eq!(db.get_user(1).await.unwrap().unwrap().profile, p);

    // Reject: no new request possible
    assert_eq!(
        db.change_user_status(1, &[UserStatus::Pending], UserStatus::Rejected)
            .await
            .unwrap(),
        StatusChange::Changed
    );
    assert_eq!(
        db.create_access_request(1, &p).await.unwrap(),
        RequestOutcome::Existing(UserStatus::Rejected)
    );
    assert_eq!(
        db.get_user(1).await.unwrap().unwrap().status,
        UserStatus::Rejected
    );
}

#[tokio::test]
async fn status_changes_only_from_allowed_states() {
    let (db, _f) = create_db().await;
    db.create_access_request(1, &UserProfile::default())
        .await
        .unwrap();

    // Pausing a pending user is not possible
    assert_eq!(
        db.change_user_status(1, &[UserStatus::Approved], UserStatus::Paused)
            .await
            .unwrap(),
        StatusChange::NotApplicable(UserStatus::Pending)
    );
    assert_eq!(
        db.change_user_status(1, &[UserStatus::Pending], UserStatus::Approved)
            .await
            .unwrap(),
        StatusChange::Changed
    );
    // A second decision on the same request fails
    assert_eq!(
        db.change_user_status(1, &[UserStatus::Pending], UserStatus::Rejected)
            .await
            .unwrap(),
        StatusChange::NotApplicable(UserStatus::Approved)
    );
    assert_eq!(
        db.change_user_status(1, &[UserStatus::Approved], UserStatus::Paused)
            .await
            .unwrap(),
        StatusChange::Changed
    );
    assert_eq!(
        db.change_user_status(1, &[UserStatus::Paused], UserStatus::Approved)
            .await
            .unwrap(),
        StatusChange::Changed
    );
    assert_eq!(
        db.change_user_status(99, &[UserStatus::Paused], UserStatus::Approved)
            .await
            .unwrap(),
        StatusChange::NotFound
    );
    assert_eq!(
        db.change_user_status(1, &[], UserStatus::Paused)
            .await
            .unwrap(),
        StatusChange::NotApplicable(UserStatus::Approved)
    );
}

#[tokio::test]
async fn invalid_status_is_rejected_by_the_database() {
    let (db, _f) = create_db().await;
    let result = sqlx::query(
        "INSERT INTO users (user_id, status, created_at, status_changed_at) VALUES (1, 'admin', 'x', 'x')",
    )
    .execute(db.pool())
    .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn profile_updates_only_for_registered_users() {
    let (db, _f) = create_db().await;
    // Unknown users are never stored by just writing to the bot
    assert!(!db
        .update_user_profile(5, &profile("Neu", None))
        .await
        .unwrap());
    assert_eq!(db.get_user(5).await.unwrap(), None);

    db.create_access_request(5, &profile("Alt", Some("alt")))
        .await
        .unwrap();
    assert!(db
        .update_user_profile(5, &profile("Neu", Some("neu")))
        .await
        .unwrap());
    // Unchanged profile: no write
    assert!(!db
        .update_user_profile(5, &profile("Neu", Some("neu")))
        .await
        .unwrap());
    let user = db.get_user(5).await.unwrap().unwrap();
    assert_eq!(user.profile.first_name.as_deref(), Some("Neu"));
    assert_eq!(user.profile.username.as_deref(), Some("neu"));
    // Clearing the username is stored too
    db.update_user_profile(5, &profile("Neu", None))
        .await
        .unwrap();
    assert_eq!(
        db.get_user(5).await.unwrap().unwrap().profile.username,
        None
    );
}

#[tokio::test]
async fn sync_admins_registers_and_approves_admins() {
    let (db, _f) = create_db().await;
    db.create_access_request(1, &UserProfile::default())
        .await
        .unwrap();
    db.change_user_status(1, &[UserStatus::Pending], UserStatus::Rejected)
        .await
        .unwrap();

    db.sync_admins(&[1, 2].into_iter().collect()).await.unwrap();
    assert_eq!(
        db.get_user(1).await.unwrap().unwrap().status,
        UserStatus::Approved
    );
    assert_eq!(
        db.get_user(2).await.unwrap().unwrap().status,
        UserStatus::Approved
    );
    // Idempotent
    db.sync_admins(&[1, 2].into_iter().collect()).await.unwrap();
    assert_eq!(
        db.count_users_by_status().await.unwrap(),
        UserCounts {
            approved: 2,
            ..Default::default()
        }
    );
}

#[tokio::test]
async fn overview_contains_only_count_and_last_entry() {
    let (db, _f) = create_db().await;
    db.create_access_request(1, &profile("Alice", Some("alice")))
        .await
        .unwrap();
    db.change_user_status(1, &[UserStatus::Pending], UserStatus::Approved)
        .await
        .unwrap();
    db.create_access_request(2, &profile("bob", None))
        .await
        .unwrap();
    add_entry(&db, 1, "2026-12-01 10:00").await;
    add_entry(&db, 1, "2026-12-03 22:15").await;
    add_entry(&db, 1, "2026-11-20 08:00").await;
    // Entries of an unregistered ID never show up
    add_entry(&db, 77, "2026-12-05 08:00").await;

    let users = db
        .list_user_overviews(UserListKind::Users.statuses())
        .await
        .unwrap();
    assert_eq!(users.len(), 1);
    assert_eq!(
        users[0],
        UserOverview {
            user_id: 1,
            profile: profile("Alice", Some("alice")),
            status: UserStatus::Approved,
            entry_count: 3,
            last_entry: Some("2026-12-03 22:15".to_string()),
        }
    );

    let requests = db
        .list_user_overviews(UserListKind::Requests.statuses())
        .await
        .unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].user_id, 2);
    assert_eq!(requests[0].entry_count, 0);
    assert_eq!(requests[0].last_entry, None);

    assert_eq!(db.get_user_overview(1).await.unwrap().unwrap(), users[0]);
    assert_eq!(db.get_user_overview(77).await.unwrap(), None);
    assert!(db.list_user_overviews(&[]).await.unwrap().is_empty());

    assert_eq!(
        db.count_users_by_status().await.unwrap(),
        UserCounts {
            approved: 1,
            pending: 1,
            ..Default::default()
        }
    );
}

#[tokio::test]
async fn overview_is_sorted_by_entry_count_then_name() {
    let (db, _f) = create_db().await;
    // 10 vs. 2 entries: the count is compared as a number, not as text
    for (id, name, entries) in [
        (1, "zora", 0),
        (2, "Anna", 0),
        (3, "berta", 0),
        (4, "Carl", 2),
        (5, "Xaver", 10),
        (6, "dora", 2),
    ] {
        db.create_access_request(id, &profile(name, None))
            .await
            .unwrap();
        db.change_user_status(id, &[UserStatus::Pending], UserStatus::Approved)
            .await
            .unwrap();
        for day in 1..=entries {
            add_entry(&db, id, &format!("2026-12-{:02} 10:00", day)).await;
        }
    }
    // The status does not matter for the order
    db.change_user_status(5, &[UserStatus::Approved], UserStatus::Paused)
        .await
        .unwrap();

    let names: Vec<String> = db
        .list_user_overviews(UserListKind::Users.statuses())
        .await
        .unwrap()
        .into_iter()
        .map(|u| u.profile.display_name())
        .collect();
    // Most entries first; same count: by name, ignoring case
    assert_eq!(
        names,
        vec!["Xaver", "Carl", "dora", "Anna", "berta", "zora"]
    );
}

#[tokio::test]
async fn delete_user_data_removes_only_that_user() {
    let (db, _f) = create_db().await;
    for id in [1, 2] {
        db.create_access_request(id, &UserProfile::default())
            .await
            .unwrap();
    }
    add_entry(&db, 1, "2026-12-01 10:00").await;
    add_entry(&db, 1, "2026-12-02 10:00").await;
    let kept = add_entry(&db, 2, "2026-12-01 10:00").await;

    assert_eq!(db.delete_user_data(1).await.unwrap(), 2);
    assert_eq!(db.get_user(1).await.unwrap(), None);
    assert!(db.get_all_entries(1).await.unwrap().is_empty());

    let keywords: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM entry_keywords")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let partners: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM entry_partners")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!((keywords, partners), (1, 1));
    assert!(db.get_entry_by_id(kept, 2).await.unwrap().is_some());
    assert!(db.get_user(2).await.unwrap().is_some());

    // Deleting a user without data works and is a no-op the second time
    assert_eq!(db.delete_user_data(1).await.unwrap(), 0);
}

#[tokio::test]
async fn existing_entry_owners_are_registered_once_as_paused() {
    let (db, _f) = create_db().await;
    // Simulate entries written before the users table existed
    sqlx::query("DROP TABLE users")
        .execute(db.pool())
        .await
        .unwrap();
    add_entry(&db, 10, "2026-12-01 10:00").await;
    add_entry(&db, 10, "2026-12-02 10:00").await;
    add_entry(&db, 11, "2026-12-01 10:00").await;

    db.init_db().await.unwrap();
    assert_eq!(
        db.get_user(10).await.unwrap().unwrap().status,
        UserStatus::Paused
    );
    assert_eq!(
        db.get_user(11).await.unwrap().unwrap().status,
        UserStatus::Paused
    );
    db.sync_admins(&[10].into_iter().collect()).await.unwrap();
    assert_eq!(
        db.get_user(10).await.unwrap().unwrap().status,
        UserStatus::Approved
    );

    // Re-running the migration keeps decisions
    db.change_user_status(11, &[UserStatus::Paused], UserStatus::Approved)
        .await
        .unwrap();
    db.init_db().await.unwrap();
    assert_eq!(
        db.get_user(11).await.unwrap().unwrap().status,
        UserStatus::Approved
    );
    assert_eq!(db.get_all_entries(10).await.unwrap().len(), 2);
}

// =============================================================================
// Admin views
// =============================================================================

#[test]
fn admin_action_roundtrip_and_rejects_garbage() {
    let actions = [
        AdminAction::Menu,
        AdminAction::Close,
        AdminAction::Users(0),
        AdminAction::Users(3),
        AdminAction::Requests(1),
        AdminAction::User(123456789),
        AdminAction::Approve(5),
        AdminAction::Reject(5),
        AdminAction::Pause(5),
        AdminAction::Resume(5),
        AdminAction::DeleteStep1(5),
        AdminAction::DeleteStep2(5),
        AdminAction::DeleteExecute(5),
        AdminAction::User(-100),
    ];
    for a in actions {
        let data = a.to_data();
        assert!(data.len() <= 64, "callback data too long: {data}");
        assert_eq!(AdminAction::parse(&data), Some(a), "{data}");
    }
    for bad in [
        "",
        "ADM_",
        "ADM_U_",
        "ADM_U_x",
        "ADM_XYZ_1",
        "ADM_L_-1",
        "ADM_DEL3",
        "TYPE_SIMPLE",
        "ADM_U_1_2",
    ] {
        assert_eq!(AdminAction::parse(bad), None, "{bad}");
    }
}

fn overview(id: i64, name: &str, status: UserStatus, count: i64) -> UserOverview {
    UserOverview {
        user_id: id,
        profile: profile(name, Some(&name.to_lowercase())),
        status,
        entry_count: count,
        last_entry: (count > 0).then(|| "2026-12-03 22:15".to_string()),
    }
}

#[test]
fn user_list_rendering_and_paging() {
    assert_eq!(page_count(0), 1);
    assert_eq!(page_count(ADMIN_PAGE_SIZE), 1);
    assert_eq!(page_count(ADMIN_PAGE_SIZE + 1), 2);

    let users: Vec<UserOverview> = (0..10)
        .map(|i| overview(i, &format!("U{i}"), UserStatus::Approved, i))
        .collect();
    let (text, kb) = render_user_list(UserListKind::Users, &users, 0, |id| id == 0);
    assert!(text.contains("10 gesamt"));
    assert!(text.contains("Seite 1/2"));
    assert!(text.contains("<b>U0</b> (@u0) 👑"));
    assert!(text.contains("1 Eintrag ·"));
    assert!(text.contains("03.12.2026 um 22:15 Uhr"));
    let b = buttons(&kb);
    assert_eq!(b[0], ("1. U0 (@u0)".to_string(), "ADM_U_0".to_string()));
    assert!(b.iter().any(|(_, d)| d == "ADM_L_1"));
    assert!(!b.iter().any(|(t, _)| t.contains("◀️")));

    // Page out of range is clamped to the last page
    let (text, kb) = render_user_list(UserListKind::Users, &users, 99, |_| false);
    assert!(text.contains("Seite 2/2"));
    assert!(text.contains("9. "));
    assert!(buttons(&kb).iter().any(|(_, d)| d == "ADM_L_0"));

    let (text, kb) = render_user_list(UserListKind::Requests, &[], 0, |_| false);
    assert!(text.contains("keine offenen Anfragen"));
    assert_eq!(
        buttons(&kb),
        vec![("🔙 Adminmenü".to_string(), "ADM_MENU".to_string())]
    );
}

#[test]
fn user_list_escapes_html_in_names() {
    let mut u = overview(1, "x", UserStatus::Approved, 0);
    u.profile.first_name = Some("<b>Evil</b> & Co".to_string());
    let (text, _) = render_user_list(UserListKind::Users, &[u], 0, |_| false);
    assert!(text.contains("&lt;b&gt;Evil&lt;/b&gt; &amp; Co"));
}

#[test]
fn user_detail_buttons_depend_on_status() {
    let data = |status, is_admin| {
        let (_, kb) = render_user_detail(&overview(7, "X", status, 2), is_admin, None);
        buttons(&kb).into_iter().map(|(_, d)| d).collect::<Vec<_>>()
    };
    assert_eq!(
        data(UserStatus::Pending, false),
        vec!["ADM_OK_7", "ADM_NO_7", "ADM_DEL1_7", "ADM_R_0"]
    );
    assert_eq!(
        data(UserStatus::Approved, false),
        vec!["ADM_PAUSE_7", "ADM_DEL1_7", "ADM_L_0"]
    );
    assert_eq!(
        data(UserStatus::Paused, false),
        vec!["ADM_RESUME_7", "ADM_DEL1_7", "ADM_L_0"]
    );
    assert_eq!(
        data(UserStatus::Rejected, false),
        vec!["ADM_OK_7", "ADM_DEL1_7", "ADM_L_0"]
    );
    // Admins can be looked at, nothing else
    assert_eq!(data(UserStatus::Approved, true), vec!["ADM_L_0"]);

    let (text, _) = render_user_detail(
        &overview(7, "X", UserStatus::Paused, 2),
        false,
        Some("NOTICE"),
    );
    assert!(text.starts_with("NOTICE\n\n"));
    assert!(text.contains("Pausiert"));
    assert!(text.contains("Einträge: <b>2</b>"));
}

#[test]
fn delete_steps_have_swapped_buttons_and_name_the_count() {
    let u = overview(7, "Alice", UserStatus::Approved, 3);
    let (t1, k1) = render_delete_step1(&u);
    let (t2, k2) = render_delete_step2(&u);
    assert!(t1.contains("Schritt 1 von 2") && t1.contains("3 Einträge"));
    assert!(t2.contains("Schritt 2 von 2") && t2.contains("<b>3</b> Einträge"));
    let d1: Vec<String> = buttons(&k1).into_iter().map(|(_, d)| d).collect();
    let d2: Vec<String> = buttons(&k2).into_iter().map(|(_, d)| d).collect();
    assert_eq!(d1, vec!["ADM_DEL2_7", "ADM_U_7"]);
    // The confirming button is not in the same place as in step 1
    assert_eq!(d2, vec!["ADM_U_7", "ADM_DEL3_7"]);
}

#[test]
fn delete_confirmation_must_match_message_and_target() {
    let state = State::AdminDeleteConfirm {
        target_user_id: 7,
        last_keyboard_msg_id: Some(50),
    };
    assert_eq!(confirmed_admin_delete_target(&state, 50, 7), Some(7));
    assert_eq!(confirmed_admin_delete_target(&state, 51, 7), None);
    assert_eq!(confirmed_admin_delete_target(&state, 50, 8), None);
    assert_eq!(confirmed_admin_delete_target(&State::Start, 50, 7), None);
    let other = State::DeleteConfirm {
        ids: vec![7],
        last_keyboard_msg_id: Some(50),
    };
    assert_eq!(confirmed_admin_delete_target(&other, 50, 7), None);
    assert_eq!(state.last_keyboard_msg_id(), Some(50));
}

#[test]
fn notification_and_menu_texts() {
    let text = format_request_notification(&profile("Alice", Some("alice")));
    assert!(text.contains("Alice") && text.contains("@alice"));
    let text = format_request_notification(&profile("Bob", None));
    assert!(text.contains("Username: –"));

    let menu = format_admin_menu(&UserCounts {
        approved: 3,
        paused: 1,
        pending: 2,
        rejected: 0,
    });
    assert!(menu.contains("Aktive Nutzer: <b>3</b>"));
    assert!(menu.contains("Offene Anfragen: <b>2</b>"));

    let long = profile(&"x".repeat(60), Some("y"));
    assert_eq!(user_button_label(&long).chars().count(), 40);
}
