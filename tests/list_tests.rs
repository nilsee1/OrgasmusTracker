//! Tests of `/liste`: turning pages and, above all, that deleting entries
//! removes exactly the confirmed entries and never anything else.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{Harness, TgUser};
use orgasmus_tracker::access::UserStatus;
use orgasmus_tracker::handlers::State;
use orgasmus_tracker::list::{
    render_list, render_selection, shown_selection, ListAction, DELETE_CONFIRM_INACTIVE_ALERT,
    LIST_CHANGED_ALERT, NOTHING_SELECTED_ALERT,
};
use orgasmus_tracker::models::{EntriesPage, Entry, NewEntry};
use sqlx::Row;
use teloxide::dispatching::dialogue::Storage;
use teloxide::types::{ChatId, InlineKeyboardMarkup};

const ADMIN_ID: i64 = 1001;

fn admin() -> TgUser {
    TgUser::new(ADMIN_ID, "Nils", Some("nils_admin"))
}

fn alice() -> TgUser {
    TgUser::new(2001, "Alice", Some("alice_tg"))
}

fn bob() -> TgUser {
    TgUser::new(2002, "Bob", None)
}

async fn set_status(h: &Harness, user: &TgUser, status: UserStatus) {
    use UserStatus::*;
    h.db.create_access_request(user.id, &Default::default())
        .await
        .unwrap();
    h.db.change_user_status(user.id, &[Pending, Approved, Paused, Rejected], status)
        .await
        .unwrap();
}

/// Timestamp of test entry `i`; every entry has its own minute.
fn timestamp(i: usize) -> String {
    format!(
        "2026-{:02}-{:02} 12:{:02}",
        1 + i / 600,
        1 + (i / 60) % 10,
        i % 60
    )
}

/// The timestamp as shown in the chat.
fn shown(timestamp: &str) -> String {
    orgasmus_tracker::utils::format_timestamp_display(timestamp)
}

async fn add_entry(h: &Harness, user_id: i64, i: usize) -> i64 {
    h.db.add_entry(NewEntry {
        user_id,
        entry_type: "detailed",
        timestamp: &timestamp(i),
        company: Some("Mit anderer Person"),
        partners: &["Julia".to_string(), format!("Person {}", i % 4)],
        location: Some("Zuhause"),
        quality: Some(1 + (i % 10) as i64),
        keywords: &["Entspannt".to_string(), format!("Wort {}", i % 5)],
        description: Some(&format!("Notiz {i}")),
        created_at: None,
    })
    .await
    .unwrap()
}

/// Add `count` entries, oldest first. Returns the IDs in the order of the
/// list: index 0 is number 1 (the newest entry).
async fn add_entries(h: &Harness, user_id: i64, count: usize) -> Vec<i64> {
    let mut ids = Vec::new();
    for i in 0..count {
        ids.push(add_entry(h, user_id, i).await);
    }
    ids.reverse();
    ids
}

/// Every row of every table with entry data, by entry ID.
async fn snapshot(h: &Harness) -> BTreeMap<i64, Vec<String>> {
    let mut rows: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for query in [
        "SELECT id AS entry_id, 'entry' || '|' || user_id || '|' || type || '|' || timestamp
            || '|' || COALESCE(company, '-') || '|' || COALESCE(partner_name, '-')
            || '|' || COALESCE(location, '-') || '|' || COALESCE(quality, '-')
            || '|' || COALESCE(keywords, '-') || '|' || COALESCE(description, '-')
            || '|' || created_at AS data FROM entries ORDER BY id",
        "SELECT entry_id, 'keyword' || '|' || keyword || '|' || position AS data
            FROM entry_keywords ORDER BY entry_id, position",
        "SELECT entry_id, 'partner' || '|' || name || '|' || position AS data
            FROM entry_partners ORDER BY entry_id, position",
    ] {
        for row in sqlx::query(query).fetch_all(h.db.pool()).await.unwrap() {
            rows.entry(row.get("entry_id"))
                .or_default()
                .push(row.get("data"));
        }
    }
    rows
}

/// `before` without the entries `deleted` (which must have existed).
fn without(before: &BTreeMap<i64, Vec<String>>, deleted: &[i64]) -> BTreeMap<i64, Vec<String>> {
    let mut expected = before.clone();
    for id in deleted {
        let rows = expected.remove(id).expect("entry existed");
        assert_eq!(rows.len(), 5, "entry, two keywords, two partners");
    }
    expected
}

async fn state_of(h: &Harness, user: &TgUser) -> State {
    std::sync::Arc::clone(&h.storage)
        .get_dialogue(ChatId(user.id))
        .await
        .unwrap()
        .unwrap_or_default()
}

