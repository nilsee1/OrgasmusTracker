//! Access requests of unknown users and the admin mode (`/admin`).
//!
//! - Unknown users can send one access request to the admins. Rejected users
//!   cannot send another one.
//! - Admins approve or reject requests, see a list of all users (Telegram
//!   name, username, number of entries, latest entry; nothing else), pause and
//!   resume users, and delete all data of a user after two confirmations.
//!
//! Every admin action is checked again on the server side: the access level
//! of the pressing user, the target's current status, and for the deletion
//! the confirmation message stored in the dialogue state.

use std::sync::Arc;

use teloxide::prelude::*;
use teloxide::types::{
    CallbackQuery, InlineKeyboardButton, InlineKeyboardMarkup, MessageId, ParseMode,
};
use teloxide::{ApiError, RequestError};

use crate::access::{Access, RequestOutcome, StatusChange, UserOverview, UserProfile, UserStatus};
use crate::config::Config;
use crate::database::Database;
use crate::handlers::{
    clear_previous_keyboard, commands_overview_text, edit_view, ignore_not_modified, HandlerResult,
    MyDialogue, State, PAUSED_ALERT, PAUSED_NOTICE,
};
use crate::logging::describe_request_error;
use crate::telegram::RetryExt;
use crate::utils::format_timestamp_display;

// =============================================================================
// Callback data
// =============================================================================

/// Button of an unknown user to send an access request.
pub const ACCESS_REQUEST: &str = "ACCESS_REQUEST";

/// Prefix of every admin callback.
pub const ADMIN_PREFIX: &str = "ADM_";

/// Number of users per page in the admin lists.
pub const ADMIN_PAGE_SIZE: usize = 8;

/// An admin button, parsed from its callback data. User IDs in the data only
/// select the target; whether the action is allowed is always checked again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminAction {
    /// Main menu with the counts.
    Menu,
    /// List of all users except open requests, page (from 0).
    Users(usize),
    /// List of open access requests, page (from 0).
    Requests(usize),
    /// Details of one user.
    User(i64),
    Approve(i64),
    Reject(i64),
    Pause(i64),
    Resume(i64),
    /// Deletion, step 1 of 2: first warning.
    DeleteStep1(i64),
    /// Deletion, step 2 of 2: final confirmation (stored in the dialogue).
    DeleteStep2(i64),
    /// Deletion confirmed in the final confirmation message.
    DeleteExecute(i64),
    Close,
}

impl AdminAction {
    pub fn to_data(self) -> String {
        match self {
            AdminAction::Menu => "ADM_MENU".to_string(),
            AdminAction::Users(p) => format!("ADM_L_{}", p),
            AdminAction::Requests(p) => format!("ADM_R_{}", p),
            AdminAction::User(id) => format!("ADM_U_{}", id),
            AdminAction::Approve(id) => format!("ADM_OK_{}", id),
            AdminAction::Reject(id) => format!("ADM_NO_{}", id),
            AdminAction::Pause(id) => format!("ADM_PAUSE_{}", id),
            AdminAction::Resume(id) => format!("ADM_RESUME_{}", id),
            AdminAction::DeleteStep1(id) => format!("ADM_DEL1_{}", id),
            AdminAction::DeleteStep2(id) => format!("ADM_DEL2_{}", id),
            AdminAction::DeleteExecute(id) => format!("ADM_DEL3_{}", id),
            AdminAction::Close => "ADM_CLOSE".to_string(),
        }
    }

    pub fn parse(data: &str) -> Option<Self> {
        match data {
            "ADM_MENU" => return Some(AdminAction::Menu),
            "ADM_CLOSE" => return Some(AdminAction::Close),
            _ => {}
        }
        let rest = data.strip_prefix(ADMIN_PREFIX)?;
        let (kind, arg) = rest.rsplit_once('_')?;
        match kind {
            "L" => arg.parse().ok().map(AdminAction::Users),
            "R" => arg.parse().ok().map(AdminAction::Requests),
            _ => {
                let id: i64 = arg.parse().ok()?;
                match kind {
                    "U" => Some(AdminAction::User(id)),
                    "OK" => Some(AdminAction::Approve(id)),
                    "NO" => Some(AdminAction::Reject(id)),
                    "PAUSE" => Some(AdminAction::Pause(id)),
                    "RESUME" => Some(AdminAction::Resume(id)),
                    "DEL1" => Some(AdminAction::DeleteStep1(id)),
                    "DEL2" => Some(AdminAction::DeleteStep2(id)),
                    "DEL3" => Some(AdminAction::DeleteExecute(id)),
                    _ => None,
                }
            }
        }
    }

    fn button(self, label: impl Into<String>) -> InlineKeyboardButton {
        InlineKeyboardButton::callback(label, self.to_data())
    }
}

