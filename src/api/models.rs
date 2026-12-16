use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::error::AppError;

/// Site24x7 monitor status mapped from integer API v2.0 status codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MonitorStatus {
    Down,
    Critical,
    Trouble,
    ConfigurationError,
    Maintenance,
    Discovery,
    Suspended,
    Up,
    Unknown(i32),
}

impl MonitorStatus {
    /// Converts a Site24x7 integer status code into `MonitorStatus`.
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Down,
            1 => Self::Up,
            2 => Self::Trouble,
            3 => Self::Critical,
            5 => Self::Suspended,
            7 => Self::Maintenance,
            9 => Self::Discovery,
            10 => Self::ConfigurationError,
            other => Self::Unknown(other),
        }
    }

    /// Returns the underlying Site24x7 integer status code.
    pub fn code(&self) -> i32 {
        match self {
            Self::Down => 0,
            Self::Up => 1,
            Self::Trouble => 2,
            Self::Critical => 3,
            Self::Suspended => 5,
            Self::Maintenance => 7,
            Self::Discovery => 9,
            Self::ConfigurationError => 10,
            Self::Unknown(code) => *code,
        }
    }

    /// Urgency rank for sorting (1 = highest urgency `Down`, 8 = healthy `Up`).
    pub fn severity_rank(&self) -> u8 {
        match self {
            Self::Down => 1,
            Self::Critical => 2,
            Self::Trouble => 3,
            Self::ConfigurationError => 4,
            Self::Maintenance => 5,
            Self::Discovery => 6,
            Self::Suspended => 7,
            Self::Up => 8,
            Self::Unknown(_) => 9,
        }
    }

    /// Returns `true` for active operational issue states.
    pub fn is_issue(&self) -> bool {
        matches!(
            self,
            Self::Down | Self::Critical | Self::Trouble | Self::ConfigurationError
        )
    }

    /// Returns a canonical human-readable label.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Down => "Down",
            Self::Critical => "Critical",
            Self::Trouble => "Trouble",
            Self::ConfigurationError => "ConfigurationError",
            Self::Maintenance => "Maintenance",
            Self::Discovery => "Discovery",
            Self::Suspended => "Suspended",
            Self::Up => "Up",
            Self::Unknown(_) => "Unknown",
        }
    }
}

impl fmt::Display for MonitorStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(code) => write!(f, "Unknown({code})"),
            other => f.write_str(other.label()),
        }
    }
}

impl FromStr for MonitorStatus {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let normalized = s.trim().to_ascii_lowercase();
        if let Ok(code) = normalized.parse::<i32>() {
            return Ok(Self::from_code(code));
        }

        match normalized.as_str() {
            "down" => Ok(Self::Down),
            "up" => Ok(Self::Up),
            "trouble" => Ok(Self::Trouble),
            "critical" => Ok(Self::Critical),
            "suspended" => Ok(Self::Suspended),
            "maintenance" | "maint" => Ok(Self::Maintenance),
            "discovery" => Ok(Self::Discovery),
            "configurationerror" | "configuration_error" | "config_error" | "configerror" => {
                Ok(Self::ConfigurationError)
            }
            _ => Err(AppError::InvalidArgument(format!(
                "Unknown monitor status '{s}'. Expected one of: down, critical, trouble, \
                 configuration_error, maintenance, discovery, suspended, up"
            ))),
        }
    }
}

impl Serialize for MonitorStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for MonitorStatus {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        match value {
            Value::Number(n) => n
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .map(MonitorStatus::from_code)
                .ok_or_else(|| serde::de::Error::custom("invalid integer monitor status")),
            Value::String(s) => MonitorStatus::from_str(&s).map_err(serde::de::Error::custom),
            _ => Err(serde::de::Error::custom(
                "expected string or integer for MonitorStatus",
            )),
        }
    }
}

/// Translates human-friendly CLI period strings into official Site24x7 v2.0 integer `period` codes.
///
/// Official Site24x7 period codes:
/// - `0`: Last 1 hour
/// - `1`: Last 24 hours (`6h`/`12h` also map to `1` on report endpoints; client-side event filtering preserves exact 6h/12h windows)
/// - `2`: Last 7 days
/// - `3`: Today
/// - `4`: Yesterday
/// - `5`: Last 30 days
/// - `7`: Last month
/// - `8`: This year
/// - `11`: This week
/// - `25`: Last 3 months (via raw integer string `"25"`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ReportPeriod {
    LastHour,
    Last6Hours,
    Last12Hours,
    #[default]
    Last24Hours,
    Today,
    Yesterday,
    Last7Days,
    Last30Days,
    LastMonth,
    ThisYear,
    ThisWeek,
    Custom(i32),
}

impl ReportPeriod {
    /// Returns the official Site24x7 v2.0 integer `period` query parameter.
    pub fn code(&self) -> i32 {
        match self {
            Self::LastHour => 0,
            // Site24x7 v2.0 has no dedicated 6h/12h report code; use 1 (Last 24 hours) as closest superset.
            Self::Last6Hours | Self::Last12Hours | Self::Last24Hours => 1,
            Self::Last7Days => 2,
            Self::Today => 3,
            Self::Yesterday => 4,
            Self::Last30Days => 5,
            Self::LastMonth => 7,
            Self::ThisYear => 8,
            Self::ThisWeek => 11,
            Self::Custom(code) => *code,
        }
    }

