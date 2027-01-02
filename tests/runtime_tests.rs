//! Tests of the running bot (`runtime::run`) against the simulated Bot API:
//! receiving updates, a log without private content, and stopping.

mod common;

use std::collections::BTreeMap;
use std::future::Future;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use common::{ApiFailure, Harness, TgUser, UNREADABLE_ANSWER};
use orgasmus_tracker::access::UserStatus;
use orgasmus_tracker::bot::menu_commands;
use orgasmus_tracker::logging::{describe_raw_update, describe_update};
use orgasmus_tracker::runtime::{run, stop_signal};
use serde_json::{json, Value};
use teloxide::types::Update;
use teloxide::{ApiError, RequestError};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

const ADMIN_ID: i64 = 1001;

/// A user whose name and messages must not appear in the log.
fn secret_user() -> TgUser {
    let mut user = TgUser::new(ADMIN_ID, "GEHEIMVORNAME", Some("geheimusername"));
    user.last_name = Some("GEHEIMNACHNAME".to_string());
    user
}

// =============================================================================
// Helpers
// =============================================================================

/// Collects everything logged at the level used in production ("info").
struct LogCapture(Mutex<Vec<String>>);

impl log::Log for LogCapture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let line = format!("{} {} {}", record.level(), record.target(), record.args());
        self.0.lock().unwrap().push(line);
    }

    fn flush(&self) {}
}

/// The log of one test. The tests of this file share one process and one log,
/// so they run one after the other while they hold this.
struct TestLog {
    capture: &'static LogCapture,
    _only_one_test: MutexGuard<'static, ()>,
}

impl TestLog {
    fn start() -> Self {
        static CAPTURE: OnceLock<LogCapture> = OnceLock::new();
        static ONLY_ONE_TEST: Mutex<()> = Mutex::new(());
        let only_one_test = ONLY_ONE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let capture = CAPTURE.get_or_init(|| LogCapture(Mutex::new(Vec::new())));
        if log::set_logger(capture).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
        capture.0.lock().unwrap().clear();
        Self {
            capture,
            _only_one_test: only_one_test,
        }
    }

    fn text(&self) -> String {
        self.capture.0.lock().unwrap().join("\n")
    }

    fn assert_contains(&self, expected: &str) {
        let text = self.text();
        assert!(text.contains(expected), "no '{expected}' in:\n{text}");
    }

    fn assert_no_secrets(&self) {
        let text = self.text();
        assert!(!text.to_uppercase().contains("GEHEIM"), "{text}");
    }
}

/// A bot running in the background.
struct RunningBot {
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<(), RequestError>>,
}

impl RunningBot {
    fn start(h: &Harness) -> Self {
        let (stop, stopped) = oneshot::channel::<()>();
        let (bot, config, db) = (h.bot.clone(), Arc::clone(&h.config), Arc::clone(&h.db));
        let task = tokio::spawn(run(bot, config, db, async move {
            stopped.await.unwrap();
        }));
        Self { stop, task }
    }

    /// Stop the bot and wait until it is finished. Returns how long it took.
    async fn stop(self) -> Duration {
        let start = Instant::now();
        self.stop.send(()).expect("the bot is still running");
        finished(self.task).await.expect("the bot ends normally");
        start.elapsed()
    }
}

async fn finished(task: JoinHandle<Result<(), RequestError>>) -> Result<(), RequestError> {
    within_30_s("the bot to end", task).await.unwrap()
}

async fn within_30_s<T>(what: &str, future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), future)
        .await
        .unwrap_or_else(|_| panic!("waited too long for {what}"))
}

