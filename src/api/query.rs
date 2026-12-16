use std::borrow::Borrow;
use std::cmp::Ordering;
use std::str::FromStr;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::api::models::{
    AvailabilityReportRow, DashboardGroupSummary, EventRecord, MonitorRecord, MonitorStatus,
    ReportPeriod,
};
use crate::error::AppError;

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortOrder {
    #[default]
    Asc,
    Desc,
}

impl SortOrder {
    pub fn from_desc_flag(desc: bool) -> Self {
        if desc { Self::Desc } else { Self::Asc }
    }

    fn apply(self, ord: Ordering) -> Ordering {
        match self {
            Self::Asc => ord,
            Self::Desc => ord.reverse(),
        }
    }
}

/// 1-indexed paginated slice result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaginatedResult<T> {
    pub items: Vec<T>,
    pub page: usize,
    pub limit: usize,
    pub total_items: usize,
    pub total_pages: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_hit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
}

/// Slices `items` into a 1-indexed page (`page >= 1`, `limit >= 1`).
pub fn paginate<T>(items: Vec<T>, page: usize, limit: usize) -> PaginatedResult<T> {
    let page = page.max(1);
    let limit = limit.max(1);
    let total_items = items.len();
    let total_pages = if total_items == 0 {
        0
    } else {
        total_items.div_ceil(limit)
    };
    let start = (page - 1).saturating_mul(limit);
    let sliced = items.into_iter().skip(start).take(limit).collect();

    PaginatedResult {
        items: sliced,
        page,
        limit,
        total_items,
        total_pages,
        cache_hit: None,
        fetched_at: None,
    }
}

// ---------------------------------------------------------------------------
// Monitors filtering & sorting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct MonitorFilter {
    pub statuses: Vec<MonitorStatus>,
    pub monitor_type: Option<String>,
    pub group: Option<String>,
    pub search: Option<String>,
    pub only_issues: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MonitorSortField {
    Name,
    #[default]
    Status,
    Type,
    ResponseTime,
    LastPolled,
    Group,
}

impl FromStr for MonitorSortField {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "name" | "monitor" => Ok(Self::Name),
            "status" | "state" => Ok(Self::Status),
            "type" | "monitor_type" => Ok(Self::Type),
            "rt" | "response_time" | "response_time_ms" | "latency" => Ok(Self::ResponseTime),
            "last_polled" | "polled" | "time" => Ok(Self::LastPolled),
            "group" | "groups" => Ok(Self::Group),
            other => Err(AppError::InvalidArgument(format!(
                "Unknown monitor sort column '{other}'. Expected: name, status, type, response_time, last_polled, group"
            ))),
        }
    }
}

const SEARCH_STOPWORDS: &[&str] = &[
    "or",
    "and",
    "the",
    "for",
    "in",
    "of",
    "with",
    "api",
    "endpoint",
    "endpoints",
    "on",
    "to",
    "by",
    "at",
    "is",
    "as",
    "an",
    "a",
];

/// Splits a free-text search query into lowercased, deduplicated keywords after stripping stopwords.
pub(crate) fn tokenize_search_query(raw: &str) -> Option<(String, Vec<String>)> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    let mut tokens = Vec::new();
    for part in trimmed.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.is_empty() || SEARCH_STOPWORDS.contains(&part) {
            continue;
        }
        if !tokens.iter().any(|existing: &String| existing == part) {
            tokens.push(part.to_string());
        }
    }
    if tokens.is_empty() {
        for part in trimmed.split(|c: char| !c.is_ascii_alphanumeric()) {
            if !part.is_empty() && !tokens.iter().any(|existing: &String| existing == part) {
                tokens.push(part.to_string());
            }
        }
    }
    if tokens.is_empty() {
        tokens.push(trimmed.clone());
    }
    Some((trimmed, tokens))
}

#[cfg(test)]
fn slice_matches_exact<'a>(slice: &[&'a str], tok: &str, cache: &mut Option<Vec<&'a str>>) -> bool {
    if tok.len() <= 2 {
        let ws = cache.get_or_insert_with(|| {
            slice
                .iter()
                .flat_map(|h| h.split(|c: char| !c.is_ascii_alphanumeric()))
                .filter(|w| !w.is_empty())
                .collect()
        });
        ws.contains(&tok)
    } else {
        slice.iter().any(|h| h.contains(tok))
    }
}