    /// Converts an official Site24x7 integer code into the canonical `ReportPeriod`.
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::LastHour,
            1 => Self::Last24Hours,
            2 => Self::Last7Days,
            3 => Self::Today,
            4 => Self::Yesterday,
            5 => Self::Last30Days,
            7 => Self::LastMonth,
            8 => Self::ThisYear,
            11 => Self::ThisWeek,
            other => Self::Custom(other),
        }
    }

    /// Approximate time window in seconds for client-side filtering (e.g., events/outages).
    pub fn approx_window_secs(&self) -> Option<i64> {
        match self {
            Self::LastHour => Some(3600),
            Self::Last6Hours => Some(6 * 3600),
            Self::Last12Hours => Some(12 * 3600),
            Self::Last24Hours | Self::Today => Some(24 * 3600),
            Self::Yesterday => Some(48 * 3600),
            Self::Last7Days | Self::ThisWeek => Some(7 * 24 * 3600),
            Self::Last30Days | Self::LastMonth => Some(30 * 24 * 3600),
            Self::ThisYear => Some(365 * 24 * 3600),
            Self::Custom(_) => None,
        }
    }

    /// Returns a canonical human label for the period.
    pub fn as_label(&self) -> String {
        match self {
            Self::LastHour => "1h".to_string(),
            Self::Last6Hours => "6h".to_string(),
            Self::Last12Hours => "12h".to_string(),
            Self::Last24Hours => "24h".to_string(),
            Self::Today => "today".to_string(),
            Self::Yesterday => "yesterday".to_string(),
            Self::Last7Days => "7d".to_string(),
            Self::Last30Days => "30d".to_string(),
            Self::LastMonth => "last_month".to_string(),
            Self::ThisYear => "this_year".to_string(),
            Self::ThisWeek => "this_week".to_string(),
            Self::Custom(c) => format!("period:{c}"),
        }
    }
}

impl fmt::Display for ReportPeriod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_label())
    }
}

impl FromStr for ReportPeriod {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase();
        if let Ok(code) = norm.parse::<i32>() {
            return Ok(Self::from_code(code));
        }

        match norm.as_str() {
            "1h" | "last_hour" | "lasthour" => Ok(Self::LastHour),
            "6h" | "last_6h" | "last6h" | "last_6_hours" => Ok(Self::Last6Hours),
            "12h" | "last_12h" | "last12h" | "last_12_hours" => Ok(Self::Last12Hours),
            "24h" | "1d" | "last_24h" | "last24h" | "last_24_hours" => Ok(Self::Last24Hours),
            "today" => Ok(Self::Today),
            "yesterday" => Ok(Self::Yesterday),
            "7d" | "1w" | "last_7d" | "last_7_days" => Ok(Self::Last7Days),
            "30d" | "1m" | "last_30d" | "last_30_days" => Ok(Self::Last30Days),
            "last_month" | "lastmonth" => Ok(Self::LastMonth),
            "this_year" | "thisyear" => Ok(Self::ThisYear),
            "this_week" | "thisweek" => Ok(Self::ThisWeek),
            _ => Err(AppError::InvalidArgument(format!(
                "Invalid period '{s}'. Expected one of: 1h, 6h, 12h, 24h, today, yesterday, 7d, 30d, last_month, this_week, this_year, or numeric code"
            ))),
        }
    }
}

// ---------------------------------------------------------------------------
// Raw Site24x7 v2.0 Serde Models (lenient via #[serde(default)])
// ---------------------------------------------------------------------------

/// Standard Site24x7 API v2.0 response wrapper.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiEnvelope<T> {
    #[serde(default)]
    pub code: i64,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub data: Option<T>,
}

/// Raw `data` payload returned by `GET /api/current_status`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawCurrentStatusData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<RawCurrentStatusMonitor>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitor_groups: Vec<RawCurrentStatusGroup>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub alarms: Vec<RawAlarmRecord>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub outages: Vec<RawOutageItem>,
}

/// Raw monitor status entry inside `/api/current_status`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawCurrentStatusMonitor {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(
        default,
        alias = "display_name",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub name: String,
    #[serde(
        default,
        alias = "type",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub monitor_type: String,
    #[serde(default, deserialize_with = "deserialize_i32_lenient")]
    pub status: i32,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub attribute_value: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub response_time: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub last_polled_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub last_polled: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub duration: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub down_duration: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub group_ids: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitor_groups: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub outage_reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub down_reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub location: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub unit: Option<String>,
    /// Unknown fields: accepted (keeping map-only parsing) but not stored; nothing reads them.
    #[serde(flatten)]
    pub extra: IgnoredFields,
}

/// Flattened sink that accepts and discards a struct's unnamed fields.
///
/// Keeps `#[serde(flatten)]` semantics (the struct still parses only from a JSON object)
/// without holding a `serde_json::Map` of unknown values per entry. Serializes as nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IgnoredFields;

impl<'de> Deserialize<'de> for IgnoredFields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SinkVisitor;

        impl<'de> serde::de::Visitor<'de> for SinkVisitor {
            type Value = IgnoredFields;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<IgnoredFields, A::Error> {
                while map
                    .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(IgnoredFields)
            }
        }

        deserializer.deserialize_map(SinkVisitor)
    }
}

impl Serialize for IgnoredFields {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        serializer.serialize_map(Some(0))?.end()
    }
}

/// Raw group status block inside `/api/current_status` (when present).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawCurrentStatusGroup {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub group_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub group_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<RawCurrentStatusMonitor>,
}

/// Raw monitor configuration returned by `GET /api/monitors` or `GET /api/monitors/{id}`.
///
/// `Deserialize` is hand-written below (see [`RawMonitorConfigVisitor`]); the wire contract it
/// implements is the derive kept as `RawMonitorConfigDerived` in this file's tests.
#[derive(Debug, Clone, Default, Serialize)]
pub struct RawMonitorConfig {
    pub monitor_id: String,
    pub display_name: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub monitor_type: Option<String>,
    pub website: Option<String>,
    pub host_name: Option<String>,
    pub ip_address: Option<String>,
    pub domain_name: Option<String>,
    pub target: Option<String>,
    pub check_frequency: Option<u32>,
    pub timeout: Option<u32>,
    pub monitor_groups: Vec<String>,
    pub locations: Vec<String>,
    pub location_profile_name: Option<String>,
    pub dependency_resource_ids: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Wraps a lenient field parser so it can be used as a `MapAccess::next_value` target, the way
/// serde's derive does for `deserialize_with`.
macro_rules! lenient_field {
    ($name:ident, $ty:ty, $parse:path) => {
        struct $name($ty);
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                $parse(deserializer).map($name)
            }
        }
    };
}

