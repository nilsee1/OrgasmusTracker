//! Configuration management for the Telegram Bot.

use std::collections::HashSet;
use std::env;
use std::str::FromStr;
use thiserror::Error;

use crate::models::{MAX_DEFAULT_KEYWORDS, MAX_KEYWORD_LENGTH};

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("TELEGRAM_BOT_TOKEN ist nicht gesetzt oder leer. Bitte in der .env angeben.")]
    MissingBotToken,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bot_token: String,
    /// Telegram user IDs from `ALLOWED_USER_IDS`. Since multi-user support
    /// these are the admins; other users request access in the bot.
    pub admin_user_ids: HashSet<i64>,
    pub db_path: String,
    pub timezone: chrono_tz::Tz,
    pub keywords: Vec<String>,
}

impl Config {
    /// Load configuration from environment variables and optional .env file.
    pub fn from_env() -> Result<Self, ConfigError> {
        let _ = dotenvy::dotenv();
        Self::from_lookup(|key| env::var(key).ok())
    }

    /// Build the configuration from a variable lookup (e.g. the process
    /// environment or a map in tests). `lookup` returns `None` for variables
    /// that are not set; all parsing, defaults and validation happen here.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let bot_token = lookup("TELEGRAM_BOT_TOKEN")
            .unwrap_or_default()
            .trim()
            .to_string();

        if bot_token.is_empty() {
            return Err(ConfigError::MissingBotToken);
        }

        let raw_allowed = lookup("ALLOWED_USER_IDS").unwrap_or_default();
        let admin_user_ids = Self::parse_allowed_user_ids(&raw_allowed);

        let db_path = lookup("DB_PATH")
            .unwrap_or_else(|| "/app/data/tracker.db".to_string())
            .trim()
            .to_string();

        let tz_str = lookup("TZ").unwrap_or_else(|| "Europe/Berlin".to_string());
        let timezone = chrono_tz::Tz::from_str(tz_str.trim()).unwrap_or_else(|_| {
            log::warn!(
                "Konnte Zeitzone '{}' nicht parsen. Fallback auf 'Europe/Berlin'.",
                tz_str
            );
            chrono_tz::Europe::Berlin
        });

        let raw_keywords = lookup("KEYWORDS").unwrap_or_default();
        let keywords = parse_keywords(&raw_keywords);

        Ok(Self {
            bot_token,
            admin_user_ids,
            db_path,
            timezone,
            keywords,
        })
    }

    /// Parse comma-separated user IDs into a HashSet of integers.
    pub fn parse_allowed_user_ids(raw_ids: &str) -> HashSet<i64> {
        let mut allowed = HashSet::new();
        for item in raw_ids.split(',') {
            let cleaned = item.trim();
            if cleaned.is_empty() {
                continue;
            }
            match cleaned.parse::<i64>() {
                Ok(id) => {
                    allowed.insert(id);
                }
                Err(_) => {
                    log::warn!(
                        "Ungültige User-ID in ALLOWED_USER_IDS ignoriert: '{}'",
                        cleaned
                    );
                }
            }
        }
        allowed
    }

    /// Check if the given Telegram user ID is an admin (listed in
    /// `ALLOWED_USER_IDS`).
    pub fn is_admin(&self, user_id: i64) -> bool {
        self.admin_user_ids.contains(&user_id)
    }
}

/// Parse the comma-separated `KEYWORDS` list into the selectable keywords.
///
/// Items are trimmed and empty items dropped. Duplicates are removed
/// case-insensitively, keeping the first occurrence and the original order.
/// Items longer than `MAX_KEYWORD_LENGTH` characters are skipped, and at most
/// `MAX_DEFAULT_KEYWORDS` items are kept; both cases log a warning.
pub fn parse_keywords(raw: &str) -> Vec<String> {
    let mut keywords: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut ignored_over_limit: Vec<&str> = Vec::new();

    for item in raw.split(',') {
        let cleaned = item.trim();
        if cleaned.is_empty() {
            continue;
        }

        let length = cleaned.chars().count();
        if length > MAX_KEYWORD_LENGTH {
            log::warn!(
                "Stichwort in KEYWORDS ignoriert, da es länger als {} Zeichen ist ({} Zeichen): '{}'",
                MAX_KEYWORD_LENGTH,
                length,
                cleaned
            );
            continue;
        }

        if !seen.insert(cleaned.to_lowercase()) {
            continue;
        }

        if keywords.len() >= MAX_DEFAULT_KEYWORDS {
            ignored_over_limit.push(cleaned);
            continue;
        }

        keywords.push(cleaned.to_string());
    }

    if !ignored_over_limit.is_empty() {
        log::warn!(
            "KEYWORDS enthält mehr als {} Stichworte. Folgende werden ignoriert: {}",
            MAX_DEFAULT_KEYWORDS,
            ignored_over_limit.join(", ")
        );
    }

    keywords
}

/// Resolve the build/runtime commit SHA, preferring non-placeholder runtime
/// environment variables (`IMAGE_SHA`, `GIT_HASH`) and falling back to the
/// compile-time `GIT_HASH` or `"unknown"`.
pub fn resolve_commit_sha(
    compile_time_sha: Option<&str>,
    runtime_git_hash: Option<&str>,
    runtime_image_sha: Option<&str>,
) -> String {
    fn clean(val: Option<&str>) -> Option<&str> {
        val.map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("unknown"))
    }

    clean(runtime_image_sha)
        .or_else(|| clean(runtime_git_hash))
        .or_else(|| clean(compile_time_sha))
        .unwrap_or("unknown")
        .to_string()
}

/// Resolve the application commit SHA from compile-time `GIT_HASH` and
/// optional runtime environment variables (`GIT_HASH`, `IMAGE_SHA`).
pub fn get_commit_sha(compile_time_sha: Option<&str>) -> String {
    let runtime_git_hash = env::var("GIT_HASH").ok();
    let runtime_image_sha = env::var("IMAGE_SHA").ok();
    resolve_commit_sha(
        compile_time_sha,
        runtime_git_hash.as_deref(),
        runtime_image_sha.as_deref(),
    )
}