/// Text that message `message_id` currently shows.
fn message_text(h: &Harness, chat_id: i64, message_id: i32) -> String {
    h.calls()
        .into_iter()
        .rev()
        .find(|c| {
            c.chat_id == Some(chat_id)
                && c.message_id == Some(message_id)
                && (c.method == "sendMessage" || c.method == "editMessageText")
        })
        .expect("message exists")
        .text()
}

/// The entries in a list, selection or prompt text: number -> shown date.
fn entries_in_text(text: &str) -> BTreeMap<usize, String> {
    text.lines()
        .filter_map(|line| {
            let (number, rest) = line.strip_prefix("<b>")?.split_once(".</b> 📅 <b>")?;
            let (date, _) = rest.split_once("</b>")?;
            Some((number.parse().ok()?, date.to_string()))
        })
        .collect()
}

/// Labels of the buttons currently shown in message `message_id`.
fn labels(h: &Harness, chat_id: i64, message_id: i32) -> Vec<String> {
    let keyboards = h.current_keyboards(chat_id);
    let Some(markup) = keyboards.get(&message_id) else {
        return Vec::new();
    };
    let markup: InlineKeyboardMarkup = serde_json::from_value(markup.clone()).unwrap();
    markup
        .inline_keyboard
        .into_iter()
        .flatten()
        .map(|b| b.text)
        .collect()
}

/// Send /liste and return the message ID of the list.
async fn open_list(h: &Harness, user: &TgUser) -> i32 {
    let mark = h.mark();
    h.send_text(user, "/liste").await;
    let calls = h.calls_since(mark);
    let list = calls.iter().rfind(|c| c.method == "sendMessage").unwrap();
    list.message_id.unwrap()
}

/// A page of simple entries with the IDs 1, 2, 3, … without a database.
fn page_of(total: usize, page: usize) -> EntriesPage {
    let entries = (page * 10 + 1..=total.min(page * 10 + 10))
        .map(|id| Entry {
            id: id as i64,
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
        })
        .collect();
    EntriesPage {
        entries,
        page,
        total,
    }
}

fn button_rows(keyboard: &InlineKeyboardMarkup) -> Vec<Vec<&str>> {
    keyboard
        .inline_keyboard
        .iter()
        .map(|row| row.iter().map(|b| b.text.as_str()).collect())
        .collect()
}

// =============================================================================
// Buttons and views without a bot
// =============================================================================

#[test]
fn list_actions_survive_the_callback_data() {
    for page in [0, 1, 12, usize::MAX] {
        for action in [
            ListAction::Show(page),
            ListAction::Select(page),
            ListAction::Toggle {
                page,
                entry_id: i64::MAX,
            },
            ListAction::Confirm(page),
            ListAction::Execute(page),
        ] {
            let data = action.to_data();
            assert_eq!(ListAction::parse(&data), Some(action), "{data}");
            assert!(data.starts_with("LIST_"));
            assert!(data.len() <= 64, "Telegram's limit: {data}");
        }
    }
}

#[test]
fn buttons_of_old_lists_belong_to_the_first_page() {
    for (data, action) in [
        ("LIST_DEL_MODE", ListAction::Select(0)),
        ("LIST_DEL_CONFIRM", ListAction::Confirm(0)),
        ("LIST_DEL_EXEC", ListAction::Execute(0)),
        ("LIST_DEL_CANCEL", ListAction::Show(0)),
        (
            "LIST_TOGGLE_123",
            ListAction::Toggle {
                page: 0,
                entry_id: 123,
            },
        ),
    ] {
        assert_eq!(ListAction::parse(data), Some(action), "{data}");
    }
}

#[test]
fn malformed_callback_data_is_no_list_action() {
    for data in [
        "",
        "LIST_",
        "LIST_PAGE",
        "LIST_PAGE_",
        "LIST_PAGE_x",
        "LIST_PAGE_-1",
        "LIST_PAGE_1_2",
        "LIST_TOGGLE_",
        "LIST_TOGGLE_1_",
        "LIST_TOGGLE__1",
        "LIST_TOGGLE_1_2_3",
        "LIST_DEL_EXEC_x",
        "LIST_DEL_1",
        "ADM_L_1",
        "KW_TOGGLE_1",
    ] {
        assert_eq!(ListAction::parse(data), None, "{data}");
    }
}