lenient_field!(LenientString, String, deserialize_string_lenient);
lenient_field!(
    LenientOptString,
    Option<String>,
    deserialize_opt_string_lenient
);
lenient_field!(LenientOptU32, Option<u32>, deserialize_opt_u32);
lenient_field!(LenientVecString, Vec<String>, deserialize_vec_lenient);

/// Keys of [`RawMonitorConfig`], in declaration order (aliases map to their field).
#[derive(Clone, Copy)]
enum MonitorConfigKey {
    MonitorId,
    DisplayName,
    Name,
    Type,
    Website,
    HostName,
    IpAddress,
    DomainName,
    Target,
    CheckFrequency,
    Timeout,
    MonitorGroups,
    Locations,
    LocationProfileName,
    DependencyResourceIds,
}

impl MonitorConfigKey {
    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "monitor_id" => Self::MonitorId,
            "display_name" => Self::DisplayName,
            "name" => Self::Name,
            "type" | "monitor_type" => Self::Type,
            "website" => Self::Website,
            "host_name" => Self::HostName,
            "ip_address" => Self::IpAddress,
            "domain_name" => Self::DomainName,
            "target" => Self::Target,
            "check_frequency" => Self::CheckFrequency,
            "timeout" => Self::Timeout,
            "monitor_groups" => Self::MonitorGroups,
            "locations" => Self::Locations,
            "location_profile_name" => Self::LocationProfileName,
            "dependency_resource_ids" | "dependent_monitors" => Self::DependencyResourceIds,
            _ => return None,
        })
    }

    /// Name reported in `duplicate field` errors (the primary name, never an alias).
    fn field_name(self) -> &'static str {
        match self {
            Self::MonitorId => "monitor_id",
            Self::DisplayName => "display_name",
            Self::Name => "name",
            Self::Type => "type",
            Self::Website => "website",
            Self::HostName => "host_name",
            Self::IpAddress => "ip_address",
            Self::DomainName => "domain_name",
            Self::Target => "target",
            Self::CheckFrequency => "check_frequency",
            Self::Timeout => "timeout",
            Self::MonitorGroups => "monitor_groups",
            Self::Locations => "locations",
            Self::LocationProfileName => "location_profile_name",
            Self::DependencyResourceIds => "dependency_resource_ids",
        }
    }
}

/// A map key: a known field, or an unknown name destined for `extra`.
enum MonitorConfigField {
    Known(MonitorConfigKey),
    Other(String),
}

impl<'de> Deserialize<'de> for MonitorConfigField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeyVisitor;
        impl serde::de::Visitor<'_> for KeyVisitor {
            type Value = MonitorConfigField;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("field identifier")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match MonitorConfigKey::from_key(v) {
                    Some(k) => MonitorConfigField::Known(k),
                    None => MonitorConfigField::Other(v.to_owned()),
                })
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(match MonitorConfigKey::from_key(&v) {
                    Some(k) => MonitorConfigField::Known(k),
                    None => MonitorConfigField::Other(v),
                })
            }
        }
        deserializer.deserialize_identifier(KeyVisitor)
    }
}

/// Same behaviour as serde's derive for a struct with a `#[serde(flatten)]` map: it only
/// accepts a map, rejects a repeated known field (aliases included) with serde's
/// `duplicate field` error, parses known fields with the same lenient helpers, and keeps every
/// other entry in `extra` in input order (a repeated unknown key keeps its last value). The
/// derive first buffers unknown entries as `serde::__private::de::Content` and converts them
/// afterwards; this parses them straight into `Value`, through the same `deserialize_any`.
struct RawMonitorConfigVisitor;

impl<'de> serde::de::Visitor<'de> for RawMonitorConfigVisitor {
    type Value = RawMonitorConfig;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("struct RawMonitorConfig")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        use serde::de::Error;

        let mut monitor_id: Option<String> = None;
        let mut strings: [Option<Option<String>>; 9] = Default::default();
        let mut check_frequency: Option<Option<u32>> = None;
        let mut timeout: Option<Option<u32>> = None;
        let mut monitor_groups: Option<Vec<String>> = None;
        let mut locations: Option<Vec<String>> = None;
        let mut dependency_resource_ids: Option<Vec<String>> = None;
        let mut extra = Map::new();

        // Like the derive, a repeated field fails before its value is read.
        fn dup<T, E: Error>(slot: &Option<T>, key: MonitorConfigKey) -> Result<(), E> {
            if slot.is_some() {
                Err(E::duplicate_field(key.field_name()))
            } else {
                Ok(())
            }
        }

        while let Some(field) = map.next_key::<MonitorConfigField>()? {
            use MonitorConfigKey as K;
            let key = match field {
                MonitorConfigField::Other(name) => {
                    let value: Value = map.next_value()?;
                    extra.insert(name, value);
                    continue;
                }
                MonitorConfigField::Known(key) => key,
            };
            match key {
                K::MonitorId => {
                    dup(&monitor_id, key)?;
                    monitor_id = Some(map.next_value::<LenientString>()?.0);
                }
                K::CheckFrequency | K::Timeout => {
                    let slot = if matches!(key, K::CheckFrequency) {
                        &mut check_frequency
                    } else {
                        &mut timeout
                    };
                    dup(slot, key)?;
                    *slot = Some(map.next_value::<LenientOptU32>()?.0);
                }
                K::MonitorGroups | K::Locations | K::DependencyResourceIds => {
                    let slot = match key {
                        K::MonitorGroups => &mut monitor_groups,
                        K::Locations => &mut locations,
                        _ => &mut dependency_resource_ids,
                    };
                    dup(slot, key)?;
                    *slot = Some(map.next_value::<LenientVecString>()?.0);
                }
                K::DisplayName
                | K::Name
                | K::Type
                | K::Website
                | K::HostName
                | K::IpAddress
                | K::DomainName
                | K::Target
                | K::LocationProfileName => {
                    let idx = match key {
                        K::DisplayName => 0,
                        K::Name => 1,
                        K::Type => 2,
                        K::Website => 3,
                        K::HostName => 4,
                        K::IpAddress => 5,
                        K::DomainName => 6,
                        K::Target => 7,
                        _ => 8,
                    };
                    dup(&strings[idx], key)?;
                    strings[idx] = Some(map.next_value::<LenientOptString>()?.0);
                }
            }
        }

