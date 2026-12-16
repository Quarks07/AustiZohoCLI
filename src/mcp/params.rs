use std::collections::BTreeMap;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// Deserializes `Option<Vec<String>>` accepting `null`, a JSON array of strings,
/// or a comma-separated string (e.g. `"down,trouble"`).
pub fn deserialize_opt_string_vec<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptStringVecVisitor;

    impl<'de> Visitor<'de> for OptStringVecVisitor {
        type Value = Option<Vec<String>>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("string array, comma-separated string, or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            deserializer.deserialize_any(self)
        }

        fn visit_str<E>(self, s: &str) -> Result<Self::Value, E> {
            let items: Vec<String> = s
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(ToOwned::to_owned)
                .collect();
            if items.is_empty() {
                Ok(None)
            } else {
                Ok(Some(items))
            }
        }

        fn visit_string<E: de::Error>(self, s: String) -> Result<Self::Value, E> {
            self.visit_str(&s)
        }

        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(elem) = seq.next_element::<OptStringElem>()? {
                if let Some(trimmed) = elem.0 {
                    items.push(trimmed);
                }
            }
            if items.is_empty() {
                Ok(None)
            } else {
                Ok(Some(items))
            }
        }
    }

    struct OptStringElem(Option<String>);

    impl<'de> Deserialize<'de> for OptStringElem {
        fn deserialize<D2>(deserializer: D2) -> Result<Self, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            struct ElemVisitor;

            impl<'de> Visitor<'de> for ElemVisitor {
                type Value = OptStringElem;

                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("string element or null in array")
                }

                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(OptStringElem(None))
                }

                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(OptStringElem(None))
                }

                fn visit_str<E>(self, s: &str) -> Result<Self::Value, E> {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        Ok(OptStringElem(None))
                    } else {
                        Ok(OptStringElem(Some(trimmed.to_owned())))
                    }
                }

                fn visit_string<E>(self, s: String) -> Result<Self::Value, E> {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        Ok(OptStringElem(None))
                    } else if trimmed.len() == s.len() {
                        Ok(OptStringElem(Some(s)))
                    } else {
                        Ok(OptStringElem(Some(trimmed.to_owned())))
                    }
                }
            }

            deserializer.deserialize_any(ElemVisitor)
        }
    }

    deserializer.deserialize_any(OptStringVecVisitor)
}

/// Deserializes `Vec<String>` accepting `null`, a JSON array of strings, or a comma-separated string.
pub fn deserialize_string_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(deserialize_opt_string_vec(deserializer)?.unwrap_or_default())
}

/// Deserializes an optional JSON object/value accepting `null`, omitted, a JSON object,
/// or a JSON-encoded object string.
pub fn deserialize_opt_json_value<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
                return Ok(None);
            }
            let parsed: Value = serde_json::from_str(trimmed).map_err(|e| {
                serde::de::Error::custom(format!("expected JSON object for config: {e}"))
            })?;
            match parsed {
                Value::Null => Ok(None),
                other => Ok(Some(other)),
            }
        }
        Some(other) => Ok(Some(other)),
    }
}

fn opt_json_object_schema(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["object", "null"],
        "additionalProperties": true
    })
}

fn opt_catalog_domain_schema(_gen: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": ["string", "null"],
        "enum": [
            "aiops",
            "apm",
            "applogs",
            "billing",
            "bu",
            "cloud",
            "core",
            "crud",
            "ipam",
            "msp",
            "ncm",
            "netflow",
            "network",
            "org",
            "pollers",
            "reports",
            "rum",
            "security",
            "servers",
            "tickets"
        ]
    })
}

/// Deserializes `Option<String>` accepting `null` or empty/whitespace strings as `None`.
pub fn deserialize_opt_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptStringVisitor;

    impl<'de> Visitor<'de> for OptStringVisitor {
        type Value = Option<String>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("string or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            deserializer.deserialize_any(self)
        }

        fn visit_str<E>(self, s: &str) -> Result<Self::Value, E> {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_owned()))
            }
        }

        fn visit_string<E>(self, s: String) -> Result<Self::Value, E> {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.len() == s.len() {
                Ok(Some(s))
            } else {
                Ok(Some(trimmed.to_owned()))
            }
        }

        fn visit_i64<E>(self, n: i64) -> Result<Self::Value, E> {
            Ok(Some(n.to_string()))
        }

        fn visit_u64<E>(self, n: u64) -> Result<Self::Value, E> {
            Ok(Some(n.to_string()))
        }

        fn visit_f64<E>(self, n: f64) -> Result<Self::Value, E> {
            Ok(Some(n.to_string()))
        }

        fn visit_bool<E>(self, b: bool) -> Result<Self::Value, E> {
            Ok(Some(b.to_string()))
        }
    }

    deserializer.deserialize_any(OptStringVisitor)
}

