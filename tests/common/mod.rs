//! Test harness that runs the real update handler tree (`bot::schema()`)
//! against a simulated Telegram Bot API.
//!
//! A local HTTP mock server answers every Bot API call and records it, so a
//! test can send updates (messages, button presses) as a given Telegram user
//! and then inspect exactly what the bot sent to which chat. Buttons are
//! pressed by their label, and only if the bot currently shows them, as in a
//! real Telegram client.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orgasmus_tracker::bot::{schema, UpdateHandler};
use orgasmus_tracker::config::Config;
use orgasmus_tracker::database::Database;
use orgasmus_tracker::handlers::State;
use orgasmus_tracker::models::MAX_MESSAGE_LENGTH;
use orgasmus_tracker::utils::visible_message_length;
use serde_json::{json, Value};
use teloxide::dispatching::dialogue::InMemStorage;
use teloxide::prelude::*;
use teloxide::types::{Me, Update};
use tempfile::NamedTempFile;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

pub const BOT_ID: i64 = 999_000;

/// One recorded Bot API call.
#[derive(Debug, Clone)]
pub struct ApiCall {
    pub method: String,
    pub body: Value,
    /// Raw body (for multipart requests such as `sendDocument`).
    pub raw: String,
    pub chat_id: Option<i64>,
    /// Assigned (send*) or edited (edit*) message ID.
    pub message_id: Option<i32>,
}

impl ApiCall {
    pub fn text(&self) -> String {
        self.body
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// Callback data of all buttons in this call's inline keyboard.
    pub fn buttons(&self) -> Vec<(String, String)> {
        keyboard_buttons(self.body.get("reply_markup"))
    }
}

fn keyboard_buttons(markup: Option<&Value>) -> Vec<(String, String)> {
    let mut result = Vec::new();
    if let Some(rows) = markup
        .and_then(|m| m.get("inline_keyboard"))
        .and_then(Value::as_array)
    {
        for row in rows {
            for btn in row.as_array().into_iter().flatten() {
                let text = btn.get("text").and_then(Value::as_str).unwrap_or_default();
                let data = btn
                    .get("callback_data")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                result.push((text.to_string(), data.to_string()));
            }
        }
    }
    result
}

/// An error the simulated Bot API answers with instead of executing a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiFailure {
    /// Flood control: "429 Too Many Requests" with the seconds to wait.
    TooManyRequests { retry_after: u32 },
    /// Any other error, which must not be retried.
    BadRequest,
    /// "403 Forbidden": the user blocked the bot.
    Blocked,
    /// "403 Forbidden": the user deleted their Telegram account.
    AccountDeleted,
    /// "401 Unauthorized": the bot token is not valid.
    InvalidToken,
    /// An answer teloxide cannot parse. It contains `UNREADABLE_ANSWER`.
    Unreadable,
}

/// Content of an unreadable answer; it must never be logged.
pub const UNREADABLE_ANSWER: &str = "GEHEIMANTWORT";

impl ApiFailure {
    fn response(self) -> ResponseTemplate {
        match self {
            ApiFailure::TooManyRequests { retry_after } => ResponseTemplate::new(429)
                .set_body_json(json!({
                    "ok": false,
                    "error_code": 429,
                    "description": format!("Too Many Requests: retry after {retry_after}"),
                    "parameters": { "retry_after": retry_after }
                })),
            ApiFailure::BadRequest => bad_request("simulated failure"),
            ApiFailure::Blocked => error(403, "Forbidden: bot was blocked by the user"),
            ApiFailure::AccountDeleted => error(403, "Forbidden: user is deactivated"),
            ApiFailure::InvalidToken => error(401, "Unauthorized"),
            ApiFailure::Unreadable => ResponseTemplate::new(200)
                .set_body_json(json!({ "ok": true, "result": UNREADABLE_ANSWER })),
        }
    }
}

fn error(code: u16, description: &str) -> ResponseTemplate {
    ResponseTemplate::new(code).set_body_json(json!({
        "ok": false,
        "error_code": code,
        "description": description
    }))
}

fn bad_request(description: &str) -> ResponseTemplate {
    error(400, &format!("Bad Request: {description}"))
}

/// Failures planned with `Harness::fail_next`, and the calls they refused.
#[derive(Default)]
struct Failures {
    planned: Vec<(String, ApiFailure)>,
    refused: Vec<String>,
}

/// Text and buttons of a message, as far as the recorded calls tell.
type MessageView = (String, Vec<(String, String)>);