        let [
            display_name,
            name,
            monitor_type,
            website,
            host_name,
            ip_address,
            domain_name,
            target,
            location_profile_name,
        ] = strings.map(Option::unwrap_or_default);
        Ok(RawMonitorConfig {
            monitor_id: monitor_id.unwrap_or_default(),
            display_name,
            name,
            monitor_type,
            website,
            host_name,
            ip_address,
            domain_name,
            target,
            check_frequency: check_frequency.unwrap_or_default(),
            timeout: timeout.unwrap_or_default(),
            monitor_groups: monitor_groups.unwrap_or_default(),
            locations: locations.unwrap_or_default(),
            location_profile_name,
            dependency_resource_ids: dependency_resource_ids.unwrap_or_default(),
            extra,
        })
    }
}

impl<'de> Deserialize<'de> for RawMonitorConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(RawMonitorConfigVisitor)
    }
}

impl RawMonitorConfig {
    /// Extracts IT Automation `action_id` strings mapped to this monitor across `action_ids`,
    /// `actions`, and `it_automation_ids`.
    pub fn extract_action_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        for key in ["action_ids", "actions", "it_automation_ids"] {
            if let Some(Value::Array(arr)) = self.extra.get(key) {
                for item in arr {
                    match item {
                        Value::String(s) if !s.trim().is_empty() => {
                            let id = s.trim().to_string();
                            if !out.contains(&id) {
                                out.push(id);
                            }
                        }
                        Value::Number(n) => {
                            let id = n.to_string();
                            if !out.contains(&id) {
                                out.push(id);
                            }
                        }
                        Value::Object(map) => {
                            for id_key in ["action_id", "automation_id", "id"] {
                                if let Some(v) = map.get(id_key) {
                                    let id = match v {
                                        Value::String(s) if !s.trim().is_empty() => {
                                            Some(s.trim().to_string())
                                        }
                                        Value::Number(n) => Some(n.to_string()),
                                        _ => None,
                                    };
                                    if let Some(val) = id
                                        && !out.contains(&val)
                                    {
                                        out.push(val);
                                        break;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        out
    }

    /// Extracts the primary target URL, hostname, domain, or IP configured on this monitor.
    pub fn resolve_target(&self) -> Option<String> {
        [
            self.target.as_deref(),
            self.website.as_deref(),
            self.host_name.as_deref(),
            self.domain_name.as_deref(),
            self.ip_address.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(ToOwned::to_owned)
    }
}

/// Raw monitor group returned by `GET /api/monitor_groups`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawMonitorGroup {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub group_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<String>,
}

/// Raw alarm/event item used for alarms and outage-backed event feeds.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawAlarmRecord {
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub event_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub outage_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub timestamp: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub start_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub end_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub severity: Option<String>,
    #[serde(default)]
    pub status: Option<Value>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub event_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub duration: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u64")]
    pub duration_secs: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub location: Option<String>,
}

/// Raw `data` payload returned by `GET /api/reports/alarm?period=...`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAlarmReportData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub outage_details: Vec<RawAlarmMonitorGroup>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub alarms: Vec<RawAlarmRecord>,
}

/// Monitor block inside `/api/reports/alarm`'s `outage_details`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAlarmMonitorGroup {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(
        default,
        alias = "monitor_name",
        alias = "name",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub display_name: Option<String>,
    #[serde(
        default,
        alias = "type",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub monitor_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub outages: Vec<RawAlarmOutageEntry>,
}

/// Outage/alarm entry inside `/api/reports/alarm` `outage_details[].outages`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAlarmOutageEntry {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub outage_id: String,
    #[serde(
        default,
        alias = "outage_start_time",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub start_time: String,
    #[serde(
        default,
        alias = "outage_end_time",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub end_time: Option<String>,
    #[serde(
        default,
        alias = "outage_duration",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub duration: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub reason: String,
    #[serde(default)]
    pub status: Option<Value>,
}

/// Raw outage item returned inside `/api/reports/outage/{monitor_id}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawOutageItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub outage_id: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub start_time: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub end_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u64")]
    pub duration_secs: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub duration: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub reason: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub status: Option<String>,
}

/// Raw `/api/reports/outage/{monitor_id}` data payload.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawOutageReportData {
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub outages: Vec<RawOutageItem>,
}

/// Raw availability row inside `/api/reports/availability_summary/...`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAvailabilityItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub group_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub group_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub name: Option<String>,
    #[serde(
        default,
        alias = "type",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub monitor_type: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub availability_percentage: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub availability_pct: Option<f64>,
    #[serde(
        default,
        alias = "downtime",
        alias = "total_downtime",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub downtime_duration: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u64")]
    pub downtime_secs: Option<u64>,
    #[serde(
        default,
        alias = "total_outages",
        alias = "outages",
        alias = "down_count",
        deserialize_with = "deserialize_opt_u32"
    )]
    pub outage_count: Option<u32>,
    #[serde(default, alias = "mttr", deserialize_with = "deserialize_opt_u64")]
    pub mttr_secs: Option<u64>,
    #[serde(default, alias = "mtbf", deserialize_with = "deserialize_opt_u64")]
    pub mtbf_secs: Option<u64>,
}

