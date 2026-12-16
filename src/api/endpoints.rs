use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::{Arc, Weak};
use std::time::Duration as StdDuration;

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde_json::Value;
use tokio::sync::{Mutex, RwLock};
use tokio::time::Instant;

use crate::api::client::{FLEET_DISK_CACHE_TTL_SECS, Site24x7Client};
use crate::api::models::{
    AvailabilityReportRow, DashboardGroupSummary, DashboardOverview, EventRecord, MonitorDetail,
    MonitorGroupRecord, MonitorRecord, MonitorStatus, MonitorTimeline, OutageRecord,
    PerformanceReportRow, PollLogRecord, RawAlarmOutageEntry, RawAlarmRecord, RawAlarmReportData,
    RawAvailabilityItem, RawAvailabilityReportData, RawCurrentStatusData, RawCurrentStatusMonitor,
    RawMonitorConfig, RawMonitorGroup, RawOutageReportData, RawPerformanceReportData,
    RawPollLogItem, RawPollLogReportData, RawSummaryReportData, ReportPeriod, SummaryReport,
    TriageSnapshot, format_duration_secs,
};
use crate::api::query::{
    AvailabilitySortField, DashboardSortField, EventFilter, EventSortField, MonitorFilter,
    MonitorSortField, PaginatedResult, SortOrder, filter_events_at, filter_monitors, paginate,
    sort_availability_rows, sort_dashboard_summaries, sort_events, sort_monitors,
};
use crate::api::rca_endpoints::RcaEndpoints;
use crate::config::RcaEndpointConfig;
use crate::error::AppError;

/// Default TTL in seconds for hot `/current_status` and `/monitor_groups` caches.
pub const DEFAULT_CACHE_TTL_SECS: u64 = 45;

#[derive(Debug, Clone)]
struct CachedEntry<T> {
    value: T,
    fetched_at: DateTime<Utc>,
    monotonic: Instant,
}

#[derive(Debug, Default)]
struct ServiceTtlCache {
    current_status: Option<CachedEntry<Arc<RawCurrentStatusData>>>,
    current_status_slim: Option<CachedEntry<Arc<RawCurrentStatusData>>>,
    monitor_groups: Option<CachedEntry<Arc<Vec<RawMonitorGroup>>>>,
    location_names: Option<CachedEntry<HashMap<String, String>>>,
}

#[derive(Debug, Clone)]
struct CacheFetch<T> {
    data: T,
    cache_hit: bool,
    fetched_at: DateTime<Utc>,
}

/// Last enriched monitor list, keyed by the identity of the cached inputs it was built from.
/// `Weak` keys keep the allocations alive (so addresses cannot be reused) without keeping the
/// payloads themselves alive once the TTL caches drop them.
struct MonitorsMemo {
    status: Weak<RawCurrentStatusData>,
    meta: Option<Weak<Vec<RawMonitorConfig>>>,
    include_groups_api: bool,
    groups: Option<Weak<Vec<RawMonitorGroup>>>,
    records: Arc<Vec<MonitorRecord>>,
}

type FlatStatus = (Vec<RawCurrentStatusMonitor>, HashMap<String, String>);

/// Flattened view of one cached `/current_status` payload (full or slim).
struct FlattenMemo {
    status: Weak<RawCurrentStatusData>,
    flat: Arc<FlatStatus>,
}

fn same_arc<T>(weak: &Weak<T>, arc: &Arc<T>) -> bool {
    std::ptr::eq(weak.as_ptr(), Arc::as_ptr(arc))
}

fn same_opt_arc<T>(weak: Option<&Weak<T>>, arc: Option<&Arc<T>>) -> bool {
    match (weak, arc) {
        (Some(w), Some(a)) => same_arc(w, a),
        (None, None) => true,
        _ => false,
    }
}

