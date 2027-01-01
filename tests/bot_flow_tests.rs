//! End-to-end tests of the multi-user and admin features: the real handler
//! tree runs against a simulated Telegram Bot API (see `common`).

mod common;

use common::{ApiFailure, Harness, TgUser};
use orgasmus_tracker::access::UserStatus;
use orgasmus_tracker::admin::{AdminAction, Delivery, ACCESS_REQUEST};
use orgasmus_tracker::keyboards::{ACTION_FINISH, TYPE_SIMPLE};
use orgasmus_tracker::models::NewEntry;
use teloxide::prelude::*;
use teloxide::RequestError;

const ADMIN_ID: i64 = 1001;
const ADMIN2_ID: i64 = 1002;

fn admin() -> TgUser {
    TgUser::new(ADMIN_ID, "Nils", Some("nils_admin"))
}

fn admin2() -> TgUser {
    TgUser::new(ADMIN2_ID, "Zweitadmin", None)
}

fn alice() -> TgUser {
    TgUser::new(2001, "Alice", Some("alice_tg"))
}

fn bob() -> TgUser {
    TgUser::new(2002, "Bob", None)
}

/// Unknown user requests access and an admin approves it.
async fn request_and_approve(h: &Harness, admin: &TgUser, user: &TgUser) {
    h.send_text(user, "/start").await;
    h.press(user, "Freischaltung anfragen").await;
    h.press(admin, "Annehmen").await;
    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Approved));
}

/// Save a simple entry through the bot.
async fn save_simple_entry(h: &Harness, user: &TgUser) {
    h.send_text(user, "/orgasmus").await;
    h.press(user, "Einfach (Jetzt)").await;
}

/// Save a detailed entry with distinctive private values through the bot.
async fn save_detailed_entry(h: &Harness, user: &TgUser) {
    h.send_text(user, "/orgasmus").await;
    h.press(user, "Ausführlich").await;
    h.press(user, "Jetzt (Aktuelle Zeit)").await;
    h.press(user, "Mit anderer Person").await;
    h.send_text(user, "GEHEIMPARTNER").await;
    h.press(user, "➡️ Weiter").await;
    h.send_text(user, "GEHEIMORT").await;
    h.press(user, "⭐ 7").await;
    h.send_text(user, "GEHEIMWORT").await;
    h.press(user, "➡️ Weiter").await;
    h.send_text(user, "GEHEIMNOTIZ").await;
}

// =============================================================================
// Access requests
// =============================================================================

#[tokio::test]
async fn unknown_user_is_offered_an_access_request_and_has_no_access() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = alice();

    let mark = h.mark();
    h.send_text(&user, "/start").await;
    assert!(h.sent_since_contains(mark, user.id, "Dieser Bot ist privat"));
    assert!(h.sent_since_contains(mark, user.id, "Deine Telegram-ID: <code>2001</code>"));
    assert!(h.find_button(user.id, "Freischaltung anfragen").is_some());
    // Nothing is stored before the request is sent
    assert_eq!(h.status_of(user.id).await, None);

    // Every command only shows the prompt, no data and no entry dialogue
    for cmd in [
        "/orgasmus",
        "/liste",
        "/statistik",
        "/export",
        "/admin",
        "hallo",
    ] {
        let mark = h.mark();
        h.send_text(&user, cmd).await;
        let texts = h.texts_since(mark, user.id);
        assert_eq!(texts.len(), 1, "{cmd}: {texts:?}");
        assert!(texts[0].contains("Dieser Bot ist privat"), "{cmd}");
    }
    assert!(h.find_button(user.id, "Einfach (Jetzt)").is_none());

    // A forged entry button saves nothing
    let mark = h.mark();
    h.press_raw(&user, 1, TYPE_SIMPLE).await;
    assert!(h.alerts_since(mark)[0].contains("Zugriff verweigert"));
    assert_eq!(h.entry_count(user.id).await, 0);

    // Forged admin buttons do nothing either
    let mark = h.mark();
    h.press_raw(&user, 1, &AdminAction::Approve(user.id).to_data())
        .await;
    assert!(h.alerts_since(mark)[0].contains("Zugriff verweigert"));
    assert_eq!(h.status_of(user.id).await, None);
}

#[tokio::test]
async fn access_request_notifies_all_admins_with_name_and_username_only() {
    let h = Harness::new(&[ADMIN_ID, ADMIN2_ID]).await;
    let user = alice();

    h.send_text(&user, "/start").await;
    let mark = h.mark();
    h.press(&user, "Freischaltung anfragen").await;

    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Pending));
    assert!(h.sent_since_contains(mark, user.id, "Anfrage gesendet"));
    // The request button is gone
    assert!(h.find_button(user.id, "Freischaltung anfragen").is_none());

    for admin_id in [ADMIN_ID, ADMIN2_ID] {
        let texts = h.texts_since(mark, admin_id);
        assert_eq!(texts.len(), 1, "{texts:?}");
        assert!(texts[0].contains("Neue Anfrage auf Freischaltung"));
        assert!(texts[0].contains("Alice"));
        assert!(texts[0].contains("@alice_tg"));
        assert!(h.find_button(admin_id, "Annehmen").is_some());
        assert!(h.find_button(admin_id, "Ablehnen").is_some());
    }

    // While pending: a hint, no second request, no second notification
    let mark = h.mark();
    h.send_text(&user, "/start").await;
    assert!(h.sent_since_contains(mark, user.id, "wartet noch"));
    h.press_raw(&user, 1, ACCESS_REQUEST).await;
    assert!(h.texts_since(mark, ADMIN_ID).is_empty());
    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Pending));
    // A pending user still cannot use the bot
    h.press_raw(&user, 1, TYPE_SIMPLE).await;
    assert_eq!(h.entry_count(user.id).await, 0);
}

