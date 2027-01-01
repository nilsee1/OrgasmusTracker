//! Main entrypoint for the Orgasmus-Tracker Bot.

use std::sync::Arc;
use teloxide::Bot;

use orgasmus_tracker::config::{get_commit_sha, Config};
use orgasmus_tracker::database::Database;
use orgasmus_tracker::runtime::{run, stop_signal};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stop = stop_signal()?;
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
    let result = run(bot, config, Arc::clone(&db), stop).await;
    db.close().await;
    result?;
    log::info!("OrgasmusTracker wurde beendet.");
    Ok(())
}