enum TargetKind {
    Monitor {
        id: String,
        name: String,
        monitor_type: String,
    },
    Group {
        id: String,
        name: String,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct CacheMetadata {
    pub cache_hit: bool,
    pub fetched_at: DateTime<Utc>,
}

/// High-level Site24x7 domain operations for the CLI.
#[derive(Clone)]
pub struct Site24x7Service {
    client: Site24x7Client,
    cache_ttl: StdDuration,
    cache: Arc<RwLock<ServiceTtlCache>>,
    status_inflight: Arc<Mutex<()>>,
    groups_inflight: Arc<Mutex<()>>,
    locations_inflight: Arc<Mutex<()>>,
    last_fetch_meta: Arc<RwLock<Option<CacheMetadata>>>,
    monitors_memo: Arc<std::sync::Mutex<Option<MonitorsMemo>>>,
    flatten_memo: Arc<std::sync::Mutex<Vec<FlattenMemo>>>,
    rca_endpoints: RcaEndpoints,
}

impl Site24x7Service {
    pub fn new(client: Site24x7Client) -> Self {
        Self::with_rca_endpoints(client, RcaEndpointConfig::default())
    }

    pub fn with_rca_endpoints(client: Site24x7Client, rca_config: RcaEndpointConfig) -> Self {
        Self {
            client,
            cache_ttl: StdDuration::from_secs(DEFAULT_CACHE_TTL_SECS),
            cache: Arc::new(RwLock::new(ServiceTtlCache::default())),
            status_inflight: Arc::new(Mutex::new(())),
            groups_inflight: Arc::new(Mutex::new(())),
            locations_inflight: Arc::new(Mutex::new(())),
            last_fetch_meta: Arc::new(RwLock::new(None)),
            monitors_memo: Arc::new(std::sync::Mutex::new(None)),
            flatten_memo: Arc::new(std::sync::Mutex::new(Vec::new())),
            rca_endpoints: RcaEndpoints::new(rca_config),
        }
    }

    pub fn with_cache_ttl(client: Site24x7Client, cache_ttl: StdDuration) -> Self {
        Self {
            client,
            cache_ttl,
            cache: Arc::new(RwLock::new(ServiceTtlCache::default())),
            status_inflight: Arc::new(Mutex::new(())),
            groups_inflight: Arc::new(Mutex::new(())),
            locations_inflight: Arc::new(Mutex::new(())),
            last_fetch_meta: Arc::new(RwLock::new(None)),
            monitors_memo: Arc::new(std::sync::Mutex::new(None)),
            flatten_memo: Arc::new(std::sync::Mutex::new(Vec::new())),
            rca_endpoints: RcaEndpoints::new(RcaEndpointConfig::default()),
        }
    }

    pub fn client(&self) -> &Site24x7Client {
        &self.client
    }

    pub(crate) fn rca_endpoints(&self) -> &RcaEndpoints {
        &self.rca_endpoints
    }

    /// Returns metadata for the most recent cached `/current_status` access.
    pub async fn last_fetch_metadata(&self) -> Option<CacheMetadata> {
        *self.last_fetch_meta.read().await
    }

    /// Clears all in-memory short-TTL caches (Service + HTTP GET ResponseCache).
    pub async fn invalidate_cache(&self) {
        {
            let mut guard = self.cache.write().await;
            guard.current_status = None;
            guard.current_status_slim = None;
            guard.monitor_groups = None;
            guard.location_names = None;
        }
        self.clear_monitors_memo();
        self.client.invalidate_response_cache().await;
    }

    /// Lists monitor configurations directly via `GET /monitors` (`--config-only`, skipping `/current_status`).
    pub async fn list_monitors_config_only(
        &self,
        filter: &MonitorFilter,
        sort_by: MonitorSortField,
        order: SortOrder,
        page: usize,
        limit: usize,
        refresh: Option<bool>,
    ) -> Result<PaginatedResult<MonitorRecord>, AppError> {
        let raw_cfgs: Vec<RawMonitorConfig> = if refresh.unwrap_or(false) {
            self.client.get("/monitors").await?
        } else {
            self.client.get_monitors_metadata_cached().await?
        };
        let group_map = self.peek_cached_groups_map().await;
        let mut records = build_config_only_monitor_records_sync(raw_cfgs, &group_map);
        records = filter_monitors(records, filter);
        sort_monitors(&mut records, sort_by, order);
        Ok(paginate(records, page, limit))
    }

    /// Queries and filters monitors with optional sorting, returning full matched list plus cache metadata.
    pub async fn query_monitors(
        &self,
        filter: &MonitorFilter,
        sort_by: Option<MonitorSortField>,
        order: SortOrder,
        refresh: Option<bool>,
    ) -> Result<(Vec<MonitorRecord>, bool, String), AppError> {
        let (records, total, cache_hit, fetched_at) = self
            .query_monitors_window(filter, sort_by, order, refresh, 0, usize::MAX)
            .await?;
        debug_assert_eq!(records.len(), total);
        Ok((records, cache_hit, fetched_at))
    }

    /// Filters and sorts the cached fleet by reference and clones only `skip..skip+take`.
    /// Returns `(window, total_matches, cache_hit, fetched_at)`.
    pub async fn query_monitors_window(
        &self,
        filter: &MonitorFilter,
        sort_by: Option<MonitorSortField>,
        order: SortOrder,
        refresh: Option<bool>,
        skip: usize,
        take: usize,
    ) -> Result<(Vec<MonitorRecord>, usize, bool, String), AppError> {
        let fetch = self
            .load_enriched_monitors_with_meta(refresh.unwrap_or(false))
            .await?;
        let mut refs: Vec<&MonitorRecord> = filter_monitors(fetch.data.iter(), filter);
        if let Some(col) = sort_by {
            sort_monitors(&mut refs, col, order);
        }
        let total = refs.len();
        let window = refs.into_iter().skip(skip).take(take).cloned().collect();
        Ok((
            window,
            total,
            fetch.cache_hit,
            fetch.fetched_at.to_rfc3339(),
        ))
    }

    /// Lists current monitor statuses enriched with cached `/monitors` target metadata and group names.
    pub async fn list_monitors(
        &self,
        filter: &MonitorFilter,
        sort_by: MonitorSortField,
        order: SortOrder,
        page: usize,
        limit: usize,
        refresh: Option<bool>,
    ) -> Result<PaginatedResult<MonitorRecord>, AppError> {
        let page = page.max(1);
        let limit = limit.max(1);
        let start = (page - 1).saturating_mul(limit);
        let (items, total_items, cache_hit, fetched_at) = self
            .query_monitors_window(filter, Some(sort_by), order, refresh, start, limit)
            .await?;
        let total_pages = if total_items == 0 {
            0
        } else {
            total_items.div_ceil(limit)
        };
        Ok(PaginatedResult {
            items,
            page,
            limit,
            total_items,
            total_pages,
            cache_hit: Some(cache_hit),
            fetched_at: Some(fetched_at),
        })
    }

    /// Resolves a monitor by exact `monitor_id` or case-insensitive `name` and merges live status
    /// with configuration details from `/monitors/{id}`.
    pub async fn get_monitor(&self, id_or_name: &str) -> Result<MonitorDetail, AppError> {
        let trimmed = id_or_name.trim();
        if is_numeric_id(trimmed) {
            let mon_path = format!("/monitors/{trimmed}");
            let status_path = format!("/current_status/{trimmed}");
            let (cfg_res, status_res, notes) = tokio::join!(
                self.client.get::<RawMonitorConfig>(&mon_path),
                self.client.get::<RawCurrentStatusMonitor>(&status_path),
                self.get_monitor_notes_or_empty(trimmed),
            );
            let raw_cfg = cfg_res?;
            match status_res {
                Ok(raw_status) => {
                    let group_map = self.peek_cached_groups_map().await;
                    let summary = monitor_record_from_pair(raw_status, &raw_cfg, &group_map);
                    return Ok(build_monitor_detail_with_notes(summary, raw_cfg, notes));
                }
                Err(AppError::ResourceNotFound(_)) => {
                    // Fallback for offline `--mock` / test routers that only serve `/current_status`.
                    if let Ok(monitors) = self.load_monitors_core(false, false).await
                        && let Some(summary) = monitors
                            .data
                            .iter()
                            .find(|m| m.monitor_id == trimmed)
                            .cloned()
                    {
                        return Ok(build_monitor_detail_with_notes(summary, raw_cfg, notes));
                    }
                    let group_map = self.peek_cached_groups_map().await;
                    let summary = monitor_record_from_config(&raw_cfg, &group_map);
                    return Ok(build_monitor_detail_with_notes(summary, raw_cfg, notes));
                }
                Err(err) => return Err(err),
            }
        }

        let monitors = self.load_monitors_core(false, false).await?.data;
        let needle = trimmed.to_ascii_lowercase();
        let summary = monitors
            .iter()
            .find(|m| {
                m.monitor_id.eq_ignore_ascii_case(&needle) || m.name.eq_ignore_ascii_case(&needle)
            })
            .cloned()
            .ok_or_else(|| {
                AppError::ResourceNotFound(format!("Monitor '{id_or_name}' not found"))
            })?;

        let detail_path = format!("/monitors/{}", summary.monitor_id);
        let (raw_cfg_res, notes) = tokio::join!(
            self.client.get::<RawMonitorConfig>(&detail_path),
            self.get_monitor_notes_or_empty(&summary.monitor_id),
        );
        let raw_cfg = raw_cfg_res?;

        Ok(build_monitor_detail_with_notes(summary, raw_cfg, notes))
    }

    /// Lists all monitor groups with live health breakdowns.
    pub async fn list_monitor_groups(
        &self,
        refresh: Option<bool>,
    ) -> Result<Vec<MonitorGroupRecord>, AppError> {
        let force_refresh = refresh.unwrap_or(false);
        let (status_res, groups_res) = tokio::join!(
            self.fetch_current_status_slim(force_refresh),
            self.fetch_monitor_groups(force_refresh),
        );
        let status_fetch = status_res?;
        let flat = self.flattened(&status_fetch.data);
        let groups = groups_res.ok().map(|g| g.data);
        Ok(build_monitor_groups_from_flat(
            &flat.0,
            &flat.1,
            groups.as_deref().map(Vec::as_slice),
        ))
    }

    /// Lightweight live API check (`GET /current_status`) returning monitor counts.
    pub async fn verify_connection(&self) -> Result<DashboardOverview, AppError> {
        let fetch = self.fetch_current_status(true).await?;
        let current = fetch.data;
        let (flattened, _) = flatten_current_status(&current);
        let mut up = 0usize;
        let mut down = 0usize;
        let mut trouble = 0usize;
        let mut critical = 0usize;
        let mut maintenance = 0usize;
        let mut suspended = 0usize;
        for m in &flattened {
            match MonitorStatus::from_code(m.status) {
                MonitorStatus::Up => up += 1,
                MonitorStatus::Down => down += 1,
                MonitorStatus::Trouble => trouble += 1,
                MonitorStatus::Critical => critical += 1,
                MonitorStatus::Maintenance => maintenance += 1,
                MonitorStatus::Suspended => suspended += 1,
                _ => {}
            }
        }
        let total = flattened.len();
        let health_pct = if total == 0 {
            0.0
        } else {
            (up as f64 / total as f64) * 100.0
        };
        Ok(DashboardOverview {
            total_monitors: total,
            up,
            down,
            trouble,
            critical,
            maintenance,
            suspended,
            health_pct,
            avg_response_time_ms: None,
            p50_response_time_ms: None,
            p95_response_time_ms: None,
            p99_response_time_ms: None,
            outliers: Vec::new(),
            failing_monitors: Vec::new(),
            slowest_monitors: Vec::new(),
            cache_hit: fetch.cache_hit,
            fetched_at: Some(fetch.fetched_at.to_rfc3339()),
        })
    }

    /// Builds an aggregated dashboard health overview from `/current_status`.
    pub async fn get_dashboard_overview(
        &self,
        only_issues: bool,
        group_id: Option<&str>,
        refresh: Option<bool>,
    ) -> Result<DashboardOverview, AppError> {
        let fetch = self
            .load_enriched_monitors_with_meta(refresh.unwrap_or(false))
            .await?;
        Ok(compute_dashboard_overview_sync(
            &fetch.data,
            only_issues,
            group_id,
            fetch.cache_hit,
            fetch.fetched_at,
        ))
    }

    /// Aggregates monitor health grouped by monitor group.
    pub async fn get_dashboard_by_group(
        &self,
        sort_by: DashboardSortField,
        order: SortOrder,
    ) -> Result<Vec<DashboardGroupSummary>, AppError> {
        let (monitors_res, groups) = tokio::join!(
            self.load_enriched_monitors(false),
            self.load_groups_map(false)
        );
        let monitors = monitors_res?;
        Ok(compute_dashboard_by_group_sync(
            &monitors, &groups, sort_by, order,
        ))
    }

    /// Aggregates monitor health grouped by monitor type (`URL`, `RESTAPI`, `SERVER`, etc.).
    pub async fn get_dashboard_by_type(
        &self,
        sort_by: DashboardSortField,
        order: SortOrder,
    ) -> Result<Vec<DashboardGroupSummary>, AppError> {
        let monitors = self.load_monitors_core(false, false).await?.data;
        Ok(compute_dashboard_by_type_sync(&monitors, sort_by, order))
    }

    /// Combines active alarms and recent outage events, applies filters & sorting, and paginates.
    pub async fn list_events(
        &self,
        filter: &EventFilter,
        sort_by: EventSortField,
        order: SortOrder,
        page: usize,
        limit: usize,
        refresh: Option<bool>,
    ) -> Result<PaginatedResult<EventRecord>, AppError> {
        let alarm_period_code = filter.period.map(|p| p.code()).unwrap_or(1);
        let alarm_path = format!("/reports/alarm?period={alarm_period_code}");
        let force_refresh = refresh.unwrap_or(false);

        let (status_res, alarm_res) = tokio::join!(
            self.fetch_current_status_slim(force_refresh),
            self.client.get::<RawAlarmReportData>(&alarm_path),
        );

        let fetch = status_res?;
        let current = fetch.data;
        let flat = self.flattened(&current);
        let flattened_monitors = &flat.0;
        let mon_by_id: HashMap<&str, &RawCurrentStatusMonitor> = flattened_monitors
            .iter()
            .map(|m| (m.monitor_id.as_str(), m))
            .collect();
        let mut events = Vec::new();
        let mut seen_keys: HashSet<String> = HashSet::new();

        let alarm_endpoint_ok = match alarm_res {
            Ok(alarm_rep) => {
                for ev in alarm_report_to_events(alarm_rep, &mon_by_id) {
                    let dedup_key = format!("{}|{}|{}", ev.monitor_id, ev.timestamp, ev.event_type);
                    if seen_keys.insert(dedup_key) {
                        events.push(ev);
                    }
                }
                true
            }
            Err(err) => {
                tracing::debug!(
                    path = %alarm_path,
                    error = %err,
                    "Alarm report endpoint unavailable; falling back to /current_status + concurrent outages"
                );
                false
            }
        };

        for alarm in &current.alarms {
            let ev = alarm_to_event(alarm);
            let dedup_key = format!("{}|{}|{}", ev.monitor_id, ev.timestamp, ev.severity);
            if seen_keys.insert(dedup_key) {
                events.push(ev);
            }
        }

        // Include any inline `outages` array returned directly on /current_status.
        for o in &current.outages {
            let mid = o.monitor_id.clone().unwrap_or_default();
            let mname = o.monitor_name.clone().unwrap_or_else(|| mid.clone());
            let duration_secs = o.duration_secs.unwrap_or(0);
            let duration_human = o
                .duration
                .clone()
                .unwrap_or_else(|| format_duration_secs(duration_secs));
            let sev = if o
                .status
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("Ongoing"))
                || o.end_time.is_none()
            {
                "Down"
            } else {
                "Outage"
            };
            let ev = EventRecord {
                event_id: if o.outage_id.is_empty() {
                    format!("out-{mid}-{}", o.start_time)
                } else {
                    o.outage_id.clone()
                },
                timestamp: o.start_time.clone(),
                monitor_id: mid,
                monitor_name: mname,
                monitor_type: "UNKNOWN".to_string(),
                severity: sev.to_string(),
                event_type: "Outage".to_string(),
                duration: Some(duration_human),
                reason: o.reason.clone(),
                location: None,
            };
            let dedup_key = format!("{}|{}|{}", ev.monitor_id, ev.timestamp, ev.event_type);
            if seen_keys.insert(dedup_key) {
                events.push(ev);
            }
        }

        // Synthesize active alarm events for issue monitors not already covered in `current.alarms`.
        // `severity_index` answers "does `events` hold this monitor with this severity
        // (ASCII case-insensitive)?" without rescanning `events` per monitor.
        let mut severity_index: Option<HashMap<String, Vec<String>>> = None;
        for m in flattened_monitors {
            let status = MonitorStatus::from_code(m.status);
            if status.is_issue() {
                let index = severity_index.get_or_insert_with(|| {
                    let mut idx: HashMap<String, Vec<String>> = HashMap::new();
                    for e in &events {
                        idx.entry(e.monitor_id.clone())
                            .or_default()
                            .push(e.severity.to_ascii_lowercase());
                    }
                    idx
                });
                let already_has_active = index.get(m.monitor_id.as_str()).is_some_and(|sevs| {
                    sevs.iter().any(|s| s.eq_ignore_ascii_case(status.label()))
                });
                if !already_has_active {
                    let ts = m
                        .last_polled_time
                        .clone()
                        .or_else(|| m.last_polled.clone())
                        .unwrap_or_default();
                    let ev = EventRecord {
                        event_id: format!("active-{}", m.monitor_id),
                        timestamp: ts.clone(),
                        monitor_id: m.monitor_id.clone(),
                        monitor_name: m.name.clone(),
                        monitor_type: m.monitor_type.clone(),
                        severity: status.label().to_string(),
                        event_type: "Alarm".to_string(),
                        duration: m.duration.clone().or_else(|| m.down_duration.clone()),
                        reason: m
                            .outage_reason
                            .clone()
                            .or_else(|| m.down_reason.clone())
                            .unwrap_or_else(|| format!("Monitor is {}", status.label())),
                        location: m.location.clone(),
                    };
                    let dedup_key = format!("{}|{}|{}", ev.monitor_id, ev.timestamp, ev.severity);
                    if seen_keys.insert(dedup_key) {
                        index
                            .entry(ev.monitor_id.clone())
                            .or_default()
                            .push(ev.severity.to_ascii_lowercase());
                        events.push(ev);
                    }
                }
            }
        }

        // Only fan out to per-monitor outages when `/reports/alarm` failed or returned no outage details,
        // and execute those lookups concurrently instead of sequentially.
        if !alarm_endpoint_ok {
            let issue_monitors: Vec<(String, String, String, Option<String>)> = flattened_monitors
                .iter()
                .filter(|m| MonitorStatus::from_code(m.status).is_issue())
                .take(5)
                .map(|m| {
                    (
                        m.monitor_id.clone(),
                        m.name.clone(),
                        m.monitor_type.clone(),
                        m.location.clone(),
                    )
                })
                .collect();

            if !issue_monitors.is_empty() {
                let fallback_period = Some(filter.period.unwrap_or(ReportPeriod::Last24Hours));
                let mut join_set = tokio::task::JoinSet::new();
                for (mid, mname, mtype, mloc) in issue_monitors {
                    let svc = self.clone();
                    join_set.spawn(async move {
                        let res = svc
                            .fetch_outages_for_monitor(&mid, &mname, fallback_period)
                            .await;
                        (mid, mtype, mloc, res)
                    });
                }

                while let Some(joined) = join_set.join_next().await {
                    if let Ok((mid, mtype, mloc, res)) = joined {
                        match res {
                            Ok(outages) => {
                                for o in outages {
                                    let sev = if o.status.eq_ignore_ascii_case("Ongoing") {
                                        "Down"
                                    } else {
                                        "Outage"
                                    };
                                    let ev = EventRecord {
                                        event_id: o.outage_id,
                                        timestamp: o.start_time.clone(),
                                        monitor_id: o.monitor_id.clone(),
                                        monitor_name: o.monitor_name.clone(),
                                        monitor_type: mtype.clone(),
                                        severity: sev.to_string(),
                                        event_type: "Outage".to_string(),
                                        duration: Some(o.duration_human),
                                        reason: o.reason,
                                        location: mloc.clone(),
                                    };
                                    let dedup_key = format!(
                                        "{}|{}|{}",
                                        ev.monitor_id, ev.timestamp, ev.event_type
                                    );
                                    if seen_keys.insert(dedup_key) {
                                        events.push(ev);
                                    }
                                }
                            }
                            Err(err) => {
                                tracing::debug!(
                                    monitor_id = %mid,
                                    error = %err,
                                    "Skipping optional outage history lookup during list_events"
                                );
                            }
                        }
                    }
                }
            }
        }

        let reference_now = if self.client.is_mock() {
            latest_event_timestamp(&events).unwrap_or_else(Utc::now)
        } else {
            Utc::now()
        };

        let mut filtered = filter_events_at(events, filter, reference_now);
        sort_events(&mut filtered, sort_by, order);
        let mut out = paginate(filtered, page, limit);
        out.cache_hit = Some(fetch.cache_hit);
        out.fetched_at = Some(fetch.fetched_at.to_rfc3339());
        Ok(out)
    }

    /// Returns alarms via `GET /reports/alarm?period=1` (1 HTTP call, no outage fan-out),
    /// falling back to `/current_status` active issues in `--mock` or when `/reports/alarm` is absent.
    pub async fn list_alarms(&self) -> Result<Vec<EventRecord>, AppError> {
        if !self.client.is_mock()
            && let Ok(alarm_rep) = self
                .client
                .get::<RawAlarmReportData>("/reports/alarm?period=1")
                .await
        {
            let empty_map = HashMap::new();
            let mut events = alarm_report_to_events(alarm_rep, &empty_map);
            sort_events(&mut events, EventSortField::Time, SortOrder::Desc);
            return Ok(events);
        }

        let fetch = self.fetch_current_status_slim(false).await?;
        let current = fetch.data;
        let flat = self.flattened(&current);
        let flattened_monitors = &flat.0;
        let mut alarms: Vec<EventRecord> = Vec::new();
        let mut covered_monitors: HashSet<String> = HashSet::new();

        for m in flattened_monitors {
            let status = MonitorStatus::from_code(m.status);
            if matches!(
                status,
                MonitorStatus::Down | MonitorStatus::Critical | MonitorStatus::Trouble
            ) {
                covered_monitors.insert(m.monitor_id.clone());
                let matching_alarm = current.alarms.iter().find(|a| {
                    a.monitor_id == m.monitor_id && a.event_type.as_deref() == Some("Alarm")
                });

                alarms.push(EventRecord {
                    event_id: matching_alarm
                        .and_then(|a| a.event_id.clone())
                        .unwrap_or_else(|| format!("alarm-{}", m.monitor_id)),
                    timestamp: m
                        .last_polled_time
                        .clone()
                        .or_else(|| m.last_polled.clone())
                        .unwrap_or_default(),
                    monitor_id: m.monitor_id.clone(),
                    monitor_name: m.name.clone(),
                    monitor_type: m.monitor_type.clone(),
                    severity: status.label().to_string(),
                    event_type: "Alarm".to_string(),
                    duration: m.duration.clone().or_else(|| m.down_duration.clone()),
                    reason: m
                        .outage_reason
                        .clone()
                        .or_else(|| m.down_reason.clone())
                        .unwrap_or_else(|| format!("Monitor is {}", status.label())),
                    location: m.location.clone(),
                });
            }
        }

        sort_events(&mut alarms, EventSortField::Severity, SortOrder::Asc);
        Ok(alarms)
    }

    /// Lists outages for a specific monitor (by ID or name) or aggregates across issue monitors.
    pub async fn list_outages(
        &self,
        monitor_id_or_name: Option<&str>,
        period: Option<ReportPeriod>,
        desc: bool,
        page: usize,
        limit: usize,
    ) -> Result<PaginatedResult<OutageRecord>, AppError> {
        let monitors = self.load_monitors_core(false, false).await?.data;
        let mut outages = Vec::new();

        if let Some(target) = monitor_id_or_name.map(str::trim).filter(|s| !s.is_empty()) {
            let m = find_monitor(&monitors, target)?;
            outages.extend(
                self.fetch_outages_for_monitor(&m.monitor_id, &m.name, period)
                    .await?,
            );
        } else {
            for m in monitors.iter().filter(|m| m.status.is_issue()) {
                outages.extend(
                    self.fetch_outages_for_monitor(&m.monitor_id, &m.name, period)
                        .await?,
                );
            }
        }

        outages.sort_by(|a, b| {
            let ord = a.start_time.cmp(&b.start_time);
            if desc { ord.reverse() } else { ord }
        });

        Ok(paginate(outages, page, limit))
    }

    /// Fetches availability report rows for either a monitor or a monitor group,
    /// computing deterministic SLA compliance (`sla_breached`, `sla_margin_pct`).
    pub async fn get_availability_report(
        &self,
        target: &str,
        period: ReportPeriod,
        sort_by: AvailabilitySortField,
        order: SortOrder,
        sla_target: Option<f64>,
    ) -> Result<Vec<AvailabilityReportRow>, AppError> {
        self.get_availability_report_for_target(target, None, period, sort_by, order, sla_target)
            .await
    }

    /// Availability report with an optional explicit group hint (`Some(true)` = group, `Some(false)` = monitor),
    /// fast-pathing numeric IDs to 1 RTT without awaiting `/current_status` first.
    pub async fn get_availability_report_for_target(
        &self,
        target: &str,
        is_group_hint: Option<bool>,
        period: ReportPeriod,
        sort_by: AvailabilitySortField,
        order: SortOrder,
        sla_target: Option<f64>,
    ) -> Result<Vec<AvailabilityReportRow>, AppError> {
        let target_pct = sla_target.unwrap_or(99.9);
        if !target_pct.is_finite() || !(0.0..=100.0).contains(&target_pct) {
            return Err(AppError::InvalidArgument(format!(
                "Invalid sla_target '{target_pct}'. Expected a percentage between 0 and 100."
            )));
        }
        let target_pct_rounded = round_4(target_pct);

        let trimmed = target.trim();
        let resolved = match (is_group_hint, is_numeric_id(trimmed)) {
            (Some(true), true) => TargetKind::Group {
                id: trimmed.to_string(),
                name: String::new(),
            },
            (Some(false), true) => TargetKind::Monitor {
                id: trimmed.to_string(),
                name: String::new(),
                monitor_type: String::new(),
            },
            _ => self.resolve_target(target).await?,
        };
        let path = match &resolved {
            TargetKind::Group { id, .. } => {
                format!(
                    "/reports/availability_summary/group/{id}?period={}",
                    period.code()
                )
            }
            TargetKind::Monitor { id, .. } => {
                format!(
                    "/reports/availability_summary/{id}?period={}",
                    period.code()
                )
            }
        };

        let raw: RawAvailabilityReportData = self.client.get(&path).await?;
        let period_label = period.as_label();

        let top_id = raw.top.resolve_id();
        let top_name = raw.top.resolve_name();
        let top_type = raw.top.resolve_type();
        let (fallback_id, fallback_name, fallback_type) = match &resolved {
            TargetKind::Monitor {
                id,
                name,
                monitor_type,
            } => (
                non_empty(&top_id).unwrap_or_else(|| id.clone()),
                non_empty(&top_name).unwrap_or_else(|| name.clone()),
                non_numeric_type(&top_type).unwrap_or_else(|| monitor_type.clone()),
            ),
            TargetKind::Group { id, name } => (
                non_empty(&top_id).unwrap_or_else(|| id.clone()),
                non_empty(&top_name).unwrap_or_else(|| name.clone()),
                "GROUP".to_string(),
            ),
        };

        let mut rows = Vec::new();
        let mut unpacked_list_rows = false;

        for item in raw.monitors.into_iter().chain(raw.availability_summary) {
            unpacked_list_rows = true;
            rows.push(raw_availability_to_row(
                item,
                &period_label,
                None,
                None,
                None,
            ));
        }

        for grp in raw.monitor_groups {
            let grp_name = grp.display_name.or(grp.group_name);
            for item in grp.monitors.into_iter().chain(grp.availability_summary) {
                unpacked_list_rows = true;
                rows.push(raw_availability_to_row(
                    item,
                    &period_label,
                    grp.group_id.as_deref(),
                    grp_name.as_deref(),
                    None,
                ));
            }
        }

        if !unpacked_list_rows {
            let merged =
                merge_availability_items(raw.info.as_ref(), raw.summary_details.as_ref(), &raw.top);
            rows.push(raw_availability_to_row(
                merged,
                &period_label,
                Some(&fallback_id),
                Some(&fallback_name),
                Some(&fallback_type),
            ));
        }

        // If any per-monitor row still lacks a name or type, enrich from /current_status once.
        let needs_lookup = rows
            .iter()
            .any(|r| r.monitor_name.trim().is_empty() || r.monitor_type.trim().is_empty());
        if needs_lookup && let Ok(fetch) = self.load_monitors_core(false, false).await {
            let monitors = fetch.data;
            let by_id: HashMap<&str, &MonitorRecord> = monitors
                .iter()
                .map(|m| (m.monitor_id.as_str(), m))
                .collect();
            for row in &mut rows {
                if let Some(m) = by_id.get(row.monitor_id.as_str()) {
                    if row.monitor_name.trim().is_empty() {
                        row.monitor_name = m.name.clone();
                    }
                    if row.monitor_type.trim().is_empty() {
                        row.monitor_type = m.monitor_type.clone();
                    }
                }
            }
        }

        // Final fallback for single/group rows if still blank, plus deterministic SLA math.
        let is_group_target = matches!(resolved, TargetKind::Group { .. });
        for row in &mut rows {
            if row.monitor_id.trim().is_empty() {
                row.monitor_id = fallback_id.clone();
            }
            if row.monitor_name.trim().is_empty() {
                row.monitor_name = fallback_name.clone();
            }
            if (is_group_target && !unpacked_list_rows)
                || row.monitor_type.trim().is_empty()
                || row.monitor_type.trim().chars().all(|c| c.is_ascii_digit())
            {
                row.monitor_type = fallback_type.clone();
            }
            row.sla_target_pct = target_pct_rounded;
            row.sla_breached = row.availability_pct < target_pct;
            row.sla_margin_pct = round_4(row.availability_pct - target_pct);
        }

        sort_availability_rows(&mut rows, sort_by, order);
        Ok(rows)
    }

    /// Fetches performance metric rows for either a monitor or a monitor group.
    pub async fn get_performance_report(
        &self,
        target: &str,
        attribute: Option<&str>,
        period: ReportPeriod,
    ) -> Result<Vec<PerformanceReportRow>, AppError> {
        self.get_performance_report_for_target(target, None, attribute, period)
            .await
    }

    /// Performance report with an optional explicit group hint, fast-pathing numeric IDs to 1 RTT.
    pub async fn get_performance_report_for_target(
        &self,
        target: &str,
        is_group_hint: Option<bool>,
        attribute: Option<&str>,
        period: ReportPeriod,
    ) -> Result<Vec<PerformanceReportRow>, AppError> {
        let trimmed = target.trim();
        let resolved = match (is_group_hint, is_numeric_id(trimmed)) {
            (Some(true), true) => TargetKind::Group {
                id: trimmed.to_string(),
                name: String::new(),
            },
            (Some(false), true) => TargetKind::Monitor {
                id: trimmed.to_string(),
                name: String::new(),
                monitor_type: String::new(),
            },
            _ => self.resolve_target(target).await?,
        };
        let explicit_attr = attribute
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("response_time"));

        let base_path = match &resolved {
            TargetKind::Group { id, .. } => {
                format!("/reports/performance/group/{id}?period={}", period.code())
            }
            TargetKind::Monitor { id, .. } => {
                format!("/reports/performance/{id}?period={}", period.code())
            }
        };

        let path = match explicit_attr {
            Some(attr) => {
                let encoded: String =
                    url::form_urlencoded::byte_serialize(attr.as_bytes()).collect();
                format!("{base_path}&report_attribute={encoded}")
            }
            None => base_path,
        };

        let raw: RawPerformanceReportData = self.client.get(&path).await?;
        let default_attr = raw
            .report_attribute
            .clone()
            .or_else(|| raw.attribute.clone())
            .or_else(|| {
                attribute
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| "response_time".to_string());
        let default_unit = raw
            .unit
            .clone()
            .or_else(|| {
                raw.info
                    .as_ref()
                    .and_then(|v| find_str_in_value(v, &["unit"]))
            })
            .unwrap_or_else(|| "ms".to_string());
        let period_label = period.as_label();

        let (fallback_id, fallback_name) = match &resolved {
            TargetKind::Monitor { id, name, .. } => (id.as_str(), name.as_str()),
            TargetKind::Group { id, name } => (id.as_str(), name.as_str()),
        };

        let source_series = if !raw.series.is_empty() {
            raw.series
        } else {
            raw.monitors
        };

        if !source_series.is_empty() {
            let rows = source_series
                .into_iter()
                .map(|s| {
                    let (min_v, avg_v, max_v, latest_v, count) = if !s.values.is_empty() {
                        let min = s.values.iter().copied().reduce(f64::min);
                        let max = s.values.iter().copied().reduce(f64::max);
                        let avg = Some(s.values.iter().sum::<f64>() / s.values.len() as f64);
                        let latest = s.values.last().copied();
                        (
                            s.min_value.or(min),
                            s.avg_value.or(avg),
                            s.max_value.or(max),
                            s.latest_value.or(latest),
                            s.sample_count.unwrap_or(s.values.len()),
                        )
                    } else {
                        (
                            s.min_value,
                            s.avg_value,
                            s.max_value,
                            s.latest_value,
                            s.sample_count.unwrap_or(0),
                        )
                    };

                    let mname = [
                        Some(s.monitor_name.as_str()),
                        s.resource_name.as_deref(),
                        s.display_name.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .map(str::trim)
                    .find(|v| !v.is_empty())
                    .unwrap_or(fallback_name)
                    .to_string();

                    PerformanceReportRow {
                        monitor_id: if s.monitor_id.trim().is_empty() {
                            fallback_id.to_string()
                        } else {
                            s.monitor_id
                        },
                        monitor_name: mname,
                        attribute: s.attribute.unwrap_or_else(|| default_attr.clone()),
                        unit: s.unit.unwrap_or_else(|| default_unit.clone()),
                        period: period_label.clone(),
                        min_value: min_v,
                        avg_value: avg_v,
                        max_value: max_v,
                        latest_value: latest_v,
                        sample_count: count,
                    }
                })
                .collect();
            return Ok(rows);
        }

        // Live Site24x7 performance payload fallback (`info` + `summary_details` / `table_data` / `chart_data` / `charts`).
        let mon_id = raw
            .monitor_id
            .or_else(|| {
                raw.info
                    .as_ref()
                    .and_then(|v| find_str_in_value(v, &["monitor_id", "resource_id", "group_id"]))
            })
            .unwrap_or_else(|| fallback_id.to_string());
        let mut mon_name = raw
            .monitor_name
            .or(raw.resource_name)
            .or(raw.display_name)
            .or_else(|| {
                raw.info.as_ref().and_then(|v| {
                    find_str_in_value(
                        v,
                        &[
                            "resource_name",
                            "display_name",
                            "monitor_name",
                            "group_name",
                            "name",
                        ],
                    )
                })
            })
            .unwrap_or_else(|| fallback_name.to_string());

        if mon_name.trim().is_empty()
            && let Ok(fetch) = self.load_monitors_core(false, false).await
            && let Some(m) = fetch.data.iter().find(|m| m.monitor_id == mon_id)
        {
            mon_name = m.name.clone();
        }

        let (mut min_v, mut avg_v, mut max_v, mut latest_v, mut count) =
            extract_stats_from_summary_details(raw.summary_details.as_ref());

        let mut samples = Vec::new();
        if let Some(ref td) = raw.table_data {
            collect_samples_from_json(td, &mut samples);
        }
        if samples.is_empty()
            && let Some(ref cd) = raw.chart_data
        {
            collect_samples_from_json(cd, &mut samples);
        }
        if samples.is_empty() {
            for c in &raw.charts {
                collect_samples_from_json(c, &mut samples);
            }
        }

        if !samples.is_empty() {
            min_v = min_v.or_else(|| samples.iter().copied().reduce(f64::min));
            max_v = max_v.or_else(|| samples.iter().copied().reduce(f64::max));
            avg_v = avg_v.or_else(|| Some(samples.iter().sum::<f64>() / samples.len() as f64));
            latest_v = latest_v.or_else(|| samples.last().copied());
            if count == 0 {
                count = samples.len();
            }
        }

        Ok(vec![PerformanceReportRow {
            monitor_id: mon_id,
            monitor_name: mon_name,
            attribute: default_attr,
            unit: default_unit,
            period: period_label,
            min_value: min_v,
            avg_value: avg_v,
            max_value: max_v,
            latest_value: latest_v,
            sample_count: count,
        }])
    }

    /// Fetches a combined availability + latency summary report for a single monitor.
    pub async fn get_summary_report(
        &self,
        monitor_id_or_name: &str,
        period: ReportPeriod,
    ) -> Result<SummaryReport, AppError> {
        let trimmed = monitor_id_or_name.trim();
        let (id, name, monitor_type) = if is_numeric_id(trimmed) {
            (trimmed.to_string(), String::new(), String::new())
        } else {
            let TargetKind::Monitor {
                id,
                name,
                monitor_type,
            } = self.resolve_monitor_target(monitor_id_or_name).await?
            else {
                unreachable!();
            };
            (id, name, monitor_type)
        };

        let path = format!("/reports/summary/{id}?period={}", period.code());
        let raw: RawSummaryReportData = self.client.get(&path).await?;

        let resolved_id = [
            Some(raw.monitor_id.as_str()),
            raw.info
                .as_ref()
                .and_then(|v| find_str_in_value(v, &["monitor_id", "resource_id"]))
                .as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();

        let mut resolved_name = [
            Some(raw.monitor_name.as_str()),
            raw.resource_name.as_deref(),
            raw.display_name.as_deref(),
            raw.name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            raw.info.as_ref().and_then(|v| {
                find_str_in_value(
                    v,
                    &["resource_name", "display_name", "monitor_name", "name"],
                )
            })
        })
        .unwrap_or(name);

        let mut resolved_type = [
            Some(raw.monitor_type.as_str()),
            raw.resource_type.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.chars().all(|c| c.is_ascii_digit()))
        .map(ToOwned::to_owned)
        .or_else(|| {
            raw.info
                .as_ref()
                .and_then(|v| find_str_in_value(v, &["monitor_type", "resource_type", "type"]))
                .and_then(|s| non_numeric_type(&s))
        })
        .unwrap_or(monitor_type);

        if (resolved_name.trim().is_empty() || resolved_type.trim().is_empty())
            && let Ok(fetch) = self.load_monitors_core(false, false).await
            && let Some(m) = fetch.data.iter().find(|m| m.monitor_id == resolved_id)
        {
            if resolved_name.trim().is_empty() {
                resolved_name = m.name.clone();
            }
            if resolved_type.trim().is_empty() {
                resolved_type = m.monitor_type.clone();
            }
        }

        let availability_pct = raw
            .availability_percentage
            .or(raw.availability_pct)
            .or_else(|| {
                raw.availability_details.as_ref().and_then(|v| {
                    find_f64_in_value(v, &["availability_percentage", "availability_pct"])
                })
            })
            .or_else(|| {
                raw.summary_details.as_ref().and_then(|v| {
                    find_f64_in_value(v, &["availability_percentage", "availability_pct"])
                })
            })
            .or_else(|| {
                raw.info.as_ref().and_then(|v| {
                    find_f64_in_value(v, &["availability_percentage", "availability_pct"])
                })
            })
            .unwrap_or(100.0);

        let downtime_duration = raw
            .downtime_duration
            .or_else(|| {
                raw.availability_details.as_ref().and_then(|v| {
                    find_str_in_value(v, &["downtime_duration", "downtime", "total_downtime"])
                })
            })
            .or_else(|| {
                raw.summary_details.as_ref().and_then(|v| {
                    find_str_in_value(v, &["downtime_duration", "downtime", "total_downtime"])
                })
            })
            .or_else(|| {
                raw.info.as_ref().and_then(|v| {
                    find_str_in_value(v, &["downtime_duration", "downtime", "total_downtime"])
                })
            })
            .unwrap_or_else(|| "0s".to_string());

        let outage_count = raw
            .outage_count
            .or_else(|| {
                raw.availability_details.as_ref().and_then(|v| {
                    find_u32_in_value(v, &["outage_count", "total_outages", "down_count"])
                })
            })
            .or_else(|| {
                raw.summary_details.as_ref().and_then(|v| {
                    find_u32_in_value(v, &["outage_count", "total_outages", "down_count"])
                })
            })
            .or_else(|| {
                raw.info.as_ref().and_then(|v| {
                    find_u32_in_value(v, &["outage_count", "total_outages", "down_count"])
                })
            })
            .unwrap_or(0);

        let (perf_min, perf_avg, perf_max, perf_latest, _) =
            extract_stats_from_summary_details(raw.performance_details.as_ref());
        let (sum_min, sum_avg, sum_max, sum_latest, _) =
            extract_stats_from_summary_details(raw.summary_details.as_ref());

        let avg_rt = raw
            .avg_response_time_ms
            .or(raw.avg_response_time)
            .or(raw.average_response_time)
            .or(raw.response_time)
            .or(perf_avg)
            .or(perf_latest)
            .or(sum_avg)
            .or(sum_latest);
        let min_rt = raw
            .min_response_time_ms
            .or(raw.min_response_time)
            .or(perf_min)
            .or(sum_min);
        let max_rt = raw
            .max_response_time_ms
            .or(raw.max_response_time)
            .or(perf_max)
            .or(sum_max);

        Ok(SummaryReport {
            monitor_id: resolved_id,
            monitor_name: resolved_name,
            monitor_type: resolved_type,
            period: period.as_label(),
            availability_pct,
            downtime_duration,
            outage_count,
            avg_response_time_ms: avg_rt,
            min_response_time_ms: min_rt,
            max_response_time_ms: max_rt,
        })
    }

    /// Fetches recent poll check logs for a single monitor (defaults `date` to today `YYYY-MM-DD`).
    pub async fn get_poll_logs(
        &self,
        monitor_id_or_name: &str,
        date: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PollLogRecord>, AppError> {
        let trimmed = monitor_id_or_name.trim();
        if is_numeric_id(trimmed) {
            return self.get_poll_logs_by_id(trimmed, "", date, limit).await;
        }
        let TargetKind::Monitor { id, name, .. } =
            self.resolve_monitor_target(monitor_id_or_name).await?
        else {
            unreachable!();
        };
        self.get_poll_logs_by_id(&id, &name, date, limit).await
    }

    async fn get_poll_logs_by_id(
        &self,
        id: &str,
        name: &str,
        date: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PollLogRecord>, AppError> {
        let resolved_date = match date.map(str::trim).filter(|s| !s.is_empty()) {
            Some(d) => {
                NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| {
                    AppError::InvalidArgument(format!(
                        "Invalid date '{d}'. Expected YYYY-MM-DD format."
                    ))
                })?;
                d.to_string()
            }
            None => Local::now().format("%Y-%m-%d").to_string(),
        };

        let path = format!("/reports/log_reports/{id}?date={resolved_date}");
        let raw_val: Value = self.client.get(&path).await?;

        let (default_id, mut default_name, raw_items): (String, String, Vec<RawPollLogItem>) =
            if raw_val.is_array() {
                let items: Vec<RawPollLogItem> = serde_json::from_value(raw_val)?;
                (id.to_string(), name.to_string(), items)
            } else {
                let raw: RawPollLogReportData = serde_json::from_value(raw_val)?;
                let def_id = raw.monitor_id.unwrap_or_else(|| id.to_string());
                let def_name = raw
                    .monitor_name
                    .or(raw.resource_name)
                    .or(raw.display_name)
                    .unwrap_or_else(|| name.to_string());
                let items = if !raw.logs.is_empty() {
                    raw.logs
                } else if !raw.log_details.is_empty() {
                    raw.log_details
                } else {
                    raw.report
                };
                (def_id, def_name, items)
            };

        if default_name.trim().is_empty()
            && let Ok(fetch) = self.load_monitors_core(false, false).await
            && let Some(m) = fetch.data.iter().find(|m| m.monitor_id == default_id)
        {
            default_name = m.name.clone();
        }

        let needs_loc_lookup = raw_items.iter().any(|item| {
            let direct_empty = [
                Some(item.location.as_str()),
                item.location_name.as_deref(),
                item.loc_name.as_deref(),
            ]
            .into_iter()
            .flatten()
            .map(str::trim)
            .all(str::is_empty);
            direct_empty
                && item
                    .location_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty())
        });
        let location_map = if needs_loc_lookup {
            self.load_location_map().await
        } else {
            HashMap::new()
        };

        let mut logs: Vec<PollLogRecord> = raw_items
            .into_iter()
            .map(|item| {
                let ts = [
                    Some(item.timestamp.as_str()),
                    item.checked_time.as_deref(),
                    item.polled_time.as_deref(),
                    item.collection_time.as_deref(),
                ]
                .into_iter()
                .flatten()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .to_string();

                let direct_loc = [
                    Some(item.location.as_str()),
                    item.location_name.as_deref(),
                    item.loc_name.as_deref(),
                ]
                .into_iter()
                .flatten()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .map(ToOwned::to_owned);

                let loc = direct_loc
                    .or_else(|| {
                        item.location_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|lid| {
                                location_map
                                    .get(lid)
                                    .cloned()
                                    .unwrap_or_else(|| format!("Location #{lid}"))
                            })
                    })
                    .unwrap_or_default();

                PollLogRecord {
                    timestamp: ts,
                    monitor_id: item.monitor_id.unwrap_or_else(|| default_id.clone()),
                    monitor_name: item.monitor_name.unwrap_or_else(|| default_name.clone()),
                    location: loc,
                    status: parse_poll_log_status(&item.status),
                    response_time_ms: item.response_time_ms.or(item.response_time),
                    detail: item
                        .detail
                        .or(item.reason)
                        .or(item.status_message)
                        .unwrap_or_else(|| "OK".to_string()),
                }
            })
            .collect();

        logs.truncate(limit.max(1));
        Ok(logs)
    }

    /// Parallel NOC triage composite: fetches overview + percentiles/outliers, failing monitors,
    /// slowest monitors, and latest events concurrently while hitting `/current_status` at most once.
    pub async fn get_triage_snapshot(
        &self,
        limit: Option<usize>,
        events_limit: Option<usize>,
        refresh: Option<bool>,
    ) -> Result<TriageSnapshot, AppError> {
        let mon_limit = limit.unwrap_or(10).max(1);
        let ev_limit = events_limit.unwrap_or(5).max(1);
        let force_refresh = refresh.unwrap_or(false);
        if force_refresh {
            self.invalidate_cache().await;
        }
        let cache_hit = !force_refresh && self.is_current_status_fresh().await;

        let failing_filter = MonitorFilter {
            only_issues: true,
            ..Default::default()
        };
        let default_mon_filter = MonitorFilter::default();
        let default_ev_filter = EventFilter::default();

        let (overview_res, failing_res, slow_res, events_res) = tokio::join!(
            self.get_dashboard_overview(false, None, Some(false)),
            self.list_monitors(
                &failing_filter,
                MonitorSortField::ResponseTime,
                SortOrder::Desc,
                1,
                mon_limit,
                Some(false),
            ),
            self.list_monitors(
                &default_mon_filter,
                MonitorSortField::ResponseTime,
                SortOrder::Desc,
                1,
                mon_limit,
                Some(false),
            ),
            self.list_events(
                &default_ev_filter,
                EventSortField::Time,
                SortOrder::Desc,
                1,
                ev_limit,
                Some(false),
            ),
        );

        let mut overview = overview_res?;
        overview.cache_hit = cache_hit;
        let fetched_at = overview
            .fetched_at
            .clone()
            .unwrap_or_else(|| Utc::now().to_rfc3339());
        overview.fetched_at = Some(fetched_at.clone());

        let failing_monitors = failing_res?.items;
        let slowest_monitors = slow_res?.items;
        let latest_events = events_res?.items;

        Ok(TriageSnapshot {
            overview,
            failing_monitors,
            slowest_monitors,
            latest_events,
            cache_hit,
            fetched_at,
        })
    }

    /// Parallel root-cause monitor timeline: concurrently fetches monitor configuration details,
    /// monitor-scoped events, outage history, and recent poll logs via `tokio::join!`.
    /// Partial sub-endpoint failures are captured in `warnings` without failing the call.
    pub async fn get_monitor_timeline(
        &self,
        id_or_name: &str,
        period: ReportPeriod,
        logs_limit: usize,
        date: Option<&str>,
        refresh: Option<bool>,
    ) -> Result<MonitorTimeline, AppError> {
        let fetch = self
            .load_monitors_core(refresh.unwrap_or(false), false)
            .await?;
        let mut summary = find_monitor(&fetch.data, id_or_name)?.clone();

        let monitor_id = summary.monitor_id.clone();
        let monitor_name = summary.name.clone();
        let detail_path = format!("/monitors/{monitor_id}");
        let ev_filter = EventFilter {
            monitor: Some(monitor_id.clone()),
            period: Some(period),
            ..Default::default()
        };

        let (cfg_res, events_res, outages_res, logs_res) = tokio::join!(
            self.client.get::<RawMonitorConfig>(&detail_path),
            self.list_events(
                &ev_filter,
                EventSortField::Time,
                SortOrder::Desc,
                1,
                25,
                Some(false)
            ),
            self.fetch_outages_for_monitor(&monitor_id, &monitor_name, Some(period)),
            self.get_poll_logs_by_id(&monitor_id, &monitor_name, date, logs_limit.max(1)),
        );

        let mut warnings = Vec::new();
        let detail = match cfg_res {
            Ok(raw_cfg) => {
                if summary.target.is_none() {
                    summary.target = raw_cfg.resolve_target();
                }
                Some(build_monitor_detail(summary.clone(), raw_cfg))
            }
            Err(err) => {
                warnings.push(format!("monitor_detail: {err}"));
                None
            }
        };

        let events = match events_res {
            Ok(page) => page.items,
            Err(err) => {
                warnings.push(format!("events: {err}"));
                Vec::new()
            }
        };

        let outages = match outages_res {
            Ok(rows) => rows,
            Err(err) => {
                warnings.push(format!("outages: {err}"));
                Vec::new()
            }
        };

        let poll_logs = match logs_res {
            Ok(rows) => rows,
            Err(err) => {
                warnings.push(format!("poll_logs: {err}"));
                Vec::new()
            }
        };

        Ok(MonitorTimeline {
            monitor_id,
            monitor_name,
            summary,
            detail,
            period: period.as_label(),
            events,
            outages,
            poll_logs,
            warnings,
            cache_hit: fetch.cache_hit,
            fetched_at: fetch.fetched_at.to_rfc3339(),
        })
    }

    // -----------------------------------------------------------------------
    // Internal enrichment & resolution helpers
    // -----------------------------------------------------------------------

    async fn is_current_status_fresh(&self) -> bool {
        let guard = self.cache.read().await;
        guard
            .current_status
            .as_ref()
            .is_some_and(|e| e.monotonic.elapsed() < self.cache_ttl)
    }

    async fn fetch_current_status(
        &self,
        refresh: bool,
    ) -> Result<CacheFetch<Arc<RawCurrentStatusData>>, AppError> {
        if !refresh {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .current_status
                .as_ref()
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                let fetch = CacheFetch {
                    data: entry.value.clone(),
                    cache_hit: true,
                    fetched_at: entry.fetched_at,
                };
                drop(guard);
                *self.last_fetch_meta.write().await = Some(CacheMetadata {
                    cache_hit: true,
                    fetched_at: fetch.fetched_at,
                });
                return Ok(fetch);
            }
        }

        let _inflight = self.status_inflight.lock().await;
        if !refresh {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .current_status
                .as_ref()
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                let fetch = CacheFetch {
                    data: entry.value.clone(),
                    cache_hit: true,
                    fetched_at: entry.fetched_at,
                };
                drop(guard);
                *self.last_fetch_meta.write().await = Some(CacheMetadata {
                    cache_hit: true,
                    fetched_at: fetch.fetched_at,
                });
                return Ok(fetch);
            }
            drop(guard);

            if let Some((value, fetched_at)) =
                self.client.read_fleet_disk_cache::<RawCurrentStatusData>(
                    "current_status",
                    FLEET_DISK_CACHE_TTL_SECS,
                )
            {
                let value = Arc::new(value);
                {
                    let mut guard = self.cache.write().await;
                    guard.current_status = Some(CachedEntry {
                        value: value.clone(),
                        fetched_at,
                        monotonic: Instant::now(),
                    });
                }
                *self.last_fetch_meta.write().await = Some(CacheMetadata {
                    cache_hit: true,
                    fetched_at,
                });
                return Ok(CacheFetch {
                    data: value,
                    cache_hit: true,
                    fetched_at,
                });
            }
        }