#[tokio::test]
async fn approved_user_gets_full_access_to_own_data_only() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user, other) = (admin(), alice(), bob());

    h.send_text(&user, "/start").await;
    h.press(&user, "Freischaltung anfragen").await;
    let mark = h.mark();
    h.press(&admin, "Annehmen").await;

    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Approved));
    assert!(h.sent_since_contains(mark, user.id, "Du wurdest freigeschaltet"));
    assert!(h.sent_since_contains(mark, ADMIN_ID, "Freigeschaltet"));
    // The notification's buttons were replaced by the user detail view
    assert!(h.find_button(ADMIN_ID, "Annehmen").is_none());

    // The user can track, list, see statistics and export
    save_simple_entry(&h, &user).await;
    save_detailed_entry(&h, &user).await;
    assert_eq!(h.entry_count(user.id).await, 2);

    // The admin has entries of their own; they must never show up for the user
    save_simple_entry(&h, &admin).await;
    request_and_approve(&h, &admin, &other).await;
    save_detailed_entry(&h, &other).await;

    let mark = h.mark();
    h.send_text(&user, "/liste").await;
    let list = h.texts_since(mark, user.id).join("\n");
    assert!(list.contains("(2 gesamt)"), "{list}");
    assert!(h.find_button(user.id, "Einträge löschen").is_some());

    let mark = h.mark();
    h.send_text(&user, "/statistik").await;
    assert!(h.sent_since_contains(mark, user.id, "Gesamt"));

    let mark = h.mark();
    h.send_text(&user, "/export").await;
    let export: Vec<_> = h
        .calls_since(mark)
        .into_iter()
        .filter(|c| c.method == "sendDocument")
        .collect();
    assert_eq!(export.len(), 1);
    assert_eq!(export[0].chat_id, Some(user.id));
    // Exactly the 2 own entries; nothing of other users
    let csv = &export[0].raw;
    assert!(csv.contains("ID;Typ;Datum_Uhrzeit"), "{csv}");
    let csv_rows = csv
        .lines()
        .filter(|l| l.contains(";simple;") || l.contains(";detailed;"))
        .count();
    assert_eq!(csv_rows, 2, "{csv}");
    assert!(csv.contains("GEHEIMORT"));

    assert_eq!(h.entry_count(ADMIN_ID).await, 1);
    assert_eq!(h.entry_count(other.id).await, 1);
    // Entries are stored under the right user
    for e in h.db.get_all_entries(user.id).await.unwrap() {
        assert_eq!(e.user_id, user.id);
    }

    // Normal users do not get /admin
    let mark = h.mark();
    h.send_text(&user, "/admin").await;
    assert!(h.sent_since_contains(mark, user.id, "nur für Admins"));
    // Normal users do not see the admin command in the overview
    let mark = h.mark();
    h.send_text(&user, "/start").await;
    assert!(!h.sent_since_contains(mark, user.id, "/admin"));
    let mark = h.mark();
    h.send_text(&admin, "/start").await;
    assert!(h.sent_since_contains(mark, ADMIN_ID, "/admin"));
}

#[tokio::test]
async fn rejected_user_cannot_request_again() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user) = (admin(), bob());

    h.send_text(&user, "/start").await;
    h.press(&user, "Freischaltung anfragen").await;
    let mark = h.mark();
    h.press(&admin, "Ablehnen").await;

    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Rejected));
    assert!(h.sent_since_contains(mark, user.id, "abgelehnt"));
    assert!(h.sent_since_contains(mark, ADMIN_ID, "Abgelehnt"));

    // Every message only gets the rejection, without a request button
    let mark = h.mark();
    h.send_text(&user, "/start").await;
    h.send_text(&user, "/orgasmus").await;
    let texts = h.texts_since(mark, user.id);
    assert_eq!(texts.len(), 2);
    assert!(texts.iter().all(|t| t.contains("abgelehnt")));
    assert!(h.find_button(user.id, "Freischaltung anfragen").is_none());

    // Even the old (or a forged) request button does not create a new request
    let mark = h.mark();
    h.press_raw(&user, 1, ACCESS_REQUEST).await;
    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Rejected));
    assert!(h.texts_since(mark, ADMIN_ID).is_empty());
    assert!(h.sent_since_contains(mark, user.id, "abgelehnt"));
    h.press_raw(&user, 1, TYPE_SIMPLE).await;
    assert_eq!(h.entry_count(user.id).await, 0);
}

#[tokio::test]
async fn second_admin_sees_that_the_request_was_already_decided() {
    let h = Harness::new(&[ADMIN_ID, ADMIN2_ID]).await;
    let user = alice();
    h.send_text(&user, "/start").await;
    h.press(&user, "Freischaltung anfragen").await;

    h.press(&admin(), "Annehmen").await;
    let mark = h.mark();
    h.press(&admin2(), "Ablehnen").await;

    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Approved));
    assert!(h.alerts_since(mark)[0].contains("Nicht möglich"));
    // The user was not told about a rejection
    assert!(!h.sent_since_contains(mark, user.id, "abgelehnt"));
}

#[tokio::test]
async fn admin_can_approve_a_rejected_user_later() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user) = (admin(), bob());
    h.send_text(&user, "/start").await;
    h.press(&user, "Freischaltung anfragen").await;
    h.press(&admin, "Ablehnen").await;

    h.send_text(&admin, "/admin").await;
    h.press(&admin, "Nutzerliste").await;
    h.press(&admin, "Bob").await;
    let mark = h.mark();
    h.press(&admin, "Doch freischalten").await;
    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Approved));
    assert!(h.sent_since_contains(mark, user.id, "Du wurdest freigeschaltet"));
}

// =============================================================================
// Admin mode: overview and privacy
// =============================================================================

#[tokio::test]
async fn admin_overview_shows_only_name_username_count_and_last_entry() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user, other) = (admin(), alice(), bob());
    request_and_approve(&h, &admin, &user).await;
    save_detailed_entry(&h, &user).await;
    save_simple_entry(&h, &user).await;

    // Open request of another user
    h.send_text(&other, "/start").await;
    h.press(&other, "Freischaltung anfragen").await;

    let mark = h.mark();
    h.send_text(&admin, "/admin").await;
    let menu = h.texts_since(mark, ADMIN_ID).join("\n");
    assert!(menu.contains("Adminbereich"));
    assert!(menu.contains("Offene Anfragen: <b>1</b>"), "{menu}");
    assert!(menu.contains("Aktive Nutzer: <b>2</b>"), "{menu}");

    h.press(&admin, "Nutzerliste").await;
    let list = h.texts_since(mark, ADMIN_ID).join("\n");
    assert!(list.contains("Alice"));
    assert!(list.contains("@alice_tg"));
    assert!(list.contains("2 Einträge"), "{list}");
    assert!(list.contains("Nils"));
    assert!(list.contains("👑"));
    // Open requests are in their own list
    assert!(!list.contains("Bob"));

    h.press(&admin, "Alice").await;
    let detail = h.texts_since(mark, ADMIN_ID).last().unwrap().clone();
    assert!(detail.contains("Einträge: <b>2</b>"), "{detail}");
    assert!(detail.contains("Letzter Eintrag:"));
    assert!(detail.contains(" um "), "{detail}");
    assert!(h.find_button(ADMIN_ID, "Deaktivieren").is_some());
    assert!(h.find_button(ADMIN_ID, "Alle Daten löschen").is_some());

    h.press(&admin, "Zur Nutzerliste").await;
    h.press(&admin, "Adminmenü").await;
    h.press(&admin, "Offene Anfragen").await;
    let requests = h.texts_since(mark, ADMIN_ID).last().unwrap().clone();
    assert!(requests.contains("Bob"), "{requests}");
    assert!(requests.contains("Anfrage offen"));
    h.press(&admin, "Bob").await;
    assert!(h.find_button(ADMIN_ID, "Annehmen").is_some());

    // Nothing the admin ever received contains entry details of others
    let everything = h.everything_sent_to(ADMIN_ID);
    for secret in [
        "GEHEIMPARTNER",
        "GEHEIMORT",
        "GEHEIMWORT",
        "GEHEIMNOTIZ",
        "7/10",
    ] {
        assert!(!everything.contains(secret), "admin saw {secret}");
    }

    h.press(&admin, "Zu den Anfragen").await;
    h.press(&admin, "Adminmenü").await;
    let mark = h.mark();
    h.press(&admin, "Schließen").await;
    assert!(h.sent_since_contains(mark, ADMIN_ID, "geschlossen"));
}