#[test]
fn page_buttons_are_only_shown_where_there_is_a_page() {
    let delete = "🗑️ Einträge löschen";
    for (total, page, expected) in [
        (1, 0, vec![vec![delete]]),
        (10, 0, vec![vec![delete]]),
        (11, 0, vec![vec!["Weiter ▶️"], vec![delete]]),
        (11, 1, vec![vec!["◀️ Zurück"], vec![delete]]),
        (30, 1, vec![vec!["◀️ Zurück", "Weiter ▶️"], vec![delete]]),
        (30, 2, vec![vec!["◀️ Zurück"], vec![delete]]),
    ] {
        let (_, keyboard) = render_list(&page_of(total, page), true, None);
        assert_eq!(button_rows(&keyboard.unwrap()), expected, "{total} {page}");
    }

    // Read-only: the same page buttons, never the delete button
    let (_, keyboard) = render_list(&page_of(30, 1), false, None);
    assert_eq!(
        button_rows(&keyboard.unwrap()),
        [["◀️ Zurück", "Weiter ▶️"]]
    );
    assert!(render_list(&page_of(10, 0), false, None).1.is_none());
    assert!(render_list(&page_of(0, 0), true, None).1.is_none());
}

#[test]
fn selection_has_continuous_numbers_and_no_page_buttons() {
    let page = page_of(25, 1);
    let (text, keyboard) = render_selection(&page, &BTreeSet::new());
    assert!(text.contains("nur für diese Seite"));
    assert_eq!(
        button_rows(&keyboard),
        [
            vec!["⬜ 11", "⬜ 12", "⬜ 13", "⬜ 14", "⬜ 15"],
            vec!["⬜ 16", "⬜ 17", "⬜ 18", "⬜ 19", "⬜ 20"],
            vec!["❌ Abbrechen"],
        ]
    );

    // Entries of other pages (1 and 21) are neither shown nor counted
    let (_, keyboard) = render_selection(&page, &BTreeSet::from([1, 12, 20, 21]));
    assert_eq!(
        button_rows(&keyboard),
        [
            vec!["⬜ 11", "☑️ 12", "⬜ 13", "⬜ 14", "⬜ 15"],
            vec!["⬜ 16", "⬜ 17", "⬜ 18", "⬜ 19", "☑️ 20"],
            vec!["🗑️ Auswahl löschen (2)"],
            vec!["❌ Abbrechen"],
        ]
    );
    assert_eq!(
        shown_selection(Some(&keyboard)),
        ((11..=20).collect(), BTreeSet::from([12, 20]))
    );
    assert_eq!(shown_selection(None), (Vec::new(), BTreeSet::new()));

    // With a single page there is nothing to explain
    let (text, _) = render_selection(&page_of(3, 0), &BTreeSet::new());
    assert!(!text.contains("nur für diese Seite"));
}

// =============================================================================
// Turning pages
// =============================================================================

#[tokio::test]
async fn pages_show_all_entries_with_continuous_numbers() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    add_entries(&h, user.id, 25).await;
    add_entries(&h, bob().id, 12).await;
    let before = snapshot(&h).await;

    let list = open_list(&h, &user).await;
    for (page, numbers, buttons) in [
        (1, 1..=10, vec!["Weiter ▶️", "🗑️ Einträge löschen"]),
        (
            2,
            11..=20,
            vec!["◀️ Zurück", "Weiter ▶️", "🗑️ Einträge löschen"],
        ),
        (3, 21..=25, vec!["◀️ Zurück", "🗑️ Einträge löschen"]),
    ] {
        let text = message_text(&h, user.id, list);
        assert!(text.contains(&format!("(25 gesamt) – Seite {page}/3")));
        let expected: BTreeMap<usize, String> = numbers
            .map(|number| (number, shown(&timestamp(25 - number))))
            .collect();
        assert_eq!(entries_in_text(&text), expected);
        assert_eq!(labels(&h, user.id, list), buttons);
        if page < 3 {
            // The same message is edited
            assert_eq!(h.press(&user, "Weiter ▶️").await, list);
        }
    }

    h.press(&user, "◀️ Zurück").await;
    assert!(message_text(&h, user.id, list).contains("Seite 2/3"));
    h.press(&user, "◀️ Zurück").await;
    assert!(message_text(&h, user.id, list).contains("Seite 1/3"));
    assert_eq!(snapshot(&h).await, before);
}

#[tokio::test]
async fn up_to_ten_entries_have_no_page_buttons() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();

    let list = open_list(&h, &user).await;
    assert!(message_text(&h, user.id, list).contains("noch keine Einträge"));
    assert!(labels(&h, user.id, list).is_empty());

    add_entries(&h, user.id, 10).await;
    let list = open_list(&h, &user).await;
    let text = message_text(&h, user.id, list);
    assert!(text.contains("(10 gesamt)") && !text.contains("Seite"));
    assert_eq!(labels(&h, user.id, list), ["🗑️ Einträge löschen"]);
}