impl RawAvailabilityItem {
    pub fn resolve_id(&self) -> String {
        [
            Some(self.monitor_id.as_str()),
            self.resource_id.as_deref(),
            self.group_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_string()
    }

    pub fn resolve_name(&self) -> String {
        [
            Some(self.monitor_name.as_str()),
            self.resource_name.as_deref(),
            self.display_name.as_deref(),
            self.group_name.as_deref(),
            self.name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_string()
    }

    pub fn resolve_type(&self) -> String {
        [
            Some(self.monitor_type.as_str()),
            self.resource_type.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or("")
        .to_string()
    }
}

/// Nested group container inside `/api/reports/availability_summary/group/...`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAvailabilityGroupContainer {
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub group_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub group_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<RawAvailabilityItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub availability_summary: Vec<RawAvailabilityItem>,
}

/// Raw `/api/reports/availability_summary/...` data payload.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAvailabilityReportData {
    #[serde(default)]
    pub info: Option<RawAvailabilityItem>,
    #[serde(default)]
    pub summary_details: Option<RawAvailabilityItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<RawAvailabilityItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub availability_summary: Vec<RawAvailabilityItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitor_groups: Vec<RawAvailabilityGroupContainer>,
    #[serde(flatten)]
    pub top: RawAvailabilityItem,
}

/// Raw performance data point or aggregate series inside `/api/reports/performance/...`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawPerformanceSeries {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub attribute: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub unit: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub min_value: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub avg_value: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub max_value: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub latest_value: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub sample_count: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_vec_f64_lenient")]
    pub values: Vec<f64>,
}

/// Raw `/api/reports/performance/...` data payload.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawPerformanceReportData {
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub attribute: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub report_attribute: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub unit: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub series: Vec<RawPerformanceSeries>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<RawPerformanceSeries>,
    #[serde(default)]
    pub info: Option<Value>,
    #[serde(default)]
    pub summary_details: Option<Value>,
    #[serde(default)]
    pub table_data: Option<Value>,
    #[serde(default)]
    pub chart_data: Option<Value>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub charts: Vec<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Raw `/api/reports/summary/{monitor_id}` data payload.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawSummaryReportData {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub name: Option<String>,
    #[serde(
        default,
        alias = "type",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub monitor_type: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub availability_percentage: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub availability_pct: Option<f64>,
    #[serde(
        default,
        alias = "downtime",
        alias = "total_downtime",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub downtime_duration: Option<String>,
    #[serde(
        default,
        alias = "total_outages",
        alias = "outages",
        alias = "down_count",
        deserialize_with = "deserialize_opt_u32"
    )]
    pub outage_count: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub avg_response_time_ms: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub avg_response_time: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub average_response_time: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub min_response_time_ms: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub min_response_time: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub max_response_time_ms: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub max_response_time: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub response_time: Option<f64>,
    #[serde(default)]
    pub info: Option<Value>,
    #[serde(default)]
    pub summary_details: Option<Value>,
    #[serde(default)]
    pub performance_details: Option<Value>,
    #[serde(default)]
    pub availability_details: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Raw poll log entry inside `/api/reports/log_reports/{monitor_id}`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawPollLogItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub timestamp: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub checked_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub polled_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub collection_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub location: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub location_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub loc_name: Option<String>,
    #[serde(
        default,
        alias = "loc_id",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub location_id: Option<String>,
    #[serde(default)]
    pub status: Value,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub response_time_ms: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub response_time: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub detail: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub status_message: Option<String>,
}

/// Raw `/api/reports/log_reports/{monitor_id}` data payload.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawPollLogReportData {
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub logs: Vec<RawPollLogItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub log_details: Vec<RawPollLogItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub report: Vec<RawPollLogItem>,
}