#[tokio::test]
async fn admin_list_is_paginated() {
    let h = Harness::new(&[ADMIN_ID]).await;
    for i in 0..12 {
        let u = TgUser::new(3000 + i, &format!("User{:02}", i), None);
        request_and_approve(&h, &admin(), &u).await;
    }
    let admin = admin();
    h.send_text(&admin, "/admin").await;
    let mark = h.mark();
    h.press(&admin, "Nutzerliste").await;
    let page1 = h.texts_since(mark, ADMIN_ID).last().unwrap().clone();
    assert!(page1.contains("13 gesamt"), "{page1}");
    assert!(page1.contains("Seite 1/2"));
    assert!(h.find_button(ADMIN_ID, "◀️").is_none());
    h.press(&admin, "Weiter ▶️").await;
    let page2 = h.texts_since(mark, ADMIN_ID).last().unwrap().clone();
    assert!(page2.contains("Seite 2/2"));
    assert!(page2.contains("9. "));
    assert!(h.find_button(ADMIN_ID, "Weiter ▶️").is_none());
    h.press(&admin, "◀️ Zurück").await;
    assert!(h
        .texts_since(mark, ADMIN_ID)
        .last()
        .unwrap()
        .contains("Seite 1/2"));
}

#[tokio::test]
async fn admin_buttons_are_refused_for_normal_users() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user, other) = (admin(), alice(), bob());
    request_and_approve(&h, &admin, &user).await;
    request_and_approve(&h, &admin, &other).await;
    save_simple_entry(&h, &other).await;

    for action in [
        AdminAction::Menu,
        AdminAction::Users(0),
        AdminAction::User(other.id),
        AdminAction::Pause(other.id),
        AdminAction::Reject(other.id),
        AdminAction::DeleteStep1(other.id),
        AdminAction::DeleteStep2(other.id),
        AdminAction::DeleteExecute(other.id),
    ] {
        let mark = h.mark();
        h.press_raw(&user, 1, &action.to_data()).await;
        assert_eq!(h.alerts_since(mark), vec!["⛔ Nur für Admins.".to_string()]);
        assert!(h.texts_since(mark, user.id).is_empty());
    }
    assert_eq!(h.status_of(other.id).await, Some(UserStatus::Approved));
    assert_eq!(h.entry_count(other.id).await, 1);
}

#[tokio::test]
async fn admins_from_env_cannot_be_paused_or_deleted() {
    let h = Harness::new(&[ADMIN_ID, ADMIN2_ID]).await;
    let admin = admin();
    save_simple_entry(&h, &admin2()).await;

    h.send_text(&admin, "/admin").await;
    h.press(&admin, "Nutzerliste").await;
    h.press(&admin, "Zweitadmin").await;
    assert!(h.find_button(ADMIN_ID, "Deaktivieren").is_none());
    assert!(h.find_button(ADMIN_ID, "Alle Daten löschen").is_none());

    for action in [
        AdminAction::Pause(ADMIN2_ID),
        AdminAction::Reject(ADMIN2_ID),
        AdminAction::DeleteStep1(ADMIN2_ID),
        AdminAction::DeleteStep2(ADMIN2_ID),
        AdminAction::DeleteExecute(ADMIN2_ID),
    ] {
        let mark = h.mark();
        h.press_raw(&admin, 1, &action.to_data()).await;
        assert!(!h.alerts_since(mark).is_empty(), "{action:?}");
    }
    assert_eq!(h.status_of(ADMIN2_ID).await, Some(UserStatus::Approved));
    assert_eq!(h.entry_count(ADMIN2_ID).await, 1);
}

// =============================================================================
// Pause / resume
// =============================================================================