// =============================================================================
// Texts
// =============================================================================

/// Prompt for a user who has never requested access. Shows the user's own
/// Telegram ID, e.g. to look it up for `ALLOWED_USER_IDS`.
pub fn access_prompt_text(user_id: i64) -> String {
    format!(
        "🔒 <b>Dieser Bot ist privat.</b>\n\n\
        Du bist noch nicht freigeschaltet. Du kannst beim Admin eine Freischaltung \
        anfragen. Dabei werden dein Telegram-Name und dein Username an den Admin \
        übermittelt.\n\n\
        Deine Telegram-ID: <code>{}</code>",
        user_id
    )
}

pub const ACCESS_REQUEST_SENT_TEXT: &str = "📨 <b>Anfrage gesendet!</b>\n\n\
    Deine Anfrage auf Freischaltung wurde an den Admin geschickt. Du bekommst \
    eine Nachricht, sobald darüber entschieden wurde.";

pub const ACCESS_PENDING_TEXT: &str = "⏳ <b>Deine Anfrage wartet noch.</b>\n\n\
    Ein Admin hat noch nicht über deine Freischaltung entschieden. Du bekommst \
    eine Nachricht, sobald es so weit ist.";

pub const ACCESS_REJECTED_TEXT: &str = "⛔ <b>Zugriff verweigert.</b>\n\n\
    Deine Anfrage auf Freischaltung wurde abgelehnt. Eine neue Anfrage ist \
    nicht möglich.";

pub const ACCESS_ALREADY_GRANTED_ALERT: &str = "✅ Du bist bereits freigeschaltet.";

pub const ADMIN_ONLY_ALERT: &str = "⛔ Nur für Admins.";

pub const ADMIN_DELETE_INACTIVE_ALERT: &str =
    "⚠️ Diese Löschbestätigung ist nicht mehr aktiv. Bitte starte das Löschen erneut über /admin.";

pub const ADMIN_TARGET_IS_ADMIN_ALERT: &str =
    "👑 Admins aus der .env können hier nicht pausiert, abgelehnt oder gelöscht werden.";

pub const ADMIN_USER_NOT_FOUND_ALERT: &str = "ℹ️ Diesen Nutzer gibt es nicht (mehr).";

/// Message to a user whose request was approved.
pub fn approved_user_text() -> String {
    format!(
        "✅ <b>Du wurdest freigeschaltet!</b>\n\n\
        Du kannst jetzt deine eigenen Einträge erfassen, ansehen, auswerten und \
        exportieren. Deine Daten sieht niemand außer dir.\n\n{}",
        commands_overview_text(false)
    )
}

pub const REJECTED_USER_TEXT: &str = "⛔ <b>Deine Anfrage auf Freischaltung wurde abgelehnt.</b>";

pub const RESUMED_USER_TEXT: &str = "▶️ <b>Dein Profil ist wieder aktiv.</b>\n\n\
    Du kannst wieder neue Einträge speichern. Starte mit /orgasmus.";

pub const DELETED_USER_TEXT: &str = "🗑️ <b>Deine Daten wurden gelöscht.</b>\n\n\
    Ein Admin hat alle deine Einträge und dein Profil gelöscht. Du bist nicht \
    mehr freigeschaltet.";

fn esc(text: &str) -> String {
    html_escape::encode_text(text).to_string()
}

/// "Name (@username)" with HTML escaping, the name in bold.
pub fn format_user_label(profile: &UserProfile) -> String {
    match &profile.username {
        Some(_) => format!(
            "<b>{}</b> ({})",
            esc(&profile.display_name()),
            esc(&profile.display_username())
        ),
        None => format!("<b>{}</b>", esc(&profile.display_name())),
    }
}

/// Plain button label for a user, at most 40 characters.
pub fn user_button_label(profile: &UserProfile) -> String {
    let mut label = profile.display_name();
    if let Some(u) = &profile.username {
        label = format!("{} (@{})", label, u.trim_start_matches('@'));
    }
    if label.chars().count() > 40 {
        label = label.chars().take(39).collect::<String>() + "…";
    }
    label
}

fn format_last_entry(last_entry: Option<&str>) -> String {
    match last_entry {
        Some(ts) => esc(&format_timestamp_display(ts)),
        None => "–".to_string(),
    }
}

/// Notification sent to every admin for a new access request.
pub fn format_request_notification(profile: &UserProfile) -> String {
    format!(
        "📨 <b>Neue Anfrage auf Freischaltung</b>\n\n\
        👤 Name: <b>{}</b>\n\
        🔗 Username: {}",
        esc(&profile.display_name()),
        esc(&profile.display_username())
    )
}

pub fn request_notification_keyboard(user_id: i64) -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![vec![
        AdminAction::Approve(user_id).button("✅ Annehmen"),
        AdminAction::Reject(user_id).button("❌ Ablehnen"),
    ]])
}