#[cfg(test)]
fn slice_matches_stemmed(slice: &[&str], tok: &str) -> bool {
    if tok.len() >= 5 && tok.ends_with('s') {
        let singular = &tok[..tok.len() - 1];
        slice.iter().any(|h| h.contains(singular))
    } else {
        false
    }
}

pub(crate) type SearchScore = (bool, usize, usize, usize);

/// Scores how well lowercased haystacks match `(raw_query, tokens)`.
/// `primary_count` marks how many leading entries in `haystacks` are primary identifiers/paths/names.
/// Returns `(exact_phrase, exact_token_hits, primary_field_hits, total_token_hits)`.
#[cfg(test)]
pub(crate) fn score_tokenized_match(
    haystacks: &[&str],
    primary_count: usize,
    raw_query: &str,
    tokens: &[String],
) -> SearchScore {
    let exact = haystacks.iter().any(|h| h.contains(raw_query));
    let mut all_words: Option<Vec<&str>> = None;
    let mut primary_words: Option<Vec<&str>> = None;
    let primary = &haystacks[..primary_count.min(haystacks.len())];
    let mut exact_tok_hits = 0usize;
    let mut primary_hits = 0usize;
    let mut total_hits = 0usize;

    for tok in tokens {
        let pri_exact = slice_matches_exact(primary, tok, &mut primary_words);
        let any_exact = pri_exact || slice_matches_exact(haystacks, tok, &mut all_words);
        let pri_stem = !pri_exact && slice_matches_stemmed(primary, tok);
        let any_stem = !any_exact && (pri_stem || slice_matches_stemmed(haystacks, tok));

        if any_exact {
            exact_tok_hits += 1;
        }
        if pri_exact || pri_stem {
            primary_hits += 1;
        }
        if any_exact || any_stem {
            total_hits += 1;
        }
    }

    (exact, exact_tok_hits, primary_hits, total_hits)
}

#[inline]
fn contains_ascii_ci(haystack: &str, needle_lc: &str) -> bool {
    let nb = needle_lc.as_bytes();
    if nb.is_empty() {
        return true;
    }
    let hb = haystack.as_bytes();
    let nlen = nb.len();
    if nlen > hb.len() {
        return false;
    }
    let first_lo = nb[0];
    let first_hi = first_lo.to_ascii_uppercase();
    let rest = &nb[1..];
    let limit = hb.len() - nlen;
    let mut i = 0;
    if first_lo == first_hi {
        while i <= limit {
            if hb[i] == first_lo
                && (rest.is_empty() || hb[i + 1..i + nlen].eq_ignore_ascii_case(rest))
            {
                return true;
            }
            i += 1;
        }
    } else {
        while i <= limit {
            let b = hb[i];
            if (b == first_lo || b == first_hi)
                && (rest.is_empty() || hb[i + 1..i + nlen].eq_ignore_ascii_case(rest))
            {
                return true;
            }
            i += 1;
        }
    }
    false
}

#[inline]
fn slice_matches_exact_ci(slice: &[&str], tok_lc: &str) -> bool {
    if tok_lc.len() <= 2 {
        // Byte split: non-ASCII bytes are never ASCII alphanumeric, so the non-empty words
        // match a `char` split exactly.
        let tb = tok_lc.as_bytes();
        slice.iter().any(|h| {
            h.as_bytes()
                .split(|b| !b.is_ascii_alphanumeric())
                .any(|w| !w.is_empty() && w.eq_ignore_ascii_case(tb))
        })
    } else {
        slice.iter().any(|h| contains_ascii_ci(h, tok_lc))
    }
}

#[inline]
fn slice_matches_stemmed_ci(slice: &[&str], tok_lc: &str) -> bool {
    if tok_lc.len() >= 5 && tok_lc.ends_with('s') {
        let singular = &tok_lc[..tok_lc.len() - 1];
        slice.iter().any(|h| contains_ascii_ci(h, singular))
    } else {
        false
    }
}