#[tokio::test]
async fn paused_user_can_read_but_not_write_and_no_data_is_deleted() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user) = (admin(), alice());
    request_and_approve(&h, &admin, &user).await;
    save_simple_entry(&h, &user).await;
    save_detailed_entry(&h, &user).await;

    // The user starts a new detailed entry and is paused in the middle of it
    h.send_text(&user, "/orgasmus").await;
    h.press(&user, "Ausführlich").await;
    h.press(&user, "Jetzt (Aktuelle Zeit)").await;
    h.press(&user, "Alleine").await;

    h.send_text(&admin, "/admin").await;
    h.press(&admin, "Nutzerliste").await;
    h.press(&admin, "Alice").await;
    let mark = h.mark();
    h.press(&admin, "Deaktivieren").await;

    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Paused));
    assert!(h.sent_since_contains(mark, user.id, "pausiert"));
    assert!(h.sent_since_contains(mark, ADMIN_ID, "Pausiert"));
    assert!(h.find_button(ADMIN_ID, "Wieder aktivieren").is_some());
    assert_eq!(h.entry_count(user.id).await, 2, "pausing deletes nothing");

    // The running dialogue cannot be finished
    let mark = h.mark();
    h.send_text(&user, "Ein Ort").await;
    assert!(h.sent_since_contains(mark, user.id, "pausiert"));
    h.press_raw(&user, 1, "ACTION_FINISH").await;
    assert_eq!(h.entry_count(user.id).await, 2);

    // No new entries
    let mark = h.mark();
    h.send_text(&user, "/orgasmus").await;
    assert!(h.sent_since_contains(mark, user.id, "pausiert"));
    assert!(h.find_button(user.id, "Einfach (Jetzt)").is_none());
    let mark = h.mark();
    h.press_raw(&user, 1, TYPE_SIMPLE).await;
    assert!(h.alerts_since(mark)[0].contains("pausiert"));
    assert_eq!(h.entry_count(user.id).await, 2);

    // Reading still works: list without delete button, statistics, export
    let mark = h.mark();
    h.send_text(&user, "/liste").await;
    let list = h.texts_since(mark, user.id).join("\n");
    assert!(list.contains("(2 gesamt)"), "{list}");
    assert!(list.contains("GEHEIMORT"), "own data stays visible");
    assert!(h.find_button(user.id, "Einträge löschen").is_none());

    let mark = h.mark();
    h.send_text(&user, "/statistik").await;
    assert!(h.sent_since_contains(mark, user.id, "Gesamt"));

    let mark = h.mark();
    h.send_text(&user, "/export").await;
    assert!(h
        .calls_since(mark)
        .iter()
        .any(|c| c.method == "sendDocument" && c.chat_id == Some(user.id)));

    // Deleting own entries is not possible either (forged buttons)
    let entry_id = h.db.get_all_entries(user.id).await.unwrap()[0].id;
    for data in [
        "LIST_DEL_MODE".to_string(),
        format!("LIST_TOGGLE_{}", entry_id),
        "LIST_DEL_CONFIRM".to_string(),
        "LIST_DEL_EXEC".to_string(),
    ] {
        h.press_raw(&user, 1, &data).await;
    }
    assert_eq!(h.entry_count(user.id).await, 2);

    // Resume
    h.send_text(&admin, "/admin").await;
    h.press(&admin, "Nutzerliste").await;
    h.press(&admin, "Alice").await;
    let mark = h.mark();
    h.press(&admin, "Wieder aktivieren").await;
    assert_eq!(h.status_of(user.id).await, Some(UserStatus::Approved));
    assert!(h.sent_since_contains(mark, user.id, "wieder aktiv"));

    save_simple_entry(&h, &user).await;
    assert_eq!(h.entry_count(user.id).await, 3);
    h.send_text(&user, "/liste").await;
    assert!(h.find_button(user.id, "Einträge löschen").is_some());
}

#[tokio::test]
async fn approved_user_can_still_delete_own_entries() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user) = (admin(), alice());
    request_and_approve(&h, &admin, &user).await;
    save_simple_entry(&h, &user).await;
    save_simple_entry(&h, &user).await;

    h.send_text(&user, "/liste").await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 1").await;
    h.press(&user, "Auswahl löschen").await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(h.entry_count(user.id).await, 1);
}

// =============================================================================
// Delete all data of a user
// =============================================================================

async fn open_user_detail(h: &Harness, admin: &TgUser, name: &str) {
    h.send_text(admin, "/admin").await;
    h.press(admin, "Nutzerliste").await;
    h.press(admin, name).await;
}

#[tokio::test]
async fn deleting_all_data_needs_two_confirmations_and_only_hits_the_target() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user, other) = (admin(), alice(), bob());
    request_and_approve(&h, &admin, &user).await;
    request_and_approve(&h, &admin, &other).await;
    save_detailed_entry(&h, &user).await;
    save_simple_entry(&h, &user).await;
    save_detailed_entry(&h, &other).await;
    save_simple_entry(&h, &admin).await;

    open_user_detail(&h, &admin, "Alice").await;

    // Step 1 deletes nothing; cancel goes back
    let mark = h.mark();
    h.press(&admin, "Alle Daten löschen").await;
    assert!(h.sent_since_contains(mark, ADMIN_ID, "Schritt 1 von 2"));
    assert!(h.sent_since_contains(mark, ADMIN_ID, "2 Einträge"));
    h.press(&admin, "Nein, abbrechen").await;
    assert_eq!(h.entry_count(user.id).await, 2);

    // Step 2 deletes nothing; cancel goes back
    h.press(&admin, "Alle Daten löschen").await;
    h.press(&admin, "Ja, weiter zu Schritt 2").await;
    assert!(h
        .find_button(ADMIN_ID, "Ja, endgültig alles löschen")
        .is_some());
    h.press(&admin, "Nein, nichts löschen").await;
    assert_eq!(h.entry_count(user.id).await, 2);
    assert!(h
        .find_button(ADMIN_ID, "Ja, endgültig alles löschen")
        .is_none());

    // Full flow
    h.press(&admin, "Alle Daten löschen").await;
    h.press(&admin, "Ja, weiter zu Schritt 2").await;
    let mark = h.mark();
    h.press(&admin, "Ja, endgültig alles löschen").await;

    assert_eq!(h.entry_count(user.id).await, 0);
    assert_eq!(h.status_of(user.id).await, None);
    assert!(h.sent_since_contains(mark, ADMIN_ID, "Gelöscht"));
    assert!(h.sent_since_contains(mark, ADMIN_ID, "2 Einträge"));
    assert!(h.sent_since_contains(mark, user.id, "Deine Daten wurden gelöscht"));
    let keyword_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM entry_keywords k JOIN entries e ON e.id = k.entry_id",
    )
    .fetch_one(h.db.pool())
    .await
    .unwrap();
    let orphan_rows: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM entry_keywords WHERE entry_id NOT IN (SELECT id FROM entries)) \
         + (SELECT COUNT(*) FROM entry_partners WHERE entry_id NOT IN (SELECT id FROM entries))",
    )
    .fetch_one(h.db.pool())
    .await
    .unwrap();
    assert_eq!(orphan_rows, 0);
    assert_eq!(keyword_rows, 1, "only Bob's keyword is left");

    // Everyone else is untouched
    assert_eq!(h.entry_count(other.id).await, 1);
    assert_eq!(h.entry_count(ADMIN_ID).await, 1);
    assert_eq!(h.status_of(other.id).await, Some(UserStatus::Approved));

    // The deleted user is unknown again and has no access
    let mark = h.mark();
    h.send_text(&user, "/liste").await;
    assert!(h.sent_since_contains(mark, user.id, "Dieser Bot ist privat"));
}

