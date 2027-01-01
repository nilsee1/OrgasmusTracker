//! SQLite database persistence layer for orgasm tracking entries.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteRow};
use sqlx::{ConnectOptions, Connection, Error as SqlxError, Row, SqlitePool};
use std::collections::HashSet;
use std::path::Path;
use std::str::FromStr;
use thiserror::Error;

use crate::models::{
    EntriesPage, Entry, KeywordStatItem, NewEntry, RankedStatItem, StatsSummary,
    TimeOfDayDistribution, BEST_KEYWORD_MIN_COUNT, ENTRIES_PAGE_SIZE, KEYWORD_SEPARATOR,
    PARTNER_SEPARATOR, TOP_KEYWORDS_STATS_LIMIT,
};

/// Round to one decimal place, as shown in the statistics.
fn round_to_tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLx-Fehler: {0}")]
    Sqlx(#[from] SqlxError),

    #[error("Ungültiger Eintragstyp: '{0}'. Erlaubt sind nur 'simple' oder 'detailed'.")]
    InvalidType(String),

    #[error("Ungültige Qualität: {0}. Erlaubt sind Werte von 1 bis 10.")]
    InvalidQuality(i64),

    #[error("Ungültiger Nutzerstatus in der Datenbank: '{0}'")]
    InvalidStatus(String),

    #[error("I/O-Fehler beim Erstellen des Datenbankverzeichnisses: {0}")]
    Io(#[from] std::io::Error),
}

/// Keywords or partners as stored in `entry_keywords` / `entry_partners`, in
/// selection order: trimmed, blank items dropped and exact duplicates removed
/// (the first occurrence wins).
fn normalize_entry_items<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut result: Vec<&str> = Vec::new();
    for item in items.into_iter().map(str::trim).filter(|i| !i.is_empty()) {
        if !result.contains(&item) {
            result.push(item);
        }
    }
    result
}

/// Keep the first `limit` names of `names` (already ranked), dropping names
/// that only differ in case from an earlier one.
fn dedupe_ranked_names(names: Vec<String>, limit: usize) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    names
        .into_iter()
        .filter(|name| seen.insert(name.trim().to_lowercase()))
        .take(limit)
        .collect()
}

#[derive(Clone, Debug)]
pub struct Database {
    pool: SqlitePool,
    timezone: chrono_tz::Tz,
}

impl Database {
    /// Create a new Database connection pool with default Europe/Berlin timezone.
    pub async fn connect(db_path: &str) -> Result<Self, DbError> {
        Self::connect_with_tz(db_path, chrono_tz::Europe::Berlin).await
    }

    /// Create a new Database connection pool with a specific timezone.
    pub async fn connect_with_tz(db_path: &str, tz: chrono_tz::Tz) -> Result<Self, DbError> {
        if let Some(parent) = Path::new(db_path).parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }

        // Enable foreign keys on every pooled connection (a PRAGMA executed
        // through the pool only affects the one connection that runs it).
        let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", db_path))?
            .create_if_missing(true)
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await?;