        if refresh {
            self.client
                .invalidate_response_cache_key("/current_status?locations_required=false")
                .await;
        }
        let value: RawCurrentStatusData = self
            .client
            .get("/current_status?locations_required=false")
            .await?;
        let fetched_at = Utc::now();
        self.client
            .write_fleet_disk_cache("current_status", &value, fetched_at);
        let value = Arc::new(value);
        {
            let mut guard = self.cache.write().await;
            guard.current_status = Some(CachedEntry {
                value: value.clone(),
                fetched_at,
                monotonic: Instant::now(),
            });
        }
        *self.last_fetch_meta.write().await = Some(CacheMetadata {
            cache_hit: false,
            fetched_at,
        });
        Ok(CacheFetch {
            data: value,
            cache_hit: false,
            fetched_at,
        })
    }

    async fn fetch_current_status_slim(
        &self,
        refresh: bool,
    ) -> Result<CacheFetch<Arc<RawCurrentStatusData>>, AppError> {
        if !refresh {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .current_status_slim
                .as_ref()
                .or(guard.current_status.as_ref())
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                let fetch = CacheFetch {
                    data: entry.value.clone(),
                    cache_hit: true,
                    fetched_at: entry.fetched_at,
                };
                drop(guard);
                *self.last_fetch_meta.write().await = Some(CacheMetadata {
                    cache_hit: true,
                    fetched_at: fetch.fetched_at,
                });
                return Ok(fetch);
            }
        }

        let _inflight = self.status_inflight.lock().await;
        if !refresh {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .current_status_slim
                .as_ref()
                .or(guard.current_status.as_ref())
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                let fetch = CacheFetch {
                    data: entry.value.clone(),
                    cache_hit: true,
                    fetched_at: entry.fetched_at,
                };
                drop(guard);
                *self.last_fetch_meta.write().await = Some(CacheMetadata {
                    cache_hit: true,
                    fetched_at: fetch.fetched_at,
                });
                return Ok(fetch);
            }
            drop(guard);

            if let Some((value, fetched_at)) = self
                .client
                .read_fleet_disk_cache::<RawCurrentStatusData>(
                    "current_status_slim",
                    FLEET_DISK_CACHE_TTL_SECS,
                )
                .or_else(|| {
                    self.client.read_fleet_disk_cache::<RawCurrentStatusData>(
                        "current_status",
                        FLEET_DISK_CACHE_TTL_SECS,
                    )
                })
            {
                let value = Arc::new(value);
                {
                    let mut guard = self.cache.write().await;
                    guard.current_status_slim = Some(CachedEntry {
                        value: value.clone(),
                        fetched_at,
                        monotonic: Instant::now(),
                    });
                }
                *self.last_fetch_meta.write().await = Some(CacheMetadata {
                    cache_hit: true,
                    fetched_at,
                });
                return Ok(CacheFetch {
                    data: value,
                    cache_hit: true,
                    fetched_at,
                });
            }
        }

        if refresh {
            self.client
                .invalidate_response_cache_key(
                    "/current_status?locations_required=false&group_required=false",
                )
                .await;
        }
        let value: RawCurrentStatusData = self
            .client
            .get("/current_status?locations_required=false&group_required=false")
            .await?;
        let fetched_at = Utc::now();
        self.client
            .write_fleet_disk_cache("current_status_slim", &value, fetched_at);
        let value = Arc::new(value);
        {
            let mut guard = self.cache.write().await;
            guard.current_status_slim = Some(CachedEntry {
                value: value.clone(),
                fetched_at,
                monotonic: Instant::now(),
            });
        }
        *self.last_fetch_meta.write().await = Some(CacheMetadata {
            cache_hit: false,
            fetched_at,
        });
        Ok(CacheFetch {
            data: value,
            cache_hit: false,
            fetched_at,
        })
    }

    async fn peek_cached_groups_map(&self) -> HashMap<String, String> {
        {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .monitor_groups
                .as_ref()
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                return entry
                    .value
                    .iter()
                    .map(|g| (g.group_id.clone(), g.display_name.clone()))
                    .collect();
            }
        }
        if let Some((groups, _)) = self.client.read_fleet_disk_cache::<Vec<RawMonitorGroup>>(
            "monitor_groups",
            FLEET_DISK_CACHE_TTL_SECS,
        ) {
            return groups
                .into_iter()
                .map(|g| (g.group_id, g.display_name))
                .collect();
        }
        HashMap::new()
    }

    async fn fetch_monitor_groups(
        &self,
        refresh: bool,
    ) -> Result<CacheFetch<Arc<Vec<RawMonitorGroup>>>, AppError> {
        if !refresh {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .monitor_groups
                .as_ref()
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                return Ok(CacheFetch {
                    data: entry.value.clone(),
                    cache_hit: true,
                    fetched_at: entry.fetched_at,
                });
            }
        }

        let _inflight = self.groups_inflight.lock().await;
        if !refresh {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .monitor_groups
                .as_ref()
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                return Ok(CacheFetch {
                    data: entry.value.clone(),
                    cache_hit: true,
                    fetched_at: entry.fetched_at,
                });
            }
            drop(guard);

            if let Some((value, fetched_at)) =
                self.client.read_fleet_disk_cache::<Vec<RawMonitorGroup>>(
                    "monitor_groups",
                    FLEET_DISK_CACHE_TTL_SECS,
                )
            {
                let value = Arc::new(value);
                let mut guard = self.cache.write().await;
                guard.monitor_groups = Some(CachedEntry {
                    value: value.clone(),
                    fetched_at,
                    monotonic: Instant::now(),
                });
                return Ok(CacheFetch {
                    data: value,
                    cache_hit: true,
                    fetched_at,
                });
            }
        }

        if refresh {
            self.client
                .invalidate_response_cache_key("/monitor_groups")
                .await;
        }
        let value: Vec<RawMonitorGroup> = self.client.get("/monitor_groups").await?;
        let fetched_at = Utc::now();
        self.client
            .write_fleet_disk_cache("monitor_groups", &value, fetched_at);
        let value = Arc::new(value);
        {
            let mut guard = self.cache.write().await;
            guard.monitor_groups = Some(CachedEntry {
                value: value.clone(),
                fetched_at,
                monotonic: Instant::now(),
            });
        }
        Ok(CacheFetch {
            data: value,
            cache_hit: false,
            fetched_at,
        })
    }

    pub(crate) async fn load_enriched_monitors_cached(
        &self,
        refresh: bool,
    ) -> Result<(Arc<Vec<MonitorRecord>>, bool, DateTime<Utc>), AppError> {
        let fetch = self.load_enriched_monitors_with_meta(refresh).await?;
        Ok((fetch.data, fetch.cache_hit, fetch.fetched_at))
    }

    async fn load_enriched_monitors(
        &self,
        refresh: bool,
    ) -> Result<Arc<Vec<MonitorRecord>>, AppError> {
        self.load_enriched_monitors_with_meta(refresh)
            .await
            .map(|f| f.data)
    }

    async fn load_enriched_monitors_with_meta(
        &self,
        refresh: bool,
    ) -> Result<CacheFetch<Arc<Vec<MonitorRecord>>>, AppError> {
        self.load_monitors_core(refresh, true).await
    }

    fn clear_monitors_memo(&self) {
        if let Ok(mut memo) = self.monitors_memo.lock() {
            *memo = None;
        }
        if let Ok(mut memo) = self.flatten_memo.lock() {
            memo.clear();
        }
    }

    /// `flatten_current_status` for a cached payload, computed once per payload.
    /// Keeps at most the full and the slim payload's results, and drops results whose
    /// payload the TTL cache has already released.
    fn flattened(&self, status: &Arc<RawCurrentStatusData>) -> Arc<FlatStatus> {
        if let Ok(mut memo) = self.flatten_memo.lock() {
            memo.retain(|m| m.status.strong_count() > 0);
            if let Some(hit) = memo.iter().find(|m| same_arc(&m.status, status)) {
                return Arc::clone(&hit.flat);
            }
            let flat = Arc::new(flatten_current_status(status));
            if memo.len() >= 2 {
                memo.remove(0);
            }
            memo.push(FlattenMemo {
                status: Arc::downgrade(status),
                flat: Arc::clone(&flat),
            });
            return flat;
        }
        Arc::new(flatten_current_status(status))
    }

    /// Returns the memoized monitor list when it was built from exactly these cached inputs.
    fn memo_lookup(
        &self,
        status: &Arc<RawCurrentStatusData>,
        meta: Option<&Arc<Vec<RawMonitorConfig>>>,
        include_groups_api: bool,
    ) -> Option<(Arc<Vec<MonitorRecord>>, bool)> {
        let memo = self.monitors_memo.lock().ok()?;
        let memo = memo.as_ref()?;
        if memo.include_groups_api != include_groups_api
            || !same_arc(&memo.status, status)
            || !same_opt_arc(memo.meta.as_ref(), meta)
        {
            return None;
        }
        Some((Arc::clone(&memo.records), memo.groups.is_some()))
    }

    async fn load_monitors_core(
        &self,
        refresh: bool,
        include_groups_api: bool,
    ) -> Result<CacheFetch<Arc<Vec<MonitorRecord>>>, AppError> {
        let (status_res, meta_res) = tokio::join!(
            self.fetch_current_status(refresh),
            self.client.get_monitors_metadata_shared(),
        );
        let status_fetch = status_res?;
        let meta_arc = match meta_res {
            Ok(list) => Some(list),
            Err(err) => {
                tracing::debug!(
                    error = %err,
                    "Skipping /monitors metadata enrichment; returning /current_status data"
                );
                None
            }
        };

        // Same inputs as the last build: reuse it. When that build consulted /monitor_groups,
        // fetch it again (same request pattern as before) and reuse only if it is unchanged.
        if let Some((records, used_groups)) =
            self.memo_lookup(&status_fetch.data, meta_arc.as_ref(), include_groups_api)
        {
            let reuse = if used_groups {
                let groups = self.fetch_monitor_groups_logged(refresh).await;
                let memo = self.monitors_memo.lock().ok();
                memo.as_ref()
                    .and_then(|m| m.as_ref())
                    .is_some_and(|m| same_opt_arc(m.groups.as_ref(), groups.as_ref()))
            } else {
                true
            };
            if reuse {
                return Ok(CacheFetch {
                    data: records,
                    cache_hit: status_fetch.cache_hit,
                    fetched_at: status_fetch.fetched_at,
                });
            }
        }

        let (flattened, inline_groups) = flatten_current_status(&status_fetch.data);

        let metadata_map: HashMap<&str, &RawMonitorConfig> = match &meta_arc {
            Some(list) => list.iter().map(|m| (m.monitor_id.as_str(), m)).collect(),
            None => HashMap::new(),
        };

        // Only fetch /monitor_groups when explicitly requested AND any monitor references
        // a group_id not already mapped by inline `monitor_groups` in /current_status.
        let mut merged_groups = inline_groups;
        let mut groups_used: Option<Option<Arc<Vec<RawMonitorGroup>>>> = None;
        if include_groups_api {
            let needs_groups_api = flattened.iter().any(|raw| {
                let gids = if !raw.group_ids.is_empty() {
                    &raw.group_ids
                } else if !raw.monitor_groups.is_empty() {
                    &raw.monitor_groups
                } else if let Some(cfg) = metadata_map.get(raw.monitor_id.as_str()) {
                    &cfg.monitor_groups
                } else {
                    return false;
                };
                gids.iter().any(|gid| !merged_groups.contains_key(gid))
            });
            if needs_groups_api {
                let groups = self.fetch_monitor_groups_logged(refresh).await;
                if let Some(list) = &groups {
                    for g in list.iter() {
                        merged_groups.insert(g.group_id.clone(), g.display_name.clone());
                    }
                }
                groups_used = Some(groups);
            }
        }

        let mut records = Vec::with_capacity(flattened.len());
        for raw in flattened {
            let status = MonitorStatus::from_code(raw.status);
            let mut group_ids = if !raw.group_ids.is_empty() {
                raw.group_ids
            } else {
                raw.monitor_groups
            };

            let meta = metadata_map.get(raw.monitor_id.as_str()).copied();
            if group_ids.is_empty()
                && let Some(cfg) = meta
            {
                group_ids = cfg.monitor_groups.clone();
            }

            let group_names: Vec<String> = group_ids
                .iter()
                .map(|gid| {
                    merged_groups
                        .get(gid)
                        .cloned()
                        .unwrap_or_else(|| gid.clone())
                })
                .collect();

            let target = meta.and_then(RawMonitorConfig::resolve_target);

            records.push(MonitorRecord {
                monitor_id: raw.monitor_id,
                name: raw.name,
                monitor_type: raw.monitor_type,
                status,
                status_code: raw.status,
                response_time_ms: raw.attribute_value.or(raw.response_time),
                last_polled: raw.last_polled_time.or(raw.last_polled),
                duration: raw.duration.or(raw.down_duration),
                group_ids,
                group_names,
                outage_reason: raw.outage_reason.or(raw.down_reason),
                target,
            });
        }
        drop(metadata_map);

        let records = Arc::new(records);
        if let Ok(mut memo) = self.monitors_memo.lock() {
            *memo = Some(MonitorsMemo {
                status: Arc::downgrade(&status_fetch.data),
                meta: meta_arc.as_ref().map(Arc::downgrade),
                include_groups_api,
                groups: groups_used.map(|g| match g {
                    Some(arc) => Arc::downgrade(&arc),
                    // Sentinel that never matches a live Arc: forces a rebuild next time.
                    None => Weak::new(),
                }),
                records: Arc::clone(&records),
            });
        }

        Ok(CacheFetch {
            data: records,
            cache_hit: status_fetch.cache_hit,
            fetched_at: status_fetch.fetched_at,
        })
    }

    /// `fetch_monitor_groups` with the same debug log `load_groups_map` emits on failure.
    async fn fetch_monitor_groups_logged(
        &self,
        refresh: bool,
    ) -> Option<Arc<Vec<RawMonitorGroup>>> {
        match self.fetch_monitor_groups(refresh).await {
            Ok(groups) => Some(groups.data),
            Err(err) => {
                tracing::debug!(error = %err, "Failed to load /monitor_groups map");
                None
            }
        }
    }

    async fn load_groups_map(&self, refresh: bool) -> HashMap<String, String> {
        match self.fetch_monitor_groups(refresh).await {
            Ok(groups) => groups
                .data
                .iter()
                .map(|g| (g.group_id.clone(), g.display_name.clone()))
                .collect(),
            Err(err) => {
                tracing::debug!(error = %err, "Failed to load /monitor_groups map");
                HashMap::new()
            }
        }
    }

    async fn load_location_map(&self) -> HashMap<String, String> {
        {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .location_names
                .as_ref()
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                return entry.value.clone();
            }
        }

        let _inflight = self.locations_inflight.lock().await;
        {
            let guard = self.cache.read().await;
            if let Some(entry) = guard
                .location_names
                .as_ref()
                .filter(|e| e.monotonic.elapsed() < self.cache_ttl)
            {
                return entry.value.clone();
            }
        }

        let mut map = HashMap::new();
        for path in ["/location_template", "/locations", "/location_profiles"] {
            match self.client.get::<Value>(path).await {
                Ok(val) => {
                    collect_location_names_from_value(&val, &mut map);
                    if !map.is_empty() {
                        break;
                    }
                }
                Err(err) => {
                    tracing::debug!(path = path, error = %err, "Location lookup endpoint unavailable");
                }
            }
        }

        let mut guard = self.cache.write().await;
        guard.location_names = Some(CachedEntry {
            value: map.clone(),
            fetched_at: Utc::now(),
            monotonic: Instant::now(),
        });
        map
    }

    async fn fetch_outages_for_monitor(
        &self,
        monitor_id: &str,
        monitor_name: &str,
        period: Option<ReportPeriod>,
    ) -> Result<Vec<OutageRecord>, AppError> {
        let path = match period {
            Some(p) => format!("/reports/outage/{monitor_id}?period={}", p.code()),
            None => format!("/reports/outage/{monitor_id}"),
        };

        let raw: RawOutageReportData = self.client.get(&path).await?;
        let default_id = raw.monitor_id.unwrap_or_else(|| monitor_id.to_string());
        let default_name = raw.monitor_name.unwrap_or_else(|| monitor_name.to_string());

        Ok(raw
            .outages
            .into_iter()
            .map(|o| {
                let duration_secs = o.duration_secs.unwrap_or(0);
                let duration_human = o
                    .duration
                    .unwrap_or_else(|| format_duration_secs(duration_secs));
                let status = o.status.unwrap_or_else(|| {
                    if o.end_time.is_none() {
                        "Ongoing".to_string()
                    } else {
                        "Resolved".to_string()
                    }
                });

                OutageRecord {
                    outage_id: o.outage_id,
                    monitor_id: o.monitor_id.unwrap_or_else(|| default_id.clone()),
                    monitor_name: o.monitor_name.unwrap_or_else(|| default_name.clone()),
                    start_time: o.start_time,
                    end_time: o.end_time,
                    duration_secs,
                    duration_human,
                    reason: o.reason,
                    status,
                }
            })
            .collect())
    }

    async fn resolve_target(&self, target: &str) -> Result<TargetKind, AppError> {
        let needle = target.trim().to_ascii_lowercase();

        // Check monitors and inline groups from /current_status first so single-monitor
        // and active-group reports do NOT issue an unnecessary /monitor_groups request.
        let monitors = self.load_monitors_core(false, false).await?.data;
        if let Ok(m) = find_monitor(&monitors, target) {
            return Ok(TargetKind::Monitor {
                id: m.monitor_id.clone(),
                name: m.name.clone(),
                monitor_type: m.monitor_type.clone(),
            });
        }

        if let Ok(fetch) = self.fetch_current_status(false).await {
            let flat = self.flattened(&fetch.data);
            let inline_groups = &flat.1;
            if let Some((gid, gname)) = inline_groups.iter().find(|(id, name)| {
                id.eq_ignore_ascii_case(&needle) || name.eq_ignore_ascii_case(&needle)
            }) {
                return Ok(TargetKind::Group {
                    id: gid.clone(),
                    name: gname.clone(),
                });
            }
        }

        let groups = self.load_groups_map(false).await;
        if let Some((gid, gname)) = groups.iter().find(|(id, name)| {
            id.eq_ignore_ascii_case(&needle) || name.eq_ignore_ascii_case(&needle)
        }) {
            return Ok(TargetKind::Group {
                id: gid.clone(),
                name: gname.clone(),
            });
        }

        Err(AppError::ResourceNotFound(format!(
            "Monitor or group '{target}' not found"
        )))
    }

    async fn resolve_monitor_target(&self, id_or_name: &str) -> Result<TargetKind, AppError> {
        let monitors = self.load_monitors_core(false, false).await?.data;
        let m = find_monitor(&monitors, id_or_name)?;
        Ok(TargetKind::Monitor {
            id: m.monitor_id.clone(),
            name: m.name.clone(),
            monitor_type: m.monitor_type.clone(),
        })
    }
}