#[tokio::test]
async fn final_delete_button_only_works_from_the_active_confirmation() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user, other) = (admin(), alice(), bob());
    request_and_approve(&h, &admin, &user).await;
    request_and_approve(&h, &admin, &other).await;
    save_simple_entry(&h, &user).await;
    save_simple_entry(&h, &other).await;

    // Forged final button without the confirmation steps
    let mark = h.mark();
    h.press_raw(&admin, 1, &AdminAction::DeleteExecute(user.id).to_data())
        .await;
    assert!(h.alerts_since(mark)[0].contains("nicht mehr aktiv"));
    assert_eq!(h.entry_count(user.id).await, 1);

    // Confirmation for Alice, but the final button names Bob
    open_user_detail(&h, &admin, "Alice").await;
    h.press(&admin, "Alle Daten löschen").await;
    let confirm_msg = h.press(&admin, "Ja, weiter zu Schritt 2").await;
    h.press_raw(
        &admin,
        confirm_msg,
        &AdminAction::DeleteExecute(other.id).to_data(),
    )
    .await;
    assert_eq!(h.entry_count(other.id).await, 1);
    assert_eq!(h.entry_count(user.id).await, 1);

    // Confirmation shown, but the admin navigated away: the old button is dead
    open_user_detail(&h, &admin, "Alice").await;
    h.press(&admin, "Alle Daten löschen").await;
    let confirm_msg = h.press(&admin, "Ja, weiter zu Schritt 2").await;
    h.send_text(&admin, "/admin").await; // new menu, dialogue reset
    let mark = h.mark();
    h.press_raw(
        &admin,
        confirm_msg,
        &AdminAction::DeleteExecute(user.id).to_data(),
    )
    .await;
    assert!(h.alerts_since(mark)[0].contains("nicht mehr aktiv"));
    assert_eq!(h.entry_count(user.id).await, 1);

    // Confirmation in one message, final button from another message
    open_user_detail(&h, &admin, "Alice").await;
    h.press(&admin, "Alle Daten löschen").await;
    let confirm_msg = h.press(&admin, "Ja, weiter zu Schritt 2").await;
    h.press_raw(
        &admin,
        confirm_msg + 1,
        &AdminAction::DeleteExecute(user.id).to_data(),
    )
    .await;
    assert_eq!(h.entry_count(user.id).await, 1);

    // The real flow still works afterwards
    h.press(&admin, "Ja, endgültig alles löschen").await;
    assert_eq!(h.entry_count(user.id).await, 0);
    assert_eq!(h.entry_count(other.id).await, 1);
}

#[tokio::test]
async fn deleted_user_can_request_access_again() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user) = (admin(), alice());
    request_and_approve(&h, &admin, &user).await;
    open_user_detail(&h, &admin, "Alice").await;
    h.press(&admin, "Alle Daten löschen").await;
    h.press(&admin, "Ja, weiter zu Schritt 2").await;
    h.press(&admin, "Ja, endgültig alles löschen").await;

    request_and_approve(&h, &admin, &user).await;
    save_simple_entry(&h, &user).await;
    assert_eq!(h.entry_count(user.id).await, 1);
}

// =============================================================================
// Other
// =============================================================================

#[tokio::test]
async fn profile_changes_are_shown_to_the_admin() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let admin = admin();
    let mut user = alice();
    request_and_approve(&h, &admin, &user).await;

    user.first_name = "Alicia".to_string();
    user.username = Some("alicia_neu".to_string());
    h.send_text(&user, "/start").await;

    let mark = h.mark();
    h.send_text(&admin, "/admin").await;
    h.press(&admin, "Nutzerliste").await;
    let list = h.texts_since(mark, ADMIN_ID).join("\n");
    assert!(list.contains("Alicia"));
    assert!(list.contains("@alicia_neu"));
    assert!(!list.contains("@alice_tg"));
}

#[tokio::test]
async fn group_chats_are_still_refused_for_everyone() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let mark = h.mark();
    h.send_group_text(&admin(), -500, "/admin").await;
    h.send_group_text(&alice(), -500, "/start").await;
    let texts = h.texts_since(mark, -500);
    assert_eq!(texts.len(), 2);
    assert!(texts.iter().all(|t| t.contains("nicht in Gruppen")));
    assert!(h.texts_since(mark, ADMIN_ID).is_empty());
    assert_eq!(h.status_of(alice().id).await, None);
}

#[tokio::test]
async fn admin_without_entries_keeps_full_access() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let admin = admin();
    save_detailed_entry(&h, &admin).await;
    assert_eq!(h.entry_count(ADMIN_ID).await, 1);
    let mark = h.mark();
    h.send_text(&admin, "/liste").await;
    assert!(h.sent_since_contains(mark, ADMIN_ID, "GEHEIMORT"));
}

// =============================================================================
// Migration of an existing single-user database
// =============================================================================

/// Create a database file in the layout of v1.4.0 (no `users` table) with
/// entries of an admin and of a user that is no longer listed.
async fn create_v1_4_database(path: &str) {
    use sqlx::sqlite::SqliteConnectOptions;
    use std::str::FromStr;
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path))
        .unwrap()
        .create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    for sql in [
        "CREATE TABLE entries (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, \
         type TEXT NOT NULL, timestamp TEXT NOT NULL, company TEXT NULL, partner_name TEXT NULL, \
         location TEXT NULL, quality INTEGER NULL, keywords TEXT NULL, description TEXT NULL, \
         created_at TEXT NOT NULL)",
        "CREATE TABLE entry_keywords (entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE, \
         keyword TEXT NOT NULL, position INTEGER NOT NULL, PRIMARY KEY (entry_id, keyword))",
        "CREATE TABLE entry_partners (entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE, \
         name TEXT NOT NULL, position INTEGER NOT NULL, PRIMARY KEY (entry_id, name))",
        "INSERT INTO entries VALUES (1, 1001, 'detailed', '2026-11-01 21:00', 'Mit anderer Person', \
         'Julia', 'Zuhause', 9, 'Entspannt', 'Alt', '2026-11-01T21:05:00+01:00')",
        "INSERT INTO entries VALUES (2, 1001, 'simple', '2026-11-03 08:00', NULL, NULL, NULL, NULL, \
         NULL, NULL, '2026-11-03T08:00:00+01:00')",
        "INSERT INTO entries VALUES (3, 4242, 'simple', '2026-10-01 10:00', NULL, NULL, NULL, NULL, \
         NULL, NULL, '2026-10-01T10:00:00+02:00')",
        "INSERT INTO entry_keywords VALUES (1, 'Entspannt', 0)",
        "INSERT INTO entry_partners VALUES (1, 'Julia', 0)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;
}