struct Recorder {
    /// Current content of every message, by chat and message ID.
    views: Mutex<BTreeMap<(i64, i32), MessageView>>,
    calls: Arc<Mutex<Vec<ApiCall>>>,
    failures: Arc<Mutex<Failures>>,
    incoming: Arc<Mutex<Vec<Value>>>,
    next_message_id: AtomicI32,
}

impl Recorder {
    /// Like the real Bot API: updates before `offset` are confirmed and never
    /// sent again. Without new updates the answer takes `timeout` seconds.
    fn get_updates(&self, body: &Value) -> ResponseTemplate {
        let offset = body.get("offset").and_then(Value::as_i64).unwrap_or(0);
        let timeout = body.get("timeout").and_then(Value::as_u64).unwrap_or(0);
        let mut incoming = self.incoming.lock().unwrap();
        incoming.retain(|update| update["update_id"].as_i64().unwrap() >= offset);
        let delay = if incoming.is_empty() { timeout } else { 0 };
        ResponseTemplate::new(200)
            .set_body_json(json!({ "ok": true, "result": *incoming }))
            .set_delay(Duration::from_secs(delay))
    }
}

fn multipart_field(raw: &str, name: &str) -> Option<String> {
    let marker = format!("name=\"{}\"", name);
    let start = raw.find(&marker)? + marker.len();
    let rest = &raw[start..];
    let value_start = rest.find("\r\n\r\n")? + 4;
    let value = &rest[value_start..];
    let end = value.find("\r\n")?;
    Some(value[..end].to_string())
}

impl Respond for Recorder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let method = request
            .url
            .path_segments()
            .and_then(|mut s| s.next_back())
            .unwrap_or_default()
            .to_string();
        // teloxide uses "SendMessage"; normalise to the Bot API's "sendMessage"
        let method = {
            let mut chars = method.chars();
            match chars.next() {
                Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
                None => method,
            }
        };
        {
            let mut failures = self.failures.lock().unwrap();
            if let Some(i) = failures.planned.iter().position(|(m, _)| *m == method) {
                let (_, failure) = failures.planned.remove(i);
                failures.refused.push(method);
                return failure.response();
            }
        }
        let raw = String::from_utf8_lossy(&request.body).to_string();
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let chat_id = body
            .get("chat_id")
            .and_then(Value::as_i64)
            .or_else(|| multipart_field(&raw, "chat_id").and_then(|v| v.parse().ok()));

        // Like the real Bot API, refuse texts over the length limit
        let text = body.get("text").and_then(Value::as_str).unwrap_or_default();
        if method.contains("essage") && visible_message_length(text) > MAX_MESSAGE_LENGTH {
            self.failures.lock().unwrap().refused.push(method);
            return bad_request("message is too long");
        }

        let edited_id = body.get("message_id").and_then(Value::as_i64);
        if let (true, Some(chat), Some(mid)) = (method.starts_with("edit"), chat_id, edited_id) {
            let mut views = self.views.lock().unwrap();
            let current = views.get(&(chat, mid as i32));
            let text = match (method.as_str(), current) {
                ("editMessageReplyMarkup", Some((current_text, _))) => current_text.clone(),
                _ => text.to_string(),
            };
            let view = (text, keyboard_buttons(body.get("reply_markup")));
            // Like the real Bot API, refuse edits that change nothing
            if current == Some(&view) {
                self.failures.lock().unwrap().refused.push(method);
                return bad_request(
                    "message is not modified: specified new message content and reply markup \
                    are exactly the same as a current content and reply markup of the message",
                );
            }
            views.insert((chat, mid as i32), view);
        }

        let (result, message_id) = match method.as_str() {
            "answerCallbackQuery" | "setMyCommands" | "deleteMyCommands" | "deleteMessage" => {
                (json!(true), None)
            }
            "getMe" => (me_json(), None),
            "getWebhookInfo" => (
                json!({ "url": "", "has_custom_certificate": false, "pending_update_count": 0 }),
                None,
            ),
            "getUpdates" => (Value::Null, None),
            m if m.starts_with("edit") => {
                let mid = body.get("message_id").and_then(Value::as_i64).unwrap_or(1) as i32;
                (message_json(mid, chat_id.unwrap_or(1)), Some(mid))
            }
            _ => {
                let mid = self.next_message_id.fetch_add(1, Ordering::SeqCst);
                let view = (text.to_string(), keyboard_buttons(body.get("reply_markup")));
                let key = (chat_id.unwrap_or(1), mid);
                self.views.lock().unwrap().insert(key, view);
                (message_json(mid, chat_id.unwrap_or(1)), Some(mid))
            }
        };

        let updates = (method == "getUpdates").then(|| self.get_updates(&body));
        self.calls.lock().unwrap().push(ApiCall {
            method,
            body,
            raw,
            chat_id,
            message_id,
        });
        if let Some(updates) = updates {
            return updates;
        }
        ResponseTemplate::new(200).set_body_json(json!({ "ok": true, "result": result }))
    }
}