pub fn access_request_keyboard() -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![vec![InlineKeyboardButton::callback(
        "📨 Freischaltung anfragen",
        ACCESS_REQUEST,
    )]])
}

/// Main menu of the admin mode.
pub fn format_admin_menu(counts: &crate::access::UserCounts) -> String {
    format!(
        "🛠️ <b>Adminbereich</b>\n\n\
        ✅ Aktive Nutzer: <b>{}</b>\n\
        ⏸️ Pausiert: <b>{}</b>\n\
        ⏳ Offene Anfragen: <b>{}</b>\n\
        ⛔ Abgelehnt: <b>{}</b>\n\n\
        <i>Im Adminbereich siehst du von anderen Nutzern nur Telegram-Name, \
        Username, Anzahl der Einträge und den Zeitpunkt des letzten Eintrags.</i>",
        counts.approved, counts.paused, counts.pending, counts.rejected
    )
}

pub fn admin_menu_keyboard(pending: i64) -> InlineKeyboardMarkup {
    InlineKeyboardMarkup::new(vec![
        vec![AdminAction::Users(0).button("👥 Nutzerliste")],
        vec![AdminAction::Requests(0).button(format!("📨 Offene Anfragen ({})", pending))],
        vec![AdminAction::Close.button("❌ Schließen")],
    ])
}

/// Which list is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserListKind {
    /// Active, paused and rejected users (everyone except open requests).
    Users,
    /// Open access requests.
    Requests,
}

impl UserListKind {
    pub fn statuses(self) -> &'static [UserStatus] {
        match self {
            UserListKind::Users => &[
                UserStatus::Approved,
                UserStatus::Paused,
                UserStatus::Rejected,
            ],
            UserListKind::Requests => &[UserStatus::Pending],
        }
    }

    fn page_action(self, page: usize) -> AdminAction {
        match self {
            UserListKind::Users => AdminAction::Users(page),
            UserListKind::Requests => AdminAction::Requests(page),
        }
    }
}

/// Number of pages for `count` users (at least 1).
pub fn page_count(count: usize) -> usize {
    count.div_ceil(ADMIN_PAGE_SIZE).max(1)
}

/// Text and keyboard of a user list page. `page` is clamped to the last page.
/// `is_admin` tells which users are admins from the configuration.
pub fn render_user_list(
    kind: UserListKind,
    users: &[UserOverview],
    page: usize,
    is_admin: impl Fn(i64) -> bool,
) -> (String, InlineKeyboardMarkup) {
    let pages = page_count(users.len());
    let page = page.min(pages - 1);
    let start = page * ADMIN_PAGE_SIZE;
    let shown = users.iter().skip(start).take(ADMIN_PAGE_SIZE);

    let title = match kind {
        UserListKind::Users => "👥 <b>Nutzerliste</b>",
        UserListKind::Requests => "📨 <b>Offene Anfragen</b>",
    };
    let mut lines = vec![format!("{} ({} gesamt)", title, users.len())];
    if pages > 1 {
        lines[0].push_str(&format!(" – Seite {}/{}", page + 1, pages));
    }
    lines.push(String::new());

    let mut rows: Vec<Vec<InlineKeyboardButton>> = Vec::new();
    if users.is_empty() {
        lines.push(match kind {
            UserListKind::Users => "Noch keine Nutzer vorhanden.".to_string(),
            UserListKind::Requests => "Es gibt keine offenen Anfragen.".to_string(),
        });
    }
    for (offset, user) in shown.enumerate() {
        let number = start + offset + 1;
        let admin_mark = if is_admin(user.user_id) { " 👑" } else { "" };
        lines.push(format!(
            "{}. {}{}\n    {} · 📊 {} {} · 🕒 {}",
            number,
            format_user_label(&user.profile),
            admin_mark,
            user.status.label(),
            user.entry_count,
            if user.entry_count == 1 {
                "Eintrag"
            } else {
                "Einträge"
            },
            format_last_entry(user.last_entry.as_deref())
        ));
        rows.push(vec![AdminAction::User(user.user_id).button(format!(
            "{}. {}",
            number,
            user_button_label(&user.profile)
        ))]);
    }

    if pages > 1 {
        let mut nav = Vec::new();
        if page > 0 {
            nav.push(kind.page_action(page - 1).button("◀️ Zurück"));
        }
        if page + 1 < pages {
            nav.push(kind.page_action(page + 1).button("Weiter ▶️"));
        }
        rows.push(nav);
    }
    rows.push(vec![AdminAction::Menu.button("🔙 Adminmenü")]);

    (lines.join("\n"), InlineKeyboardMarkup::new(rows))
}