#[tokio::test]
async fn migration_keeps_existing_data_and_assigns_it_to_the_previous_users() {
    use orgasmus_tracker::database::Database;
    let file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path().to_str().unwrap().to_string();
    create_v1_4_database(&path).await;

    let db = Database::connect(&path).await.unwrap();
    let h = Harness::with_db(
        common::test_config(&[ADMIN_ID], &["Entspannt"]),
        db,
        Some(file),
    )
    .await;

    // All entries are still there, with their user and details
    let admin_entries = h.db.get_all_entries(ADMIN_ID).await.unwrap();
    assert_eq!(admin_entries.len(), 2);
    assert_eq!(admin_entries[0].location.as_deref(), Some("Zuhause"));
    assert_eq!(admin_entries[0].partner_name.as_deref(), Some("Julia"));
    assert_eq!(admin_entries[0].description.as_deref(), Some("Alt"));
    assert_eq!(h.entry_count(4242).await, 1);

    // The listed ID is an admin with full access, the former user is paused
    assert_eq!(h.status_of(ADMIN_ID).await, Some(UserStatus::Approved));
    assert_eq!(h.status_of(4242).await, Some(UserStatus::Paused));

    let admin = admin();
    let mark = h.mark();
    h.send_text(&admin, "/liste").await;
    let list = h.texts_since(mark, ADMIN_ID).join("\n");
    assert!(list.contains("(2 gesamt)"), "{list}");
    assert!(list.contains("Zuhause"));
    let mark = h.mark();
    h.send_text(&admin, "/statistik").await;
    assert!(h.sent_since_contains(mark, ADMIN_ID, "Julia"));
    save_simple_entry(&h, &admin).await;
    assert_eq!(h.entry_count(ADMIN_ID).await, 3);

    // The former user can read their data but not write
    let former = TgUser::new(4242, "Früher", Some("frueher"));
    let mark = h.mark();
    h.send_text(&former, "/liste").await;
    assert!(h.sent_since_contains(mark, 4242, "(1 gesamt)"));
    assert!(h.sent_since_contains(mark, 4242, "01.10.2026"));
    let mark = h.mark();
    h.send_text(&former, "/orgasmus").await;
    assert!(h.sent_since_contains(mark, 4242, "pausiert"));
    assert_eq!(h.entry_count(4242).await, 1);

    // The admin sees the former user (name known after their first message)
    // and can reactivate them
    h.send_text(&admin, "/admin").await;
    h.press(&admin, "Nutzerliste").await;
    h.press(&admin, "Früher").await;
    h.press(&admin, "Wieder aktivieren").await;
    assert_eq!(h.status_of(4242).await, Some(UserStatus::Approved));
}

#[tokio::test]
async fn migration_is_idempotent_and_keeps_admin_decisions_across_restarts() {
    use orgasmus_tracker::database::Database;
    let file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path().to_str().unwrap().to_string();
    create_v1_4_database(&path).await;

    {
        let db = Database::connect(&path).await.unwrap();
        db.sync_admins(&[ADMIN_ID].into_iter().collect())
            .await
            .unwrap();
        // Admin approves the former user and a new one is rejected
        db.change_user_status(4242, &[UserStatus::Paused], UserStatus::Approved)
            .await
            .unwrap();
        db.create_access_request(5555, &Default::default())
            .await
            .unwrap();
        db.change_user_status(5555, &[UserStatus::Pending], UserStatus::Rejected)
            .await
            .unwrap();
        db.add_entry(NewEntry {
            user_id: 4242,
            entry_type: "simple",
            timestamp: "2026-12-01 10:00",
            ..Default::default()
        })
        .await
        .unwrap();
        db.pool().close().await;
    }

    // Restart twice
    for _ in 0..2 {
        let db = Database::connect(&path).await.unwrap();
        db.sync_admins(&[ADMIN_ID].into_iter().collect())
            .await
            .unwrap();
        assert_eq!(
            db.get_user(4242).await.unwrap().unwrap().status,
            UserStatus::Approved
        );
        assert_eq!(
            db.get_user(5555).await.unwrap().unwrap().status,
            UserStatus::Rejected
        );
        assert_eq!(
            db.get_user(ADMIN_ID).await.unwrap().unwrap().status,
            UserStatus::Approved
        );
        assert_eq!(db.get_all_entries(ADMIN_ID).await.unwrap().len(), 2);
        assert_eq!(db.get_all_entries(4242).await.unwrap().len(), 2);
        db.pool().close().await;
    }
}

// =============================================================================
// Telegram's limits: message length and flood control
// =============================================================================

/// 429 without a waiting time, so that the tests do not have to wait.
const TOO_MANY_REQUESTS: ApiFailure = ApiFailure::TooManyRequests { retry_after: 0 };

#[tokio::test]
async fn list_and_deletion_work_with_ten_entries_of_maximum_length() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let partners: Vec<String> = (0..10).map(|i| format!("{i}{}", "p".repeat(99))).collect();
    let keywords: Vec<String> = (0..15)
        .map(|i| format!("{i:02}{}", "k".repeat(18)))
        .collect();
    for _ in 0..11 {
        h.db.add_entry(NewEntry {
            user_id: user.id,
            entry_type: "detailed",
            timestamp: "2026-12-17 12:00",
            company: Some("Mit anderer Person"),
            partners: &partners,
            location: Some(&"o".repeat(100)),
            quality: Some(10),
            keywords: &keywords,
            description: Some(&"n".repeat(300)),
            created_at: None,
        })
        .await
        .unwrap();
    }

    // The simulated API refuses messages that are too long, like Telegram
    let mark = h.mark();
    h.send_text(&user, "/liste").await;
    assert!(h.sent_since_contains(mark, user.id, "(11 gesamt) – Seite 1/2"));
    h.press(&user, "Einträge löschen").await;
    assert!(h.sent_since_contains(mark, user.id, "Wähle die Nummern"));
    for number in 1..=10 {
        h.press(&user, &format!("⬜ {number}")).await;
    }
    h.press(&user, "Auswahl löschen (10)").await;
    assert!(h.sent_since_contains(mark, user.id, "Sicherheitsabfrage"));
    h.press(&user, "Ja, endgültig löschen").await;
    assert!(h.sent_since_contains(mark, user.id, "erfolgreich gelöscht"));
    assert_eq!(h.entry_count(user.id).await, 1);
    assert!(h.refused_calls().is_empty());
}

