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

pub fn filter_monitors(items: Vec<MonitorRecord>, filter: &MonitorFilter) -> Vec<MonitorRecord> {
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
    let search_filter = filter
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    items
        .into_iter()
        .filter(|m| {
            if filter.only_issues && !m.status.is_issue() {
                return false;
            }
            if !filter.statuses.is_empty() && !filter.statuses.contains(&m.status) {
                return false;
            }
            if let Some(ref ty) = type_filter
                && m.monitor_type.to_ascii_lowercase() != *ty
            {
                return false;
            }
            if let Some(ref grp) = group_filter {
                let id_match = m.group_ids.iter().any(|g| g.to_ascii_lowercase() == *grp);
                let name_match = m
                    .group_names
                    .iter()
                    .any(|g| g.to_ascii_lowercase().contains(grp));
                if !id_match && !name_match {
                    return false;
                }
            }
            if let Some(ref q) = search_filter {
                let name_match = m.name.to_ascii_lowercase().contains(q);
                let id_match = m.monitor_id.to_ascii_lowercase().contains(q);
                let target_match = m
                    .target
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(q));
                let reason_match = m
                    .outage_reason
                    .as_deref()
                    .is_some_and(|r| r.to_ascii_lowercase().contains(q));
                if !name_match && !id_match && !target_match && !reason_match {
                    return false;
                }
            }
            true
        })
        .collect()
}

pub fn sort_monitors(items: &mut [MonitorRecord], sort_by: MonitorSortField, order: SortOrder) {
    items.sort_by(|a, b| {
        let primary = match sort_by {
            MonitorSortField::Name => order.apply(
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase()),
            ),
            MonitorSortField::Status => {
                order.apply(a.status.severity_rank().cmp(&b.status.severity_rank()))
            }
            MonitorSortField::Type => order.apply(
                a.monitor_type
                    .to_ascii_lowercase()
                    .cmp(&b.monitor_type.to_ascii_lowercase()),
            ),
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
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let bg = b
                    .group_names
                    .first()
                    .or_else(|| b.group_ids.first())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                order.apply(ag.cmp(&bg))
            }
        };

        primary.then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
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
                let id_match = ev.monitor_id.to_ascii_lowercase() == *mf;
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
            EventSortField::Monitor => order.apply(
                a.monitor_name
                    .to_ascii_lowercase()
                    .cmp(&b.monitor_name.to_ascii_lowercase()),
            ),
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
            DashboardSortField::Name => order.apply(
                a.bucket_name
                    .to_ascii_lowercase()
                    .cmp(&b.bucket_name.to_ascii_lowercase()),
            ),
            DashboardSortField::Total => order.apply(a.total.cmp(&b.total)),
            DashboardSortField::Up => order.apply(a.up.cmp(&b.up)),
            DashboardSortField::Down => order.apply(a.down.cmp(&b.down)),
            DashboardSortField::Trouble => order.apply(a.trouble.cmp(&b.trouble)),
            DashboardSortField::HealthPct => order.apply(a.health_pct.total_cmp(&b.health_pct)),
            DashboardSortField::ResponseTime => {
                compare_opt_f64_none_last(a.avg_response_time_ms, b.avg_response_time_ms, order)
            }
        };

        primary.then_with(|| {
            a.bucket_name
                .to_ascii_lowercase()
                .cmp(&b.bucket_name.to_ascii_lowercase())
        })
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
            AvailabilitySortField::Name => order.apply(
                a.monitor_name
                    .to_ascii_lowercase()
                    .cmp(&b.monitor_name.to_ascii_lowercase()),
            ),
            AvailabilitySortField::Availability => {
                order.apply(a.availability_pct.total_cmp(&b.availability_pct))
            }
            AvailabilitySortField::Downtime => order.apply(a.downtime_secs.cmp(&b.downtime_secs)),
            AvailabilitySortField::Outages => order.apply(a.outage_count.cmp(&b.outage_count)),
        };

        primary.then_with(|| {
            a.monitor_name
                .to_ascii_lowercase()
                .cmp(&b.monitor_name.to_ascii_lowercase())
        })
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
}