/// Zero-allocation ASCII case-insensitive scorer for catalog search against static strings.
/// `raw_query_lc` and every element of `tokens_lc` must already be ASCII-lowercased.
pub(crate) fn score_tokenized_match_ci(
    haystacks: &[&str],
    primary_count: usize,
    raw_query_lc: &str,
    tokens_lc: &[String],
) -> SearchScore {
    let exact = haystacks.iter().any(|h| contains_ascii_ci(h, raw_query_lc));
    let (primary, rest) = haystacks.split_at(primary_count.min(haystacks.len()));
    let mut exact_tok_hits = 0usize;
    let mut primary_hits = 0usize;
    let mut total_hits = 0usize;

    // `rest` instead of all haystacks: each `||` branch only runs after `primary` missed.
    for tok in tokens_lc {
        let pri_exact = slice_matches_exact_ci(primary, tok);
        let any_exact = pri_exact || slice_matches_exact_ci(rest, tok);
        let pri_stem = !pri_exact && slice_matches_stemmed_ci(primary, tok);
        let any_stem = !any_exact && (pri_stem || slice_matches_stemmed_ci(rest, tok));

        if any_exact {
            exact_tok_hits += 1;
        }
        if pri_exact || pri_stem {
            primary_hits += 1;
        }
        if any_exact || any_stem {
            total_hits += 1;
        }
    }

    (exact, exact_tok_hits, primary_hits, total_hits)
}

pub fn filter_monitors<T, I>(items: I, filter: &MonitorFilter) -> Vec<T>
where
    T: Borrow<MonitorRecord>,
    I: IntoIterator<Item = T>,
{
    let type_filter = filter
        .monitor_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let group_filter = filter
        .group
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let search_query = filter.search.as_deref().and_then(tokenize_search_query);

    let mut matched: Vec<(SearchScore, T)> = items
        .into_iter()
        .filter_map(|item| {
            let m = item.borrow();
            if filter.only_issues && !m.status.is_issue() {
                return None;
            }
            if !filter.statuses.is_empty() && !filter.statuses.contains(&m.status) {
                return None;
            }
            if let Some(ref ty) = type_filter
                && !m.monitor_type.eq_ignore_ascii_case(ty)
            {
                return None;
            }
            if let Some(ref grp) = group_filter {
                let id_match = m.group_ids.iter().any(|g| g.eq_ignore_ascii_case(grp));
                let name_match = m.group_names.iter().any(|g| contains_ascii_ci(g, grp));
                if !id_match && !name_match {
                    return None;
                }
            }
            let score = if let Some((ref raw_q, ref tokens)) = search_query {
                let score = score_tokenized_match_ci(
                    &[
                        &m.name,
                        &m.monitor_id,
                        &m.monitor_type,
                        m.target.as_deref().unwrap_or_default(),
                        m.status.label(),
                        m.outage_reason.as_deref().unwrap_or_default(),
                    ],
                    4,
                    raw_q,
                    tokens,
                );
                if !score.0 && score.3 == 0 {
                    return None;
                }
                score
            } else {
                (false, 0, 0, 0)
            };
            Some((score, item))
        })
        .collect();

    if search_query.is_some() {
        matched.sort_by_key(|a| std::cmp::Reverse(a.0));
    }
    matched.into_iter().map(|(_, m)| m).collect()
}

/// Orders two strings exactly like comparing their `to_ascii_lowercase()` copies, without
/// allocating those copies on every comparison.
fn cmp_ascii_ci(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

pub fn sort_monitors<T: Borrow<MonitorRecord>>(
    items: &mut [T],
    sort_by: MonitorSortField,
    order: SortOrder,
) {
    items.sort_by(|a, b| monitor_cmp(a.borrow(), b.borrow(), sort_by, order));
}

/// Comparator behind `sort_monitors` (a total order: ties fall back to the name).
fn monitor_cmp(
    a: &MonitorRecord,
    b: &MonitorRecord,
    sort_by: MonitorSortField,
    order: SortOrder,
) -> Ordering {
    let primary = match sort_by {
        MonitorSortField::Name => order.apply(cmp_ascii_ci(&a.name, &b.name)),
        MonitorSortField::Status => {
            order.apply(a.status.severity_rank().cmp(&b.status.severity_rank()))
        }
        MonitorSortField::Type => order.apply(cmp_ascii_ci(&a.monitor_type, &b.monitor_type)),
        MonitorSortField::ResponseTime => {
            compare_opt_f64_none_last(a.response_time_ms, b.response_time_ms, order)
        }
        MonitorSortField::LastPolled => {
            compare_opt_str_none_last(a.last_polled.as_deref(), b.last_polled.as_deref(), order)
        }
        MonitorSortField::Group => {
            let ag = a
                .group_names
                .first()
                .or_else(|| a.group_ids.first())
                .map_or("", String::as_str);
            let bg = b
                .group_names
                .first()
                .or_else(|| b.group_ids.first())
                .map_or("", String::as_str);
            order.apply(cmp_ascii_ci(ag, bg))
        }
    };

    primary.then_with(|| cmp_ascii_ci(&a.name, &b.name))
}

/// The first `k` entries of `sort_monitors(items)`, in order, without sorting the rest.
///
/// A stable sort orders entries by (comparator, input position); selecting and sorting by
/// that same pair yields exactly the stable sort's prefix.
pub fn top_k_monitors<'a>(
    items: Vec<&'a MonitorRecord>,
    k: usize,
    sort_by: MonitorSortField,
    order: SortOrder,
) -> Vec<&'a MonitorRecord> {
    if k >= items.len() {
        let mut all = items;
        sort_monitors(&mut all, sort_by, order);
        return all;
    }
    if k == 0 {
        return Vec::new();
    }
    let cmp = |a: &(usize, &MonitorRecord), b: &(usize, &MonitorRecord)| {
        monitor_cmp(a.1, b.1, sort_by, order).then(a.0.cmp(&b.0))
    };
    let mut indexed: Vec<(usize, &'a MonitorRecord)> = items.into_iter().enumerate().collect();
    indexed.select_nth_unstable_by(k - 1, cmp);
    indexed.truncate(k);
    indexed.sort_unstable_by(cmp);
    indexed.into_iter().map(|(_, m)| m).collect()
}