#[tokio::test]
async fn requests_refused_by_the_flood_control_are_sent_again() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();

    // New messages
    let mark = h.mark();
    h.fail_next(
        "sendMessage",
        1,
        ApiFailure::TooManyRequests { retry_after: 1 },
    );
    let start = std::time::Instant::now();
    h.send_text(&user, "/orgasmus").await;
    assert!(
        start.elapsed() >= std::time::Duration::from_secs(1),
        "waits"
    );
    assert_eq!(h.texts_since(mark, user.id).len(), 1, "sent only once");

    // Button answers and edited messages, up to three retries each
    let mark = h.mark();
    h.fail_next("answerCallbackQuery", 3, TOO_MANY_REQUESTS);
    h.fail_next("editMessageText", 3, TOO_MANY_REQUESTS);
    h.press(&user, "Einfach (Jetzt)").await;
    assert!(h.sent_since_contains(mark, user.id, "erfolgreich gespeichert"));
    assert_eq!(h.entry_count(user.id).await, 1);

    // File uploads
    let mark = h.mark();
    h.fail_next("sendDocument", 1, TOO_MANY_REQUESTS);
    h.send_text(&user, "/export").await;
    let uploads = h.calls_since(mark);
    let upload = uploads.iter().find(|c| c.method == "sendDocument").unwrap();
    assert!(upload.raw.contains(";simple;"), "{}", upload.raw);

    assert_eq!(h.refused_calls().len(), 8);
}

#[tokio::test]
async fn flood_control_retries_are_limited_and_other_errors_not_retried() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();

    // Given up after three retries
    h.fail_next("sendMessage", 4, TOO_MANY_REQUESTS);
    h.expect_handler_error("Retry after 0");
    h.send_text(&user, "/hilfe").await;
    assert_eq!(h.refused_calls().len(), 4);

    // A waiting time that is too long is not waited for
    h.fail_next(
        "sendMessage",
        1,
        ApiFailure::TooManyRequests { retry_after: 3600 },
    );
    h.expect_handler_error("Retry after 3600");
    h.send_text(&user, "/hilfe").await;
    assert_eq!(h.refused_calls().len(), 5);

    // Other errors are not retried
    h.fail_next("sendMessage", 1, ApiFailure::BadRequest);
    h.expect_handler_error("simulated failure");
    h.send_text(&user, "/hilfe").await;
    assert_eq!(h.refused_calls().len(), 6);

    let mark = h.mark();
    h.send_text(&user, "/hilfe").await;
    assert_eq!(h.texts_since(mark, user.id).len(), 1, "works again");
}

#[tokio::test]
async fn replies_to_users_without_access_are_not_retried() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = alice();

    h.fail_next("sendMessage", 1, TOO_MANY_REQUESTS);
    h.expect_handler_error("Retry after 0");
    h.send_text(&user, "/start").await;
    assert_eq!(h.refused_calls().len(), 1);
    assert!(h.texts_since(0, user.id).is_empty());

    // But the admins are notified reliably of a new request
    h.send_text(&user, "/start").await;
    h.fail_next("sendMessage", 1, TOO_MANY_REQUESTS);
    h.press(&user, "Freischaltung anfragen").await;
    assert!(h.sent_since_contains(0, ADMIN_ID, "Neue Anfrage auf Freischaltung"));
}

#[tokio::test]
async fn simple_entry_is_saved_only_once_if_the_confirmation_fails() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();

    h.send_text(&user, "/orgasmus").await;
    h.fail_next("editMessageText", 1, ApiFailure::BadRequest);
    h.expect_handler_error("simulated failure");
    h.press(&user, "Einfach (Jetzt)").await;
    assert_eq!(h.entry_count(user.id).await, 1);

    // The button is still shown; pressing it again saves nothing
    let mark = h.mark();
    h.press(&user, "Einfach (Jetzt)").await;
    assert!(h.alerts_since(mark)[0].contains("schon gespeichert"));
    assert_eq!(h.entry_count(user.id).await, 1);

    // Neither does the old button while a new entry has been started
    let old_message = h.find_button(user.id, "Einfach (Jetzt)").unwrap().0;
    h.send_text(&user, "/orgasmus").await;
    h.press_raw(&user, old_message, TYPE_SIMPLE).await;
    assert_eq!(h.entry_count(user.id).await, 1);
    h.press(&user, "Einfach (Jetzt)").await;
    assert_eq!(h.entry_count(user.id).await, 2);
}

#[tokio::test]
async fn detailed_entry_is_saved_only_once_if_the_confirmation_fails() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();

    // Saved with "Fertigstellen"
    h.send_text(&user, "/orgasmus").await;
    h.press(&user, "Ausführlich").await;
    h.fail_next("editMessageText", 1, ApiFailure::BadRequest);
    h.expect_handler_error("simulated failure");
    h.press(&user, "Fertigstellen").await;
    assert_eq!(h.entry_count(user.id).await, 1);
    let mark = h.mark();
    h.press(&user, "Fertigstellen").await;
    assert!(h.alerts_since(mark)[0].contains("schon gespeichert"));
    assert_eq!(h.entry_count(user.id).await, 1);

    // Saved by sending the description
    h.send_text(&user, "/orgasmus").await;
    h.press(&user, "Ausführlich").await;
    h.press(&user, "Jetzt (Aktuelle Zeit)").await;
    h.press(&user, "Alleine").await;
    h.send_text(&user, "Zuhause").await;
    h.press(&user, "⭐ 7").await;
    h.press(&user, "➡️ Weiter").await;
    h.fail_next("sendMessage", 1, ApiFailure::BadRequest);
    h.expect_handler_error("simulated failure");
    h.send_text(&user, "Schön").await;
    assert_eq!(h.entry_count(user.id).await, 2);
    h.send_text(&user, "Schön").await;
    h.press_raw(&user, 1, ACTION_FINISH).await;
    assert_eq!(h.entry_count(user.id).await, 2);
}

#[tokio::test]
async fn help_matches_the_rights_of_the_user() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (admin, user) = (admin(), alice());
    request_and_approve(&h, &admin, &user).await;

    let mark = h.mark();
    h.send_text(&admin, "/hilfe").await;
    h.send_text(&user, "/help").await;
    let admin_help = h.texts_since(mark, admin.id);
    let user_help = h.texts_since(mark, user.id);
    assert_eq!((admin_help.len(), user_help.len()), (1, 1));
    assert!(admin_help[0].contains("/admin"));
    assert!(!user_help[0].contains("/admin"));
    assert!(user_help[0].contains("/orgasmus"));
    // The harness configures keywords, so their step is described
    assert!(user_help[0].contains("🏷️ Stichworte"));

    h.db.change_user_status(user.id, &[UserStatus::Approved], UserStatus::Paused)
        .await
        .unwrap();
    let mark = h.mark();
    h.send_text(&user, "/hilfe").await;
    let paused_help = h.texts_since(mark, user.id);
    assert!(paused_help[0].contains("Dein Profil ist pausiert"));
    assert!(!paused_help[0].contains("/orgasmus"));
}