// ---------------------------------------------------------------------------
// Normalized Output Structs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorRecord {
    pub monitor_id: String,
    pub name: String,
    pub monitor_type: String,
    pub status: MonitorStatus,
    pub status_code: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_polled: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outage_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorDetail {
    pub summary: MonitorRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_frequency_mins: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<crate::api::phase1_models::MonitorNoteRecord>,
    pub raw_attributes: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorGroupRecord {
    pub group_id: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub total_monitors: usize,
    pub up: usize,
    pub down: usize,
    pub trouble: usize,
    pub critical: usize,
    pub maintenance: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardOverview {
    pub total_monitors: usize,
    pub up: usize,
    pub down: usize,
    pub trouble: usize,
    pub critical: usize,
    pub maintenance: usize,
    pub suspended: usize,
    pub health_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p50_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p95_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p99_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outliers: Vec<MonitorRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_monitors: Vec<MonitorRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slowest_monitors: Vec<MonitorRecord>,
    #[serde(default)]
    pub cache_hit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardGroupSummary {
    pub bucket_id: String,
    pub bucket_name: String,
    pub total: usize,
    pub up: usize,
    pub down: usize,
    pub trouble: usize,
    pub critical: usize,
    pub maintenance: usize,
    pub health_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_response_time_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRecord {
    pub event_id: String,
    pub timestamp: String,
    pub monitor_id: String,
    pub monitor_name: String,
    pub monitor_type: String,
    pub severity: String,
    pub event_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutageRecord {
    pub outage_id: String,
    pub monitor_id: String,
    pub monitor_name: String,
    pub start_time: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
    pub duration_secs: u64,
    pub duration_human: String,
    pub reason: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvailabilityReportRow {
    pub monitor_id: String,
    pub monitor_name: String,
    pub monitor_type: String,
    pub period: String,
    pub availability_pct: f64,
    pub downtime_duration: String,
    pub downtime_secs: u64,
    pub outage_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mttr_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtbf_secs: Option<u64>,
    #[serde(default)]
    pub sla_target_pct: f64,
    #[serde(default)]
    pub sla_breached: bool,
    #[serde(default)]
    pub sla_margin_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PerformanceReportRow {
    pub monitor_id: String,
    pub monitor_name: String,
    pub attribute: String,
    pub unit: String,
    pub period: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_value: Option<f64>,
    pub sample_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SummaryReport {
    pub monitor_id: String,
    pub monitor_name: String,
    pub monitor_type: String,
    pub period: String,
    pub availability_pct: f64,
    pub downtime_duration: String,
    pub outage_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_response_time_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PollLogRecord {
    pub timestamp: String,
    pub monitor_id: String,
    pub monitor_name: String,
    pub location: String,
    pub status: MonitorStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<f64>,
    pub detail: String,
}

/// Unified NOC triage snapshot correlating health KPIs, percentiles, failing monitors,
/// slowest monitors, and latest events in a single response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriageSnapshot {
    pub overview: DashboardOverview,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_monitors: Vec<MonitorRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slowest_monitors: Vec<MonitorRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub latest_events: Vec<EventRecord>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

/// Unified incident timeline combining monitor status/details, events, outages, and poll logs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorTimeline {
    pub monitor_id: String,
    pub monitor_name: String,
    pub summary: MonitorRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<MonitorDetail>,
    pub period: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<EventRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outages: Vec<OutageRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub poll_logs: Vec<PollLogRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

/// Formats seconds into a concise human-readable duration (e.g. `1h 12m 5s`).
pub fn format_duration_secs(secs: u64) -> String {
    if secs == 0 {
        return "0s".to_string();
    }
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_secs = secs % 60;

    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days}d"));
    }
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if mins > 0 {
        parts.push(format!("{mins}m"));
    }
    if rem_secs > 0 || parts.is_empty() {
        parts.push(format!("{rem_secs}s"));
    }
    parts.join(" ")
}

pub(crate) fn deserialize_i32_lenient<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<i32, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(n)) => Ok(n.as_i64().and_then(|v| i32::try_from(v).ok()).unwrap_or(0)),
        Some(Value::String(s)) => Ok(s.trim().parse::<i32>().unwrap_or(0)),
        _ => Ok(0),
    }
}

pub(crate) fn deserialize_opt_f64<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<f64>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_f64()),
        Some(Value::String(s)) => {
            let trimmed = s.trim().trim_end_matches('%').trim();
            if trimmed.is_empty() || trimmed == "-" {
                Ok(None)
            } else {
                Ok(trimmed.parse::<f64>().ok())
            }
        }
        _ => Ok(None),
    }
}

pub(crate) fn deserialize_opt_u32<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u32>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_u64().and_then(|v| u32::try_from(v).ok())),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "-" {
                Ok(None)
            } else {
                Ok(trimmed.parse::<u32>().ok())
            }
        }
        _ => Ok(None),
    }
}

pub(crate) fn deserialize_opt_u64<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_u64()),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "-" {
                Ok(None)
            } else {
                Ok(trimmed.parse::<u64>().ok())
            }
        }
        _ => Ok(None),
    }
}

#[allow(dead_code)]
pub(crate) fn deserialize_opt_usize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<usize>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_u64().and_then(|v| usize::try_from(v).ok())),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed == "-" {
                Ok(None)
            } else {
                Ok(trimmed.parse::<usize>().ok())
            }
        }
        _ => Ok(None),
    }
}

pub(crate) fn deserialize_string_lenient<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    Ok(deserialize_opt_string_lenient(deserializer)?.unwrap_or_default())
}

pub(crate) fn deserialize_opt_string_lenient<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(Value::Number(n)) => Ok(Some(n.to_string())),
        Some(Value::Bool(b)) => Ok(Some(b.to_string())),
        _ => Ok(None),
    }
}

pub(crate) fn deserialize_opt_bool_lenient<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<bool>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(b)),
        Some(Value::Number(n)) => Ok(n.as_i64().map(|v| v != 0)),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "enabled" | "on" => Ok(Some(true)),
            "false" | "0" | "no" | "disabled" | "off" => Ok(Some(false)),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

pub(crate) fn deserialize_vec_lenient<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    let val = Option::<Vec<T>>::deserialize(deserializer)?;
    Ok(val.unwrap_or_default())
}