/// Text and keyboard of a user's detail view. `notice` is shown on top, e.g.
/// the result of the last action.
pub fn render_user_detail(
    user: &UserOverview,
    is_admin: bool,
    notice: Option<&str>,
) -> (String, InlineKeyboardMarkup) {
    let mut text = String::new();
    if let Some(n) = notice {
        text.push_str(n);
        text.push_str("\n\n");
    }
    text.push_str(&format!(
        "👤 <b>{}</b>{}\n\
        🔗 Username: {}\n\
        📌 Status: {}\n\
        📊 Einträge: <b>{}</b>\n\
        🕒 Letzter Eintrag: {}",
        esc(&user.profile.display_name()),
        if is_admin { " 👑 Admin" } else { "" },
        esc(&user.profile.display_username()),
        user.status.label(),
        user.entry_count,
        format_last_entry(user.last_entry.as_deref())
    ));

    let id = user.user_id;
    let mut rows: Vec<Vec<InlineKeyboardButton>> = Vec::new();
    if is_admin {
        text.push_str(
            "\n\n<i>Admins werden über ALLOWED_USER_IDS in der .env festgelegt und \
            können hier nicht pausiert oder gelöscht werden.</i>",
        );
    } else {
        match user.status {
            UserStatus::Pending => rows.push(vec![
                AdminAction::Approve(id).button("✅ Annehmen"),
                AdminAction::Reject(id).button("❌ Ablehnen"),
            ]),
            UserStatus::Approved => rows.push(vec![
                AdminAction::Pause(id).button("⏸️ Deaktivieren (pausieren)")
            ]),
            UserStatus::Paused => {
                rows.push(vec![AdminAction::Resume(id).button("▶️ Wieder aktivieren")])
            }
            UserStatus::Rejected => {
                rows.push(vec![AdminAction::Approve(id).button("✅ Doch freischalten")])
            }
        }
        rows.push(vec![
            AdminAction::DeleteStep1(id).button("🗑️ Alle Daten löschen")
        ]);
    }
    let back = match user.status {
        UserStatus::Pending => AdminAction::Requests(0).button("🔙 Zu den Anfragen"),
        _ => AdminAction::Users(0).button("🔙 Zur Nutzerliste"),
    };
    rows.push(vec![back]);

    (text, InlineKeyboardMarkup::new(rows))
}

/// Deletion step 1 of 2: first warning.
pub fn render_delete_step1(user: &UserOverview) -> (String, InlineKeyboardMarkup) {
    let text = format!(
        "⚠️ <b>Alle Daten löschen – Schritt 1 von 2</b>\n\n\
        Möchtest du wirklich <b>alle Daten</b> von {} löschen?\n\n\
        • {} {} werden gelöscht.\n\
        • Das Profil wird entfernt, der Nutzer verliert den Zugang und müsste \
        eine neue Anfrage stellen.\n\n\
        Das kann <b>nicht rückgängig</b> gemacht werden.",
        format_user_label(&user.profile),
        user.entry_count,
        if user.entry_count == 1 {
            "Eintrag"
        } else {
            "Einträge"
        },
    );
    let keyboard = InlineKeyboardMarkup::new(vec![
        vec![AdminAction::DeleteStep2(user.user_id).button("⚠️ Ja, weiter zu Schritt 2")],
        vec![AdminAction::User(user.user_id).button("❌ Nein, abbrechen")],
    ]);
    (text, keyboard)
}

/// Deletion step 2 of 2: final confirmation. The buttons are in the opposite
/// order of step 1, so a double tap cannot confirm both steps.
pub fn render_delete_step2(user: &UserOverview) -> (String, InlineKeyboardMarkup) {
    let text = format!(
        "🛑 <b>Alle Daten löschen – Schritt 2 von 2</b>\n\n\
        Letzte Bestätigung: Alle <b>{}</b> {} und das Profil von {} werden jetzt \
        <b>endgültig</b> gelöscht.\n\n\
        Bist du dir absolut sicher?",
        user.entry_count,
        if user.entry_count == 1 {
            "Eintrag"
        } else {
            "Einträge"
        },
        format_user_label(&user.profile),
    );
    let keyboard = InlineKeyboardMarkup::new(vec![
        vec![AdminAction::User(user.user_id).button("❌ Nein, nichts löschen")],
        vec![AdminAction::DeleteExecute(user.user_id).button("🗑️ Ja, endgültig alles löschen")],
    ]);
    (text, keyboard)
}

/// Return the target of the final deletion confirmation if `state` holds it
/// for exactly message `callback_msg_id` and user `target_user_id`.
pub fn confirmed_admin_delete_target(
    state: &State,
    callback_msg_id: i32,
    target_user_id: i64,
) -> Option<i64> {
    match state {
        State::AdminDeleteConfirm {
            target_user_id: stored,
            last_keyboard_msg_id: Some(msg_id),
        } if *msg_id == callback_msg_id && *stored == target_user_id => Some(*stored),
        _ => None,
    }
}