fn build_monitor_detail(summary: MonitorRecord, raw_cfg: RawMonitorConfig) -> MonitorDetail {
    build_monitor_detail_with_notes(summary, raw_cfg, Vec::new())
}

fn build_monitor_detail_with_notes(
    mut summary: MonitorRecord,
    raw_cfg: RawMonitorConfig,
    notes: Vec<crate::api::phase1_models::MonitorNoteRecord>,
) -> MonitorDetail {
    if summary.target.is_none() {
        summary.target = raw_cfg.resolve_target();
    }
    let raw_attributes = serde_json::to_value(&raw_cfg).unwrap_or(Value::Null);
    MonitorDetail {
        summary,
        poll_frequency_mins: raw_cfg.check_frequency,
        timeout_secs: raw_cfg.timeout,
        locations: raw_cfg.locations,
        notes,
        raw_attributes,
    }
}

pub(crate) fn build_config_only_monitor_records_sync(
    raw_cfgs: Vec<RawMonitorConfig>,
    group_map: &HashMap<String, String>,
) -> Vec<MonitorRecord> {
    let mut out = Vec::with_capacity(raw_cfgs.len());
    for cfg in raw_cfgs {
        let target = cfg.resolve_target();
        let name = cfg
            .display_name
            .clone()
            .or(cfg.name.clone())
            .unwrap_or_else(|| cfg.monitor_id.clone());
        let group_names = cfg
            .monitor_groups
            .iter()
            .map(|gid| group_map.get(gid).cloned().unwrap_or_else(|| gid.clone()))
            .collect();
        out.push(MonitorRecord {
            monitor_id: cfg.monitor_id,
            name,
            monitor_type: cfg.monitor_type.unwrap_or_else(|| "UNKNOWN".to_string()),
            status: MonitorStatus::Unknown(-1),
            status_code: -1,
            response_time_ms: None,
            last_polled: None,
            duration: None,
            group_ids: cfg.monitor_groups,
            group_names,
            outage_reason: None,
            target,
        });
    }
    out
}

