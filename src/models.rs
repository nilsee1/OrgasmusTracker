//! Data models and domain types for the Orgasmus-Tracker Bot.

use serde::{Deserialize, Serialize};

/// Maximum allowed length (in characters) of a single partner name.
pub const MAX_PARTNER_NAME_LENGTH: usize = 100;

/// Maximum number of persons shown in the partner selection step: the user's
/// most frequent partners, then the names typed in during the step.
pub const MAX_SHOWN_PARTNERS: usize = 10;

/// Separator used to store multiple selected partners in `entries.partner_name`.
pub const PARTNER_SEPARATOR: &str = ", ";

/// Maximum allowed length for location input.
pub const MAX_LOCATION_LENGTH: usize = 100;

/// Maximum allowed length for description notes.
pub const MAX_DESCRIPTION_LENGTH: usize = 300;

/// Telegram's maximum length of a message: UTF-16 code units of the visible
/// text, so HTML tags do not count.
pub const MAX_MESSAGE_LENGTH: usize = 4096;

/// Maximum visible length of the `/liste` text. The rest of the message is
/// reserved for the prompt or notice that the deletion steps add to the list.
pub const MAX_LIST_TEXT_LENGTH: usize = MAX_MESSAGE_LENGTH - 196;

/// Maximum number of default keywords (from `KEYWORDS` in the configuration)
/// offered in the keyword selection step.
pub const MAX_DEFAULT_KEYWORDS: usize = 5;

/// Maximum number of a user's own (custom) keywords offered in the keyword
/// selection step, in addition to the default keywords.
pub const MAX_CUSTOM_KEYWORDS: usize = 10;

/// Maximum number of keywords shown in the keyword selection step: the
/// default keywords first, then the user's custom keywords.
pub const MAX_SHOWN_KEYWORDS: usize = MAX_DEFAULT_KEYWORDS + MAX_CUSTOM_KEYWORDS;

/// Maximum allowed length (in characters) of a single keyword, configured or
/// typed in by the user.
pub const MAX_KEYWORD_LENGTH: usize = 20;

/// Separator used to store multiple selected keywords in a single database column.
pub const KEYWORD_SEPARATOR: &str = ", ";

/// Database model representing an orgasm tracker entry.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub user_id: i64,
    pub r#type: String, // "simple" or "detailed"
    pub timestamp: String,
    pub company: Option<String>,
    pub partner_name: Option<String>, // joined with PARTNER_SEPARATOR, NULL if none
    pub location: Option<String>,
    pub quality: Option<i64>,
    pub keywords: Option<String>, // joined with KEYWORD_SEPARATOR, NULL if none selected
    pub description: Option<String>,
    pub created_at: String,
}

/// Number of entries per page in `/liste`.
pub const ENTRIES_PAGE_SIZE: usize = 10;

/// One page of a user's entries for `/liste`, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntriesPage {
    /// The entries of this page, at most `ENTRIES_PAGE_SIZE`.
    pub entries: Vec<Entry>,
    /// Index of this page, from 0.
    pub page: usize,
    /// Number of entries on all pages.
    pub total: usize,
}

impl EntriesPage {
    /// Number of pages (at least 1).
    pub fn page_count(&self) -> usize {
        self.total.div_ceil(ENTRIES_PAGE_SIZE).max(1)
    }

    /// Continuous number of the entry at `index` of this page: 1 to 10 on the
    /// first page, 11 to 20 on the second one.
    pub fn number(&self, index: usize) -> usize {
        self.page * ENTRIES_PAGE_SIZE + index + 1
    }

    /// IDs of the entries of this page, in display order.
    pub fn entry_ids(&self) -> Vec<i64> {
        self.entries.iter().map(|entry| entry.id).collect()
    }
}

/// Field values for inserting a new entry via `Database::add_entry`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NewEntry<'a> {
    pub user_id: i64,
    pub entry_type: &'a str,
    pub timestamp: &'a str,
    pub company: Option<&'a str>,
    /// Selected partners; stored joined with `PARTNER_SEPARATOR`, or NULL if empty.
    pub partners: &'a [String],
    pub location: Option<&'a str>,
    pub quality: Option<i64>,
    /// Selected keywords; stored joined with `KEYWORD_SEPARATOR`, or NULL if empty.
    pub keywords: &'a [String],
    pub description: Option<&'a str>,
    /// Creation timestamp (RFC 3339); defaults to the current UTC time if `None`.
    pub created_at: Option<&'a str>,
}

/// Draft entry collected progressively during the conversation flow.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftEntry {
    pub r#type: String,
    pub timestamp: Option<String>,
    pub company: Option<String>,
    /// Selected partners, in button order; empty if none were selected.
    #[serde(default)]
    pub partners: Vec<String>,
    pub location: Option<String>,
    pub quality: Option<i64>,
    /// Keyword step result: `None` if the step was never completed (skipped,
    /// not configured, or finished early), `Some(vec![])` if it was completed
    /// without a selection, `Some(list)` for the selected keywords.
    #[serde(default)]
    pub keywords: Option<Vec<String>>,
    pub description: Option<String>,
}

/// An item in a ranked top-list (e.g. top location or partner).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RankedStatItem {
    pub name: String,
    pub count: i64,
    pub avg_quality: Option<f64>,
}

/// Maximum number of keywords listed in the "Top Stichworte" statistics section.
pub const TOP_KEYWORDS_STATS_LIMIT: i64 = 5;

/// Minimum number of uses for a keyword to qualify as "Beste Qualität".
pub const BEST_KEYWORD_MIN_COUNT: i64 = 3;

/// A keyword in the statistics, with its usage and quality figures.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KeywordStatItem {
    pub name: String,
    /// Number of the user's entries with this keyword.
    pub count: i64,
    /// `count` as a rounded percentage of the user's entries with keywords.
    pub share_percent: i64,
    /// Average quality of the entries with this keyword (1 decimal), ignoring
    /// entries without a quality; `None` if none of them has one.
    pub avg_quality: Option<f64>,
    /// `avg_quality` minus the overall average quality (1 decimal).
    pub quality_delta: Option<f64>,
}

/// Distribution of entries across times of day.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TimeOfDayDistribution {
    pub morning: i64,   // 06:00 - 11:59
    pub afternoon: i64, // 12:00 - 17:59
    pub evening: i64,   // 18:00 - 23:59
    pub night: i64,     // 00:00 - 05:59
}

/// Aggregated user statistics summary.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StatsSummary {
    pub total_count: i64,
    pub count_last_7_days: i64,
    pub count_last_30_days: i64,
    pub count_current_year: i64,
    pub count_last_365_days: i64,
    pub count_previous_year: i64,
    pub count_alone: i64,
    pub count_partner: i64,
    pub avg_quality: Option<f64>,
    pub top_locations: Vec<RankedStatItem>,
    pub top_partners: Vec<RankedStatItem>,
    pub current_streak_days: i64,
    pub longest_streak_days: i64,
    pub days_since_last: Option<i64>,
    pub longest_gap_days: Option<i64>,
    pub avg_days_between: Option<f64>,
    pub most_active_weekday: Option<(String, i64)>,
    pub time_of_day: TimeOfDayDistribution,
    /// Number of the user's entries with at least one keyword.
    pub keyword_entry_count: i64,
    pub top_keywords: Vec<KeywordStatItem>,
    pub best_quality_keyword: Option<KeywordStatItem>,
}