// ---------------------------------------------------------------------------
// Events filtering & sorting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub severities: Vec<String>,
    pub monitor: Option<String>,
    pub period: Option<ReportPeriod>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventSortField {
    #[default]
    Time,
    Severity,
    Monitor,
    Duration,
}

impl FromStr for EventSortField {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "time" | "timestamp" => Ok(Self::Time),
            "severity" | "status" => Ok(Self::Severity),
            "monitor" | "monitor_name" | "name" => Ok(Self::Monitor),
            "duration" => Ok(Self::Duration),
            other => Err(AppError::InvalidArgument(format!(
                "Unknown event sort column '{other}'. Expected: time, severity, monitor, duration"
            ))),
        }
    }
}

pub fn filter_events_at(
    items: Vec<EventRecord>,
    filter: &EventFilter,
    reference_now: DateTime<Utc>,
) -> Vec<EventRecord> {
    let sev_filters: Vec<String> = filter
        .severities
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let monitor_filter = filter
        .monitor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let cutoff = filter
        .period
        .and_then(|p| p.approx_window_secs())
        .map(|secs| reference_now - Duration::seconds(secs));

    items
        .into_iter()
        .filter(|ev| {
            if !sev_filters.is_empty() {
                let ev_sev = ev.severity.to_ascii_lowercase();
                if !sev_filters.contains(&ev_sev) {
                    return false;
                }
            }
            if let Some(ref mf) = monitor_filter {
                let id_match = ev.monitor_id.eq_ignore_ascii_case(mf);
                let name_match = ev.monitor_name.to_ascii_lowercase().contains(mf);
                if !id_match && !name_match {
                    return false;
                }
            }
            if let Some(cutoff_dt) = cutoff
                && let Ok(ts) = DateTime::parse_from_rfc3339(&ev.timestamp)
                && ts.with_timezone(&Utc) < cutoff_dt
            {
                return false;
            }
            true
        })
        .collect()
}

pub fn sort_events(items: &mut [EventRecord], sort_by: EventSortField, order: SortOrder) {
    items.sort_by(|a, b| {
        let primary = match sort_by {
            EventSortField::Time => order.apply(a.timestamp.cmp(&b.timestamp)),
            EventSortField::Severity => {
                let ar = severity_rank_label(&a.severity);
                let br = severity_rank_label(&b.severity);
                order.apply(ar.cmp(&br))
            }
            EventSortField::Monitor => order.apply(cmp_ascii_ci(&a.monitor_name, &b.monitor_name)),
            EventSortField::Duration => {
                let ad = a.duration.as_deref().map(parse_duration_str_secs);
                let bd = b.duration.as_deref().map(parse_duration_str_secs);
                compare_opt_u64_none_last(ad, bd, order)
            }
        };

        primary.then_with(|| b.timestamp.cmp(&a.timestamp))
    });
}