async fn wait_until(what: &str, condition: impl Fn() -> bool) {
    within_30_s(what, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}

/// Bodies of all `getUpdates` calls.
fn polls(h: &Harness) -> Vec<Value> {
    let calls = h.calls().into_iter();
    calls
        .filter(|c| c.method == "getUpdates")
        .map(|c| c.body)
        .collect()
}

/// Wait until every queued update up to `last_id` was fetched and confirmed.
async fn wait_until_fetched(h: &Harness, last_id: i32) {
    wait_until("the updates to be fetched", || {
        polls(h)
            .iter()
            .any(|p| p["offset"].as_i64() == Some(last_id as i64 + 1))
    })
    .await
}

fn sent(h: &Harness, text: &str) -> bool {
    h.sent_since_contains(0, ADMIN_ID, text)
}

/// Messages without a command: (content, description in the log).
fn messages_with_secrets() -> Vec<(Value, &'static str)> {
    let file = json!({ "file_id": "GEHEIM1", "file_unique_id": "GEHEIM2", "file_size": 5,
        "width": 10, "height": 10, "duration": 3, "file_name": "GEHEIM.mp4", "mime_type": "video/mp4" });
    let location = json!({ "latitude": 52.5, "longitude": 13.4 });
    vec![
        (json!({ "text": "GEHEIMTEXT" }), "message (text)"),
        (
            json!({ "photo": [file.clone()], "caption": "GEHEIMTEXT" }),
            "message (photo)",
        ),
        (
            json!({ "document": file.clone(), "caption": "GEHEIMTEXT" }),
            "message (document)",
        ),
        (
            // Telegram sends both fields for a GIF
            json!({ "animation": file.clone(), "document": file.clone() }),
            "message (animation)",
        ),
        (
            json!({ "video": file.clone(), "caption": "GEHEIMTEXT" }),
            "message (video)",
        ),
        (json!({ "voice": file }), "message (voice)"),
        (
            json!({ "contact": { "phone_number": "GEHEIM4711", "first_name": "GEHEIMKONTAKT" } }),
            "message (contact)",
        ),
        (json!({ "location": location }), "message (location)"),
        (
            json!({
                "text": "GEHEIMANTWORT",
                "reply_to_message": {
                    "message_id": 1, "date": 1_700_000_000, "text": "GEHEIMZITAT",
                    "chat": { "id": ADMIN_ID, "type": "private", "first_name": "GEHEIMCHAT" }
                }
            }),
            "message (text)",
        ),
    ]
}

// =============================================================================
// Receiving updates and logging
// =============================================================================

#[tokio::test(flavor = "multi_thread")]
async fn running_bot_registers_its_commands_and_answers() {
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    wait_until("the answer", || sent(&h, "/orgasmus")).await;
    bot.stop().await;

    let methods: Vec<String> = h.calls().into_iter().map(|c| c.method).collect();
    assert_eq!(methods[..2], ["setMyCommands", "deleteMyCommands"]);
    let allowed: Vec<Value> =
        serde_json::from_value(polls(&h)[0]["allowed_updates"].clone()).unwrap();
    assert!(allowed.contains(&json!("message")), "{allowed:?}");
    assert!(allowed.contains(&json!("callback_query")), "{allowed:?}");
    log.assert_contains("Bot-Befehle erfolgreich im Telegram-Menü registriert.");
    log.assert_no_secrets();
}

/// Command menus by scope, as Telegram stores them: `None` is the menu for
/// everyone, `Some` the one of a single chat, which takes precedence.
type Menus = BTreeMap<Option<i64>, Vec<String>>;

/// Apply all menu requests of the bot to `menus`.
fn apply_menu_requests(h: &Harness, menus: &mut Menus) {
    for call in h.calls() {
        let scope = call.body.get("scope").map(|scope| {
            assert_eq!(scope["type"], "chat", "{scope}");
            scope["chat_id"].as_i64().unwrap()
        });
        match call.method.as_str() {
            "setMyCommands" => {
                let commands = call.body["commands"].as_array().unwrap().iter();
                let names = commands.map(|c| c["command"].as_str().unwrap().to_string());
                menus.insert(scope, names.collect());
            }
            "deleteMyCommands" => {
                menus.remove(&scope);
            }
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_sees_the_admin_command_in_the_menu() {
    const FORMER_ADMIN: i64 = 2001;
    const PAUSED_USER: i64 = 2002;
    const BLOCKED_THE_BOT: i64 = 2003;
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    for user_id in [FORMER_ADMIN, PAUSED_USER, BLOCKED_THE_BOT] {
        let user = TgUser::new(user_id, "Alice", None);
        h.send_text(&user, "/start").await;
        h.press(&user, "Freischaltung anfragen").await;
    }
    let statuses = [UserStatus::Pending];
    h.db.change_user_status(FORMER_ADMIN, &statuses, UserStatus::Approved)
        .await
        .unwrap();
    h.db.change_user_status(PAUSED_USER, &statuses, UserStatus::Paused)
        .await
        .unwrap();

    // What version 1.5.4 left behind at Telegram
    let with_admin = || vec!["orgasmus".to_string(), "admin".to_string()];
    let mut menus = Menus::from([
        (None, vec!["orgasmus".to_string()]),
        (Some(ADMIN_ID), with_admin()),
        (Some(FORMER_ADMIN), with_admin()),
        (Some(PAUSED_USER), with_admin()),
    ]);
    // One request fails, which must not stop the others or the bot
    h.fail_next("deleteMyCommands", 1, ApiFailure::Blocked);
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    wait_until("the answer", || sent(&h, "/orgasmus")).await;
    bot.stop().await;
    log.assert_contains("Konnte das alte Menü von Nutzer");
    assert!(!log.text().contains("ERROR"), "{}", log.text());

    // The next start removes the remaining one
    let bot = RunningBot::start(&h);
    wait_until("the second start", || {
        h.calls().iter().filter(|c| c.method == "getMe").count() == 2
    })
    .await;
    bot.stop().await;
    log.assert_no_secrets();

    apply_menu_requests(&h, &mut menus);
    let expected = menu_commands().into_iter().map(|c| c.command).collect();
    assert_eq!(menus, Menus::from([(None, expected)]));
    assert!(!menus[&None].contains(&"admin".to_string()));
    // Admins still find the command in the help
    assert!(sent(&h, "/admin"));
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_outside_a_dialogue_are_logged_without_content() {
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    let messages = messages_with_secrets();
    for (content, _) in &messages {
        h.queue_message(&secret_user(), content.clone());
    }
    // Updates of one chat are handled in order, so the rest is done after this
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    wait_until("the answer", || sent(&h, "/orgasmus")).await;
    bot.stop().await;

    for (_, description) in &messages {
        log.assert_contains(&format!("Nicht verarbeitet: {description}"));
    }
    let unhandled = log.text().matches("Nicht verarbeitet").count();
    assert_eq!(unhandled, messages.len());
    assert!(!log.text().contains("WARN"), "{}", log.text());
    assert!(!log.text().contains("ERROR"), "{}", log.text());
    log.assert_no_secrets();
}

#[tokio::test(flavor = "multi_thread")]
async fn unreadable_updates_are_logged_without_content_and_skipped() {
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    // A message in a format teloxide does not know
    let broken = h.queue_message(
        &secret_user(),
        json!({ "text": "GEHEIMTEXT", "date": "GEHEIMDATUM" }),
    );
    let unknown = h.queue_update(json!({ "new_kind": { "text": "GEHEIMTEXT" } }));
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    wait_until("the answer", || sent(&h, "/orgasmus")).await;
    bot.stop().await;

    log.assert_contains("Cannot parse an update");
    log.assert_contains(&format!("message (text), ID {broken}"));
    log.assert_contains(&format!("new_kind (text), ID {unknown}"));
    log.assert_no_secrets();
}

#[tokio::test(flavor = "multi_thread")]
async fn unreadable_answers_are_logged_without_content() {
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    h.fail_next("getUpdates", 1, ApiFailure::Unreadable);
    h.fail_next("sendMessage", 1, ApiFailure::Unreadable);
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    // The first answer fails, the second one arrives
    wait_until("the answer", || sent(&h, "/orgasmus")).await;
    bot.stop().await;

    assert_eq!(h.refused_calls(), ["getUpdates", "sendMessage"]);
    log.assert_contains("Fehler beim Abrufen neuer Nachrichten: InvalidJson(Data error, 36 bytes)");
    log.assert_contains("Fehler beim Verarbeiten eines Updates: InvalidJson(Data error, 36 bytes)");
    assert!(!log.text().contains(UNREADABLE_ANSWER));
    log.assert_no_secrets();
}

#[tokio::test(flavor = "multi_thread")]
async fn other_errors_are_logged_with_their_reason() {
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    h.fail_next("getUpdates", 1, ApiFailure::BadRequest);
    h.fail_next("sendMessage", 1, ApiFailure::Blocked);
    let last = h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    wait_until_fetched(&h, last).await;
    bot.stop().await;

    log.assert_contains("Fehler beim Abrufen neuer Nachrichten: Api(Unknown(\"Bad Request: sim");
    log.assert_contains("Fehler beim Verarbeiten eines Updates: Api(BotBlocked)");
}

#[test]
fn update_descriptions_contain_only_field_names() {
    for (content, expected) in messages_with_secrets() {
        let mut raw = json!({
            "update_id": 7,
            "message": {
                "message_id": 1, "date": 1_700_000_000,
                "chat": { "id": 5, "type": "private", "first_name": "GEHEIMCHAT" },
                "from": { "id": 5, "is_bot": false, "first_name": "GEHEIMVORNAME" }
            }
        });
        for (field, value) in content.as_object().unwrap() {
            raw["message"][field] = value.clone();
        }
        assert_eq!(describe_raw_update(&raw), expected);
        let update: Update = serde_json::from_str(&raw.to_string()).unwrap();
        assert_eq!(describe_update(&update), expected);
    }
    for (raw, expected) in [
        (json!({ "update_id": 1, "message": {} }), "message"),
        (json!({ "update_id": 1, "message": "GEHEIM" }), "message"),
        (json!({ "update_id": 1 }), "unknown"),
        (json!("GEHEIM"), "unknown"),
        (Value::Null, "unknown"),
    ] {
        assert_eq!(describe_raw_update(&raw), expected);
    }
}

// =============================================================================
// Stopping
// =============================================================================

#[tokio::test(flavor = "multi_thread")]
async fn stopping_does_not_wait_for_the_running_poll() {
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    let last = h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    // From here on the bot waits for new updates, which takes 10 seconds
    wait_until_fetched(&h, last).await;
    wait_until("the answer", || sent(&h, "/orgasmus")).await;
    let duration = bot.stop().await;

    assert!(duration < Duration::from_secs(5), "{duration:?}");
    let last_poll = polls(&h).pop().unwrap();
    assert_eq!(last_poll["timeout"], 0, "the last call only confirms");
    assert_eq!(last_poll["offset"], last + 1);
    log.assert_contains("Stoppsignal erhalten, der Bot wird beendet.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_update_is_finished_before_the_bot_ends() {
    let _log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    // The answer is only accepted after one second
    h.fail_next(
        "sendMessage",
        1,
        ApiFailure::TooManyRequests { retry_after: 1 },
    );
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    let bot = RunningBot::start(&h);
    wait_until("the refused answer", || {
        h.refused_calls() == ["sendMessage"]
    })
    .await;
    assert!(!sent(&h, "/orgasmus"));
    bot.stop().await;
    assert!(sent(&h, "/orgasmus"), "the answer was lost");
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_handled_twice_or_lost_after_a_restart() {
    let _log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    let user = secret_user();
    h.send_text(&user, "/orgasmus").await;
    let (message_id, data) = h.find_button(ADMIN_ID, "Einfach (Jetzt)").unwrap();
    let press = json!({
        "callback_query": {
            "id": "1", "chat_instance": "test", "data": data,
            "from": { "id": ADMIN_ID, "is_bot": false, "first_name": "Nils" },
            "message": {
                "message_id": message_id, "date": 1_700_000_000, "text": "ok",
                "chat": { "id": ADMIN_ID, "type": "private", "first_name": "Nils" }
            }
        }
    });

    // `run` has its own dialogues, so the entry is started there again
    h.queue_message(&user, json!({ "text": "/orgasmus" }));
    let bot = RunningBot::start(&h);
    wait_until("the new buttons", || {
        h.find_button(ADMIN_ID, "Einfach (Jetzt)")
            .is_some_and(|(id, _)| id != message_id)
    })
    .await;
    bot.stop().await;

    // Sent while the bot is stopped: handled by the next one, exactly once
    let (new_id, _) = h.find_button(ADMIN_ID, "Einfach (Jetzt)").unwrap();
    let mut press = press;
    press["callback_query"]["message"]["message_id"] = json!(new_id);
    h.queue_message(&user, json!({ "text": "/liste" }));
    let last = h.queue_update(press);
    for _ in 0..2 {
        let bot = RunningBot::start(&h);
        wait_until_fetched(&h, last).await;
        bot.stop().await;
    }
    let lists = h.texts_since(0, ADMIN_ID);
    let lists = lists.iter().filter(|t| t.contains("keine Einträge"));
    assert_eq!(lists.count(), 1);
    // The dialogue was lost with the restart, so the old button saves nothing
    assert_eq!(h.entry_count(ADMIN_ID).await, 0);
    assert_eq!(h.alerts_since(0).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_works_while_the_bot_is_still_starting() {
    let log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
    // Registering the commands has to wait for 20 seconds
    h.fail_next(
        "setMyCommands",
        1,
        ApiFailure::TooManyRequests { retry_after: 20 },
    );
    let bot = RunningBot::start(&h);
    wait_until("the start", || h.refused_calls() == ["setMyCommands"]).await;
    let duration = bot.stop().await;
    assert!(duration < Duration::from_secs(5), "{duration:?}");
    assert!(h.calls().is_empty(), "{:?}", h.calls());
    log.assert_contains("Stoppsignal erhalten");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_token_ends_the_bot_with_an_error() {
    let _log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    h.fail_next("getMe", 1, ApiFailure::InvalidToken);
    let bot = RunningBot::start(&h);
    let result = finished(bot.task).await;
    assert!(
        matches!(result, Err(RequestError::Api(ApiError::InvalidToken))),
        "{result:?}"
    );
    assert!(polls(&h).is_empty());
}

/// Send a signal to this test process, like `docker stop` to the bot.
fn send_signal(name: &str) {
    let command = format!("kill -{} {}", name, std::process::id());
    let status = Command::new("sh").args(["-c", &command]).status().unwrap();
    assert!(status.success());
}

#[tokio::test(flavor = "multi_thread")]
async fn sigterm_and_sigint_stop_the_bot() {
    let _log = TestLog::start();
    for signal in ["TERM", "INT"] {
        let h = Harness::new(&[ADMIN_ID]).await;
        let last = h.queue_message(&secret_user(), json!({ "text": "/hilfe" }));
        let (bot, config, db) = (h.bot.clone(), Arc::clone(&h.config), Arc::clone(&h.db));
        let task = tokio::spawn(run(bot, config, db, stop_signal().unwrap()));
        wait_until_fetched(&h, last).await;
        assert!(!task.is_finished());
        let start = Instant::now();
        send_signal(signal);
        finished(task).await.unwrap();
        assert!(start.elapsed() < Duration::from_secs(5), "{signal}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_before_the_bot_runs_is_not_lost() {
    let _log = TestLog::start();
    let h = Harness::new(&[ADMIN_ID]).await;
    // As in `main`: the signal arrives while the database is being opened
    let stop = stop_signal().unwrap();
    send_signal("TERM");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (bot, config, db) = (h.bot.clone(), Arc::clone(&h.config), Arc::clone(&h.db));
    let task = tokio::spawn(run(bot, config, db, stop));
    finished(task).await.unwrap();
    assert!(polls(&h).is_empty());
}
