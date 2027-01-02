//! Multi-user access management: registered users, access requests and the
//! data the admin mode may see.
//!
//! Admins come from `ALLOWED_USER_IDS` in the configuration. Every other user
//! has to request access; an admin approves or rejects the request. Approved
//! users can be paused (read-only) and resumed, and all data of a user can be
//! deleted.
//!
//! Privacy: the admin overview only ever reads the Telegram name, the
//! username, the number of entries and the timestamp of the latest entry of
//! another user. No other entry data is queried here.

use std::collections::HashSet;

use sqlx::Row;

use crate::database::{Database, DbError};

/// Stored status of a user in the `users` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UserStatus {
    /// Access was requested and is waiting for an admin's decision.
    Pending,
    /// Full access: track, list, delete own entries, statistics, export.
    Approved,
    /// Read-only: list, statistics and export, but nothing new is saved and
    /// nothing is deleted. No data is removed when pausing.
    Paused,
    /// The request was rejected; the user cannot send a new request.
    Rejected,
}

impl UserStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            UserStatus::Pending => "pending",
            UserStatus::Approved => "approved",
            UserStatus::Paused => "paused",
            UserStatus::Rejected => "rejected",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(UserStatus::Pending),
            "approved" => Some(UserStatus::Approved),
            "paused" => Some(UserStatus::Paused),
            "rejected" => Some(UserStatus::Rejected),
            _ => None,
        }
    }

    /// German label with icon, as shown in the admin mode.
    pub fn label(self) -> &'static str {
        match self {
            UserStatus::Pending => "⏳ Anfrage offen",
            UserStatus::Approved => "✅ Aktiv",
            UserStatus::Paused => "⏸️ Pausiert",
            UserStatus::Rejected => "⛔ Abgelehnt",
        }
    }
}

/// What a Telegram user may do, combining the admin list from the
/// configuration with the stored status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// Listed in `ALLOWED_USER_IDS`: full access plus `/admin`.
    Admin,
    /// Approved user: full access to the own data.
    Approved,
    /// Paused user: read-only access to the own data.
    Paused,
    /// Request sent, no decision yet.
    Pending,
    /// Request rejected; no new request possible.
    Rejected,
    /// Never requested access.
    Unknown,
}

impl Access {
    /// Resolve the access level. Admins from the configuration always have
    /// full access, whatever is stored for them.
    pub fn resolve(is_admin: bool, status: Option<UserStatus>) -> Self {
        if is_admin {
            return Access::Admin;
        }
        match status {
            Some(UserStatus::Approved) => Access::Approved,
            Some(UserStatus::Paused) => Access::Paused,
            Some(UserStatus::Pending) => Access::Pending,
            Some(UserStatus::Rejected) => Access::Rejected,
            None => Access::Unknown,
        }
    }

    /// True if the user may read their own data (list, statistics, export).
    pub fn can_read(self) -> bool {
        matches!(self, Access::Admin | Access::Approved | Access::Paused)
    }

    /// True if the user may save new entries and delete their own entries.
    pub fn can_write(self) -> bool {
        matches!(self, Access::Admin | Access::Approved)
    }

    pub fn is_admin(self) -> bool {
        self == Access::Admin
    }
}

/// Telegram profile fields stored for a user (shown to admins).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserProfile {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub username: Option<String>,
}

impl UserProfile {
    pub fn from_telegram(user: &teloxide::types::User) -> Self {
        fn clean(value: Option<&str>) -> Option<String> {
            value
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        }
        Self {
            first_name: clean(Some(user.first_name.as_str())),
            last_name: clean(user.last_name.as_deref()),
            username: clean(user.username.as_deref()),
        }
    }