#[tokio::test]
async fn double_taps_and_missing_pages_do_no_harm() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    add_entries(&h, user.id, 15).await;
    let before = snapshot(&h).await;
    let list = open_list(&h, &user).await;

    // The second tap changes nothing, which Telegram reports as an error
    let next = ListAction::Show(1).to_data();
    h.press_raw(&user, list, &next).await;
    h.press_raw(&user, list, &next).await;
    assert_eq!(h.refused_calls(), ["editMessageText"]);
    assert!(message_text(&h, user.id, list).contains("Seite 2/2"));

    // A page that does not exist is the last page
    h.press_raw(&user, list, &ListAction::Show(0).to_data())
        .await;
    h.press_raw(&user, list, &ListAction::Show(usize::MAX).to_data())
        .await;
    assert!(message_text(&h, user.id, list).contains("Seite 2/2"));
    h.press_raw(&user, list, "LIST_UNKNOWN_1").await;
    assert_eq!(snapshot(&h).await, before);
}

#[tokio::test]
async fn turning_pages_leaves_an_entry_in_progress_alone() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    add_entries(&h, user.id, 15).await;
    let list = open_list(&h, &user).await;

    h.send_text(&user, "/orgasmus").await;
    h.press(&user, "Ausführlich").await;
    let draft = state_of(&h, &user).await;
    h.press_raw(&user, list, &ListAction::Show(1).to_data())
        .await;
    assert_eq!(state_of(&h, &user).await, draft);
    h.press(&user, "Fertigstellen").await;
    assert_eq!(h.entry_count(user.id).await, 16);
}

// =============================================================================
// Deleting
// =============================================================================

#[tokio::test]
async fn deleting_on_the_second_page_removes_exactly_the_selected_entries() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (user, other) = (admin(), alice());
    set_status(&h, &other, UserStatus::Approved).await;
    let ids = add_entries(&h, user.id, 25).await;
    add_entries(&h, other.id, 25).await;
    let before = snapshot(&h).await;

    let list = open_list(&h, &user).await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 11").await;
    h.press(&user, "⬜ 13").await;
    h.press(&user, "⬜ 20").await;
    h.press(&user, "☑️ 13").await;
    h.press(&user, "Auswahl löschen (2)").await;

    let prompt = message_text(&h, user.id, list);
    assert!(prompt.contains("Sicherheitsabfrage") && prompt.contains("<b>2</b>"));
    assert_eq!(
        entries_in_text(&prompt),
        BTreeMap::from([(11, shown(&timestamp(14))), (20, shown(&timestamp(5)))])
    );
    assert_eq!(snapshot(&h).await, before, "nothing is deleted yet");

    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(
        snapshot(&h).await,
        without(&before, &[ids[10], ids[19]]),
        "all other rows are unchanged, also those of the other user"
    );

    // Still on page 2, which is filled up from page 3
    let text = message_text(&h, user.id, list);
    assert!(text.contains("2 Eintrag/Einträge erfolgreich gelöscht"));
    assert!(text.contains("(23 gesamt) – Seite 2/3"));
    assert_eq!(entries_in_text(&text).len(), 10);
    assert_eq!(state_of(&h, &user).await, State::Start);
}

#[tokio::test]
async fn a_selection_only_applies_to_its_page() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 30).await;
    let before = snapshot(&h).await;

    // Select on page 1, but go to page 2 instead of deleting
    let list = open_list(&h, &user).await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 3").await;
    assert!(h.find_button(user.id, "Weiter ▶️").is_none());
    h.press(&user, "❌ Abbrechen").await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Einträge löschen").await;
    assert!(!labels(&h, user.id, list).iter().any(|l| l.contains("☑️")));
    assert!(h.find_button(user.id, "Auswahl löschen").is_none());

    // Buttons of other pages on this message select nothing here
    for id in [ids[0], ids[2], ids[25]] {
        let action = ListAction::Toggle {
            page: 1,
            entry_id: id,
        };
        h.press_raw(&user, list, &action.to_data()).await;
        assert!(!labels(&h, user.id, list).iter().any(|l| l.contains("☑️")));
    }

    h.press(&user, "⬜ 12").await;
    h.press(&user, "Auswahl löschen (1)").await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(snapshot(&h).await, without(&before, &[ids[11]]));
}

#[tokio::test]
async fn cancel_and_back_keep_the_page_and_delete_nothing() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    add_entries(&h, user.id, 25).await;
    let before = snapshot(&h).await;

    let list = open_list(&h, &user).await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 14").await;
    h.press(&user, "⬜ 17").await;
    h.press(&user, "Auswahl löschen (2)").await;
    let execute = h.find_button(user.id, "Ja, endgültig löschen").unwrap().1;

    // Back: same page, same selection, and the prompt is no longer active
    h.press(&user, "Zurück zur Auswahl").await;
    let shown_labels = labels(&h, user.id, list);
    for label in ["☑️ 14", "☑️ 17", "⬜ 11", "🗑️ Auswahl löschen (2)"] {
        assert!(shown_labels.iter().any(|l| l == label), "{label}");
    }
    let mark = h.mark();
    h.press_raw(&user, list, &execute).await;
    assert_eq!(h.alerts_since(mark), [DELETE_CONFIRM_INACTIVE_ALERT]);

    // Cancel: same page, not active either
    h.press(&user, "Auswahl löschen (2)").await;
    h.press(&user, "❌ Abbrechen").await;
    assert!(message_text(&h, user.id, list).contains("Seite 2/3"));
    let mark = h.mark();
    h.press_raw(&user, list, &execute).await;
    assert_eq!(h.alerts_since(mark), [DELETE_CONFIRM_INACTIVE_ALERT]);
    assert_eq!(snapshot(&h).await, before);
}

