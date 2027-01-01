//! The bot's update handler tree and its Telegram command menu.
//!
//! Order of the checks for every update:
//! 1. Chat type: only private chats reach anything that reads data.
//! 2. Access level (`crate::access::Access`), resolved from the admin list in
//!    the configuration and the `users` table. The stored Telegram profile of
//!    registered users is refreshed on the way.
//! 3. Users without read access (unknown, pending, rejected) only get the
//!    access request flow.
//! 4. Admin buttons go to the admin mode, which checks the admin role again.
//! 5. Paused users can use read-only commands and turn the pages of `/liste`;
//!    every other button and every dialogue message is refused.
//! 6. Everything else goes to the regular handlers.

use std::sync::Arc;

use futures::stream::{self, StreamExt};
use teloxide::dispatching::dialogue::InMemStorage;
use teloxide::dispatching::UpdateFilterExt;
use teloxide::prelude::*;
use teloxide::types::{BotCommand, BotCommandScope, CallbackQuery, Recipient, User};

use crate::access::{Access, UserProfile};
use crate::admin::{
    handle_access_request_callback, handle_admin_callback, handle_paused_callback,
    handle_paused_message, handle_unauthorized_callback, handle_unauthorized_message,
    ACCESS_REQUEST, ADMIN_PREFIX,
};
use crate::config::Config;
use crate::database::Database;
use crate::handlers::{
    handle_callback_query, handle_command, handle_datetime_message, handle_description_message,
    handle_keywords_message, handle_location_message, handle_my_chat_member,
    handle_non_private_callback, handle_non_private_message, handle_partners_message,
    is_allowed_chat_type, is_callback_from_allowed_chat, Command, State,
};
use crate::list::{handle_list_callback, is_show_page_callback, LIST_PREFIX};
use crate::telegram::RetryExt;

pub type HandlerError = Box<dyn std::error::Error + Send + Sync>;
pub type UpdateHandler = teloxide::dispatching::UpdateHandler<HandlerError>;

/// Resolve the access level of a Telegram user and refresh the stored
/// profile of registered users. Returns `None` (the update is dropped) if the
/// database cannot be read, so access is never granted by mistake.
pub async fn resolve_access(user: &User, config: &Config, db: &Database) -> Option<Access> {
    let user_id = user.id.0 as i64;
    let stored = match db.get_user(user_id).await {
        Ok(stored) => stored,
        Err(e) => {
            log::error!(
                "Konnte Zugriffsrechte von Nutzer {} nicht lesen: {}",
                user_id,
                e
            );
            return None;
        }
    };
    if stored.is_some() {
        let profile = UserProfile::from_telegram(user);
        if let Err(e) = db.update_user_profile(user_id, &profile).await {
            log::warn!(
                "Konnte Profil von Nutzer {} nicht aktualisieren: {}",
                user_id,
                e
            );
        }
    }
    Some(Access::resolve(
        config.is_admin(user_id),
        stored.map(|u| u.status),
    ))
}

async fn message_access(msg: Message, config: Arc<Config>, db: Arc<Database>) -> Option<Access> {
    let user = msg.from.as_ref()?;
    resolve_access(user, &config, &db).await
}

async fn callback_access(
    q: CallbackQuery,
    config: Arc<Config>,
    db: Arc<Database>,
) -> Option<Access> {
    resolve_access(&q.from, &config, &db).await
}

fn callback_data_is(q: &CallbackQuery, expected: &str) -> bool {
    q.data.as_deref() == Some(expected)
}

fn callback_data_starts_with(q: &CallbackQuery, prefix: &str) -> bool {
    q.data.as_deref().is_some_and(|d| d.starts_with(prefix))
}