    /// "Vorname Nachname", or "Unbekannt" if no name is known (yet).
    pub fn display_name(&self) -> String {
        let parts: Vec<&str> = [self.first_name.as_deref(), self.last_name.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if parts.is_empty() {
            "Unbekannt".to_string()
        } else {
            parts.join(" ")
        }
    }

    /// "@username", or "–" if the user has none.
    pub fn display_username(&self) -> String {
        match &self.username {
            Some(u) => format!("@{}", u.trim_start_matches('@')),
            None => "–".to_string(),
        }
    }
}

/// A stored user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotUser {
    pub user_id: i64,
    pub profile: UserProfile,
    pub status: UserStatus,
}

/// What the admin mode shows about a user. Deliberately limited to the
/// Telegram name, the username, the number of entries and the timestamp of
/// the latest entry (plus the access status needed to manage the user).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserOverview {
    pub user_id: i64,
    pub profile: UserProfile,
    pub status: UserStatus,
    pub entry_count: i64,
    /// `entries.timestamp` of the latest entry (`YYYY-MM-DD HH:MM`).
    pub last_entry: Option<String>,
}

/// Number of users per status, for the admin main menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserCounts {
    pub approved: i64,
    pub paused: i64,
    pub pending: i64,
    pub rejected: i64,
}

/// Result of an access request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOutcome {
    /// A new request was stored; the admins should be notified.
    Created,
    /// The user already has a stored status; nothing changed.
    Existing(UserStatus),
}

/// Result of a status change by an admin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusChange {
    /// The status was changed.
    Changed,
    /// The user's current status does not allow this change (e.g. another
    /// admin decided already); nothing changed.
    NotApplicable(UserStatus),
    /// No such user.
    NotFound,
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn row_to_profile(row: &sqlx::sqlite::SqliteRow) -> Result<UserProfile, sqlx::Error> {
    Ok(UserProfile {
        first_name: row.try_get("first_name")?,
        last_name: row.try_get("last_name")?,
        username: row.try_get("username")?,
    })
}

fn row_to_status(row: &sqlx::sqlite::SqliteRow) -> Result<UserStatus, DbError> {
    let raw: String = row.try_get("status")?;
    UserStatus::parse(&raw).ok_or(DbError::InvalidStatus(raw))
}