#[tokio::test]
async fn deleting_the_whole_last_page_shows_the_new_last_page() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 21).await;
    let before = snapshot(&h).await;

    let list = open_list(&h, &user).await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 21").await;
    h.press(&user, "Auswahl löschen (1)").await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(snapshot(&h).await, without(&before, &[ids[20]]));
    assert!(message_text(&h, user.id, list).contains("(20 gesamt) – Seite 2/2"));

    // All ten entries of a page
    h.press(&user, "Einträge löschen").await;
    for number in 11..=20 {
        h.press(&user, &format!("⬜ {number}")).await;
    }
    h.press(&user, "Auswahl löschen (10)").await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(snapshot(&h).await, without(&before, &ids[10..]));
    let text = message_text(&h, user.id, list);
    assert!(text.contains("(10 gesamt)") && !text.contains("Seite"));

    // And the rest
    h.press(&user, "Einträge löschen").await;
    for number in 1..=10 {
        h.press(&user, &format!("⬜ {number}")).await;
    }
    h.press(&user, "Auswahl löschen (10)").await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert!(snapshot(&h).await.is_empty());
    assert!(message_text(&h, user.id, list).contains("noch keine Einträge"));
    assert!(labels(&h, user.id, list).is_empty());
}

#[tokio::test]
async fn double_taps_while_deleting_do_no_harm() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 15).await;
    let before = snapshot(&h).await;
    let list = open_list(&h, &user).await;
    h.press(&user, "Einträge löschen").await;

    let confirm = ListAction::Confirm(0).to_data();
    let mark = h.mark();
    h.press_raw(&user, list, &confirm).await;
    assert_eq!(h.alerts_since(mark), [NOTHING_SELECTED_ALERT]);

    // Confirm twice: the prompt stays active
    h.press(&user, "⬜ 2").await;
    h.press_raw(&user, list, &confirm).await;
    h.press_raw(&user, list, &confirm).await;
    assert!(message_text(&h, user.id, list).contains("Sicherheitsabfrage"));
    assert_eq!(snapshot(&h).await, before);

    // Execute twice: the second tap deletes nothing more
    let execute = ListAction::Execute(0).to_data();
    h.press_raw(&user, list, &execute).await;
    let mark = h.mark();
    h.press_raw(&user, list, &execute).await;
    assert_eq!(h.alerts_since(mark), [DELETE_CONFIRM_INACTIVE_ALERT]);
    assert_eq!(snapshot(&h).await, without(&before, &[ids[1]]));
}

// =============================================================================
// The list changes while entries are being selected
// =============================================================================

#[tokio::test]
async fn a_new_entry_while_selecting_refreshes_the_numbers_first() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 25).await;

    let list = open_list(&h, &user).await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 11").await;
    h.press(&user, "⬜ 20").await;

    // A new entry moves everything by one: 11 becomes 12, 20 goes to page 3
    add_entry(&h, user.id, 100).await;
    let before = snapshot(&h).await;
    let mark = h.mark();
    h.press(&user, "Auswahl löschen (2)").await;
    assert_eq!(h.alerts_since(mark), [LIST_CHANGED_ALERT]);
    assert!(
        !matches!(state_of(&h, &user).await, State::DeleteConfirm { .. }),
        "no prompt for an outdated list"
    );
    let text = message_text(&h, user.id, list);
    assert_eq!(entries_in_text(&text)[&12], shown(&timestamp(14)));
    let shown_labels = labels(&h, user.id, list);
    assert!(shown_labels.iter().any(|l| l == "☑️ 12"), "still selected");
    assert!(shown_labels.iter().any(|l| l == "⬜ 11"));

    // The refreshed selection works as usual
    let mark = h.mark();
    h.press(&user, "Auswahl löschen (1)").await;
    assert!(h.alerts_since(mark).is_empty());
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(snapshot(&h).await, without(&before, &[ids[10]]));
}