fn me_json() -> Value {
    json!({
        "id": BOT_ID, "is_bot": true, "first_name": "Tracker", "username": "TrackerBot",
        "can_join_groups": true, "can_read_all_group_messages": false,
        "supports_inline_queries": false, "can_connect_to_business": false,
        "has_main_web_app": false
    })
}

fn message_json(message_id: i32, chat_id: i64) -> Value {
    json!({
        "message_id": message_id,
        "date": 1_700_000_000,
        "chat": { "id": chat_id, "type": "private", "first_name": "Chat" },
        "from": { "id": BOT_ID, "is_bot": true, "first_name": "Tracker", "username": "TrackerBot" },
        "text": "ok"
    })
}

/// A simulated Telegram user.
#[derive(Debug, Clone)]
pub struct TgUser {
    pub id: i64,
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
}

impl TgUser {
    pub fn new(id: i64, first_name: &str, username: Option<&str>) -> Self {
        Self {
            id,
            first_name: first_name.to_string(),
            last_name: None,
            username: username.map(str::to_string),
        }
    }

    fn json(&self) -> Value {
        let mut v = json!({ "id": self.id, "is_bot": false, "first_name": self.first_name });
        if let Some(l) = &self.last_name {
            v["last_name"] = json!(l);
        }
        if let Some(u) = &self.username {
            v["username"] = json!(u);
        }
        v
    }

    fn private_chat(&self) -> Value {
        json!({ "id": self.id, "type": "private", "first_name": self.first_name })
    }
}

pub struct Harness {
    pub server: MockServer,
    pub bot: Bot,
    pub handler: UpdateHandler,
    pub storage: Arc<InMemStorage<State>>,
    pub config: Arc<Config>,
    pub db: Arc<Database>,
    pub me: Me,
    calls: Arc<Mutex<Vec<ApiCall>>>,
    failures: Arc<Mutex<Failures>>,
    incoming: Arc<Mutex<Vec<Value>>>,
    expected_error: Mutex<Option<String>>,
    next_update_id: AtomicI32,
    next_user_message_id: AtomicI32,
    _db_file: Option<NamedTempFile>,
}

pub fn test_config(admins: &[i64], keywords: &[&str]) -> Config {
    Config {
        bot_token: "123456:TEST".to_string(),
        admin_user_ids: admins.iter().copied().collect::<HashSet<i64>>(),
        db_path: String::new(),
        timezone: chrono_tz::Europe::Berlin,
        keywords: keywords.iter().map(|k| k.to_string()).collect(),
    }
}

impl Harness {
    /// New harness with a fresh database file and the given admins.
    pub async fn new(admins: &[i64]) -> Self {
        let file = NamedTempFile::new().unwrap();
        let db = Database::connect(file.path().to_str().unwrap())
            .await
            .unwrap();
        Self::with_db(
            test_config(admins, &["Entspannt", "Spontan"]),
            db,
            Some(file),
        )
        .await
    }

    /// New harness on an existing database (e.g. for migration tests). Runs
    /// the same start-up steps as `main`: `sync_admins`.
    pub async fn with_db(config: Config, db: Database, file: Option<NamedTempFile>) -> Self {
        db.sync_admins(&config.admin_user_ids).await.unwrap();
        let server = MockServer::start().await;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let failures = Arc::new(Mutex::new(Failures::default()));
        let incoming = Arc::new(Mutex::new(Vec::new()));
        Mock::given(wiremock::matchers::any())
            .respond_with(Recorder {
                views: Mutex::new(BTreeMap::new()),
                calls: Arc::clone(&calls),
                failures: Arc::clone(&failures),
                incoming: Arc::clone(&incoming),
                next_message_id: AtomicI32::new(10_000),
            })
            .mount(&server)
            .await;
        let bot = Bot::new(&config.bot_token).set_api_url(url::Url::parse(&server.uri()).unwrap());
        let me: Me = serde_json::from_value(me_json()).unwrap();
        Self {
            server,
            bot,
            handler: schema(),
            storage: InMemStorage::<State>::new(),
            config: Arc::new(config),
            db: Arc::new(db),
            me,
            calls,
            failures,
            incoming,
            expected_error: Mutex::new(None),
            next_update_id: AtomicI32::new(1),
            next_user_message_id: AtomicI32::new(1),
            _db_file: file,
        }
    }