fn deserialize_vec_f64_lenient<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<f64>, D::Error> {
    let val = Option::<Vec<Value>>::deserialize(deserializer)?;
    let Some(items) = val else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::Number(n) => {
                if let Some(f) = n.as_f64() {
                    out.push(f);
                }
            }
            Value::String(s) => {
                if let Ok(f) = s.trim().parse::<f64>() {
                    out.push(f);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_status_mappings_and_urgency_rank() {
        assert_eq!(MonitorStatus::from_code(0), MonitorStatus::Down);
        assert_eq!(MonitorStatus::from_code(1), MonitorStatus::Up);
        assert_eq!(MonitorStatus::from_code(2), MonitorStatus::Trouble);
        assert_eq!(MonitorStatus::from_code(3), MonitorStatus::Critical);
        assert_eq!(MonitorStatus::from_code(5), MonitorStatus::Suspended);
        assert_eq!(MonitorStatus::from_code(7), MonitorStatus::Maintenance);
        assert_eq!(MonitorStatus::from_code(9), MonitorStatus::Discovery);
        assert_eq!(
            MonitorStatus::from_code(10),
            MonitorStatus::ConfigurationError
        );
        assert_eq!(MonitorStatus::from_code(99), MonitorStatus::Unknown(99));

        assert!(MonitorStatus::Down.is_issue());
        assert!(MonitorStatus::Critical.is_issue());
        assert!(MonitorStatus::Trouble.is_issue());
        assert!(MonitorStatus::ConfigurationError.is_issue());
        assert!(!MonitorStatus::Up.is_issue());
        assert!(!MonitorStatus::Maintenance.is_issue());

        assert!(MonitorStatus::Down.severity_rank() < MonitorStatus::Critical.severity_rank());
        assert!(MonitorStatus::Critical.severity_rank() < MonitorStatus::Trouble.severity_rank());
        assert!(MonitorStatus::Trouble.severity_rank() < MonitorStatus::Up.severity_rank());
    }

    #[test]
    fn report_period_translations() {
        assert_eq!(ReportPeriod::from_str("1h").unwrap().code(), 0);
        assert_eq!(ReportPeriod::from_str("24h").unwrap().code(), 1);
        assert_eq!(ReportPeriod::from_str("6h").unwrap().code(), 1);
        assert_eq!(ReportPeriod::from_str("12h").unwrap().code(), 1);
        assert_eq!(ReportPeriod::from_str("7d").unwrap().code(), 2);
        assert_eq!(ReportPeriod::from_str("today").unwrap().code(), 3);
        assert_eq!(ReportPeriod::from_str("yesterday").unwrap().code(), 4);
        assert_eq!(ReportPeriod::from_str("30d").unwrap().code(), 5);
        assert_eq!(ReportPeriod::from_str("last_month").unwrap().code(), 7);
        assert_eq!(ReportPeriod::from_str("this_year").unwrap().code(), 8);
        assert_eq!(ReportPeriod::from_str("this_week").unwrap().code(), 11);
        assert_eq!(
            ReportPeriod::from_str("1").unwrap(),
            ReportPeriod::Last24Hours
        );
        assert_eq!(
            ReportPeriod::from_str("2").unwrap(),
            ReportPeriod::Last7Days
        );
        assert_eq!(ReportPeriod::from_str("25").unwrap().code(), 25);
        assert!(ReportPeriod::from_str("invalid_period").is_err());
    }

    #[test]
    fn live_payload_stringified_numbers_and_null_arrays_deserialize() {
        let json = r#"{
            "monitors": null,
            "monitor_groups": [
                {
                    "group_id": 99001,
                    "group_name": "Live Group",
                    "monitors": [
                        {
                            "monitor_id": 123456,
                            "name": "API Gateway",
                            "type": "RESTAPI",
                            "status": "0",
                            "response_time": "142.5",
                            "duration": 180,
                            "group_ids": null
                        }
                    ]
                }
            ],
            "alarms": null,
            "outages": null
        }"#;

        let parsed: RawCurrentStatusData = serde_json::from_str(json).expect("deserialize");
        assert!(parsed.monitors.is_empty());
        assert_eq!(parsed.monitor_groups.len(), 1);
        assert_eq!(parsed.monitor_groups[0].group_id, "99001");
        let mon = &parsed.monitor_groups[0].monitors[0];
        assert_eq!(mon.monitor_id, "123456");
        assert_eq!(mon.status, 0);
        assert_eq!(mon.response_time, Some(142.5));
        assert_eq!(mon.duration.as_deref(), Some("180"));

        let avail_json = r#"{
            "info": {
                "monitor_id": 123456,
                "monitor_name": "API Gateway",
                "type": "RESTAPI",
                "availability_percentage": "99.95%",
                "downtime_duration": 30,
                "downtime_secs": "30",
                "total_outages": "1",
                "mttr_secs": "30",
                "mtbf_secs": null
            },
            "monitors": null
        }"#;
        let avail: RawAvailabilityReportData =
            serde_json::from_str(avail_json).expect("deserialize avail");
        let info = avail.info.expect("info");
        assert_eq!(info.availability_percentage, Some(99.95));
        assert_eq!(info.downtime_duration.as_deref(), Some("30"));
        assert_eq!(info.downtime_secs, Some(30));
        assert_eq!(info.outage_count, Some(1));
        assert_eq!(info.mttr_secs, Some(30));
        assert_eq!(info.mtbf_secs, None);
    }
}

#[cfg(test)]
mod raw_monitor_config_tests {
    use super::*;

    /// Named like the real type so serde's messages (which use the Rust name) line up.
    mod derived {
        use super::super::*;