#[tokio::test]
async fn selecting_in_an_outdated_list_selects_the_entry_the_user_saw() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 5).await;
    let list = open_list(&h, &user).await;
    h.press(&user, "Einträge löschen").await;

    add_entry(&h, user.id, 100).await;
    let before = snapshot(&h).await;
    let mark = h.mark();
    h.press(&user, "⬜ 1").await;
    assert_eq!(h.alerts_since(mark), [LIST_CHANGED_ALERT]);
    // Number 1 on the screen was the entry that is number 2 now
    let shown_labels = labels(&h, user.id, list);
    assert!(shown_labels.iter().any(|l| l == "⬜ 1"));
    assert!(shown_labels.iter().any(|l| l == "☑️ 2"));
    h.press(&user, "Auswahl löschen (1)").await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(snapshot(&h).await, without(&before, &[ids[0]]));
}

#[tokio::test]
async fn a_prompt_deletes_its_entries_even_if_they_moved_to_another_page() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 20).await;
    open_list(&h, &user).await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 10").await;
    h.press(&user, "Auswahl löschen (1)").await;

    for i in 0..3 {
        add_entry(&h, user.id, 100 + i).await;
    }
    let before = snapshot(&h).await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(snapshot(&h).await, without(&before, &[ids[9]]));
}

#[tokio::test]
async fn two_open_lists_cannot_delete_for_each_other() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 25).await;
    let before = snapshot(&h).await;

    // Prompt in the first list, then turn a page in the second one
    let second = open_list(&h, &user).await;
    let first = open_list(&h, &user).await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 1").await;
    h.press(&user, "Auswahl löschen (1)").await;
    let execute = ListAction::Execute(0).to_data();
    let mark = h.mark();
    h.press_raw(&user, second, &execute).await;
    assert_eq!(h.alerts_since(mark), [DELETE_CONFIRM_INACTIVE_ALERT]);
    h.press_raw(&user, second, &ListAction::Show(2).to_data())
        .await;
    let mark = h.mark();
    h.press_raw(&user, first, &execute).await;
    assert_eq!(h.alerts_since(mark), [DELETE_CONFIRM_INACTIVE_ALERT]);
    assert_eq!(snapshot(&h).await, before);

    // A prompt in the second list removes the buttons of the first prompt
    h.press_raw(&user, first, &ListAction::Select(0).to_data())
        .await;
    h.press(&user, "⬜ 1").await;
    h.press(&user, "Auswahl löschen (1)").await;
    h.press_raw(&user, second, &ListAction::Select(2).to_data())
        .await;
    let toggle = ListAction::Toggle {
        page: 2,
        entry_id: ids[24],
    };
    h.press_raw(&user, second, &toggle.to_data()).await;
    h.press_raw(&user, second, &ListAction::Confirm(2).to_data())
        .await;
    h.press_raw(&user, first, &execute).await;
    assert_eq!(snapshot(&h).await, before);
    h.press_raw(&user, second, &ListAction::Execute(2).to_data())
        .await;
    assert_eq!(snapshot(&h).await, without(&before, &[ids[24]]));
}

#[tokio::test]
async fn buttons_of_a_list_from_the_previous_version_still_work() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let ids = add_entries(&h, user.id, 15).await;
    let before = snapshot(&h).await;
    let list = open_list(&h, &user).await;

    h.press_raw(&user, list, "LIST_DEL_MODE").await;
    h.press_raw(&user, list, &format!("LIST_TOGGLE_{}", ids[4]))
        .await;
    h.press_raw(&user, list, "LIST_DEL_CONFIRM").await;
    h.press_raw(&user, list, "LIST_DEL_CANCEL").await;
    assert!(message_text(&h, user.id, list).contains("Seite 1/2"));
    h.press_raw(&user, list, "LIST_DEL_EXEC").await;
    assert_eq!(snapshot(&h).await, before);

    h.press_raw(&user, list, "LIST_DEL_MODE").await;
    h.press_raw(&user, list, &format!("LIST_TOGGLE_{}", ids[4]))
        .await;
    h.press_raw(&user, list, "LIST_DEL_CONFIRM").await;
    h.press_raw(&user, list, "LIST_DEL_EXEC").await;
    assert_eq!(snapshot(&h).await, without(&before, &[ids[4]]));
}

// =============================================================================
// Rights
// =============================================================================

/// Every button that selects or deletes something, for entry `entry_id`.
fn delete_actions(entry_id: i64) -> Vec<String> {
    let mut data: Vec<String> = [0, 1]
        .into_iter()
        .flat_map(|page| {
            [
                ListAction::Select(page),
                ListAction::Toggle { page, entry_id },
                ListAction::Confirm(page),
                ListAction::Execute(page),
            ]
        })
        .map(ListAction::to_data)
        .collect();
    data.extend(["LIST_DEL_MODE", "LIST_DEL_CONFIRM", "LIST_DEL_EXEC"].map(String::from));
    data.push(format!("LIST_TOGGLE_{entry_id}"));
    data
}