// ---------------------------------------------------------------------------
// Dashboard summary sorting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DashboardSortField {
    Name,
    Total,
    Up,
    #[default]
    Down,
    Trouble,
    HealthPct,
    ResponseTime,
}

impl FromStr for DashboardSortField {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "name" | "bucket" | "group" | "type" => Ok(Self::Name),
            "total" | "count" => Ok(Self::Total),
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "trouble" => Ok(Self::Trouble),
            "health" | "health_pct" => Ok(Self::HealthPct),
            "rt" | "response_time" | "avg_response_time_ms" => Ok(Self::ResponseTime),
            other => Err(AppError::InvalidArgument(format!(
                "Unknown dashboard sort column '{other}'. Expected: name, total, up, down, trouble, health_pct, response_time"
            ))),
        }
    }
}

pub fn sort_dashboard_summaries(
    items: &mut [DashboardGroupSummary],
    sort_by: DashboardSortField,
    order: SortOrder,
) {
    items.sort_by(|a, b| {
        let primary = match sort_by {
            DashboardSortField::Name => order.apply(cmp_ascii_ci(&a.bucket_name, &b.bucket_name)),
            DashboardSortField::Total => order.apply(a.total.cmp(&b.total)),
            DashboardSortField::Up => order.apply(a.up.cmp(&b.up)),
            DashboardSortField::Down => order.apply(a.down.cmp(&b.down)),
            DashboardSortField::Trouble => order.apply(a.trouble.cmp(&b.trouble)),
            DashboardSortField::HealthPct => order.apply(a.health_pct.total_cmp(&b.health_pct)),
            DashboardSortField::ResponseTime => {
                compare_opt_f64_none_last(a.avg_response_time_ms, b.avg_response_time_ms, order)
            }
        };

        primary.then_with(|| cmp_ascii_ci(&a.bucket_name, &b.bucket_name))
    });
}

// ---------------------------------------------------------------------------
// Availability report sorting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AvailabilitySortField {
    Name,
    #[default]
    Availability,
    Downtime,
    Outages,
}

impl FromStr for AvailabilitySortField {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "name" | "monitor" | "monitor_name" => Ok(Self::Name),
            "availability" | "availability_pct" | "uptime" => Ok(Self::Availability),
            "downtime" | "downtime_secs" => Ok(Self::Downtime),
            "outages" | "outage_count" => Ok(Self::Outages),
            other => Err(AppError::InvalidArgument(format!(
                "Unknown availability sort column '{other}'. Expected: name, availability, downtime, outages"
            ))),
        }
    }
}