        let db = Self { pool, timezone: tz };
        db.init_db().await?;
        Ok(db)
    }

    /// Close all connections. SQLite then merges the write-ahead log into the
    /// database file, so a backup of the stopped bot is a single file (unless
    /// another program is using the database at that moment).
    pub async fn close(&self) {
        // One call can miss a connection that is just being returned to the
        // pool (sqlx 0.8).
        self.pool.close().await;
        while self.pool.size() > 0 {
            self.pool.close().await;
        }
        // Only the last connection cleans up, but if two are closed at the
        // same time, neither of them may be the last one for SQLite.
        if let Err(e) = self.open_and_close_once().await {
            log::warn!("Konnte die Datenbank nicht aufräumen: {}", e);
        }
    }

    async fn open_and_close_once(&self) -> Result<(), SqlxError> {
        let mut connection = self.pool.connect_options().connect().await?;
        // SQLite opens the write-ahead log with the first query
        sqlx::query("SELECT COUNT(*) FROM sqlite_master")
            .execute(&mut connection)
            .await?;
        connection.close().await
    }

    /// Construct Database from an existing pool (useful for in-memory testing).
    pub fn from_pool(pool: SqlitePool) -> Self {
        Self {
            pool,
            timezone: chrono_tz::Europe::Berlin,
        }
    }

    /// Update or override the timezone configured for statistics.
    pub fn with_timezone(mut self, tz: chrono_tz::Tz) -> Self {
        self.timezone = tz;
        self
    }

    /// Access the configured timezone.
    pub fn timezone(&self) -> chrono_tz::Tz {
        self.timezone
    }

    /// Access the underlying connection pool.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// Initialize SQLite tables, pragmas, and indices.
    pub async fn init_db(&self) -> Result<(), DbError> {
        // Enable WAL mode and foreign keys
        sqlx::query("PRAGMA journal_mode = WAL;")
            .execute(&self.pool)
            .await?;
        sqlx::query("PRAGMA foreign_keys = ON;")
            .execute(&self.pool)
            .await?;

        // Create entries table
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL,
                type TEXT NOT NULL,
                timestamp TEXT NOT NULL,
                company TEXT NULL,
                partner_name TEXT NULL,
                location TEXT NULL,
                quality INTEGER NULL,
                keywords TEXT NULL,
                description TEXT NULL,
                created_at TEXT NOT NULL
            );
            "#,
        )
        .execute(&self.pool)
        .await?;

        // Migration for existing tables: ensure location and keywords columns exist
        let table_info = sqlx::query("PRAGMA table_info(entries);")
            .fetch_all(&self.pool)
            .await?;
        let has_column = |name: &str| {
            table_info.iter().any(|row| {
                let col_name: String = row.get("name");
                col_name == name
            })
        };
        if !has_column("location") {
            sqlx::query("ALTER TABLE entries ADD COLUMN location TEXT;")
                .execute(&self.pool)
                .await?;
        }
        if !has_column("keywords") {
            sqlx::query("ALTER TABLE entries ADD COLUMN keywords TEXT;")
                .execute(&self.pool)
                .await?;
        }

        // Create index for fast user history queries
        sqlx::query(
            r#"
            CREATE INDEX IF NOT EXISTS idx_entries_user_ts 
            ON entries (user_id, timestamp DESC, id DESC);
            "#,
        )
        .execute(&self.pool)
        .await?;

        // Non-destructive indices for per-user top location & partner suggestions
        sqlx::query(
            r#"
            CREATE INDEX IF NOT EXISTS idx_entries_user_location
            ON entries (user_id, location);
            "#,
        )
        .execute(&self.pool)
        .await?;

        sqlx::query(
            r#"
            CREATE INDEX IF NOT EXISTS idx_entries_user_partner
            ON entries (user_id, partner_name);
            "#,
        )
        .execute(&self.pool)
        .await?;

        // Normalised keyword storage (one row per entry and keyword) for statistics
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS entry_keywords (
                entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
                keyword  TEXT NOT NULL,
                position INTEGER NOT NULL,
                PRIMARY KEY (entry_id, keyword)
            );
            "#,
        )
        .execute(&self.pool)
        .await?;

        sqlx::query(
            r#"
            CREATE INDEX IF NOT EXISTS idx_entry_keywords_keyword
            ON entry_keywords (keyword);
            "#,
        )
        .execute(&self.pool)
        .await?;

        // Normalised partner storage (one row per entry and person) for the
        // partner suggestions and statistics
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS entry_partners (
                entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
                name     TEXT NOT NULL,
                position INTEGER NOT NULL,
                PRIMARY KEY (entry_id, name)
            );
            "#,
        )
        .execute(&self.pool)
        .await?;

        self.backfill_entry_keywords().await?;
        self.backfill_entry_partners().await?;
        self.init_users_table().await?;

        Ok(())
    }

    /// Fill `entry_keywords` from `entries.keywords` for entries that have
    /// keywords but no keyword rows yet (entries saved before v1.2.1, or while
    /// running an older version after a rollback).
    ///
    /// Idempotent: entries that already have rows are skipped, and rows are
    /// inserted with `INSERT OR IGNORE`.
    async fn backfill_entry_keywords(&self) -> Result<(), DbError> {
        let rows = sqlx::query(
            r#"
            SELECT e.id AS id, e.keywords AS keywords
            FROM entries e
            WHERE e.keywords IS NOT NULL
              AND TRIM(e.keywords) != ''
              AND NOT EXISTS (SELECT 1 FROM entry_keywords k WHERE k.entry_id = e.id);
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        if rows.is_empty() {
            return Ok(());
        }

        let mut tx = self.pool.begin().await?;
        for row in &rows {
            let entry_id: i64 = row.try_get("id")?;
            let raw: String = row.try_get("keywords")?;
            let keywords = normalize_entry_items(raw.split(KEYWORD_SEPARATOR));

            for (position, keyword) in keywords.iter().enumerate() {
                sqlx::query(
                    r#"
                    INSERT OR IGNORE INTO entry_keywords (entry_id, keyword, position)
                    VALUES (?, ?, ?);
                    "#,
                )
                .bind(entry_id)
                .bind(*keyword)
                .bind(position as i64)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;

        log::info!(
            "Stichwort-Tabelle für {} bestehende Einträge befüllt.",
            rows.len()
        );
        Ok(())
    }

    /// Fill `entry_partners` from `entries.partner_name` for entries that have
    /// a partner name but no partner rows yet (entries saved before v1.4.0, or
    /// while running an older version after a rollback).
    ///
    /// Those versions stored exactly one person per entry, so the trimmed name
    /// becomes one row, even if it contains a comma. Idempotent: entries that
    /// already have rows are skipped.
    async fn backfill_entry_partners(&self) -> Result<(), DbError> {
        let result = sqlx::query(
            r#"
            INSERT OR IGNORE INTO entry_partners (entry_id, name, position)
            SELECT e.id, TRIM(e.partner_name), 0
            FROM entries e
            WHERE e.partner_name IS NOT NULL
              AND TRIM(e.partner_name) != ''
              AND NOT EXISTS (SELECT 1 FROM entry_partners p WHERE p.entry_id = e.id);
            "#,
        )
        .execute(&self.pool)
        .await?;

        if result.rows_affected() > 0 {
            log::info!(
                "Partner-Tabelle für {} bestehende Einträge befüllt.",
                result.rows_affected()
            );
        }
        Ok(())
    }

    /// Insert a new orgasm tracking entry and return its generated ID.
    ///
    /// Keywords are written twice, in one transaction:
    /// - joined with `KEYWORD_SEPARATOR` into `entries.keywords` (NULL if none),
    ///   which stays the source for `/liste` and the CSV export and keeps a
    ///   rollback to v1.2.0 (which only knows this column) safe;
    /// - as one `entry_keywords` row per keyword (`position` = order in the
    ///   selection), which is used for the keyword statistics.
    ///
    /// Partners are written the same way: joined with `PARTNER_SEPARATOR`
    /// into `entries.partner_name` (NULL if none; source for `/liste` and the
    /// CSV export) and as one `entry_partners` row per person (partner
    /// suggestions and statistics).
    pub async fn add_entry(&self, entry: NewEntry<'_>) -> Result<i64, DbError> {
        if entry.entry_type != "simple" && entry.entry_type != "detailed" {
            return Err(DbError::InvalidType(entry.entry_type.to_string()));
        }

        if let Some(q) = entry.quality {
            if !(1..=10).contains(&q) {
                return Err(DbError::InvalidQuality(q));
            }
        }

        let default_created_at;
        let created_at_val = match entry.created_at {
            Some(ca) => ca,
            None => {
                default_created_at = chrono::Utc::now().to_rfc3339();
                &default_created_at
            }
        };

        let keywords = crate::utils::join_keywords(entry.keywords);
        let keyword_rows = normalize_entry_items(entry.keywords.iter().map(String::as_str));
        let partner_rows = normalize_entry_items(entry.partners.iter().map(String::as_str));
        let partner_name = (!partner_rows.is_empty()).then(|| partner_rows.join(PARTNER_SEPARATOR));

        let mut tx = self.pool.begin().await?;

        let result = sqlx::query(
            r#"
            INSERT INTO entries (user_id, type, timestamp, company, partner_name, location, quality, keywords, description, created_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?);
            "#,
        )
        .bind(entry.user_id)
        .bind(entry.entry_type)
        .bind(entry.timestamp)
        .bind(entry.company)
        .bind(partner_name)
        .bind(entry.location)
        .bind(entry.quality)
        .bind(keywords)
        .bind(entry.description)
        .bind(created_at_val)
        .execute(&mut *tx)
        .await?;
        let entry_id = result.last_insert_rowid();

        for (position, keyword) in keyword_rows.iter().enumerate() {
            sqlx::query(
                r#"
                INSERT INTO entry_keywords (entry_id, keyword, position)
                VALUES (?, ?, ?);
                "#,
            )
            .bind(entry_id)
            .bind(*keyword)
            .bind(position as i64)
            .execute(&mut *tx)
            .await?;
        }

        for (position, name) in partner_rows.iter().enumerate() {
            sqlx::query(
                r#"
                INSERT INTO entry_partners (entry_id, name, position)
                VALUES (?, ?, ?);
                "#,
            )
            .bind(entry_id)
            .bind(*name)
            .bind(position as i64)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(entry_id)
    }

    /// Retrieve a page (from 0) of the entries of `user_id` for `/liste`,
    /// newest first. A page after the last one yields the last page.
    ///
    /// Both queries run in one transaction, so that the number of entries and
    /// the entries always match.
    pub async fn get_entries_page(
        &self,
        user_id: i64,
        page: usize,
    ) -> Result<EntriesPage, DbError> {
        let mut tx = self.pool.begin().await?;

        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM entries WHERE user_id = ?;")
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut result = EntriesPage {
            total: total as usize,
            ..Default::default()
        };
        result.page = page.min(result.page_count() - 1);

        result.entries = sqlx::query_as::<_, Entry>(
            r#"
            SELECT id, user_id, type, timestamp, company, partner_name, location, quality, keywords, description, created_at
            FROM entries
            WHERE user_id = ?
            ORDER BY timestamp DESC, id DESC
            LIMIT ? OFFSET ?;
            "#,
        )
        .bind(user_id)
        .bind(ENTRIES_PAGE_SIZE as i64)
        .bind((result.page * ENTRIES_PAGE_SIZE) as i64)
        .fetch_all(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(result)
    }

    /// Fetch a single entry by its ID and user ID.
    pub async fn get_entry_by_id(
        &self,
        entry_id: i64,
        user_id: i64,
    ) -> Result<Option<Entry>, DbError> {
        let entry = sqlx::query_as::<_, Entry>(
            r#"
            SELECT id, user_id, type, timestamp, company, partner_name, location, quality, keywords, description, created_at
            FROM entries
            WHERE id = ? AND user_id = ?;
            "#,
        )
        .bind(entry_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(entry)
    }

    /// Delete a single entry by its ID and user ID. Returns true if deleted.
    ///
    /// The entry's `entry_keywords` and `entry_partners` rows are deleted
    /// explicitly in the same transaction instead of relying on the foreign key
    /// cascade alone.
    pub async fn delete_entry(&self, entry_id: i64, user_id: i64) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;

        for table in ["entry_keywords", "entry_partners"] {
            sqlx::query(&format!(
                "DELETE FROM {table} \
                 WHERE entry_id IN (SELECT id FROM entries WHERE id = ? AND user_id = ?);"
            ))
            .bind(entry_id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        }

        let result = sqlx::query(
            r#"
            DELETE FROM entries
            WHERE id = ? AND user_id = ?;
            "#,
        )
        .bind(entry_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(result.rows_affected() > 0)
    }

    /// Delete multiple entries belonging to user_id in a single transaction.
    /// Returns count of deleted entries.
    ///
    /// The entries' `entry_keywords` and `entry_partners` rows are deleted
    /// explicitly in the same transaction instead of relying on the foreign
    /// key cascade alone.
    pub async fn delete_entries(&self, entry_ids: &[i64], user_id: i64) -> Result<u64, DbError> {
        if entry_ids.is_empty() {
            return Ok(0);
        }

        let placeholders = entry_ids.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        let entries_query_str = format!(
            "DELETE FROM entries WHERE user_id = ? AND id IN ({});",
            placeholders
        );

        let mut tx = self.pool.begin().await?;

        for table in ["entry_keywords", "entry_partners"] {
            let rows_query_str = format!(
                "DELETE FROM {table} WHERE entry_id IN \
                 (SELECT id FROM entries WHERE user_id = ? AND id IN ({placeholders}));"
            );
            let mut rows_query = sqlx::query(&rows_query_str).bind(user_id);
            for id in entry_ids {
                rows_query = rows_query.bind(id);
            }
            rows_query.execute(&mut *tx).await?;
        }

        let mut entries_query = sqlx::query(&entries_query_str).bind(user_id);
        for id in entry_ids {
            entries_query = entries_query.bind(id);
        }
        let result = entries_query.execute(&mut *tx).await?;

        tx.commit().await?;
        Ok(result.rows_affected())
    }

    /// Retrieve all entries belonging to user_id, ordered chronologically (timestamp ASC, id ASC).
    pub async fn get_all_entries(&self, user_id: i64) -> Result<Vec<Entry>, DbError> {
        let entries = sqlx::query_as::<_, Entry>(
            r#"
            SELECT id, user_id, type, timestamp, company, partner_name, location, quality, keywords, description, created_at
            FROM entries
            WHERE user_id = ?
            ORDER BY timestamp ASC, id ASC;
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;

        Ok(entries)
    }

    /// Retrieve the most frequently used distinct locations for a specific user.
    pub async fn get_top_locations(
        &self,
        user_id: i64,
        limit: i64,
    ) -> Result<Vec<String>, DbError> {
        if limit <= 0 {
            return Ok(Vec::new());
        }

        let rows = sqlx::query(
            r#"
            SELECT TRIM(location) AS name
            FROM entries
            WHERE user_id = ? AND location IS NOT NULL AND TRIM(location) != ''
            GROUP BY TRIM(location)
            ORDER BY COUNT(*) DESC, MAX(timestamp) DESC, MAX(id) DESC, TRIM(location) ASC
            LIMIT ?;
            "#,
        )
        .bind(user_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        let mut results = Vec::with_capacity(rows.len());
        for row in rows {
            results.push(row.try_get("name")?);
        }
        Ok(results)
    }

    /// Retrieve the partners of `user_id` for the partner selection: every
    /// person counts once per entry, also when an entry has several persons.
    ///
    /// Only `entry_partners` rows of entries with `entries.user_id = user_id`
    /// are read (the table has no user column; the owner is always taken from
    /// the joined entry), and entries marked as "Alleine" are ignored.
    ///
    /// Ordered by use: most used first, then most recently used, then by name.
    /// Names that only differ in case from a higher ranked name are left out.
    /// At most `limit` names are returned.
    pub async fn get_top_partners(
        &self,
        user_id: i64,
        limit: usize,
    ) -> Result<Vec<String>, DbError> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let rows = sqlx::query(
            r#"
            SELECT p.name AS name
            FROM entry_partners p
            JOIN entries e ON e.id = p.entry_id
            WHERE e.user_id = ?
              AND (e.company IS NULL OR e.company != 'Alleine')
              AND TRIM(p.name) != ''
            GROUP BY p.name
            ORDER BY COUNT(*) DESC, MAX(e.timestamp) DESC, MAX(e.id) DESC, p.name ASC;
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;

        let names = rows
            .iter()
            .map(|row| row.try_get("name"))
            .collect::<Result<Vec<String>, _>>()?;
        Ok(dedupe_ranked_names(names, limit))
    }

    /// Retrieve the custom keywords of `user_id` for the keyword selection:
    /// the keywords stored in the user's own entries that are not among
    /// `default_keywords`.
    ///
    /// Only keyword rows of entries with `entries.user_id = user_id` are read
    /// (`entry_keywords` has no user column; the owner is always taken from
    /// the joined entry), so keywords of other users are never returned and
    /// never influence the ranking.
    ///
    /// Ordered like the location and partner suggestions: most used first,
    /// then most recently used, then by name. Keywords that only differ in
    /// case from a default keyword or from a higher ranked keyword are left
    /// out. At most `limit` keywords are returned.
    pub async fn get_custom_keywords(
        &self,
        user_id: i64,
        default_keywords: &[String],
        limit: usize,
    ) -> Result<Vec<String>, DbError> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        let rows = sqlx::query(
            r#"
            SELECT k.keyword AS name
            FROM entry_keywords k
            JOIN entries e ON e.id = k.entry_id
            WHERE e.user_id = ? AND TRIM(k.keyword) != ''
            GROUP BY k.keyword
            ORDER BY COUNT(*) DESC, MAX(e.timestamp) DESC, MAX(e.id) DESC, k.keyword ASC;
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;

        let defaults: HashSet<String> = default_keywords
            .iter()
            .map(|keyword| keyword.trim().to_lowercase())
            .collect();
        let mut names = Vec::new();
        for row in rows {
            let name: String = row.try_get("name")?;
            if !defaults.contains(&name.trim().to_lowercase()) {
                names.push(name);
            }
        }
        Ok(dedupe_ranked_names(names, limit))
    }

    /// Retrieve aggregated statistics for user_id based on configured timezone.
    pub async fn get_statistics(&self, user_id: i64) -> Result<StatsSummary, DbError> {
        let now = chrono::Utc::now().with_timezone(&self.timezone);
        self.get_statistics_at(user_id, now).await
    }

    /// Retrieve aggregated statistics at a specific reference time (useful for deterministic tests).
    pub async fn get_statistics_at(
        &self,
        user_id: i64,
        now: chrono::DateTime<chrono_tz::Tz>,
    ) -> Result<StatsSummary, DbError> {
        use chrono::Datelike;

        let ts_7_days = (now - chrono::Duration::days(7))
            .format("%Y-%m-%d %H:%M")
            .to_string();
        let ts_30_days = (now - chrono::Duration::days(30))
            .format("%Y-%m-%d %H:%M")
            .to_string();
        let ts_365_days = (now - chrono::Duration::days(365))
            .format("%Y-%m-%d %H:%M")
            .to_string();

        let current_year = now.year();
        let ts_curr_year_start = format!("{:04}-01-01 00:00", current_year);

        let prev_year = current_year - 1;
        let ts_prev_year_start = format!("{:04}-01-01 00:00", prev_year);
        let ts_prev_year_end = format!("{:04}-12-31 23:59:59", prev_year);

        let row = sqlx::query(
            r#"
            SELECT
                CAST(COUNT(*) AS INTEGER) AS total_count,
                CAST(COALESCE(SUM(CASE WHEN timestamp >= ? THEN 1 ELSE 0 END), 0) AS INTEGER) AS count_7_days,
                CAST(COALESCE(SUM(CASE WHEN timestamp >= ? THEN 1 ELSE 0 END), 0) AS INTEGER) AS count_30_days,
                CAST(COALESCE(SUM(CASE WHEN timestamp >= ? THEN 1 ELSE 0 END), 0) AS INTEGER) AS count_current_year,
                CAST(COALESCE(SUM(CASE WHEN timestamp >= ? THEN 1 ELSE 0 END), 0) AS INTEGER) AS count_365_days,
                CAST(COALESCE(SUM(CASE WHEN timestamp >= ? AND timestamp <= ? THEN 1 ELSE 0 END), 0) AS INTEGER) AS count_prev_year,
                CAST(COALESCE(SUM(CASE WHEN company = 'Alleine' THEN 1 ELSE 0 END), 0) AS INTEGER) AS count_alone,
                CAST(COALESCE(SUM(CASE WHEN company = 'Mit anderer Person' THEN 1 ELSE 0 END), 0) AS INTEGER) AS count_partner,
                AVG(quality) AS avg_quality
            FROM entries
            WHERE user_id = ?;
            "#,
        )
        .bind(&ts_7_days)
        .bind(&ts_30_days)
        .bind(&ts_curr_year_start)
        .bind(&ts_365_days)
        .bind(&ts_prev_year_start)
        .bind(&ts_prev_year_end)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;

        let total_count: i64 = row.try_get("total_count").unwrap_or(0);
        let count_last_7_days: i64 = row.try_get("count_7_days").unwrap_or(0);
        let count_last_30_days: i64 = row.try_get("count_30_days").unwrap_or(0);
        let count_current_year: i64 = row.try_get("count_current_year").unwrap_or(0);
        let count_last_365_days: i64 = row.try_get("count_365_days").unwrap_or(0);
        let count_previous_year: i64 = row.try_get("count_prev_year").unwrap_or(0);
        let count_alone: i64 = row.try_get("count_alone").unwrap_or(0);
        let count_partner: i64 = row.try_get("count_partner").unwrap_or(0);
        let raw_avg: Option<f64> = row.try_get("avg_quality").ok().flatten();

        let avg_quality = raw_avg.map(|q| (q * 10.0).round() / 10.0);

        let loc_rows = sqlx::query(
            r#"
            SELECT
                TRIM(location) AS name,
                CAST(COUNT(*) AS INTEGER) AS cnt,
                AVG(quality) AS avg_q
            FROM entries
            WHERE user_id = ? AND location IS NOT NULL AND TRIM(location) != ''
            GROUP BY TRIM(location)
            ORDER BY cnt DESC, avg_q DESC, TRIM(location) ASC
            LIMIT 3;
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;

        let mut top_locations = Vec::with_capacity(loc_rows.len());
        for row in loc_rows {
            let name: String = row.try_get("name")?;
            let count: i64 = row.try_get("cnt")?;
            let avg_q: Option<f64> = row.try_get("avg_q").ok().flatten();
            let avg_quality = avg_q.map(|q| (q * 10.0).round() / 10.0);
            top_locations.push(RankedStatItem {
                name,
                count,
                avg_quality,
            });
        }

        // Every person of an entry counts, so an entry with several persons
        // adds one to each of them
        let partner_rows = sqlx::query(
            r#"
            SELECT
                p.name AS name,
                CAST(COUNT(*) AS INTEGER) AS cnt,
                AVG(e.quality) AS avg_q
            FROM entry_partners p
            JOIN entries e ON e.id = p.entry_id
            WHERE e.user_id = ? AND e.company = 'Mit anderer Person' AND TRIM(p.name) != ''
            GROUP BY p.name
            ORDER BY cnt DESC, avg_q DESC, p.name ASC
            LIMIT 3;
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;

        let mut top_partners = Vec::with_capacity(partner_rows.len());
        for row in partner_rows {
            let name: String = row.try_get("name")?;
            let count: i64 = row.try_get("cnt")?;
            let avg_q: Option<f64> = row.try_get("avg_q").ok().flatten();
            let avg_quality = avg_q.map(|q| (q * 10.0).round() / 10.0);
            top_partners.push(RankedStatItem {
                name,
                count,
                avg_quality,
            });
        }

        let (keyword_entry_count, top_keywords, best_quality_keyword) =
            self.get_keyword_statistics(user_id, avg_quality).await?;

        let ts_rows = sqlx::query(
            r#"
            SELECT timestamp
            FROM entries
            WHERE user_id = ?
            ORDER BY timestamp ASC;
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;

        let mut parsed_datetimes: Vec<chrono::NaiveDateTime> = Vec::new();
        for row in ts_rows {
            let ts_str: String = row.try_get("timestamp")?;
            if let Some(ndt) = crate::utils::parse_german_datetime(&ts_str) {
                parsed_datetimes.push(ndt);
            } else if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts_str.trim()) {
                parsed_datetimes.push(dt.with_timezone(&self.timezone).naive_local());
            }
        }
        parsed_datetimes.sort();

        use chrono::Timelike;
        let mut time_of_day = TimeOfDayDistribution::default();
        for dt in &parsed_datetimes {
            match dt.hour() {
                6..=11 => time_of_day.morning += 1,
                12..=17 => time_of_day.afternoon += 1,
                18..=23 => time_of_day.evening += 1,
                0..=5 => time_of_day.night += 1,
                _ => unreachable!(),
            }
        }

        use chrono::Weekday;
        let most_active_weekday = if parsed_datetimes.is_empty() {
            None
        } else {
            let mut weekday_counts = [0i64; 7]; // Mon=0 .. Sun=6
            for dt in &parsed_datetimes {
                let idx = match dt.weekday() {
                    Weekday::Mon => 0,
                    Weekday::Tue => 1,
                    Weekday::Wed => 2,
                    Weekday::Thu => 3,
                    Weekday::Fri => 4,
                    Weekday::Sat => 5,
                    Weekday::Sun => 6,
                };
                weekday_counts[idx] += 1;
            }

            let german_names = [
                "Montag",
                "Dienstag",
                "Mittwoch",
                "Donnerstag",
                "Freitag",
                "Samstag",
                "Sonntag",
            ];

            let mut best_day = "";
            let mut max_count = 0i64;

            for (name, count) in german_names.iter().zip(weekday_counts.iter()) {
                if *count > max_count {
                    max_count = *count;
                    best_day = name;
                }
            }

            if max_count > 0 {
                Some((best_day.to_string(), max_count))
            } else {
                None
            }
        };

        use chrono::NaiveDate;
        let mut unique_dates: Vec<NaiveDate> =
            parsed_datetimes.iter().map(|dt| dt.date()).collect();
        unique_dates.sort();
        unique_dates.dedup();

        let days_since_last = unique_dates
            .last()
            .map(|last_date| (now.date_naive() - *last_date).num_days().max(0));

        let longest_streak_days = if unique_dates.is_empty() {
            0
        } else {
            let mut max_streak = 1i64;
            let mut current_run = 1i64;
            for i in 1..unique_dates.len() {
                if (unique_dates[i] - unique_dates[i - 1]).num_days() == 1 {
                    current_run += 1;
                } else {
                    current_run = 1;
                }
                if current_run > max_streak {
                    max_streak = current_run;
                }
            }
            max_streak
        };

        let current_streak_days = if unique_dates.is_empty() {
            0
        } else {
            let today = now.date_naive();
            let yesterday = today.pred_opt();
            let last_date = *unique_dates.last().unwrap();

            let is_active = last_date == today || Some(last_date) == yesterday;
            if !is_active {
                0
            } else {
                let mut streak = 1i64;
                for i in (1..unique_dates.len()).rev() {
                    if (unique_dates[i] - unique_dates[i - 1]).num_days() == 1 {
                        streak += 1;
                    } else {
                        break;
                    }
                }
                streak
            }
        };

        let (avg_days_between, longest_gap_days) = if parsed_datetimes.len() >= 2 {
            let n = parsed_datetimes.len();
            let first = parsed_datetimes.first().unwrap();
            let last = parsed_datetimes.last().unwrap();
            let total_seconds = (*last - *first).num_seconds() as f64;
            let avg_days = (total_seconds / (n - 1) as f64) / 86400.0;
            let rounded_avg = (avg_days * 10.0).round() / 10.0;

            let mut max_gap = 0i64;
            for i in 1..n {
                let gap = (parsed_datetimes[i].date() - parsed_datetimes[i - 1].date()).num_days();
                if gap > max_gap {
                    max_gap = gap;
                }
            }

            (Some(rounded_avg), Some(max_gap))
        } else {
            (None, None)
        };

        Ok(StatsSummary {
            total_count,
            count_last_7_days,
            count_last_30_days,
            count_current_year,
            count_last_365_days,
            count_previous_year,
            count_alone,
            count_partner,
            avg_quality,
            top_locations,
            top_partners,
            current_streak_days,
            longest_streak_days,
            days_since_last,
            longest_gap_days,
            avg_days_between,
            most_active_weekday,
            time_of_day,
            keyword_entry_count,
            top_keywords,
            best_quality_keyword,
        })
    }

    /// Keyword statistics for `user_id`, based on `entry_keywords JOIN entries`.
    ///
    /// Returns the number of the user's entries with at least one keyword, the
    /// top keywords (by count, then average quality, then name) and the keyword
    /// with the best average quality among those used at least
    /// `BEST_KEYWORD_MIN_COUNT` times. All stored keywords count, including
    /// ones no longer configured in `KEYWORDS`.
    async fn get_keyword_statistics(
        &self,
        user_id: i64,
        overall_avg_quality: Option<f64>,
    ) -> Result<(i64, Vec<KeywordStatItem>, Option<KeywordStatItem>), DbError> {
        let keyword_entry_count: i64 = sqlx::query_scalar(
            r#"
            SELECT CAST(COUNT(DISTINCT k.entry_id) AS INTEGER)
            FROM entry_keywords k
            JOIN entries e ON e.id = k.entry_id
            WHERE e.user_id = ?;
            "#,
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;

        if keyword_entry_count == 0 {
            return Ok((0, Vec::new(), None));
        }

        let to_item = |row: &SqliteRow| -> Result<KeywordStatItem, DbError> {
            let name: String = row.try_get("name")?;
            let count: i64 = row.try_get("cnt")?;
            let avg_quality = row.try_get::<Option<f64>, _>("avg_q")?.map(round_to_tenth);
            let quality_delta = match (avg_quality, overall_avg_quality) {
                (Some(keyword_avg), Some(overall_avg)) => {
                    Some(round_to_tenth(keyword_avg - overall_avg))
                }
                _ => None,
            };
            let share_percent = (count as f64 * 100.0 / keyword_entry_count as f64).round() as i64;

            Ok(KeywordStatItem {
                name,
                count,
                share_percent,
                avg_quality,
                quality_delta,
            })
        };

        let top_rows = sqlx::query(
            r#"
            SELECT
                k.keyword AS name,
                CAST(COUNT(*) AS INTEGER) AS cnt,
                AVG(e.quality) AS avg_q
            FROM entry_keywords k
            JOIN entries e ON e.id = k.entry_id
            WHERE e.user_id = ?
            GROUP BY k.keyword
            ORDER BY cnt DESC, avg_q DESC, k.keyword ASC
            LIMIT ?;
            "#,
        )
        .bind(user_id)
        .bind(TOP_KEYWORDS_STATS_LIMIT)
        .fetch_all(&self.pool)
        .await?;

        let top_keywords = top_rows
            .iter()
            .map(to_item)
            .collect::<Result<Vec<_>, _>>()?;

        let best_row = sqlx::query(
            r#"
            SELECT
                k.keyword AS name,
                CAST(COUNT(*) AS INTEGER) AS cnt,
                AVG(e.quality) AS avg_q
            FROM entry_keywords k
            JOIN entries e ON e.id = k.entry_id
            WHERE e.user_id = ?
            GROUP BY k.keyword
            HAVING COUNT(*) >= ? AND AVG(e.quality) IS NOT NULL
            ORDER BY avg_q DESC, cnt DESC, k.keyword ASC
            LIMIT 1;
            "#,
        )
        .bind(user_id)
        .bind(BEST_KEYWORD_MIN_COUNT)
        .fetch_optional(&self.pool)
        .await?;

        let best_quality_keyword = best_row.as_ref().map(to_item).transpose()?;

        Ok((keyword_entry_count, top_keywords, best_quality_keyword))
    }
}