// =============================================================================
// Sending helpers
// =============================================================================

/// Whether a message of an admin action reached the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Delivered,
    /// The user blocked the bot.
    Blocked,
    /// The user's Telegram account does not exist any more.
    AccountDeleted,
    /// Telegram refused the message for another reason.
    Refused,
    /// The connection failed, so the message may have arrived or not.
    Unknown,
}

impl Delivery {
    pub fn from_error(error: &RequestError) -> Self {
        match error {
            RequestError::Api(ApiError::BotBlocked) => Delivery::Blocked,
            RequestError::Api(ApiError::UserDeactivated) => Delivery::AccountDeleted,
            RequestError::Network(_) | RequestError::InvalidJson { .. } | RequestError::Io(_) => {
                Delivery::Unknown
            }
            RequestError::Api(_)
            | RequestError::MigrateToChatId(_)
            | RequestError::RetryAfter(_) => Delivery::Refused,
        }
    }

    /// Line for the admin about the message.
    pub fn text(self) -> &'static str {
        match self {
            Delivery::Delivered => "📨 Der Nutzer wurde benachrichtigt.",
            Delivery::Blocked => "⚠️ Nachricht nicht zugestellt: Der Nutzer hat den Bot blockiert.",
            Delivery::AccountDeleted => {
                "⚠️ Nachricht nicht zugestellt: Das Telegram-Konto des Nutzers gibt es nicht mehr."
            }
            Delivery::Refused => "⚠️ Nachricht nicht zugestellt. Der Grund steht im Log.",
            Delivery::Unknown => {
                "⚠️ Nachricht vielleicht nicht zugestellt: Die Verbindung zu Telegram war gestört."
            }
        }
    }
}

/// Send a message to a user's private chat. The admin action it is about is
/// already finished, so a failure is only logged and reported back.
async fn notify_user(bot: &Bot, user_id: i64, text: &str) -> Delivery {
    let result = bot
        .send_message(ChatId(user_id), text)
        .parse_mode(ParseMode::Html)
        .with_retry()
        .await;
    match result {
        Ok(_) => Delivery::Delivered,
        Err(e) => {
            log::warn!(
                "Konnte Nutzer {} nicht benachrichtigen: {}",
                user_id,
                describe_request_error(&e)
            );
            Delivery::from_error(&e)
        }
    }
}

/// Send the request notification to every admin. Returns the number of
/// admins that were reached.
pub async fn notify_admins_of_request(
    bot: &Bot,
    config: &Config,
    user_id: i64,
    profile: &UserProfile,
) -> usize {
    let text = format_request_notification(profile);
    let mut admin_ids: Vec<i64> = config.admin_user_ids.iter().copied().collect();
    admin_ids.sort_unstable();
    let mut reached = 0;
    for admin_id in admin_ids {
        match bot
            .send_message(ChatId(admin_id), text.clone())
            .parse_mode(ParseMode::Html)
            .reply_markup(request_notification_keyboard(user_id))
            .with_retry()
            .await
        {
            Ok(_) => reached += 1,
            Err(e) => log::warn!(
                "Konnte Admin {} nicht über eine neue Anfrage benachrichtigen: {}",
                admin_id,
                describe_request_error(&e)
            ),
        }
    }
    if reached == 0 {
        log::warn!(
            "Neue Anfrage auf Freischaltung (ID: {}), aber kein Admin erreichbar. \
            Admins müssen dem Bot einmal /start schreiben.",
            user_id
        );
    }
    reached
}

/// Send the admin main menu as a new message.
pub async fn send_admin_menu(bot: &Bot, chat_id: ChatId, db: &Database) -> HandlerResult {
    let counts = db.count_users_by_status().await?;
    bot.send_message(chat_id, format_admin_menu(&counts))
        .parse_mode(ParseMode::Html)
        .reply_markup(admin_menu_keyboard(counts.pending))
        .with_retry()
        .await?;
    Ok(())
}

// =============================================================================
// Handlers for users without access
//
// Their replies are sent without `with_retry`: waiting for Telegram's flood
// control would let strangers pile up updates and hold up the bot.
// =============================================================================

/// Message of a user without read access (unknown, pending or rejected).
pub async fn handle_unauthorized_message(bot: Bot, msg: Message, access: Access) -> HandlerResult {
    match access {
        Access::Pending => {
            bot.send_message(msg.chat.id, ACCESS_PENDING_TEXT)
                .parse_mode(ParseMode::Html)
                .await?;
        }
        Access::Rejected => {
            bot.send_message(msg.chat.id, ACCESS_REJECTED_TEXT)
                .parse_mode(ParseMode::Html)
                .await?;
        }
        _ => {
            let user_id = msg.from.as_ref().map(|u| u.id.0 as i64).unwrap_or_default();
            bot.send_message(msg.chat.id, access_prompt_text(user_id))
                .parse_mode(ParseMode::Html)
                .reply_markup(access_request_keyboard())
                .await?;
        }
    }
    Ok(())
}