pub(crate) fn build_enriched_monitor_records_sync(
    current: &RawCurrentStatusData,
    raw_cfgs: Option<&[RawMonitorConfig]>,
    extra_groups: Option<&HashMap<String, String>>,
) -> Vec<MonitorRecord> {
    let (flattened, mut merged_groups) = flatten_current_status(current);
    if let Some(g) = extra_groups {
        for (gid, gname) in g {
            merged_groups.insert(gid.clone(), gname.clone());
        }
    }
    let metadata_map: HashMap<&str, &RawMonitorConfig> = raw_cfgs
        .map(|list| list.iter().map(|m| (m.monitor_id.as_str(), m)).collect())
        .unwrap_or_default();

    let mut records = Vec::with_capacity(flattened.len());
    for raw in flattened {
        let status = MonitorStatus::from_code(raw.status);
        let mut group_ids = if !raw.group_ids.is_empty() {
            raw.group_ids
        } else {
            raw.monitor_groups
        };

        let meta = metadata_map.get(raw.monitor_id.as_str()).copied();
        if group_ids.is_empty()
            && let Some(cfg) = meta
        {
            group_ids = cfg.monitor_groups.clone();
        }

        let group_names: Vec<String> = group_ids
            .iter()
            .map(|gid| {
                merged_groups
                    .get(gid)
                    .cloned()
                    .unwrap_or_else(|| gid.clone())
            })
            .collect();

        let target = meta.and_then(RawMonitorConfig::resolve_target);

        records.push(MonitorRecord {
            monitor_id: raw.monitor_id,
            name: raw.name,
            monitor_type: raw.monitor_type,
            status,
            status_code: raw.status,
            response_time_ms: raw.attribute_value.or(raw.response_time),
            last_polled: raw.last_polled_time.or(raw.last_polled),
            duration: raw.duration.or(raw.down_duration),
            group_ids,
            group_names,
            outage_reason: raw.outage_reason.or(raw.down_reason),
            target,
        });
    }
    records
}