/// Deserializes `Option<usize>` accepting `null`, empty string, integer, or numeric string.
pub fn deserialize_opt_usize<'de, D>(deserializer: D) -> Result<Option<usize>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptUsizeVisitor;

    impl<'de> Visitor<'de> for OptUsizeVisitor {
        type Value = Option<usize>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("integer or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            deserializer.deserialize_any(self)
        }

        fn visit_u64<E: de::Error>(self, u: u64) -> Result<Self::Value, E> {
            usize::try_from(u)
                .map(Some)
                .map_err(|_| E::custom("integer out of range for usize"))
        }

        fn visit_i64<E: de::Error>(self, n: i64) -> Result<Self::Value, E> {
            let u = u64::try_from(n)
                .map_err(|_| E::custom(format!("expected non-negative integer, got {n}")))?;
            self.visit_u64(u)
        }

        fn visit_str<E: de::Error>(self, s: &str) -> Result<Self::Value, E> {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                trimmed
                    .parse::<usize>()
                    .map(Some)
                    .map_err(|_| E::custom(format!("invalid integer '{trimmed}'")))
            }
        }

        fn visit_string<E: de::Error>(self, s: String) -> Result<Self::Value, E> {
            self.visit_str(&s)
        }
    }

    deserializer.deserialize_any(OptUsizeVisitor)
}

/// Deserializes `Option<u32>` accepting `null`, empty string, integer, or numeric string.
pub fn deserialize_opt_u32<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptU32Visitor;

    impl<'de> Visitor<'de> for OptU32Visitor {
        type Value = Option<u32>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("integer or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            deserializer.deserialize_any(self)
        }

        fn visit_u64<E: de::Error>(self, u: u64) -> Result<Self::Value, E> {
            u32::try_from(u)
                .map(Some)
                .map_err(|_| E::custom("integer out of range for u32"))
        }

        fn visit_i64<E: de::Error>(self, n: i64) -> Result<Self::Value, E> {
            let u = u64::try_from(n)
                .map_err(|_| E::custom(format!("expected non-negative integer, got {n}")))?;
            self.visit_u64(u)
        }

        fn visit_str<E: de::Error>(self, s: &str) -> Result<Self::Value, E> {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                trimmed
                    .parse::<u32>()
                    .map(Some)
                    .map_err(|_| E::custom(format!("invalid integer '{trimmed}'")))
            }
        }

        fn visit_string<E: de::Error>(self, s: String) -> Result<Self::Value, E> {
            self.visit_str(&s)
        }
    }

    deserializer.deserialize_any(OptU32Visitor)
}

/// Deserializes `Option<bool>` accepting `null`, empty string, boolean, or `"true"`/`"false"`.
pub fn deserialize_opt_bool<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptBoolVisitor;

    impl<'de> Visitor<'de> for OptBoolVisitor {
        type Value = Option<bool>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("boolean or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            deserializer.deserialize_any(self)
        }

        fn visit_bool<E>(self, b: bool) -> Result<Self::Value, E> {
            Ok(Some(b))
        }

        fn visit_str<E: de::Error>(self, s: &str) -> Result<Self::Value, E> {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.eq_ignore_ascii_case("true")
                || trimmed == "1"
                || trimmed.eq_ignore_ascii_case("yes")
            {
                Ok(Some(true))
            } else if trimmed.eq_ignore_ascii_case("false")
                || trimmed == "0"
                || trimmed.eq_ignore_ascii_case("no")
            {
                Ok(Some(false))
            } else {
                Err(E::custom(format!(
                    "invalid boolean '{}'",
                    trimmed.to_ascii_lowercase()
                )))
            }
        }

        fn visit_string<E: de::Error>(self, s: String) -> Result<Self::Value, E> {
            self.visit_str(&s)
        }
    }

    deserializer.deserialize_any(OptBoolVisitor)
}