#[tokio::test]
async fn paused_users_can_turn_pages_but_not_delete() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = alice();
    set_status(&h, &user, UserStatus::Approved).await;
    let ids = add_entries(&h, user.id, 15).await;
    let before = snapshot(&h).await;

    // Paused while a prompt is open: it can no longer be confirmed
    let old = open_list(&h, &user).await;
    h.press(&user, "Einträge löschen").await;
    h.press(&user, "⬜ 1").await;
    h.press(&user, "Auswahl löschen (1)").await;
    set_status(&h, &user, UserStatus::Paused).await;
    let mark = h.mark();
    h.press_raw(&user, old, &ListAction::Execute(0).to_data())
        .await;
    assert!(h.alerts_since(mark)[0].contains("pausiert"));
    assert_eq!(snapshot(&h).await, before);

    let list = open_list(&h, &user).await;
    assert_eq!(labels(&h, user.id, list), ["Weiter ▶️"]);
    let mark = h.mark();
    h.press(&user, "Weiter ▶️").await;
    assert!(h.alerts_since(mark).is_empty());
    assert_eq!(
        entries_in_text(&message_text(&h, user.id, list)).len(),
        5,
        "second page"
    );
    assert_eq!(labels(&h, user.id, list), ["◀️ Zurück"]);

    for data in delete_actions(ids[0]) {
        let mark = h.mark();
        h.press_raw(&user, list, &data).await;
        assert!(h.alerts_since(mark)[0].contains("pausiert"), "{data}");
    }
    assert_eq!(snapshot(&h).await, before);
}

#[tokio::test]
async fn users_without_access_cannot_open_pages() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = alice();
    add_entries(&h, user.id, 15).await;
    let before = snapshot(&h).await;

    for status in [None, Some(UserStatus::Pending), Some(UserStatus::Rejected)] {
        if let Some(status) = status {
            set_status(&h, &user, status).await;
        }
        let mut actions = delete_actions(1);
        actions.push(ListAction::Show(1).to_data());
        for data in actions {
            let mark = h.mark();
            h.press_raw(&user, 1, &data).await;
            assert_eq!(h.alerts_since(mark).len(), 1, "{status:?} {data}");
            assert!(h.texts_since(mark, user.id).is_empty());
        }
    }
    assert_eq!(snapshot(&h).await, before);
}

#[tokio::test]
async fn entries_of_other_users_can_be_neither_seen_nor_deleted() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (user, other) = (alice(), bob());
    set_status(&h, &user, UserStatus::Approved).await;
    set_status(&h, &other, UserStatus::Approved).await;
    let own = add_entries(&h, user.id, 12).await;
    let foreign = add_entries(&h, other.id, 12).await;
    let before = snapshot(&h).await;

    let list = open_list(&h, &user).await;
    h.press(&user, "Einträge löschen").await;
    for data in delete_actions(foreign[0]) {
        h.press_raw(&user, list, &data).await;
    }
    assert_eq!(snapshot(&h).await, before);

    // Even a prompt that contains foreign IDs deletes only own entries
    std::sync::Arc::clone(&h.storage)
        .update_dialogue(
            ChatId(user.id),
            State::DeleteConfirm {
                ids: vec![foreign[0], own[0], foreign[1]],
                last_keyboard_msg_id: Some(list),
            },
        )
        .await
        .unwrap();
    h.press_raw(&user, list, &ListAction::Execute(0).to_data())
        .await;
    assert_eq!(snapshot(&h).await, without(&before, &[own[0]]));
}

// =============================================================================
// Limits and random use
// =============================================================================

#[tokio::test]
async fn every_page_of_maximum_length_entries_fits_into_a_message() {
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = admin();
    let partners: Vec<String> = (0..10).map(|i| format!("{i}{}", "&".repeat(99))).collect();
    let keywords: Vec<String> = (0..15)
        .map(|i| format!("{i:02}{}", "😀".repeat(18)))
        .collect();
    for _ in 0..30 {
        h.db.add_entry(NewEntry {
            user_id: user.id,
            entry_type: "detailed",
            timestamp: "2026-12-17 12:00",
            company: Some("Mit anderer Person"),
            partners: &partners,
            location: Some(&"<".repeat(100)),
            quality: Some(10),
            keywords: &keywords,
            description: Some(&"😀".repeat(300)),
            created_at: None,
        })
        .await
        .unwrap();
    }

    // The simulated API refuses messages that are too long, like Telegram
    open_list(&h, &user).await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Weiter ▶️").await;
    h.press(&user, "Einträge löschen").await;
    for number in 21..=30 {
        h.press(&user, &format!("⬜ {number}")).await;
    }
    h.press(&user, "Auswahl löschen (10)").await;
    h.press(&user, "Ja, endgültig löschen").await;
    assert_eq!(h.entry_count(user.id).await, 20);
    assert!(h.refused_calls().is_empty(), "{:?}", h.refused_calls());
}