    async fn dispatch(&self, update: Value) {
        let update: Update = serde_json::from_str(&update.to_string()).expect("valid update");
        if let teloxide::types::UpdateKind::Error(raw) = &update.kind {
            panic!("update could not be parsed by teloxide: {raw}");
        }
        let result = self
            .handler
            .dispatch(dptree::deps![
                self.bot.clone(),
                self.me.clone(),
                Arc::clone(&self.storage),
                Arc::clone(&self.config),
                Arc::clone(&self.db),
                update
            ])
            .await;
        let expected_error = self.expected_error.lock().unwrap().take();
        match result {
            ControlFlow::Break(Ok(())) => {
                assert_eq!(expected_error, None, "the handler should have failed")
            }
            ControlFlow::Break(Err(e)) => match expected_error {
                Some(expected) => assert!(e.to_string().contains(&expected), "{e}"),
                None => panic!("handler error: {e}"),
            },
            // No handler took the update (e.g. free text outside a dialogue)
            ControlFlow::Continue(_) => eprintln!("[harness] update not handled"),
        }
    }

    /// Let the next `times` calls of `method` fail with `failure`.
    pub fn fail_next(&self, method: &str, times: usize, failure: ApiFailure) {
        self.failures
            .lock()
            .unwrap()
            .planned
            .extend(std::iter::repeat_n((method.to_string(), failure), times));
    }

    /// Methods of all calls refused so far. Refused calls are not in `calls`.
    pub fn refused_calls(&self) -> Vec<String> {
        self.failures.lock().unwrap().refused.clone()
    }

    /// The handler of the next update must fail with an error containing
    /// `error`. Without this, every handler error fails the test.
    pub fn expect_handler_error(&self, error: &str) {
        *self.expected_error.lock().unwrap() = Some(error.to_string());
    }

    /// Send a text message (or command) from `user` in the private chat.
    pub async fn send_text(&self, user: &TgUser, text: &str) {
        let update_id = self.next_update_id.fetch_add(1, Ordering::SeqCst);
        let message_id = self.next_user_message_id.fetch_add(1, Ordering::SeqCst);
        self.dispatch(json!({
            "update_id": update_id,
            "message": {
                "message_id": message_id,
                "date": 1_700_000_000,
                "chat": user.private_chat(),
                "from": user.json(),
                "text": text
            }
        }))
        .await;
    }

    /// Queue an update for a bot started with `runtime::run`, which fetches it
    /// itself. `content` is everything except the update ID. Returns the ID.
    pub fn queue_update(&self, content: Value) -> i32 {
        let update_id = self.next_update_id.fetch_add(1, Ordering::SeqCst);
        let mut update = content;
        update["update_id"] = json!(update_id);
        self.incoming.lock().unwrap().push(update);
        update_id
    }

    /// `queue_update` with a private message of `user`. `content` holds the
    /// fields besides the sender, e.g. `{"text": "…"}`.
    pub fn queue_message(&self, user: &TgUser, content: Value) -> i32 {
        let mut message = json!({
            "message_id": self.next_user_message_id.fetch_add(1, Ordering::SeqCst),
            "date": 1_700_000_000,
            "chat": user.private_chat(),
            "from": user.json()
        });
        for (field, value) in content.as_object().unwrap() {
            message[field] = value.clone();
        }
        self.queue_update(json!({ "message": message }))
    }

    /// Send a text message from `user` in a group chat.
    pub async fn send_group_text(&self, user: &TgUser, group_id: i64, text: &str) {
        let update_id = self.next_update_id.fetch_add(1, Ordering::SeqCst);
        self.dispatch(json!({
            "update_id": update_id,
            "message": {
                "message_id": 1,
                "date": 1_700_000_000,
                "chat": { "id": group_id, "type": "group", "title": "Gruppe" },
                "from": user.json(),
                "text": text
            }
        }))
        .await;
    }