        /// The original derive, kept as the reference the hand-written `Deserialize` must match.
        #[derive(Debug, Deserialize)]
        pub struct RawMonitorConfig {
            #[serde(default, deserialize_with = "deserialize_string_lenient")]
            pub monitor_id: String,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub display_name: Option<String>,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub name: Option<String>,
            #[serde(
                default,
                rename = "type",
                alias = "monitor_type",
                deserialize_with = "deserialize_opt_string_lenient"
            )]
            pub monitor_type: Option<String>,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub website: Option<String>,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub host_name: Option<String>,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub ip_address: Option<String>,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub domain_name: Option<String>,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub target: Option<String>,
            #[serde(default, deserialize_with = "deserialize_opt_u32")]
            pub check_frequency: Option<u32>,
            #[serde(default, deserialize_with = "deserialize_opt_u32")]
            pub timeout: Option<u32>,
            #[serde(default, deserialize_with = "deserialize_vec_lenient")]
            pub monitor_groups: Vec<String>,
            #[serde(default, deserialize_with = "deserialize_vec_lenient")]
            pub locations: Vec<String>,
            #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
            pub location_profile_name: Option<String>,
            #[serde(
                default,
                alias = "dependent_monitors",
                deserialize_with = "deserialize_vec_lenient"
            )]
            pub dependency_resource_ids: Vec<String>,
            #[serde(flatten)]
            pub extra: Map<String, Value>,
        }
    }
    use derived::RawMonitorConfig as RawMonitorConfigDerived;

    impl From<RawMonitorConfigDerived> for RawMonitorConfig {
        fn from(d: RawMonitorConfigDerived) -> Self {
            RawMonitorConfig {
                monitor_id: d.monitor_id,
                display_name: d.display_name,
                name: d.name,
                monitor_type: d.monitor_type,
                website: d.website,
                host_name: d.host_name,
                ip_address: d.ip_address,
                domain_name: d.domain_name,
                target: d.target,
                check_frequency: d.check_frequency,
                timeout: d.timeout,
                monitor_groups: d.monitor_groups,
                locations: d.locations,
                location_profile_name: d.location_profile_name,
                dependency_resource_ids: d.dependency_resource_ids,
                extra: d.extra,
            }
        }
    }

    fn show(r: Result<RawMonitorConfig, serde_json::Error>) -> String {
        match r {
            // Debug shows `extra` in its iteration order, so order differences are caught too.
            Ok(v) => format!("ok {v:?}"),
            Err(e) => format!("err {e}"),
        }
    }

    fn same(raw: &str) {
        let derived = serde_json::from_str::<RawMonitorConfigDerived>(raw).map(Into::into);
        assert_eq!(
            show(serde_json::from_str(raw)),
            show(derived),
            "from_str: {raw}"
        );
        let derived =
            serde_json::from_slice::<RawMonitorConfigDerived>(raw.as_bytes()).map(Into::into);
        assert_eq!(
            show(serde_json::from_slice(raw.as_bytes())),
            show(derived),
            "from_slice: {raw}"
        );
        let derived =
            serde_json::from_reader::<_, RawMonitorConfigDerived>(raw.as_bytes()).map(Into::into);
        assert_eq!(
            show(serde_json::from_reader(raw.as_bytes())),
            show(derived),
            "from_reader: {raw}"
        );
        if let Ok(v) = serde_json::from_str::<Value>(raw) {
            let derived =
                serde_json::from_value::<RawMonitorConfigDerived>(v.clone()).map(Into::into);
            assert_eq!(
                show(serde_json::from_value(v)),
                show(derived),
                "from_value: {raw}"
            );
        }
        let list = format!("[{raw},{raw}]");
        let derived: Result<Vec<RawMonitorConfig>, _> =
            serde_json::from_str::<Vec<RawMonitorConfigDerived>>(&list)
                .map(|v| v.into_iter().map(Into::into).collect());
        let ours = serde_json::from_str::<Vec<RawMonitorConfig>>(&list);
        assert_eq!(format!("{ours:?}"), format!("{derived:?}"), "list: {list}");
    }

    #[test]
    fn hand_written_matches_derive_on_edge_cases() {
        let cases = [
            r#"{"monitor_id":"1","display_name":"a","type":"URL","x":1,"y":[1,{"z":null}]}"#,
            r#"{"monitor_id":5,"type":"URL","monitor_type":"DNS"}"#,
            r#"{"monitor_type":"DNS"}"#,
            r#"{"dependent_monitors":["1"],"dependency_resource_ids":["2"]}"#,
            r#"{"dependent_monitors":[1,"2",null]}"#,
            r#"{"monitor_id":"1","monitor_id":"2"}"#,
            r#"{"x":1,"x":2,"y":3,"x":4}"#,
            r#"{"check_frequency":"5","timeout":-1}"#,
            r#"{"check_frequency":5.5,"timeout":"x"}"#,
            r#"{"check_frequency":99999999999}"#,
            r#"{"monitor_groups":"g","locations":{"a":1}}"#,
            r#"{"monitor_groups":[1,2]}"#,
            r#"{"name":true,"website":12.5,"host_name":["a"],"ip_address":{"a":1}}"#,
            r#"{"t\u0079pe":"URL","\u0078":1}"#,
            r#"{"big":1e400}"#,
            r#"{"type":1e400}"#,
            r#"{"n":-0,"m":18446744073709551616,"k":-9223372036854775809}"#,
            r#"{"s":"caf\u00e9 \ud83d\ude00"}"#,
            r#"{}"#,
            r#"[]"#,
            r#"["1","a"]"#,
            r#"null"#,
            r#""str""#,
            r#"{"monitor_id":"1",}"#,
            r#"{"monitor_id":"1""#,
            r#"{"a":[1,2,]}"#,
            r#"{"a":01}"#,
            r#"{"location_profile_name":null,"target":null,"domain_name":"d"}"#,
            r#"{"extra":{"nested":true},"name":"n"}"#,
        ];
        for raw in cases {
            same(raw);
        }
    }

    #[test]
    fn hand_written_matches_derive_on_random_objects() {
        let mut seed: u64 = 0x0dd5_eed0_1234_5678;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n
        };
        let keys = [
            "monitor_id",
            "display_name",
            "name",
            "type",
            "monitor_type",
            "website",
            "host_name",
            "ip_address",
            "domain_name",
            "target",
            "check_frequency",
            "timeout",
            "monitor_groups",
            "locations",
            "location_profile_name",
            "dependency_resource_ids",
            "dependent_monitors",
            "threshold_profile_id",
            "user_group_ids",
            "action_ids",
            "azure_sub",
            "Type",
            "extra",
        ];
        let values = [
            "\"s\"",
            "\"\"",
            "\" 7 \"",
            "\"-\"",
            "1",
            "-2",
            "3.5",
            "true",
            "null",
            "[\"a\",\"b\"]",
            "[1,null]",
            "[]",
            "{}",
            "{\"k\":[1]}",
            "1e400",
            "4294967296",
            "\"\\u00e9\"",
        ];
        for _ in 0..6000 {
            let n = next(7);
            let mut parts = Vec::with_capacity(n);
            for _ in 0..n {
                parts.push(format!(
                    "\"{}\":{}",
                    keys[next(keys.len())],
                    values[next(values.len())]
                ));
            }
            same(&format!("{{{}}}", parts.join(",")));
        }
    }
}
