//! Main entrypoint for the Orgasmus-Tracker Bot.

use std::sync::Arc;
use teloxide::dispatching::dialogue::InMemStorage;
use teloxide::prelude::*;

use orgasmus_tracker::bot::{register_commands, schema};
use orgasmus_tracker::config::{get_commit_sha, Config};
use orgasmus_tracker::database::Database;
use orgasmus_tracker::handlers::State;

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
    if config.admin_user_ids.is_empty() {
        log::warn!(
            "ALLOWED_USER_IDS ist leer: Es gibt keinen Admin, Anfragen auf Freischaltung \
            können nicht angenommen werden."
        );
    }
    let db = Arc::new(Database::connect_with_tz(&config.db_path, config.timezone).await?);
    db.sync_admins(&config.admin_user_ids).await?;

    let bot = Bot::new(&config.bot_token);
    register_commands(&bot, &config).await;

    Dispatcher::builder(bot, schema())
        .dependencies(dptree::deps![InMemStorage::<State>::new(), config, db])
        .enable_ctrlc_handler()
        .build()
        .dispatch()
        .await;

    Ok(())
}