/// Deserializes `Option<f64>` accepting `null`, empty string, number, or numeric string.
pub fn deserialize_opt_f64<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptF64Visitor;

    impl<'de> Visitor<'de> for OptF64Visitor {
        type Value = Option<f64>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("number or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            deserializer.deserialize_any(self)
        }

        fn visit_f64<E>(self, n: f64) -> Result<Self::Value, E> {
            Ok(Some(n))
        }

        fn visit_i64<E>(self, n: i64) -> Result<Self::Value, E> {
            Ok(Some(n as f64))
        }

        fn visit_u64<E>(self, n: u64) -> Result<Self::Value, E> {
            Ok(Some(n as f64))
        }

        fn visit_str<E: de::Error>(self, s: &str) -> Result<Self::Value, E> {
            let trimmed = s.trim().trim_end_matches('%').trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                trimmed
                    .parse::<f64>()
                    .map(Some)
                    .map_err(|_| E::custom(format!("invalid float '{trimmed}'")))
            }
        }

        fn visit_string<E: de::Error>(self, s: String) -> Result<Self::Value, E> {
            self.visit_str(&s)
        }
    }

    deserializer.deserialize_any(OptF64Visitor)
}

/// Parameters for `list_monitors`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct ListMonitorsParams {
    /// Filter by status values: up, down, trouble, critical, maintenance, suspended.
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    pub statuses: Option<Vec<String>>,

    /// Filter by monitor type, e.g. URL, RESTAPI, SERVER, SSL_CERT, DNS, PORT.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_type: Option<String>,

    /// Filter by monitor group ID or display name.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group: Option<String>,

    /// Tokenized case-insensitive search across monitor name, type, status, target, ID, or reason.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub search: Option<String>,

    /// If true, return only Down, Critical, Trouble, or ConfigurationError monitors.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub only_issues: Option<bool>,

    /// Sort column: name, status, type, response_time, last_polled, group.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub sort_by: Option<String>,

    /// Sort descending when true.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub desc: Option<bool>,

    /// 1-indexed page number (optional legacy alias; `offset` takes precedence).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub page: Option<usize>,

    /// 0-indexed item offset for pagination (default 0).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub offset: Option<usize>,

    /// Items to return (default 20, max 100).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `list_monitor_groups`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct ListMonitorGroupsParams {
    /// Bypass the 45-second in-memory status/group cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `get_monitor`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetMonitorParams {
    /// Exact monitor ID (e.g. mon-101) or case-insensitive display name.
    pub id_or_name: String,
}

/// Parameters for `get_dashboard_overview`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct DashboardOverviewParams {
    /// Breakdown mode: 'overview' (default), 'group', or 'type'.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group_by: Option<String>,

    /// Filter to unhealthy monitors only (applies to overview mode).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub only_issues: Option<bool>,

    /// Scope overview to a specific group ID or name.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group: Option<String>,

    /// Sort field for group/type rollups: name, total, up, down, trouble, health_pct, response_time.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub sort_by: Option<String>,

    /// Sort descending when true.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub desc: Option<bool>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `list_events`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct ListEventsParams {
    /// Filter by severity: down, critical, trouble, up, maintenance.
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    pub severities: Option<Vec<String>>,

    /// Filter by monitor ID or display name substring.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor: Option<String>,

    /// Time window filter: 1h, 6h, 12h, 24h, today, yesterday, 7d, 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,

    /// If true, return only currently active Down/Critical/Trouble alarms.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub only_active_alarms: Option<bool>,

    /// Sort column: time, severity, monitor, duration.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub sort_by: Option<String>,

    /// Sort descending when true (default true for newest first).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub desc: Option<bool>,

    /// 1-indexed page number, default 1.
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub page: Option<usize>,

    /// Events per page, default 25.
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `get_availability_report`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct AvailabilityReportParams {
    /// Monitor ID or name (mutually exclusive with group_id).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Monitor group ID or name (mutually exclusive with monitor_id).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group_id: Option<String>,

    /// Reporting period: 1h, 6h, 12h, 24h, today, yesterday, 7d (default), 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,

    /// Sort column: name, availability, downtime, outages.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub sort_by: Option<String>,

    /// Sort descending when true.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub desc: Option<bool>,

    /// SLA availability target percentage (default 99.9) used to compute `sla_breached` and `sla_margin_pct`.
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub sla_target: Option<f64>,
}

/// Parameters for `get_performance_report`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct PerformanceReportParams {
    /// Monitor ID or name (mutually exclusive with group_id).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Monitor group ID or name (mutually exclusive with monitor_id).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group_id: Option<String>,

    /// Metric attribute name, default 'response_time'.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub attribute: Option<String>,

    /// Reporting period: 1h, 6h, 12h, 24h (default), today, yesterday, 7d, 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