/// Build the complete update handler. Dependencies: `Bot`, `Me`,
/// `InMemStorage<State>`, `Arc<Config>` and `Arc<Database>`.
pub fn schema() -> UpdateHandler {
    // Messages from private chats
    let private_message_handler = dptree::entry()
        .filter_map_async(message_access)
        .enter_dialogue::<Update, InMemStorage<State>, State>()
        .branch(
            dptree::filter(|access: Access| !access.can_read())
                .endpoint(handle_unauthorized_message),
        )
        .branch(
            dptree::entry()
                .filter_command::<Command>()
                .endpoint(handle_command),
        )
        .branch(
            dptree::filter(|access: Access| !access.can_write()).endpoint(handle_paused_message),
        )
        .branch(
            dptree::case![State::DateTime {
                draft,
                last_keyboard_msg_id
            }]
            .endpoint(handle_datetime_message),
        )
        .branch(
            dptree::case![State::Partners {
                draft,
                partners,
                selected,
                last_keyboard_msg_id
            }]
            .endpoint(handle_partners_message),
        )
        .branch(
            dptree::case![State::Location {
                draft,
                suggestions,
                last_keyboard_msg_id
            }]
            .endpoint(handle_location_message),
        )
        .branch(
            dptree::case![State::Keywords {
                draft,
                custom_keywords,
                selected,
                last_keyboard_msg_id
            }]
            .endpoint(handle_keywords_message),
        )
        .branch(
            dptree::case![State::Description {
                draft,
                last_keyboard_msg_id
            }]
            .endpoint(handle_description_message),
        );

    // The chat-type guard runs first: messages from other chats never reach
    // the dialogue storage, the access check or any handler that reads data.
    let message_handler = Update::filter_message()
        .branch(
            dptree::filter(|msg: Message| !is_allowed_chat_type(&msg.chat))
                .endpoint(handle_non_private_message),
        )
        .branch(private_message_handler);

    // Callback queries from private chats
    let private_callback_handler = dptree::entry()
        .filter_map_async(callback_access)
        .enter_dialogue::<Update, InMemStorage<State>, State>()
        .branch(
            dptree::filter(|q: CallbackQuery| callback_data_is(&q, ACCESS_REQUEST))
                .endpoint(handle_access_request_callback),
        )
        .branch(
            dptree::filter(|access: Access| !access.can_read())
                .endpoint(handle_unauthorized_callback),
        )
        .branch(
            dptree::filter(|q: CallbackQuery| callback_data_starts_with(&q, ADMIN_PREFIX))
                .endpoint(handle_admin_callback),
        )
        .branch(
            // Only reads data, so it comes before the check for paused users
            dptree::filter(|q: CallbackQuery| is_show_page_callback(&q))
                .endpoint(handle_list_callback),
        )
        .branch(
            dptree::filter(|access: Access| !access.can_write()).endpoint(handle_paused_callback),
        )
        .branch(
            dptree::filter(|q: CallbackQuery| callback_data_starts_with(&q, LIST_PREFIX))
                .endpoint(handle_list_callback),
        )
        .branch(dptree::endpoint(handle_callback_query));

    let callback_handler = Update::filter_callback_query()
        .branch(
            dptree::filter(|q: CallbackQuery| !is_callback_from_allowed_chat(&q))
                .endpoint(handle_non_private_callback),
        )
        .branch(private_callback_handler);

    // The bot's own membership changes: notice when it is added to a group
    let my_chat_member_handler = Update::filter_my_chat_member().endpoint(handle_my_chat_member);

    dptree::entry()
        .branch(message_handler)
        .branch(callback_handler)
        .branch(my_chat_member_handler)
}

/// Commands in the Telegram menu. It is the same for everyone, so `/admin` is
/// not part of it; admins find it in `/hilfe`.
pub fn menu_commands() -> Vec<BotCommand> {
    vec![
        BotCommand::new("orgasmus", "Neuen Orgasmus erfassen"),
        BotCommand::new("liste", "Deine Einträge anzeigen"),
        BotCommand::new("statistik", "Persönliche Statistiken anzeigen"),
        BotCommand::new("export", "Alle Daten als CSV exportieren"),
        BotCommand::new("hilfe", "Hilfe und Befehle anzeigen"),
        BotCommand::new("abbrechen", "Laufenden Vorgang abbrechen"),
    ]
}

/// Register the command menu and remove old admin menus.
pub async fn register_commands(bot: &Bot, db: &Database) {
    if let Err(e) = bot.set_my_commands(menu_commands()).with_retry().await {
        log::warn!("Konnte Bot-Befehle nicht registrieren: {}", e);
        return;
    }
    log::info!("Bot-Befehle erfolgreich im Telegram-Menü registriert.");

    match db.list_user_ids().await {
        Ok(user_ids) => remove_personal_menus(bot, user_ids).await,
        Err(e) => log::warn!("Konnte alte Admin-Menüs nicht entfernen: {}", e),
    }
}

/// Delete the menus of single chats, which hide the one for everyone.
///
/// The versions 1.5.0 to 1.5.4 set such a menu with `/admin` for every ID in
/// `ALLOWED_USER_IDS`. Telegram keeps it until it is deleted, even if the user
/// is not an admin any more. Nobody else has one, and deleting a menu that
/// does not exist is no error, so this simply covers all users. Not retried,
/// because it runs again at the next start.
async fn remove_personal_menus(bot: &Bot, user_ids: Vec<i64>) {
    stream::iter(user_ids)
        .for_each_concurrent(5, |user_id| async move {
            let scope = BotCommandScope::Chat {
                chat_id: Recipient::Id(ChatId(user_id)),
            };
            if let Err(e) = bot.delete_my_commands().scope(scope).await {
                log::info!(
                    "Konnte das alte Menü von Nutzer {} nicht entfernen: {}",
                    user_id,
                    e
                );
            }
        })
        .await;
}