    /// Press a button with arbitrary callback data on message `message_id`
    /// (simulates a stale or forged button; normal tests use `press`).
    pub async fn press_raw(&self, user: &TgUser, message_id: i32, data: &str) {
        let markup = self
            .current_keyboards(user.id)
            .get(&message_id)
            .cloned()
            .unwrap_or(Value::Null);
        let update_id = self.next_update_id.fetch_add(1, Ordering::SeqCst);
        let mut message = message_json(message_id, user.id);
        message["chat"] = user.private_chat();
        if !markup.is_null() {
            message["reply_markup"] = markup;
        }
        self.dispatch(json!({
            "update_id": update_id,
            "callback_query": {
                "id": format!("cb{}", update_id),
                "from": user.json(),
                "chat_instance": "test",
                "message": message,
                "data": data
            }
        }))
        .await;
    }

    /// Press the button whose label contains `label` in the newest message of
    /// `user`'s chat that currently shows such a button. Panics if no such
    /// button is shown. Returns the message ID.
    pub async fn press(&self, user: &TgUser, label: &str) -> i32 {
        let (message_id, data) = self.find_button(user.id, label).unwrap_or_else(|| {
            panic!(
                "no button '{}' shown to {}: {:#?}",
                label,
                user.id,
                self.current_keyboards(user.id)
            )
        });
        self.press_raw(user, message_id, &data).await;
        message_id
    }

    /// Message ID and callback data of the newest shown button containing `label`.
    pub fn find_button(&self, chat_id: i64, label: &str) -> Option<(i32, String)> {
        let keyboards = self.current_keyboards(chat_id);
        keyboards.iter().rev().find_map(|(mid, markup)| {
            keyboard_buttons(Some(markup))
                .into_iter()
                .find(|(text, _)| text.contains(label))
                .map(|(_, data)| (*mid, data))
        })
    }

    /// Inline keyboards currently shown in `chat_id`, by message ID, replaying
    /// all sends and edits (an edit without keyboard removes it).
    pub fn current_keyboards(&self, chat_id: i64) -> BTreeMap<i32, Value> {
        let mut keyboards = BTreeMap::new();
        for call in self.calls.lock().unwrap().iter() {
            if call.chat_id != Some(chat_id) {
                continue;
            }
            let Some(mid) = call.message_id else { continue };
            let markup = call.body.get("reply_markup").cloned();
            let has_buttons = !keyboard_buttons(markup.as_ref()).is_empty();
            if call.method.starts_with("send") || call.method.starts_with("edit") {
                if has_buttons {
                    keyboards.insert(mid, markup.unwrap());
                } else {
                    keyboards.remove(&mid);
                }
            }
        }
        keyboards
    }

    /// All recorded calls.
    pub fn calls(&self) -> Vec<ApiCall> {
        self.calls.lock().unwrap().clone()
    }

    /// Number of recorded calls, to look only at the calls after a step.
    pub fn mark(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    pub fn calls_since(&self, mark: usize) -> Vec<ApiCall> {
        self.calls.lock().unwrap()[mark..].to_vec()
    }

    /// Texts sent or edited in `chat_id` since `mark`.
    pub fn texts_since(&self, mark: usize, chat_id: i64) -> Vec<String> {
        self.calls_since(mark)
            .into_iter()
            .filter(|c| c.chat_id == Some(chat_id))
            .filter(|c| c.method == "sendMessage" || c.method == "editMessageText")
            .map(|c| c.text())
            .collect()
    }

    /// Alert texts of answered callback queries since `mark`.
    pub fn alerts_since(&self, mark: usize) -> Vec<String> {
        self.calls_since(mark)
            .into_iter()
            .filter(|c| c.method == "answerCallbackQuery")
            .filter_map(|c| {
                c.body
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect()
    }

    /// Everything the bot sent to `chat_id` (texts, buttons, documents) as one
    /// string, for checks that some data never appears.
    pub fn everything_sent_to(&self, chat_id: i64) -> String {
        self.calls()
            .into_iter()
            .filter(|c| c.chat_id == Some(chat_id))
            .map(|c| c.raw)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Does `chat_id` have any message since `mark` whose text contains `needle`?
    pub fn sent_since_contains(&self, mark: usize, chat_id: i64, needle: &str) -> bool {
        self.texts_since(mark, chat_id)
            .iter()
            .any(|t| t.contains(needle))
    }

    pub async fn status_of(&self, user_id: i64) -> Option<orgasmus_tracker::access::UserStatus> {
        self.db.get_user(user_id).await.unwrap().map(|u| u.status)
    }

    pub async fn entry_count(&self, user_id: i64) -> usize {
        self.db.get_all_entries(user_id).await.unwrap().len()
    }
}