/// Parameters for `get_summary_report`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SummaryReportParams {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Reporting period: 1h, 6h, 12h, 24h (default), today, yesterday, 7d, 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

/// Parameters for `get_outages_report`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct OutagesReportParams {
    /// Optional monitor ID or name; when omitted, aggregates across affected monitors.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Reporting period: 1h, 6h, 12h, 24h, today, yesterday, 7d (default), 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,

    /// Sort outages descending by start_time when true (default true).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub desc: Option<bool>,

    /// 1-indexed page number, default 1.
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub page: Option<usize>,

    /// Outages per page, default 25.
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,
}

/// Parameters for `get_poll_logs`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PollLogsParams {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Date in YYYY-MM-DD format (defaults to today's local date).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub date: Option<String>,

    /// Maximum number of recent poll log entries to return, default 25.
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,
}

/// Parameters for `get_triage_snapshot`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct TriageSnapshotParams {
    /// Maximum number of failing and slowest monitors to include in each slice (default 10).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,

    /// Maximum number of latest events/alarms to include (default 5).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub events_limit: Option<usize>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `get_monitor_timeline`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MonitorTimelineParams {
    /// Exact monitor ID or case-insensitive display name.
    pub monitor_id: String,

    /// Time window for events and outages: 1h, 6h, 12h, 24h (default), today, yesterday, 7d, 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,

    /// Maximum recent poll log entries to include (default 10).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub logs_limit: Option<usize>,

    /// Poll logs date in YYYY-MM-DD format (defaults to today's local date).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub date: Option<String>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `analyze_outage_patterns`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AnalyzeOutagePatternsParams {
    /// Target monitor ID or display name.
    pub monitor_id: String,

    /// Optional list (or comma-separated string) of dependent monitor IDs/names for cascading failure correlation.
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    pub dependent_monitor_ids: Option<Vec<String>>,

    /// Lookback window in days (clamped to 30..=90, default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days: Option<u32>,

    /// Automatically discover dependent monitors via dependency maps when dependent_monitor_ids is empty (default true).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub include_dependents: Option<bool>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `audit_alerting_config`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct AuditAlertingConfigParams {
    /// Optional monitor ID or name (omit for full-account alerting audit).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Lookback window in days for missed-alert log cross-referencing (default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days: Option<u32>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `audit_maintenance`.
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct AuditMaintenanceParams {
    /// Optional monitor ID or name (omit for full-account maintenance audit).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Lookback window in days for outage overlap and recurrence checks (default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days: Option<u32>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `get_dependency_impact`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetDependencyImpactParams {
    /// Target root monitor ID or display name.
    pub monitor_id: String,

    /// Dependency source: 'auto' (default), 'cloud', 'k8s', 'server', 'apm', or 'network'.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub source: Option<String>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `analyze_activity_changes`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AnalyzeActivityChangesParams {
    /// Target monitor ID or display name.
    pub monitor_id: String,

    /// Lookback window in hours (1..=720, default 24).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub hours: Option<u32>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `audit_it_automations`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AuditItAutomationsParams {
    /// Target monitor ID or display name.
    pub monitor_id: String,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `preview_it_automation` (strictly read-only dry-run plan).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PreviewItAutomationParams {
    /// Remediation mode: 'reuse' (map existing automation_id) or 'create' (create via POST /it_automation and map).
    pub mode: String,

    /// Destination monitor IDs or display names (array or comma-separated string).
    #[serde(default, deserialize_with = "deserialize_string_vec")]
    pub destination_monitor_ids: Vec<String>,

    /// Existing IT Automation action_id (required when mode='reuse').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub automation_id: Option<String>,

    /// New IT Automation display name (required when mode='create').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub name: Option<String>,

    /// New IT Automation action type (required when mode='create', e.g. 'Invoke REST API / Webhook' or '2').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub action_type: Option<String>,

    /// Optional JSON configuration fields for mode='create' (e.g. action_url, script_path, service_name).
    #[serde(default, deserialize_with = "deserialize_opt_json_value")]
    #[schemars(schema_with = "opt_json_object_schema")]
    pub config: Option<serde_json::Value>,
}

/// Parameters for `apply_it_automation`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ApplyItAutomationParams {
    /// Remediation mode: 'reuse' (map existing automation_id) or 'create' (create via POST /it_automation and map).
    pub mode: String,

    /// Destination monitor IDs or display names (array or comma-separated string).
    #[serde(default, deserialize_with = "deserialize_string_vec")]
    pub destination_monitor_ids: Vec<String>,

    /// Existing IT Automation action_id (required when mode='reuse').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub automation_id: Option<String>,

    /// New IT Automation display name (required when mode='create').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub name: Option<String>,

    /// New IT Automation action type (required when mode='create', e.g. 'Invoke REST API / Webhook' or '2').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub action_type: Option<String>,

    /// Optional JSON configuration fields for mode='create' (e.g. action_url, script_path, service_name).
    #[serde(default, deserialize_with = "deserialize_opt_json_value")]
    #[schemars(schema_with = "opt_json_object_schema")]
    pub config: Option<serde_json::Value>,

    /// Safety dry-run flag (default true). Must be explicitly false alongside confirm=true to execute writes.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub dry_run: Option<bool>,

    /// Explicit confirmation flag (default false). Must be explicitly true alongside dry_run=false to execute writes.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub confirm: Option<bool>,
}