impl Database {
    /// Create the `users` table and register the owners of existing entries.
    ///
    /// Before multi-user support every user with entries was on the
    /// `ALLOWED_USER_IDS` whitelist. Those users are registered as paused
    /// (their data stays untouched and readable for them); `sync_admins` then
    /// marks the ones that are still listed as admins as approved. Users that
    /// are registered already are left alone, so this is idempotent.
    pub(crate) async fn init_users_table(&self) -> Result<(), DbError> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS users (
                user_id           INTEGER PRIMARY KEY,
                first_name        TEXT NULL,
                last_name         TEXT NULL,
                username          TEXT NULL,
                status            TEXT NOT NULL
                                  CHECK (status IN ('pending', 'approved', 'paused', 'rejected')),
                created_at        TEXT NOT NULL,
                status_changed_at TEXT NOT NULL
            );
            "#,
        )
        .execute(self.pool())
        .await?;

        let now = now_rfc3339();
        let result = sqlx::query(
            r#"
            INSERT OR IGNORE INTO users (user_id, status, created_at, status_changed_at)
            SELECT DISTINCT user_id, 'paused', ?, ? FROM entries;
            "#,
        )
        .bind(&now)
        .bind(&now)
        .execute(self.pool())
        .await?;

        if result.rows_affected() > 0 {
            log::info!(
                "{} bestehende Nutzer mit Einträgen in die Nutzertabelle übernommen.",
                result.rows_affected()
            );
        }
        Ok(())
    }

    /// Register the admins from the configuration as approved users, so that
    /// they appear in the admin overview and keep their data.
    pub async fn sync_admins(&self, admin_ids: &HashSet<i64>) -> Result<(), DbError> {
        let now = now_rfc3339();
        for &id in admin_ids {
            sqlx::query(
                r#"
                INSERT INTO users (user_id, status, created_at, status_changed_at)
                VALUES (?, 'approved', ?, ?)
                ON CONFLICT (user_id) DO UPDATE SET
                    status_changed_at = CASE WHEN users.status = 'approved'
                        THEN users.status_changed_at ELSE excluded.status_changed_at END,
                    status = 'approved';
                "#,
            )
            .bind(id)
            .bind(&now)
            .bind(&now)
            .execute(self.pool())
            .await?;
        }
        Ok(())
    }

    /// Load a stored user.
    pub async fn get_user(&self, user_id: i64) -> Result<Option<BotUser>, DbError> {
        let row = sqlx::query(
            "SELECT user_id, first_name, last_name, username, status FROM users WHERE user_id = ?;",
        )
        .bind(user_id)
        .fetch_optional(self.pool())
        .await?;

        match row {
            Some(row) => Ok(Some(BotUser {
                user_id: row.try_get("user_id")?,
                profile: row_to_profile(&row)?,
                status: row_to_status(&row)?,
            })),
            None => Ok(None),
        }
    }

    /// Telegram IDs of all stored users, including the admins.
    pub async fn list_user_ids(&self) -> Result<Vec<i64>, DbError> {
        Ok(
            sqlx::query_scalar("SELECT user_id FROM users ORDER BY user_id;")
                .fetch_all(self.pool())
                .await?,
        )
    }

    /// Store the current Telegram profile of an already registered user.
    /// Unregistered users are not stored. Returns true if a row changed.
    pub async fn update_user_profile(
        &self,
        user_id: i64,
        profile: &UserProfile,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(
            r#"
            UPDATE users SET first_name = ?, last_name = ?, username = ?
            WHERE user_id = ?
              AND (first_name IS NOT ? OR last_name IS NOT ? OR username IS NOT ?);
            "#,
        )
        .bind(&profile.first_name)
        .bind(&profile.last_name)
        .bind(&profile.username)
        .bind(user_id)
        .bind(&profile.first_name)
        .bind(&profile.last_name)
        .bind(&profile.username)
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Store an access request. A user that is registered already (pending,
    /// approved, paused or rejected) is not changed, so a rejected user can
    /// never request again.
    pub async fn create_access_request(
        &self,
        user_id: i64,
        profile: &UserProfile,
    ) -> Result<RequestOutcome, DbError> {
        let now = now_rfc3339();
        let result = sqlx::query(
            r#"
            INSERT OR IGNORE INTO users
                (user_id, first_name, last_name, username, status, created_at, status_changed_at)
            VALUES (?, ?, ?, ?, 'pending', ?, ?);
            "#,
        )
        .bind(user_id)
        .bind(&profile.first_name)
        .bind(&profile.last_name)
        .bind(&profile.username)
        .bind(&now)
        .bind(&now)
        .execute(self.pool())
        .await?;

        if result.rows_affected() > 0 {
            return Ok(RequestOutcome::Created);
        }
        match self.get_user(user_id).await? {
            Some(user) => Ok(RequestOutcome::Existing(user.status)),
            // Deleted in between: treat as a fresh request on the next try.
            None => Ok(RequestOutcome::Existing(UserStatus::Pending)),
        }
    }

    /// Change a user's status from one of `from` to `to`. The check and the
    /// update are one statement, so concurrent admin actions cannot both win.
    pub async fn change_user_status(
        &self,
        user_id: i64,
        from: &[UserStatus],
        to: UserStatus,
    ) -> Result<StatusChange, DbError> {
        if from.is_empty() {
            return Ok(match self.get_user(user_id).await? {
                Some(u) => StatusChange::NotApplicable(u.status),
                None => StatusChange::NotFound,
            });
        }
        let placeholders = vec!["?"; from.len()].join(", ");
        let sql = format!(
            "UPDATE users SET status = ?, status_changed_at = ? \
             WHERE user_id = ? AND status IN ({});",
            placeholders
        );
        let mut query = sqlx::query(&sql)
            .bind(to.as_str())
            .bind(now_rfc3339())
            .bind(user_id);
        for status in from {
            query = query.bind(status.as_str());
        }
        let result = query.execute(self.pool()).await?;
        if result.rows_affected() > 0 {
            return Ok(StatusChange::Changed);
        }
        Ok(match self.get_user(user_id).await? {
            Some(u) => StatusChange::NotApplicable(u.status),
            None => StatusChange::NotFound,
        })
    }

    /// Admin overview of all users with one of `statuses`: profile, status,
    /// number of entries and timestamp of the latest entry. Sorted by number
    /// of entries (most first), then by name.
    pub async fn list_user_overviews(
        &self,
        statuses: &[UserStatus],
    ) -> Result<Vec<UserOverview>, DbError> {
        if statuses.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; statuses.len()].join(", ");
        let sql = format!(
            r#"
            SELECT u.user_id, u.first_name, u.last_name, u.username, u.status,
                   COUNT(e.id) AS entry_count, MAX(e.timestamp) AS last_entry
            FROM users u
            LEFT JOIN entries e ON e.user_id = u.user_id
            WHERE u.status IN ({})
            GROUP BY u.user_id
            ORDER BY entry_count DESC,
                     LOWER(COALESCE(u.first_name, u.username, '')) ASC, u.user_id ASC;
            "#,
            placeholders
        );
        let mut query = sqlx::query(&sql);
        for status in statuses {
            query = query.bind(status.as_str());
        }
        let rows = query.fetch_all(self.pool()).await?;
        rows.iter().map(row_to_overview).collect()
    }

    /// Admin overview of a single user (see `list_user_overviews`).
    pub async fn get_user_overview(&self, user_id: i64) -> Result<Option<UserOverview>, DbError> {
        let row = sqlx::query(
            r#"
            SELECT u.user_id, u.first_name, u.last_name, u.username, u.status,
                   COUNT(e.id) AS entry_count, MAX(e.timestamp) AS last_entry
            FROM users u
            LEFT JOIN entries e ON e.user_id = u.user_id
            WHERE u.user_id = ?
            GROUP BY u.user_id;
            "#,
        )
        .bind(user_id)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(row_to_overview).transpose()
    }

    /// Number of users per status.
    pub async fn count_users_by_status(&self) -> Result<UserCounts, DbError> {
        let rows = sqlx::query("SELECT status, COUNT(*) AS n FROM users GROUP BY status;")
            .fetch_all(self.pool())
            .await?;
        let mut counts = UserCounts::default();
        for row in &rows {
            let n: i64 = row.try_get("n")?;
            match row_to_status(row)? {
                UserStatus::Approved => counts.approved = n,
                UserStatus::Paused => counts.paused = n,
                UserStatus::Pending => counts.pending = n,
                UserStatus::Rejected => counts.rejected = n,
            }
        }
        Ok(counts)
    }

    /// Delete all data of a user in one transaction: every entry (with its
    /// keywords and partners) and the user record itself. Afterwards the user
    /// is unknown to the bot. Returns the number of deleted entries.
    pub async fn delete_user_data(&self, user_id: i64) -> Result<u64, DbError> {
        let mut tx = self.pool().begin().await?;
        // Explicit deletes of the child rows, so nothing is left behind even
        // on a connection without foreign keys.
        sqlx::query(
            "DELETE FROM entry_keywords WHERE entry_id IN (SELECT id FROM entries WHERE user_id = ?);",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM entry_partners WHERE entry_id IN (SELECT id FROM entries WHERE user_id = ?);",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        let deleted = sqlx::query("DELETE FROM entries WHERE user_id = ?;")
            .bind(user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        sqlx::query("DELETE FROM users WHERE user_id = ?;")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(deleted)
    }
}

fn row_to_overview(row: &sqlx::sqlite::SqliteRow) -> Result<UserOverview, DbError> {
    Ok(UserOverview {
        user_id: row.try_get("user_id")?,
        profile: row_to_profile(row)?,
        status: row_to_status(row)?,
        entry_count: row.try_get("entry_count")?,
        last_entry: row.try_get("last_entry")?,
    })
}
