//! Main entrypoint for the Orgasmus-Tracker Bot.

use std::sync::Arc;
use teloxide::dispatching::dialogue::InMemStorage;
use teloxide::dispatching::UpdateFilterExt;
use teloxide::prelude::*;
use teloxide::types::{BotCommand, CallbackQuery, ParseMode};

use orgasmus_tracker::config::{get_commit_sha, Config};
use orgasmus_tracker::database::Database;
use orgasmus_tracker::handlers::{
    handle_callback_query, handle_command, handle_datetime_message, handle_description_message,
    handle_keywords_message, handle_location_message, handle_my_chat_member,
    handle_non_private_callback, handle_non_private_message, handle_partners_message,
    is_allowed_chat_type, is_callback_from_allowed_chat, Command, State,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = dotenvy::dotenv();
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));

    let version = env!("CARGO_PKG_VERSION");
    let commit_sha = get_commit_sha(option_env!("GIT_HASH"));
    log::info!(
        "Starting OrgasmusTracker v{} (SHA: {})",
        version,
        commit_sha
    );

    let config = Arc::new(Config::from_env()?);
    let db = Arc::new(Database::connect_with_tz(&config.db_path, config.timezone).await?);

    let bot = Bot::new(&config.bot_token);

    // Register bot commands in Telegram menu
    let bot_commands = vec![
        BotCommand::new("orgasmus", "Neuen Orgasmus erfassen"),
        BotCommand::new("liste", "Letzte 10 Einträge anzeigen"),
        BotCommand::new("statistik", "Persönliche Statistiken anzeigen"),
        BotCommand::new("export", "Alle Daten als CSV exportieren"),
        BotCommand::new("hilfe", "Hilfe und Befehle anzeigen"),
        BotCommand::new("abbrechen", "Laufenden Vorgang abbrechen"),
    ];

    if let Err(e) = bot.set_my_commands(bot_commands).await {
        log::warn!("Konnte Bot-Befehle nicht registrieren: {}", e);
    } else {
        log::info!("Bot-Befehle erfolgreich im Telegram-Menü registriert.");
    }

    // Messages from private chats: dialogue, authorization filter, commands and steps
    let private_message_handler = dptree::entry()
        .enter_dialogue::<Update, InMemStorage<State>, State>()
        // Authorization filter
        .filter_async({
            let config = Arc::clone(&config);
            move |msg: Message, bot: Bot| {
                let config = Arc::clone(&config);
                async move {
                    let user_id = msg.from.as_ref().map(|u| u.id.0 as i64);
                    if let Some(uid) = user_id {
                        if config.is_user_allowed(uid) {
                            return true;
                        }
                    }
                    let uid_str = user_id
                        .map(|id| id.to_string())
                        .unwrap_or_else(|| "Unbekannt".to_string());
                    let text = format!(
                        "⛔ <b>Zugriff verweigert</b>\n\nDeine Telegram-ID (<code>{}</code>) ist nicht autorisiert.",
                        html_escape::encode_text(&uid_str)
                    );
                    let _ = bot
                        .send_message(msg.chat.id, text)
                        .parse_mode(ParseMode::Html)
                        .await;
                    false
                }
            }
        })
        .branch(
            dptree::entry()
                .filter_command::<Command>()
                .endpoint(handle_command),
        )
        .branch(
            dptree::case![State::DateTime { draft, last_keyboard_msg_id }]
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
            dptree::case![State::Description { draft, last_keyboard_msg_id }]
                .endpoint(handle_description_message),
        );

    // Message handler tree. The chat-type guard runs first: messages from
    // other chats never reach the dialogue storage, the authorization filter
    // or any handler that reads data.
    let message_handler = Update::filter_message()
        .branch(
            dptree::filter(|msg: Message| !is_allowed_chat_type(&msg.chat))
                .endpoint(handle_non_private_message),
        )
        .branch(private_message_handler);

    // Callback queries from private chats: dialogue, authorization filter, handler
    let private_callback_handler = dptree::entry()
        .enter_dialogue::<Update, InMemStorage<State>, State>()
        .filter_async({
            let config = Arc::clone(&config);
            move |q: CallbackQuery, bot: Bot| {
                let config = Arc::clone(&config);
                async move {
                    let uid = q.from.id.0 as i64;
                    if config.is_user_allowed(uid) {
                        return true;
                    }
                    let _ = bot
                        .answer_callback_query(q.id)
                        .text("⛔ Zugriff verweigert: Deine ID ist nicht autorisiert.")
                        .show_alert(true)
                        .await;
                    false
                }
            }
        })
        .endpoint(handle_callback_query);

    // Callback query handler tree, with the same chat-type guard first
    let callback_handler = Update::filter_callback_query()
        .branch(
            dptree::filter(|q: CallbackQuery| !is_callback_from_allowed_chat(&q))
                .endpoint(handle_non_private_callback),
        )
        .branch(private_callback_handler);

    // The bot's own membership changes: notice when it is added to a group
    let my_chat_member_handler = Update::filter_my_chat_member().endpoint(handle_my_chat_member);

    let handler = dptree::entry()
        .branch(message_handler)
        .branch(callback_handler)
        .branch(my_chat_member_handler);

    Dispatcher::builder(bot, handler)
        .dependencies(dptree::deps![InMemStorage::<State>::new(), config, db])
        .enable_ctrlc_handler()
        .build()
        .dispatch()
        .await;

    Ok(())
}