/// Parameters for `run_full_rca`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RunFullRcaParams {
    /// Target monitor ID or display name.
    pub monitor_id: String,

    /// Lookback window in days for outage patterns, alerting audit, and maintenance audit (clamped 30..=90, default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days: Option<u32>,

    /// Lookback window in hours for Audit Logs, Infra Events, and conditional Azure Activity Logs (1..=720, default 24).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub activity_hours: Option<u32>,

    /// Bypass the 45-second in-memory status cache when true (default false).
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub refresh: Option<bool>,
}

/// Parameters for `inspect_problems`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct InspectProblemsParams {
    /// Time period (default 30d).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,

    /// Optional problem ID to fetch details and causal paths.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub problem_id: Option<String>,

    /// Optional monitor ID or name for native Site24x7 outage RCA.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Optional outage start timestamp for native monitor RCA.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub downtime: Option<String>,
}

/// Parameters for `get_anomaly_insights`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetAnomalyInsightsParams {
    /// Time period (default 7d).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

/// Parameters for `get_security_posture`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetSecurityPostureParams {
    /// SSL/FQDN expiry warning threshold in days (default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days_to_expiry: Option<u32>,
}

/// Parameters for `get_performance_rankings`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetPerformanceRankingsParams {
    /// Monitor ID or name (returns trend + busy-hours when set; Top-N + Bottom-N when omitted).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Monitor type for Top-N / Bottom-N mode (default URL).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_type: Option<String>,

    /// Time period (default 24h for rankings, 7d for busy-hours).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,

    /// Max rows in Top-N / Bottom-N mode (default 10).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,

    /// Busy-hours segment type (1=Hour of Day default, 2=Day of Week, 3=Day of Month; 0 invalid).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub segment_type: Option<u32>,
}

/// Parameters for `get_sla_executive_report`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetSlaExecutiveReportParams {
    /// Optional monitor group ID or name (auto-selects first group if omitted).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group_id: Option<String>,

    /// Time period (default 7d).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

/// Parameters for `get_org_context`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetOrgContextParams {
    /// Date YYYY-MM-DD for IT automation execution logs (default today).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub date: Option<String>,

    /// Optional monitor ID or name to include monitor notes and filter logs.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,
}

/// Deserializes `Option<BTreeMap<String, String>>` accepting `null`, empty string, JSON string, or map.
pub fn deserialize_opt_string_map<'de, D>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, String>>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<Value>::deserialize(deserializer)?;
    let parsed = match val {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            serde_json::from_str::<Value>(trimmed).map_err(|e| {
                serde::de::Error::custom(format!("invalid JSON object string for params map: {e}"))
            })?
        }
        Some(other) => other,
    };
    match parsed {
        Value::Null => Ok(None),
        Value::Object(obj) => {
            let mut out = BTreeMap::new();
            for (k, v) in obj {
                let s = match v {
                    Value::String(s) => s,
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    Value::Null => continue,
                    other => other.to_string(),
                };
                out.insert(k, s);
            }
            Ok(Some(out))
        }
        other => Err(serde::de::Error::custom(format!(
            "expected JSON object or null, got {other}"
        ))),
    }
}

/// Parameters for `discover_site24x7_apis` (884-operation OpenAPI catalog).
#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct DiscoverSite24x7ApisParams {
    /// Optional domain slug filter; omit if unsure and search via `query`.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    #[schemars(schema_with = "opt_catalog_domain_schema")]
    pub domain: Option<String>,

    /// Case-insensitive tokenized keyword(s) matched across id, path, summary, and domain.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub query: Option<String>,

    /// HTTP method filter: GET, POST, PUT, or DELETE.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub method: Option<String>,

    /// Exact operation ID to inspect full parameters, path template, and required scopes.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub operation_id: Option<String>,

    /// Max matching operations to return (default 25, max 100).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,
}