pub(crate) fn build_monitor_groups_sync(
    current: &RawCurrentStatusData,
    groups_opt: Option<&[RawMonitorGroup]>,
) -> Vec<MonitorGroupRecord> {
    let (flattened, inline_groups) = flatten_current_status(current);
    build_monitor_groups_from_flat(&flattened, &inline_groups, groups_opt)
}

fn build_monitor_groups_from_flat(
    flattened: &[RawCurrentStatusMonitor],
    inline_groups: &HashMap<String, String>,
    groups_opt: Option<&[RawMonitorGroup]>,
) -> Vec<MonitorGroupRecord> {
    let inline_list: Vec<RawMonitorGroup>;
    let groups: &[RawMonitorGroup] = match groups_opt {
        Some(g) => g,
        None => {
            inline_list = inline_groups
                .iter()
                .map(|(gid, name)| RawMonitorGroup {
                    group_id: gid.clone(),
                    display_name: name.clone(),
                    description: None,
                    monitors: Vec::new(),
                })
                .collect();
            &inline_list
        }
    };

    let monitor_map: HashMap<&str, &RawCurrentStatusMonitor> = flattened
        .iter()
        .map(|m| (m.monitor_id.as_str(), m))
        .collect();

    // One pass over the fleet: group id -> ids of monitors that reference it (via `group_ids`
    // or `monitor_groups`). Replaces a full fleet scan per group.
    let mut members_by_group: HashMap<&str, Vec<&str>> = HashMap::new();
    for m in flattened {
        for gid in m.group_ids.iter().chain(m.monitor_groups.iter()) {
            members_by_group
                .entry(gid.as_str())
                .or_default()
                .push(m.monitor_id.as_str());
        }
    }

    let mut records = Vec::with_capacity(groups.len());
    for group in groups {
        let mut member_ids: HashSet<&str> = group.monitors.iter().map(String::as_str).collect();
        if let Some(ids) = members_by_group.get(group.group_id.as_str()) {
            member_ids.extend(ids.iter().copied());
        }

        let mut up = 0usize;
        let mut down = 0usize;
        let mut trouble = 0usize;
        let mut critical = 0usize;
        let mut maintenance = 0usize;

        for mid in &member_ids {
            if let Some(m) = monitor_map.get(mid) {
                match MonitorStatus::from_code(m.status) {
                    MonitorStatus::Up => up += 1,
                    MonitorStatus::Down => down += 1,
                    MonitorStatus::Trouble => trouble += 1,
                    MonitorStatus::Critical => critical += 1,
                    MonitorStatus::Maintenance => maintenance += 1,
                    _ => {}
                }
            }
        }

        let total_monitors = member_ids.len();
        records.push(MonitorGroupRecord {
            group_id: group.group_id.clone(),
            display_name: group.display_name.clone(),
            description: group.description.clone(),
            total_monitors,
            up,
            down,
            trouble,
            critical,
            maintenance,
        });
    }
    records
}