/// Button of a user without read access, other than the access request.
pub async fn handle_unauthorized_callback(
    bot: Bot,
    q: CallbackQuery,
    access: Access,
) -> HandlerResult {
    let text = match access {
        Access::Pending => "⏳ Deine Anfrage auf Freischaltung wartet noch auf einen Admin.",
        Access::Rejected => "⛔ Zugriff verweigert: Deine Anfrage wurde abgelehnt.",
        _ => "⛔ Zugriff verweigert: Du bist nicht freigeschaltet. Schreib /start, um eine Freischaltung anzufragen.",
    };
    bot.answer_callback_query(q.id)
        .text(text)
        .show_alert(true)
        .await?;
    Ok(())
}

/// "📨 Freischaltung anfragen": store the request and notify the admins.
pub async fn handle_access_request_callback(
    bot: Bot,
    q: CallbackQuery,
    access: Access,
    config: Arc<Config>,
    db: Arc<Database>,
) -> HandlerResult {
    let Some(msg) = q.regular_message() else {
        bot.answer_callback_query(q.id).await?;
        return Ok(());
    };
    let (chat_id, message_id) = (msg.chat.id, msg.id);
    let user_id = q.from.id.0 as i64;

    if access.can_read() {
        bot.answer_callback_query(q.id.clone())
            .text(ACCESS_ALREADY_GRANTED_ALERT)
            .show_alert(true)
            .await?;
        clear_previous_keyboard(&bot, chat_id, Some(message_id.0)).await;
        return Ok(());
    }

    bot.answer_callback_query(q.id.clone()).await?;
    let profile = UserProfile::from_telegram(&q.from);
    let text = match db.create_access_request(user_id, &profile).await? {
        RequestOutcome::Created => {
            log::info!(
                "Neue Anfrage auf Freischaltung von {}",
                crate::handlers::format_user_log_identifier(Some(&q.from), user_id)
            );
            notify_admins_of_request(&bot, &config, user_id, &profile).await;
            ACCESS_REQUEST_SENT_TEXT
        }
        RequestOutcome::Existing(UserStatus::Rejected) => ACCESS_REJECTED_TEXT,
        RequestOutcome::Existing(UserStatus::Pending) => ACCESS_PENDING_TEXT,
        RequestOutcome::Existing(_) => "✅ Du bist bereits freigeschaltet. Schreib /start.",
    };
    ignore_not_modified(
        bot.edit_message_text(chat_id, message_id, text)
            .parse_mode(ParseMode::Html)
            .await,
    )
}

// =============================================================================
// Handlers for paused users
// =============================================================================

/// Non-command message of a paused user. A draft started before the pause
/// is discarded; other messages are ignored as for active users.
pub async fn handle_paused_message(bot: Bot, msg: Message, dialogue: MyDialogue) -> HandlerResult {
    let state = dialogue.get().await?.unwrap_or_default();
    if state == State::Start {
        return Ok(());
    }
    clear_previous_keyboard(&bot, msg.chat.id, state.last_keyboard_msg_id()).await;
    dialogue.exit().await?;
    bot.send_message(msg.chat.id, PAUSED_NOTICE)
        .parse_mode(ParseMode::Html)
        .with_retry()
        .await?;
    Ok(())
}

/// Button of a paused user: every entry and deletion button saves or deletes
/// data, so all of them are refused, and a running dialogue is ended.
pub async fn handle_paused_callback(
    bot: Bot,
    q: CallbackQuery,
    dialogue: MyDialogue,
) -> HandlerResult {
    bot.answer_callback_query(q.id.clone())
        .text(PAUSED_ALERT)
        .show_alert(true)
        .with_retry()
        .await?;
    dialogue.exit().await?;
    if let Some(msg) = q.regular_message() {
        clear_previous_keyboard(&bot, msg.chat.id, Some(msg.id.0)).await;
    }
    Ok(())
}

// =============================================================================
// Admin mode
// =============================================================================