/// Parameters for `execute_site24x7_api` (universal catalog runner with write guardrails).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ExecuteSite24x7ApiParams {
    /// Catalog operation ID from discover_site24x7_apis.
    pub operation_id: String,

    /// Path template parameters (e.g. {"monitor_id": "7701..."}).
    #[serde(default, deserialize_with = "deserialize_opt_string_map")]
    #[schemars(schema_with = "opt_json_object_schema")]
    pub path_params: Option<BTreeMap<String, String>>,

    /// Query parameters map (e.g. {"period": "1"}).
    #[serde(default, deserialize_with = "deserialize_opt_string_map")]
    #[schemars(schema_with = "opt_json_object_schema")]
    pub query_params: Option<BTreeMap<String, String>>,

    /// Optional JSON request body for POST/PUT operations.
    #[serde(default, deserialize_with = "deserialize_opt_json_value")]
    #[schemars(schema_with = "opt_json_object_schema")]
    pub body: Option<serde_json::Value>,

    /// Optional Zoho Account/Customer ID (zaaid header) for MSP or BU scoping.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub zaaid: Option<String>,

    /// Safety dry-run flag (default true for writes). Must be false with confirm=true to execute POST/PUT/DELETE.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub dry_run: Option<bool>,

    /// Explicit confirmation required alongside dry_run=false to execute POST/PUT/DELETE writes.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub confirm: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_accept_nulls_and_comma_separated_strings() {
        let json = r#"{
            "statuses": "down, trouble",
            "monitor_type": null,
            "group": "  ",
            "only_issues": "true",
            "page": "2",
            "limit": null
        }"#;
        let parsed: ListMonitorsParams = serde_json::from_str(json).expect("deserialize");
        assert_eq!(
            parsed.statuses,
            Some(vec!["down".to_string(), "trouble".to_string()])
        );
        assert_eq!(parsed.monitor_type, None);
        assert_eq!(parsed.group, None);
        assert_eq!(parsed.only_issues, Some(true));
        assert_eq!(parsed.page, Some(2));
        assert_eq!(parsed.limit, None);

        let arr_json = r#"{"statuses": ["up", "down"], "severities": null}"#;
        let mon: ListMonitorsParams = serde_json::from_str(arr_json).expect("deserialize arr");
        assert_eq!(
            mon.statuses,
            Some(vec!["up".to_string(), "down".to_string()])
        );

        let ev: ListEventsParams =
            serde_json::from_str(r#"{"severities": "down,critical", "limit": null}"#)
                .expect("deserialize events");
        assert_eq!(
            ev.severities,
            Some(vec!["down".to_string(), "critical".to_string()])
        );
        assert_eq!(ev.limit, None);

        // Reuse mode omitting `config` or passing `config: null`
        let reuse_omitted: ApplyItAutomationParams = serde_json::from_str(
            r#"{"mode":"reuse","destination_monitor_ids":["mon-103"],"automation_id":"act-201"}"#,
        )
        .expect("reuse without config");
        assert_eq!(reuse_omitted.config, None);

        let reuse_null: ApplyItAutomationParams = serde_json::from_str(
            r#"{"mode":"reuse","destination_monitor_ids":"mon-103","automation_id":"act-201","config":null}"#,
        )
        .expect("reuse with null config");
        assert_eq!(reuse_null.config, None);

        let create_str_cfg: ApplyItAutomationParams = serde_json::from_str(
            r#"{"mode":"create","destination_monitor_ids":["mon-103"],"name":"Hook","action_type":"2","config":"{\"action_url\":\"https://ops.example/hook\"}"}"#,
        )
        .expect("create with stringified config");
        assert!(create_str_cfg.config.is_some());

        // Verify JSON schema keeps `config` optional with explicit ["object", "null"] type
        let schema = schemars::schema_for!(ApplyItAutomationParams);
        let schema_val = serde_json::to_value(schema).expect("schema json");
        let required = schema_val["required"].as_array().expect("required array");
        assert!(!required.iter().any(|v| v == "config"));
        assert_eq!(
            schema_val["properties"]["config"]["type"],
            serde_json::json!(["object", "null"])
        );
    }
}