/// Small deterministic random numbers (SplitMix64).
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % limit as u64) as usize
    }
}

/// Press random buttons in up to three open lists while entries are added.
/// After every step: the numbers on the buttons match the text, and entries
/// only disappear when a prompt is confirmed, and then exactly those that the
/// prompt showed.
async fn random_use(seed: u64) {
    let h = Harness::new(&[ADMIN_ID]).await;
    let (user, other) = (admin(), alice());
    let mut random = Random(seed);
    add_entries(&h, other.id, 15).await;
    for i in 0..33 {
        add_entry(&h, user.id, i).await;
    }
    let mut added = 33;
    let mut lists = vec![open_list(&h, &user).await];
    let mut texts = BTreeMap::from([(lists[0], message_text(&h, user.id, lists[0]))]);
    let mut before = snapshot(&h).await;
    let mut deletions = 0;

    for step in 0..300 {
        let mark = h.mark();
        let mut may_delete: Option<BTreeSet<String>> = None;
        match random.below(20) {
            0..=1 => {
                // Also in between the existing entries
                let id = add_entry(&h, user.id, added).await;
                added += 1;
                if random.below(2) == 0 {
                    sqlx::query("UPDATE entries SET timestamp = ? WHERE id = ?")
                        .bind(format!("2025-01-01 {:02}:{:02}", added / 60, added % 60))
                        .bind(id)
                        .execute(h.db.pool())
                        .await
                        .unwrap();
                }
                before = snapshot(&h).await;
            }
            2 => {
                lists.push(open_list(&h, &user).await);
                if lists.len() > 3 {
                    lists.remove(0);
                }
            }
            _ => {
                let list = lists[random.below(lists.len())];
                let keyboards = h.current_keyboards(user.id);
                let Some(markup) = keyboards.get(&list) else {
                    continue;
                };
                let buttons: Vec<&str> = markup["inline_keyboard"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|row| row.as_array().unwrap())
                    .map(|button| button["callback_data"].as_str().unwrap())
                    .collect();
                // Often go on towards the deletion, otherwise press anything
                let next = buttons.iter().find(|data| {
                    matches!(
                        ListAction::parse(data),
                        Some(
                            ListAction::Select(_) | ListAction::Confirm(_) | ListAction::Execute(_)
                        )
                    )
                });
                let data = match next {
                    Some(next) if random.below(2) == 0 => next,
                    _ => buttons[random.below(buttons.len())],
                };
                if matches!(ListAction::parse(data), Some(ListAction::Execute(_))) {
                    let prompt = entries_in_text(&texts[&list]);
                    may_delete = Some(prompt.into_values().collect());
                }
                h.press_raw(&user, list, data).await;
            }
        }

        for call in h.calls_since(mark) {
            if call.method == "sendMessage" || call.method == "editMessageText" {
                texts.insert(call.message_id.unwrap(), call.text());
            }
        }

        let after = snapshot(&h).await;
        let deleted: Vec<i64> = before
            .keys()
            .filter(|id| !after.contains_key(id))
            .copied()
            .collect();
        assert_eq!(after, without(&before, &deleted), "seed {seed} step {step}");
        if !deleted.is_empty() {
            let dates: BTreeSet<String> = deleted
                .iter()
                .map(|id| {
                    let fields: Vec<&str> = before[id][0].split('|').collect();
                    assert_eq!(fields[1], ADMIN_ID.to_string(), "only own entries");
                    shown(fields[3])
                })
                .collect();
            assert_eq!(Some(dates), may_delete, "seed {seed} step {step}");
            deletions += 1;
        }
        before = after;

        // The number on every button is the number of that entry in the text
        for (message_id, markup) in h.current_keyboards(user.id) {
            let in_text = entries_in_text(&texts[&message_id]);
            for button in markup["inline_keyboard"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|row| row.as_array().unwrap())
            {
                let data = button["callback_data"].as_str().unwrap();
                let Some(ListAction::Toggle { entry_id, .. }) = ListAction::parse(data) else {
                    continue;
                };
                let label = button["text"].as_str().unwrap();
                let number: usize = label.split(' ').nth(1).unwrap().parse().unwrap();
                // Entries that another list deleted meanwhile cannot be checked
                if let Some(rows) = before.get(&entry_id) {
                    let date = shown(rows[0].split('|').nth(3).unwrap());
                    assert_eq!(in_text[&number], date, "seed {seed} step {step}");
                }
            }
        }
    }
    eprintln!("seed {seed}: {deletions} deletions");
    assert!(deletions >= 5, "seed {seed}: only {deletions} deletions");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn random_use_never_deletes_anything_unconfirmed() {
    let runs: Vec<_> = (1..=4).map(|seed| tokio::spawn(random_use(seed))).collect();
    for run in runs {
        run.await.unwrap();
    }
}