pub fn sort_availability_rows(
    items: &mut [AvailabilityReportRow],
    sort_by: AvailabilitySortField,
    order: SortOrder,
) {
    items.sort_by(|a, b| {
        let primary = match sort_by {
            AvailabilitySortField::Name => {
                order.apply(cmp_ascii_ci(&a.monitor_name, &b.monitor_name))
            }
            AvailabilitySortField::Availability => {
                order.apply(a.availability_pct.total_cmp(&b.availability_pct))
            }
            AvailabilitySortField::Downtime => order.apply(a.downtime_secs.cmp(&b.downtime_secs)),
            AvailabilitySortField::Outages => order.apply(a.outage_count.cmp(&b.outage_count)),
        };

        primary.then_with(|| cmp_ascii_ci(&a.monitor_name, &b.monitor_name))
    });
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn compare_opt_f64_none_last(a: Option<f64>, b: Option<f64>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => order.apply(x.total_cmp(&y)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_opt_u64_none_last(a: Option<u64>, b: Option<u64>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => order.apply(x.cmp(&y)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_opt_str_none_last(a: Option<&str>, b: Option<&str>, order: SortOrder) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => order.apply(x.cmp(y)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn severity_rank_label(sev: &str) -> u8 {
    MonitorStatus::from_str(sev)
        .map(|s| s.severity_rank())
        .unwrap_or(9)
}

/// Parses human durations like `"1d 2h 15m 10s"` or `"45m"` into total seconds.
pub fn parse_duration_str_secs(input: &str) -> u64 {
    let mut total = 0u64;
    for token in input.split_whitespace() {
        let trimmed = token.trim();
        if let Some(num) = trimmed.strip_suffix('d') {
            if let Ok(v) = num.parse::<u64>() {
                total = total.saturating_add(v.saturating_mul(86_400));
            }
        } else if let Some(num) = trimmed.strip_suffix('h') {
            if let Ok(v) = num.parse::<u64>() {
                total = total.saturating_add(v.saturating_mul(3_600));
            }
        } else if let Some(num) = trimmed.strip_suffix('m') {
            if let Ok(v) = num.parse::<u64>() {
                total = total.saturating_add(v.saturating_mul(60));
            }
        } else if let Some(num) = trimmed.strip_suffix('s')
            && let Ok(v) = num.parse::<u64>()
        {
            total = total.saturating_add(v);
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paginate_clamps_and_slices_correctly() {
        let items: Vec<usize> = (1..=30).collect();

        let p1 = paginate(items.clone(), 1, 25);
        assert_eq!(p1.items.len(), 25);
        assert_eq!(p1.items.first(), Some(&1));
        assert_eq!(p1.items.last(), Some(&25));
        assert_eq!(p1.total_items, 30);
        assert_eq!(p1.total_pages, 2);

        let p2 = paginate(items.clone(), 2, 25);
        assert_eq!(p2.items, vec![26, 27, 28, 29, 30]);
        assert_eq!(p2.page, 2);

        let clamped = paginate(items, 0, 0);
        assert_eq!(clamped.page, 1);
        assert_eq!(clamped.limit, 1);
        assert_eq!(clamped.items, vec![1]);
    }

    #[test]
    fn duration_parser_handles_compound_strings() {
        assert_eq!(
            parse_duration_str_secs("1d 2h 3m 4s"),
            86400 + 7200 + 180 + 4
        );
        assert_eq!(parse_duration_str_secs("45m"), 2700);
        assert_eq!(parse_duration_str_secs("12s"), 12);
    }

    #[test]
    fn filter_monitors_tokenized_search_ranks_best_matches_first() {
        let mk = |id: &str, name: &str, mtype: &str, status: MonitorStatus, target: &str| {
            MonitorRecord {
                monitor_id: id.to_string(),
                name: name.to_string(),
                monitor_type: mtype.to_string(),
                status,
                status_code: status.code(),
                response_time_ms: Some(42.0),
                last_polled: None,
                duration: None,
                group_ids: vec![],
                group_names: vec![],
                outage_reason: None,
                target: Some(target.to_string()),
            }
        };
        let items = vec![
            mk(
                "1",
                "HomePage - alienbuster",
                "HOMEPAGE",
                MonitorStatus::Up,
                "https://alienbuster.example",
            ),
            mk(
                "2",
                "HomePage - quotes.joanathan.in",
                "HOMEPAGE",
                MonitorStatus::Up,
                "https://quotes.joanathan.in",
            ),
            mk(
                "3",
                "SSL - quotes.joanathan.in",
                "SSL_CERT",
                MonitorStatus::Trouble,
                "quotes.joanathan.in",
            ),
        ];
        let matched = filter_monitors(
            items,
            &MonitorFilter {
                search: Some("SSL or quotes".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(matched.len(), 2);
        assert_eq!(matched[0].monitor_id, "3");
        assert_eq!(matched[1].monitor_id, "2");
    }

    #[test]
    fn cmp_ascii_ci_matches_lowercased_string_ordering() {
        let samples = [
            "",
            "a",
            "A",
            "ab",
            "aB",
            "Ab",
            "b",
            "B",
            "Z",
            "_",
            "[",
            "`",
            "{",
            "0",
            "9",
            "Payments Gateway API",
            "payments gateway api",
            "Payments-Gateway",
            "Ä",
            "ä",
            "Éclair",
            "éclair",
            "e",
            "E\u{301}",
            "Grp_Core",
            "grp_core_api",
            "日本",
            "nihon",
        ];
        for a in samples {
            for b in samples {
                let (lower_a, lower_b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
                assert_eq!(cmp_ascii_ci(a, b), lower_a.cmp(&lower_b), "{a:?} vs {b:?}");
                assert_eq!(
                    a.eq_ignore_ascii_case(&lower_b),
                    lower_a == lower_b,
                    "{a:?} vs {b:?}"
                );
            }
        }
    }

    /// Tiny deterministic generator so the equivalence check needs no extra crates.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        fn text(&mut self, max_len: u64) -> String {
            const PIECES: &[&str] = &[
                "a",
                "B",
                "c",
                "D",
                "s",
                "S",
                "e",
                "monitor",
                "Monitors",
                "STATUS",
                "api",
                "Api",
                "x9",
                "42",
                " ",
                "-",
                ".",
                "_",
                "/",
                ",",
                "\u{e9}",
                "\u{dc}",
                "\u{df}",
                "\u{130}",
                "\u{212a}",
                "caf\u{e9}",
                "payments",
                "PAYMENT",
                "ok",
                "OK",
            ];
            let len = self.next() % (max_len + 1);
            (0..len)
                .map(|_| PIECES[(self.next() % PIECES.len() as u64) as usize])
                .collect()
        }
    }

    #[test]
    fn case_insensitive_scorer_matches_lowercased_scorer() {
        let mut rng = Lcg(0x5eed);
        for _ in 0..20_000 {
            let hay: Vec<String> = (0..6).map(|_| rng.text(8)).collect();
            let query = rng.text(4);
            let Some((raw_q, tokens)) = tokenize_search_query(&query) else {
                continue;
            };
            let lowered: Vec<String> = hay.iter().map(|h| h.to_ascii_lowercase()).collect();
            let lowered_refs: Vec<&str> = lowered.iter().map(String::as_str).collect();
            let hay_refs: Vec<&str> = hay.iter().map(String::as_str).collect();
            for primary in [0usize, 3, 4, 6] {
                assert_eq!(
                    score_tokenized_match(&lowered_refs, primary, &raw_q, &tokens),
                    score_tokenized_match_ci(&hay_refs, primary, &raw_q, &tokens),
                    "hay={hay:?} query={query:?} primary={primary}"
                );
            }
            let needle = rng.text(2).to_ascii_lowercase();
            for h in &hay {
                assert_eq!(
                    h.to_ascii_lowercase().contains(&needle),
                    contains_ascii_ci(h, &needle),
                    "hay={h:?} needle={needle:?}"
                );
            }
        }
    }

    #[test]
    fn top_k_monitors_matches_stable_sort_prefix() {
        let mut rng = Lcg(0x70_9b);
        let names = ["alpha", "Alpha", "beta", "", "gamma", "BETA"];
        let statuses = [
            MonitorStatus::Up,
            MonitorStatus::Down,
            MonitorStatus::Trouble,
            MonitorStatus::Critical,
        ];
        for _ in 0..400 {
            let n = (rng.next() % 40) as usize;
            let items: Vec<MonitorRecord> = (0..n)
                .map(|i| {
                    let pick = |r: &mut Lcg, len: usize| (r.next() % len as u64) as usize;
                    let rt = match rng.next() % 4 {
                        0 => None,
                        v => Some((v * 100) as f64),
                    };
                    let polled =
                        (!rng.next().is_multiple_of(3)).then(|| format!("t{}", rng.next() % 3));
                    let group = names[pick(&mut rng, names.len())].to_string();
                    MonitorRecord {
                        monitor_id: format!("m{i}"),
                        name: names[pick(&mut rng, names.len())].to_string(),
                        monitor_type: names[pick(&mut rng, names.len())].to_uppercase(),
                        status: statuses[pick(&mut rng, statuses.len())],
                        status_code: 1,
                        response_time_ms: rt,
                        last_polled: polled,
                        duration: None,
                        group_ids: vec![group.clone()],
                        group_names: if rng.next().is_multiple_of(2) {
                            vec![group]
                        } else {
                            Vec::new()
                        },
                        outage_reason: None,
                        target: None,
                    }
                })
                .collect();
            for field in [
                MonitorSortField::Name,
                MonitorSortField::Status,
                MonitorSortField::Type,
                MonitorSortField::ResponseTime,
                MonitorSortField::LastPolled,
                MonitorSortField::Group,
            ] {
                for order in [SortOrder::Asc, SortOrder::Desc] {
                    let mut full: Vec<&MonitorRecord> = items.iter().collect();
                    sort_monitors(&mut full, field, order);
                    for k in [0, 1, 2, 5, n / 2, n.saturating_sub(1), n, n + 3] {
                        let top = top_k_monitors(items.iter().collect(), k, field, order);
                        let want: Vec<&str> =
                            full.iter().take(k).map(|m| m.monitor_id.as_str()).collect();
                        let got: Vec<&str> =
                            top.iter().take(k).map(|m| m.monitor_id.as_str()).collect();
                        assert_eq!(got, want, "field={field:?} order={order:?} k={k} n={n}");
                    }
                }
            }
        }
    }
}