/// Handle every admin button (`ADM_…`).
pub async fn handle_admin_callback(
    bot: Bot,
    q: CallbackQuery,
    dialogue: MyDialogue,
    access: Access,
    config: Arc<Config>,
    db: Arc<Database>,
) -> HandlerResult {
    if !access.is_admin() {
        bot.answer_callback_query(q.id)
            .text(ADMIN_ONLY_ALERT)
            .show_alert(true)
            .with_retry()
            .await?;
        return Ok(());
    }
    let Some(msg) = q.regular_message() else {
        bot.answer_callback_query(q.id).with_retry().await?;
        return Ok(());
    };
    let (chat_id, message_id) = (msg.chat.id, msg.id);
    let Some(action) = q.data.as_deref().and_then(AdminAction::parse) else {
        bot.answer_callback_query(q.id).with_retry().await?;
        return Ok(());
    };
    let admin_id = q.from.id.0 as i64;

    // Any other admin button leaves a pending deletion confirmation, so that
    // it can never be executed later by accident.
    let state = dialogue.get().await?.unwrap_or_default();
    if !matches!(action, AdminAction::DeleteExecute(_))
        && matches!(state, State::AdminDeleteConfirm { .. })
    {
        dialogue.exit().await?;
    }

    let is_admin = |id: i64| config.is_admin(id);

    match action {
        AdminAction::Menu => {
            bot.answer_callback_query(q.id).with_retry().await?;
            let counts = db.count_users_by_status().await?;
            edit_view(
                &bot,
                chat_id,
                message_id,
                format_admin_menu(&counts),
                Some(admin_menu_keyboard(counts.pending)),
            )
            .await
        }
        AdminAction::Close => {
            bot.answer_callback_query(q.id).with_retry().await?;
            edit_view(
                &bot,
                chat_id,
                message_id,
                "🛠️ Adminbereich geschlossen.".to_string(),
                None,
            )
            .await
        }
        AdminAction::Users(page) | AdminAction::Requests(page) => {
            bot.answer_callback_query(q.id).with_retry().await?;
            let kind = if matches!(action, AdminAction::Users(_)) {
                UserListKind::Users
            } else {
                UserListKind::Requests
            };
            let users = db.list_user_overviews(kind.statuses()).await?;
            let (text, keyboard) = render_user_list(kind, &users, page, is_admin);
            edit_view(&bot, chat_id, message_id, text, Some(keyboard)).await
        }
        AdminAction::User(id) => {
            bot.answer_callback_query(q.id).with_retry().await?;
            show_user_detail(&bot, chat_id, message_id, &db, &config, id, None).await
        }
        AdminAction::Approve(id)
        | AdminAction::Reject(id)
        | AdminAction::Pause(id)
        | AdminAction::Resume(id) => {
            if is_admin(id) {
                bot.answer_callback_query(q.id)
                    .text(ADMIN_TARGET_IS_ADMIN_ALERT)
                    .show_alert(true)
                    .with_retry()
                    .await?;
                return show_user_detail(&bot, chat_id, message_id, &db, &config, id, None).await;
            }
            let (from, to, notice, user_text): (&[UserStatus], UserStatus, &str, String) =
                match action {
                    AdminAction::Approve(_) => (
                        &[UserStatus::Pending, UserStatus::Rejected],
                        UserStatus::Approved,
                        "✅ <b>Freigeschaltet.</b>",
                        approved_user_text(),
                    ),
                    AdminAction::Reject(_) => (
                        &[UserStatus::Pending],
                        UserStatus::Rejected,
                        "❌ <b>Abgelehnt.</b> Der Nutzer kann keine neue Anfrage stellen.",
                        REJECTED_USER_TEXT.to_string(),
                    ),
                    AdminAction::Pause(_) => (
                        &[UserStatus::Approved],
                        UserStatus::Paused,
                        "⏸️ <b>Pausiert.</b> Der Nutzer kann seine Daten noch ansehen, \
                        aber nichts Neues speichern. Es wurden keine Daten gelöscht.",
                        PAUSED_NOTICE.to_string(),
                    ),
                    _ => (
                        &[UserStatus::Paused],
                        UserStatus::Approved,
                        "▶️ <b>Wieder aktiviert.</b>",
                        RESUMED_USER_TEXT.to_string(),
                    ),
                };
            match db.change_user_status(id, from, to).await? {
                StatusChange::Changed => {
                    bot.answer_callback_query(q.id).with_retry().await?;
                    log::info!(
                        "Admin {} hat den Status von Nutzer {} auf '{}' gesetzt.",
                        admin_id,
                        id,
                        to.as_str()
                    );
                    let delivery = notify_user(&bot, id, &user_text).await;
                    let notice = format!("{}\n{}", notice, delivery.text());
                    show_user_detail(&bot, chat_id, message_id, &db, &config, id, Some(&notice))
                        .await
                }
                StatusChange::NotApplicable(current) => {
                    bot.answer_callback_query(q.id)
                        .text(format!(
                            "ℹ️ Nicht möglich: Der Status ist inzwischen „{}“.",
                            current.label()
                        ))
                        .show_alert(true)
                        .with_retry()
                        .await?;
                    show_user_detail(&bot, chat_id, message_id, &db, &config, id, None).await
                }
                StatusChange::NotFound => {
                    bot.answer_callback_query(q.id)
                        .text(ADMIN_USER_NOT_FOUND_ALERT)
                        .show_alert(true)
                        .with_retry()
                        .await?;
                    edit_view(
                        &bot,
                        chat_id,
                        message_id,
                        "ℹ️ Diesen Nutzer gibt es nicht mehr.".to_string(),
                        Some(InlineKeyboardMarkup::new(vec![vec![
                            AdminAction::Menu.button("🔙 Adminmenü")
                        ]])),
                    )
                    .await
                }
            }
        }
        AdminAction::DeleteStep1(id) | AdminAction::DeleteStep2(id) => {
            if is_admin(id) {
                bot.answer_callback_query(q.id)
                    .text(ADMIN_TARGET_IS_ADMIN_ALERT)
                    .show_alert(true)
                    .with_retry()
                    .await?;
                return Ok(());
            }
            let Some(user) = db.get_user_overview(id).await? else {
                bot.answer_callback_query(q.id)
                    .text(ADMIN_USER_NOT_FOUND_ALERT)
                    .show_alert(true)
                    .with_retry()
                    .await?;
                return Ok(());
            };
            bot.answer_callback_query(q.id).with_retry().await?;
            if let AdminAction::DeleteStep1(_) = action {
                let (text, keyboard) = render_delete_step1(&user);
                return edit_view(&bot, chat_id, message_id, text, Some(keyboard)).await;
            }
            // Step 2 replaces the dialogue state (e.g. an entry draft); its
            // keyboard in another message would no longer act on it.
            if let Some(prev) = state.last_keyboard_msg_id().filter(|&m| m != message_id.0) {
                if !matches!(state, State::AdminDeleteConfirm { .. }) {
                    clear_previous_keyboard(&bot, chat_id, Some(prev)).await;
                }
            }
            let (text, keyboard) = render_delete_step2(&user);
            edit_view(&bot, chat_id, message_id, text, Some(keyboard)).await?;
            dialogue
                .update(State::AdminDeleteConfirm {
                    target_user_id: id,
                    last_keyboard_msg_id: Some(message_id.0),
                })
                .await?;
            Ok(())
        }
        AdminAction::DeleteExecute(id) => {
            let Some(target) = confirmed_admin_delete_target(&state, message_id.0, id) else {
                bot.answer_callback_query(q.id)
                    .text(ADMIN_DELETE_INACTIVE_ALERT)
                    .show_alert(true)
                    .with_retry()
                    .await?;
                return Ok(());
            };
            dialogue.exit().await?;
            if is_admin(target) {
                bot.answer_callback_query(q.id)
                    .text(ADMIN_TARGET_IS_ADMIN_ALERT)
                    .show_alert(true)
                    .with_retry()
                    .await?;
                return Ok(());
            }
            let label = db
                .get_user_overview(target)
                .await?
                .map(|u| format_user_label(&u.profile));
            let Some(label) = label else {
                bot.answer_callback_query(q.id)
                    .text(ADMIN_USER_NOT_FOUND_ALERT)
                    .show_alert(true)
                    .with_retry()
                    .await?;
                return Ok(());
            };
            bot.answer_callback_query(q.id).with_retry().await?;
            let deleted = db.delete_user_data(target).await?;
            log::info!(
                "Admin {} hat alle Daten von Nutzer {} gelöscht ({} Einträge).",
                admin_id,
                target,
                deleted
            );
            let delivery = notify_user(&bot, target, DELETED_USER_TEXT).await;
            edit_view(
                &bot,
                chat_id,
                message_id,
                format!(
                    "🗑️ <b>Gelöscht.</b> Alle Daten von {} wurden entfernt ({} {}).\n{}",
                    label,
                    deleted,
                    if deleted == 1 { "Eintrag" } else { "Einträge" },
                    delivery.text()
                ),
                Some(InlineKeyboardMarkup::new(vec![
                    vec![AdminAction::Users(0).button("🔙 Zur Nutzerliste")],
                    vec![AdminAction::Menu.button("🛠️ Adminmenü")],
                ])),
            )
            .await
        }
    }
}

async fn show_user_detail(
    bot: &Bot,
    chat_id: ChatId,
    message_id: MessageId,
    db: &Database,
    config: &Config,
    user_id: i64,
    notice: Option<&str>,
) -> HandlerResult {
    match db.get_user_overview(user_id).await? {
        Some(user) => {
            let (text, keyboard) = render_user_detail(&user, config.is_admin(user_id), notice);
            edit_view(bot, chat_id, message_id, text, Some(keyboard)).await
        }
        None => {
            edit_view(
                bot,
                chat_id,
                message_id,
                "ℹ️ Diesen Nutzer gibt es nicht mehr.".to_string(),
                Some(InlineKeyboardMarkup::new(vec![vec![
                    AdminAction::Menu.button("🔙 Adminmenü")
                ]])),
            )
            .await
        }
    }
}