pub(crate) fn compute_dashboard_overview_sync(
    all_monitors: &[MonitorRecord],
    only_issues: bool,
    group_id: Option<&str>,
    cache_hit: bool,
    fetched_at: DateTime<Utc>,
) -> DashboardOverview {
    let monitors: Vec<&MonitorRecord> =
        if let Some(grp_filter) = group_id.map(str::trim).filter(|s| !s.is_empty()) {
            all_monitors
                .iter()
                .filter(|m| {
                    m.group_ids
                        .iter()
                        .any(|g| g.eq_ignore_ascii_case(grp_filter))
                        || m.group_names
                            .iter()
                            .any(|g| g.eq_ignore_ascii_case(grp_filter))
                })
                .collect()
        } else {
            all_monitors.iter().collect()
        };

    let total_monitors = monitors.len();
    let mut up = 0usize;
    let mut down = 0usize;
    let mut trouble = 0usize;
    let mut critical = 0usize;
    let mut maintenance = 0usize;
    let mut suspended = 0usize;

    let mut rt_sum = 0.0f64;
    let mut response_times: Vec<f64> = Vec::with_capacity(total_monitors);

    for m in &monitors {
        match m.status {
            MonitorStatus::Up => up += 1,
            MonitorStatus::Down => down += 1,
            MonitorStatus::Trouble => trouble += 1,
            MonitorStatus::Critical => critical += 1,
            MonitorStatus::Maintenance => maintenance += 1,
            MonitorStatus::Suspended => suspended += 1,
            _ => {}
        }
        if let Some(rt) = m.response_time_ms
            && rt.is_finite()
        {
            rt_sum += rt;
            response_times.push(rt);
        }
    }

    let health_pct = if total_monitors == 0 {
        0.0
    } else {
        (up as f64 / total_monitors as f64) * 100.0
    };
    let avg_response_time_ms = if response_times.is_empty() {
        None
    } else {
        Some(rt_sum / response_times.len() as f64)
    };

    response_times.sort_by(|a, b| a.total_cmp(b));
    let p50_raw = compute_percentile(&response_times, 50.0);
    let p50_response_time_ms = p50_raw.map(round_2);
    let p95_response_time_ms = compute_percentile(&response_times, 95.0).map(round_2);
    let p99_response_time_ms = compute_percentile(&response_times, 99.0).map(round_2);

    let mut outliers: Vec<MonitorRecord> = if let Some(p50) = p50_raw {
        let threshold = 1500.0_f64.max(2.5 * p50);
        monitors
            .iter()
            .filter(|m| m.response_time_ms.is_some_and(|rt| rt > threshold))
            .map(|m| (*m).clone())
            .collect()
    } else {
        Vec::new()
    };
    sort_monitors(
        &mut outliers,
        MonitorSortField::ResponseTime,
        SortOrder::Desc,
    );

    let mut failing_monitors: Vec<MonitorRecord> = monitors
        .iter()
        .filter(|m| m.status.is_issue())
        .map(|m| (*m).clone())
        .collect();
    sort_monitors(
        &mut failing_monitors,
        MonitorSortField::Status,
        SortOrder::Asc,
    );

    let mut slowest_refs: Vec<&MonitorRecord> = monitors
        .into_iter()
        .filter(|m| m.response_time_ms.is_some() && (!only_issues || m.status.is_issue()))
        .collect();
    sort_monitors(
        &mut slowest_refs,
        MonitorSortField::ResponseTime,
        SortOrder::Desc,
    );
    let slowest_pool: Vec<MonitorRecord> = slowest_refs.into_iter().take(5).cloned().collect();

    DashboardOverview {
        total_monitors,
        up,
        down,
        trouble,
        critical,
        maintenance,
        suspended,
        health_pct,
        avg_response_time_ms,
        p50_response_time_ms,
        p95_response_time_ms,
        p99_response_time_ms,
        outliers,
        failing_monitors,
        slowest_monitors: slowest_pool,
        cache_hit,
        fetched_at: Some(fetched_at.to_rfc3339()),
    }
}

pub(crate) fn compute_dashboard_by_group_sync(
    monitors: &[MonitorRecord],
    groups: &HashMap<String, String>,
    sort_by: DashboardSortField,
    order: SortOrder,
) -> Vec<DashboardGroupSummary> {
    let mut buckets: HashMap<String, (String, DashboardAcc)> =
        HashMap::with_capacity(groups.len() + 1);
    for (gid, gname) in groups {
        buckets.insert(gid.clone(), (gname.clone(), DashboardAcc::default()));
    }

    for m in monitors {
        if m.group_ids.is_empty() {
            buckets
                .entry("ungrouped".to_string())
                .or_insert_with(|| ("Ungrouped".to_string(), DashboardAcc::default()))
                .1
                .add(m);
        } else {
            for (idx, gid) in m.group_ids.iter().enumerate() {
                if let Some(bucket) = buckets.get_mut(gid) {
                    bucket.1.add(m);
                } else {
                    let gname = groups
                        .get(gid)
                        .cloned()
                        .or_else(|| m.group_names.get(idx).cloned())
                        .unwrap_or_else(|| gid.clone());
                    let mut acc = DashboardAcc::default();
                    acc.add(m);
                    buckets.insert(gid.clone(), (gname, acc));
                }
            }
        }
    }

    let mut summaries: Vec<DashboardGroupSummary> = buckets
        .into_iter()
        .filter(|(_, (_, acc))| acc.total > 0)
        .map(|(bucket_id, (bucket_name, acc))| acc.finish(bucket_id, bucket_name))
        .collect();

    sort_dashboard_summaries(&mut summaries, sort_by, order);
    summaries
}

pub(crate) fn compute_dashboard_by_type_sync(
    monitors: &[MonitorRecord],
    sort_by: DashboardSortField,
    order: SortOrder,
) -> Vec<DashboardGroupSummary> {
    let mut buckets: HashMap<String, DashboardAcc> = HashMap::new();
    for m in monitors {
        let key = if m.monitor_type.trim().is_empty() {
            "UNKNOWN".to_string()
        } else {
            m.monitor_type.to_uppercase()
        };
        buckets.entry(key).or_default().add(m);
    }

    let mut summaries: Vec<DashboardGroupSummary> = buckets
        .into_iter()
        .map(|(ty, acc)| acc.finish(ty.clone(), ty))
        .collect();

    sort_dashboard_summaries(&mut summaries, sort_by, order);
    summaries
}

/// Computes linear-interpolated percentile (`0.0..=100.0`) from a non-empty sorted slice.
fn compute_percentile(sorted: &[f64], percentile: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let p = percentile.clamp(0.0, 100.0) / 100.0;
    let pos = p * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    Some(sorted[lo] + frac * (sorted[hi] - sorted[lo]))
}

fn round_2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round_4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

pub(crate) fn find_monitor<'a>(
    monitors: &'a [MonitorRecord],
    id_or_name: &str,
) -> Result<&'a MonitorRecord, AppError> {
    let needle = id_or_name.trim().to_ascii_lowercase();
    monitors
        .iter()
        .find(|m| {
            m.monitor_id.eq_ignore_ascii_case(&needle) || m.name.eq_ignore_ascii_case(&needle)
        })
        .ok_or_else(|| AppError::ResourceNotFound(format!("Monitor '{id_or_name}' not found")))
}

/// Running per-bucket health counters; `add` in monitor order keeps float sums identical
/// to summing a materialized bucket list.
#[derive(Default)]
struct DashboardAcc {
    total: usize,
    up: usize,
    down: usize,
    trouble: usize,
    critical: usize,
    maintenance: usize,
    rt_sum: f64,
    rt_count: usize,
}

impl DashboardAcc {
    fn add(&mut self, m: &MonitorRecord) {
        self.total += 1;
        match m.status {
            MonitorStatus::Up => self.up += 1,
            MonitorStatus::Down => self.down += 1,
            MonitorStatus::Trouble => self.trouble += 1,
            MonitorStatus::Critical => self.critical += 1,
            MonitorStatus::Maintenance => self.maintenance += 1,
            _ => {}
        }
        if let Some(rt) = m.response_time_ms {
            self.rt_sum += rt;
            self.rt_count += 1;
        }
    }

    fn finish(self, bucket_id: String, bucket_name: String) -> DashboardGroupSummary {
        let health_pct = if self.total == 0 {
            0.0
        } else {
            (self.up as f64 / self.total as f64) * 100.0
        };
        let avg_response_time_ms = if self.rt_count == 0 {
            None
        } else {
            Some(self.rt_sum / self.rt_count as f64)
        };

        DashboardGroupSummary {
            bucket_id,
            bucket_name,
            total: self.total,
            up: self.up,
            down: self.down,
            trouble: self.trouble,
            critical: self.critical,
            maintenance: self.maintenance,
            health_pct,
            avg_response_time_ms,
        }
    }
}