// =============================================================================
// Messages to users that do not arrive
// =============================================================================

/// Text of the newest message or edit in the admin's chat.
fn latest_admin_text(h: &Harness, mark: usize) -> String {
    h.texts_since(mark, ADMIN_ID).pop().expect("no text")
}

/// Every admin action that sends a message to the user, with the buttons to
/// press and the status before and after it (`None` = data deleted).
const NOTIFYING_ACTIONS: [(&[&str], UserStatus, Option<UserStatus>, &str); 6] = [
    (
        &["Annehmen"],
        UserStatus::Pending,
        Some(UserStatus::Approved),
        "✅ <b>Freigeschaltet.</b>",
    ),
    (
        &["Ablehnen"],
        UserStatus::Pending,
        Some(UserStatus::Rejected),
        "❌ <b>Abgelehnt.</b>",
    ),
    (
        &["Doch freischalten"],
        UserStatus::Rejected,
        Some(UserStatus::Approved),
        "✅ <b>Freigeschaltet.</b>",
    ),
    (
        &["Deaktivieren"],
        UserStatus::Approved,
        Some(UserStatus::Paused),
        "⏸️ <b>Pausiert.</b>",
    ),
    (
        &["Wieder aktivieren"],
        UserStatus::Paused,
        Some(UserStatus::Approved),
        "▶️ <b>Wieder aktiviert.</b>",
    ),
    (
        &[
            "Alle Daten löschen",
            "Ja, weiter zu Schritt 2",
            "Ja, endgültig alles löschen",
        ],
        UserStatus::Approved,
        None,
        "🗑️ <b>Gelöscht.</b>",
    ),
];

#[tokio::test]
async fn admin_sees_whether_the_message_reached_the_user() {
    let failures = [
        (None, "📨 Der Nutzer wurde benachrichtigt."),
        (
            Some(ApiFailure::Blocked),
            "⚠️ Nachricht nicht zugestellt: Der Nutzer hat den Bot blockiert.",
        ),
        (
            Some(ApiFailure::AccountDeleted),
            "⚠️ Nachricht nicht zugestellt: Das Telegram-Konto des Nutzers gibt es nicht mehr.",
        ),
        (
            Some(ApiFailure::BadRequest),
            "⚠️ Nachricht nicht zugestellt. Der Grund steht im Log.",
        ),
        (
            // Longer than the bot is willing to wait
            Some(ApiFailure::TooManyRequests { retry_after: 60 }),
            "⚠️ Nachricht nicht zugestellt. Der Grund steht im Log.",
        ),
        (
            Some(ApiFailure::Unreadable),
            "⚠️ Nachricht vielleicht nicht zugestellt: Die Verbindung zu Telegram war gestört.",
        ),
    ];
    for (buttons, before, after, notice) in NOTIFYING_ACTIONS {
        for (failure, delivery) in failures {
            let case = format!("{buttons:?}, {failure:?}");
            let h = Harness::new(&[ADMIN_ID]).await;
            h.send_text(&alice(), "/start").await;
            h.press(&alice(), "Freischaltung anfragen").await;
            if before != UserStatus::Pending {
                let all = [
                    UserStatus::Pending,
                    UserStatus::Approved,
                    UserStatus::Paused,
                ];
                h.db.change_user_status(alice().id, &all, before)
                    .await
                    .unwrap();
            }
            h.db.add_entry(NewEntry {
                user_id: alice().id,
                entry_type: "simple",
                timestamp: "2026-12-01 21:15",
                ..Default::default()
            })
            .await
            .unwrap();
            let (message_id, _) = h.find_button(ADMIN_ID, "Annehmen").unwrap();
            h.press_raw(
                &admin(),
                message_id,
                &AdminAction::User(alice().id).to_data(),
            )
            .await;

            let (last, first) = buttons.split_last().unwrap();
            for button in first {
                h.press(&admin(), button).await;
            }
            let mark = h.mark();
            if let Some(failure) = failure {
                h.fail_next("sendMessage", 1, failure);
            }
            h.press(&admin(), last).await;

            let text = latest_admin_text(&h, mark);
            assert!(text.contains(notice), "{case}: {text}");
            assert!(text.contains(delivery), "{case}: {text}");
            assert_eq!(text.matches("📨 Der Nutzer wurde").count(), {
                usize::from(failure.is_none())
            });
            // The action itself never depends on the message
            assert_eq!(h.status_of(alice().id).await, after, "{case}");
            let entries = h.entry_count(alice().id).await;
            assert_eq!(entries, usize::from(after.is_some()), "{case}");
            // One attempt, so the message can never arrive twice
            let messages = h.texts_since(mark, alice().id).len();
            assert_eq!(messages, usize::from(failure.is_none()), "{case}");
            assert_eq!(h.refused_calls().len(), usize::from(failure.is_some()));
            // The admin can go on from the same message
            assert!(h.find_button(ADMIN_ID, "🔙").is_some(), "{case}");
        }
    }
}

#[tokio::test]
async fn a_message_delayed_by_the_flood_control_counts_as_delivered() {
    let h = Harness::new(&[ADMIN_ID]).await;
    h.send_text(&alice(), "/start").await;
    h.press(&alice(), "Freischaltung anfragen").await;
    h.fail_next(
        "sendMessage",
        1,
        ApiFailure::TooManyRequests { retry_after: 1 },
    );
    let mark = h.mark();
    h.press(&admin(), "Annehmen").await;
    let text = latest_admin_text(&h, mark);
    assert!(
        text.contains("📨 Der Nutzer wurde benachrichtigt."),
        "{text}"
    );
    assert!(h.sent_since_contains(mark, alice().id, "Du wurdest freigeschaltet"));
}

#[tokio::test]
async fn a_lost_connection_does_not_claim_that_the_message_is_lost() {
    // Nothing listens on this port
    let url = url::Url::parse("http://127.0.0.1:1").unwrap();
    let bot = Bot::new("123456:TEST").set_api_url(url);
    let error = bot.get_me().await.unwrap_err();
    assert!(matches!(error, RequestError::Network(_)), "{error:?}");
    assert_eq!(Delivery::from_error(&error), Delivery::Unknown);
}