fn alarm_to_event(alarm: &RawAlarmRecord) -> EventRecord {
    let severity = alarm
        .severity
        .clone()
        .or_else(|| {
            alarm.status.as_ref().and_then(|v| match v {
                Value::Number(n) => n
                    .as_i64()
                    .and_then(|c| i32::try_from(c).ok())
                    .map(|c| MonitorStatus::from_code(c).label().to_string()),
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
        })
        .unwrap_or_else(|| "Trouble".to_string());

    let timestamp = alarm
        .timestamp
        .clone()
        .or_else(|| alarm.start_time.clone())
        .unwrap_or_default();

    let duration = alarm
        .duration
        .clone()
        .or_else(|| alarm.duration_secs.map(format_duration_secs));

    EventRecord {
        event_id: alarm
            .event_id
            .clone()
            .or_else(|| alarm.outage_id.clone())
            .unwrap_or_else(|| format!("ev-{}", alarm.monitor_id)),
        timestamp,
        monitor_id: alarm.monitor_id.clone(),
        monitor_name: alarm
            .monitor_name
            .clone()
            .unwrap_or_else(|| alarm.monitor_id.clone()),
        monitor_type: alarm
            .monitor_type
            .clone()
            .unwrap_or_else(|| "UNKNOWN".to_string()),
        severity,
        event_type: alarm
            .event_type
            .clone()
            .unwrap_or_else(|| "Alarm".to_string()),
        duration,
        reason: alarm.reason.clone().unwrap_or_default(),
        location: alarm.location.clone(),
    }
}

fn non_empty(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn non_numeric_type(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.chars().all(|c| c.is_ascii_digit()) {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn collect_location_names_from_value(val: &Value, out: &mut HashMap<String, String>) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                collect_location_names_from_value(item, out);
            }
        }
        Value::Object(map) => {
            let id_val = map
                .get("location_id")
                .or_else(|| map.get("loc_id"))
                .or_else(|| map.get("id"));
            let name_val = map
                .get("display_name")
                .or_else(|| map.get("location_name"))
                .or_else(|| map.get("city_name"))
                .or_else(|| map.get("profile_name"))
                .or_else(|| map.get("name"));
            if let (Some(iv), Some(nv)) = (id_val, name_val) {
                let id_str = match iv {
                    Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                };
                if let (Some(id), Some(name)) =
                    (id_str, nv.as_str().map(str::trim).filter(|s| !s.is_empty()))
                {
                    out.entry(id).or_insert_with(|| name.to_string());
                }
            }
            for sub in map.values() {
                if sub.is_array() || sub.is_object() {
                    collect_location_names_from_value(sub, out);
                }
            }
        }
        _ => {}
    }
}

fn merge_availability_items(
    info: Option<&RawAvailabilityItem>,
    summary: Option<&RawAvailabilityItem>,
    top: &RawAvailabilityItem,
) -> RawAvailabilityItem {
    let first_non_empty = |extract: fn(&RawAvailabilityItem) -> String| -> String {
        [summary, info, Some(top)]
            .into_iter()
            .flatten()
            .map(extract)
            .find(|s| !s.trim().is_empty())
            .unwrap_or_default()
    };

    let pick_opt = |extract: fn(&RawAvailabilityItem) -> Option<f64>| -> Option<f64> {
        [summary, info, Some(top)]
            .into_iter()
            .flatten()
            .find_map(extract)
    };

    RawAvailabilityItem {
        monitor_id: first_non_empty(RawAvailabilityItem::resolve_id),
        monitor_name: first_non_empty(RawAvailabilityItem::resolve_name),
        monitor_type: first_non_empty(RawAvailabilityItem::resolve_type),
        availability_percentage: pick_opt(|i| i.availability_percentage.or(i.availability_pct)),
        downtime_duration: [summary, info, Some(top)]
            .into_iter()
            .flatten()
            .find_map(|i| i.downtime_duration.clone()),
        downtime_secs: [summary, info, Some(top)]
            .into_iter()
            .flatten()
            .find_map(|i| i.downtime_secs),
        outage_count: [summary, info, Some(top)]
            .into_iter()
            .flatten()
            .find_map(|i| i.outage_count),
        mttr_secs: [summary, info, Some(top)]
            .into_iter()
            .flatten()
            .find_map(|i| i.mttr_secs),
        mtbf_secs: [summary, info, Some(top)]
            .into_iter()
            .flatten()
            .find_map(|i| i.mtbf_secs),
        ..Default::default()
    }
}

fn raw_availability_to_row(
    item: RawAvailabilityItem,
    period_label: &str,
    fallback_id: Option<&str>,
    fallback_name: Option<&str>,
    fallback_type: Option<&str>,
) -> AvailabilityReportRow {
    let mut id = item.resolve_id();
    if id.is_empty()
        && let Some(fb) = fallback_id
    {
        id = fb.to_string();
    }
    let mut name = item.resolve_name();
    if name.is_empty()
        && let Some(fb) = fallback_name
    {
        name = fb.to_string();
    }
    let mut ty = item.resolve_type();
    if ty.is_empty()
        && let Some(fb) = fallback_type
    {
        ty = fb.to_string();
    }

    let downtime_secs = item.downtime_secs.unwrap_or(0);
    let downtime_duration = item
        .downtime_duration
        .unwrap_or_else(|| format_duration_secs(downtime_secs));

    AvailabilityReportRow {
        monitor_id: id,
        monitor_name: name,
        monitor_type: ty,
        period: period_label.to_string(),
        availability_pct: item
            .availability_percentage
            .or(item.availability_pct)
            .unwrap_or(100.0),
        downtime_duration,
        downtime_secs,
        outage_count: item.outage_count.unwrap_or(0),
        mttr_secs: item.mttr_secs,
        mtbf_secs: item.mtbf_secs,
        sla_target_pct: 99.9,
        sla_breached: false,
        sla_margin_pct: 0.0,
    }
}

fn find_str_in_value(val: &Value, keys: &[&str]) -> Option<String> {
    match val {
        Value::Object(map) => {
            for k in keys {
                if let Some(v) = map.get(*k) {
                    match v {
                        Value::String(s) if !s.trim().is_empty() => {
                            return Some(s.trim().to_string());
                        }
                        Value::Number(n) => return Some(n.to_string()),
                        _ => {}
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn value_to_f64(val: &Value) -> Option<f64> {
    match val {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let trimmed = s.trim().trim_end_matches('%').trim();
            if trimmed.is_empty() || trimmed == "-" {
                None
            } else {
                trimmed.parse::<f64>().ok()
            }
        }
        _ => None,
    }
}

fn find_f64_in_value(val: &Value, keys: &[&str]) -> Option<f64> {
    match val {
        Value::Object(map) => {
            for k in keys {
                if let Some(v) = map.get(*k).and_then(value_to_f64) {
                    return Some(v);
                }
            }
            for sub in map.values() {
                if (sub.is_object() || sub.is_array())
                    && let Some(found) = find_f64_in_value(sub, keys)
                {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_f64_in_value(item, keys) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_u32_in_value(val: &Value, keys: &[&str]) -> Option<u32> {
    match val {
        Value::Object(map) => {
            for k in keys {
                if let Some(v) = map.get(*k) {
                    match v {
                        Value::Number(n) => {
                            if let Some(u) = n.as_u64().and_then(|x| u32::try_from(x).ok()) {
                                return Some(u);
                            }
                        }
                        Value::String(s) => {
                            if let Ok(u) = s.trim().parse::<u32>() {
                                return Some(u);
                            }
                        }
                        _ => {}
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn find_usize_in_value(val: &Value, keys: &[&str]) -> Option<usize> {
    find_u32_in_value(val, keys).map(|u| u as usize)
}

fn extract_stats_from_summary_details(
    val: Option<&Value>,
) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>, usize) {
    let Some(v) = val else {
        return (None, None, None, None, 0);
    };

    // Live `/reports/summary/{id}` returns `performance_details` as an array like:
    // `[{"attribute_label":"Response Time (ms)","attribute_name":"RESPONSETIME","attribute_value":342.0}]`
    let target_val = if let Value::Array(arr) = v {
        arr.iter()
            .find(|item| {
                let name = item
                    .get("attribute_name")
                    .or_else(|| item.get("attribute_key"))
                    .or_else(|| item.get("attribute_label"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                name.contains("responsetime")
                    || name.contains("response_time")
                    || name.contains("response time")
            })
            .or_else(|| arr.first())
            .unwrap_or(v)
    } else {
        v
    };

    let min_v = find_f64_in_value(
        target_val,
        &[
            "min_value",
            "min_response_time_ms",
            "min_response_time",
            "min",
        ],
    );
    let avg_v = find_f64_in_value(
        target_val,
        &[
            "avg_value",
            "avg_response_time_ms",
            "avg_response_time",
            "average_response_time",
            "response_time",
            "attribute_value",
            "average",
            "avg",
        ],
    );
    let max_v = find_f64_in_value(
        target_val,
        &[
            "max_value",
            "max_response_time_ms",
            "max_response_time",
            "max",
        ],
    );
    let latest_v = find_f64_in_value(target_val, &["latest_value", "latest", "current"]);
    let count = find_usize_in_value(
        target_val,
        &["sample_count", "samples", "count", "total_polls"],
    )
    .unwrap_or(0);
    (min_v, avg_v, max_v, latest_v, count)
}

fn collect_samples_from_json(val: &Value, out: &mut Vec<f64>) {
    match val {
        Value::Array(arr) => {
            // Check for `[timestamp, metric, ...]` point pair
            if arr.len() >= 2
                && arr[0].is_string()
                && let Some(num) = value_to_f64(&arr[1])
            {
                out.push(num);
                return;
            }
            for item in arr {
                collect_samples_from_json(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(data_val) = map.get("data") {
                collect_samples_from_json(data_val, out);
                return;
            }
            for k in ["response_time", "value", "avg", "average", "avg_value"] {
                if let Some(num) = map.get(k).and_then(value_to_f64) {
                    out.push(num);
                    return;
                }
            }
            for v in map.values() {
                if v.is_array() || v.is_object() {
                    collect_samples_from_json(v, out);
                }
            }
        }
        _ => {}
    }
}

fn parse_poll_log_status(val: &Value) -> MonitorStatus {
    match val {
        Value::Number(n) => n
            .as_i64()
            .and_then(|c| i32::try_from(c).ok())
            .map(MonitorStatus::from_code)
            .unwrap_or(MonitorStatus::Unknown(-1)),
        Value::String(s) => MonitorStatus::from_str(s).unwrap_or(MonitorStatus::Up),
        _ => MonitorStatus::Up,
    }
}

fn latest_event_timestamp(events: &[EventRecord]) -> Option<DateTime<Utc>> {
    events
        .iter()
        .filter_map(|e| DateTime::parse_from_rfc3339(&e.timestamp).ok())
        .map(|dt| dt.with_timezone(&Utc))
        .max()
}

/// Flattens and deduplicates monitors from both top-level `data.monitors` and nested
/// `data.monitor_groups[].monitors`, preserving group associations and inline group names.
///
/// Flattened entries leave `extra` empty: no consumer reads unknown fields from them.
fn flatten_current_status(
    current: &RawCurrentStatusData,
) -> (Vec<RawCurrentStatusMonitor>, HashMap<String, String>) {
    let mut inline_groups: HashMap<String, String> = HashMap::new();
    let cap = current.monitors.len();
    let mut by_id: HashMap<&str, usize> = HashMap::with_capacity(cap);
    let mut out: Vec<RawCurrentStatusMonitor> = Vec::with_capacity(cap);

    for m in &current.monitors {
        push_or_merge_monitor(&mut out, &mut by_id, m, None);
    }

    for grp in &current.monitor_groups {
        let gid = grp.group_id.trim();
        let gname = grp
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| grp.group_name.trim());
        if !gid.is_empty() && !gname.is_empty() {
            inline_groups.insert(gid.to_string(), gname.to_string());
        }
        let group_ref = if gid.is_empty() { None } else { Some(gid) };
        for m in &grp.monitors {
            push_or_merge_monitor(&mut out, &mut by_id, m, group_ref);
        }
    }

    (out, inline_groups)
}

/// Copies every field `flatten_current_status` consumers read; `extra` stays empty.
fn copy_status_monitor(m: &RawCurrentStatusMonitor) -> RawCurrentStatusMonitor {
    RawCurrentStatusMonitor {
        monitor_id: m.monitor_id.clone(),
        name: m.name.clone(),
        monitor_type: m.monitor_type.clone(),
        status: m.status,
        attribute_value: m.attribute_value,
        response_time: m.response_time,
        last_polled_time: m.last_polled_time.clone(),
        last_polled: m.last_polled.clone(),
        duration: m.duration.clone(),
        down_duration: m.down_duration.clone(),
        group_ids: m.group_ids.clone(),
        monitor_groups: m.monitor_groups.clone(),
        outage_reason: m.outage_reason.clone(),
        down_reason: m.down_reason.clone(),
        location: m.location.clone(),
        unit: m.unit.clone(),
        extra: serde_json::Map::new(),
    }
}

fn push_or_merge_monitor<'a>(
    out: &mut Vec<RawCurrentStatusMonitor>,
    by_id: &mut HashMap<&'a str, usize>,
    m: &'a RawCurrentStatusMonitor,
    group_id: Option<&str>,
) {
    // The group this entry was nested under, unless the entry already lists it.
    let extra_gid = group_id.filter(|gid| {
        !m.group_ids.iter().any(|g| g == gid) && !m.monitor_groups.iter().any(|g| g == gid)
    });

    let existing_idx = if m.monitor_id.trim().is_empty() {
        None
    } else {
        by_id.get(m.monitor_id.as_str()).copied()
    };

    let Some(idx) = existing_idx else {
        let mut candidate = copy_status_monitor(m);
        if let Some(gid) = extra_gid {
            candidate.group_ids.push(gid.to_string());
        }
        if !m.monitor_id.trim().is_empty() {
            by_id.insert(m.monitor_id.as_str(), out.len());
        }
        out.push(candidate);
        return;
    };

    let existing = &mut out[idx];
    for gid in m
        .group_ids
        .iter()
        .map(String::as_str)
        .chain(extra_gid)
        .chain(m.monitor_groups.iter().map(String::as_str))
    {
        if !gid.is_empty()
            && !existing.group_ids.iter().any(|g| g == gid)
            && !existing.monitor_groups.iter().any(|g| g == gid)
        {
            existing.group_ids.push(gid.to_string());
        }
    }
    if existing.name.is_empty() && !m.name.is_empty() {
        existing.name = m.name.clone();
    }
    if existing.monitor_type.is_empty() && !m.monitor_type.is_empty() {
        existing.monitor_type = m.monitor_type.clone();
    }
    if existing.attribute_value.is_none() {
        existing.attribute_value = m.attribute_value;
    }
    if existing.response_time.is_none() {
        existing.response_time = m.response_time;
    }
    if existing.last_polled_time.is_none() {
        existing.last_polled_time = m.last_polled_time.clone();
    }
    if existing.last_polled.is_none() {
        existing.last_polled = m.last_polled.clone();
    }
    if existing.duration.is_none() {
        existing.duration = m.duration.clone();
    }
    if existing.down_duration.is_none() {
        existing.down_duration = m.down_duration.clone();
    }
    if existing.outage_reason.is_none() {
        existing.outage_reason = m.outage_reason.clone();
    }
    if existing.down_reason.is_none() {
        existing.down_reason = m.down_reason.clone();
    }
    if existing.location.is_none() {
        existing.location = m.location.clone();
    }
}

fn is_numeric_id(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

fn monitor_record_from_pair(
    raw: RawCurrentStatusMonitor,
    cfg: &RawMonitorConfig,
    group_map: &HashMap<String, String>,
) -> MonitorRecord {
    let status = MonitorStatus::from_code(raw.status);
    let monitor_id = if raw.monitor_id.trim().is_empty() {
        cfg.monitor_id.clone()
    } else {
        raw.monitor_id
    };
    let name = if raw.name.trim().is_empty() {
        cfg.display_name
            .clone()
            .or_else(|| cfg.name.clone())
            .unwrap_or_else(|| monitor_id.clone())
    } else {
        raw.name
    };
    let monitor_type = if raw.monitor_type.trim().is_empty() {
        cfg.monitor_type
            .clone()
            .unwrap_or_else(|| "UNKNOWN".to_string())
    } else {
        raw.monitor_type
    };
    let mut group_ids = if !raw.group_ids.is_empty() {
        raw.group_ids
    } else {
        raw.monitor_groups
    };
    if group_ids.is_empty() {
        group_ids = cfg.monitor_groups.clone();
    }
    let group_names = group_ids
        .iter()
        .map(|gid| group_map.get(gid).cloned().unwrap_or_else(|| gid.clone()))
        .collect();

    MonitorRecord {
        monitor_id,
        name,
        monitor_type,
        status,
        status_code: raw.status,
        response_time_ms: raw.attribute_value.or(raw.response_time),
        last_polled: raw.last_polled_time.or(raw.last_polled),
        duration: raw.duration.or(raw.down_duration),
        group_ids,
        group_names,
        outage_reason: raw.outage_reason.or(raw.down_reason),
        target: cfg.resolve_target(),
    }
}

fn monitor_record_from_config(
    cfg: &RawMonitorConfig,
    group_map: &HashMap<String, String>,
) -> MonitorRecord {
    let name = cfg
        .display_name
        .clone()
        .or_else(|| cfg.name.clone())
        .unwrap_or_else(|| cfg.monitor_id.clone());
    let group_names = cfg
        .monitor_groups
        .iter()
        .map(|gid| group_map.get(gid).cloned().unwrap_or_else(|| gid.clone()))
        .collect();
    MonitorRecord {
        monitor_id: cfg.monitor_id.clone(),
        name,
        monitor_type: cfg
            .monitor_type
            .clone()
            .unwrap_or_else(|| "UNKNOWN".to_string()),
        status: MonitorStatus::Unknown(-1),
        status_code: -1,
        response_time_ms: None,
        last_polled: None,
        duration: None,
        group_ids: cfg.monitor_groups.clone(),
        group_names,
        outage_reason: None,
        target: cfg.resolve_target(),
    }
}

fn alarm_report_to_events(
    report: RawAlarmReportData,
    mon_by_id: &HashMap<&str, &RawCurrentStatusMonitor>,
) -> Vec<EventRecord> {
    let mut out = Vec::new();
    for alarm in &report.alarms {
        out.push(alarm_to_event(alarm));
    }
    for grp in report.outage_details {
        let mon_meta = mon_by_id.get(grp.monitor_id.as_str()).copied();
        let monitor_name = grp
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| mon_meta.map(|m| m.name.clone()))
            .unwrap_or_else(|| grp.monitor_id.clone());
        let monitor_type = grp
            .monitor_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| mon_meta.map(|m| m.monitor_type.clone()))
            .unwrap_or_else(|| "UNKNOWN".to_string());
        let location = mon_meta.and_then(|m| m.location.clone());

        for entry in grp.outages {
            out.push(alarm_outage_entry_to_event(
                &grp.monitor_id,
                &monitor_name,
                &monitor_type,
                location.clone(),
                entry,
            ));
        }
    }
    out
}

fn alarm_outage_entry_to_event(
    monitor_id: &str,
    monitor_name: &str,
    monitor_type: &str,
    location: Option<String>,
    entry: RawAlarmOutageEntry,
) -> EventRecord {
    let is_ongoing = entry.end_time.is_none()
        || match &entry.status {
            Some(Value::Number(n)) => n.as_i64() == Some(0),
            Some(Value::String(s)) => {
                s.eq_ignore_ascii_case("ongoing") || s.eq_ignore_ascii_case("down") || s == "0"
            }
            _ => false,
        };
    let severity = if is_ongoing { "Down" } else { "Outage" };
    let event_id = if entry.outage_id.trim().is_empty() {
        format!("alarm-{monitor_id}-{}", entry.start_time)
    } else {
        entry.outage_id
    };

    EventRecord {
        event_id,
        timestamp: entry.start_time,
        monitor_id: monitor_id.to_string(),
        monitor_name: monitor_name.to_string(),
        monitor_type: monitor_type.to_string(),
        severity: severity.to_string(),
        event_type: if is_ongoing {
            "Alarm".to_string()
        } else {
            "Outage".to_string()
        },
        duration: entry.duration,
        reason: entry.reason,
        location,
    }
}
