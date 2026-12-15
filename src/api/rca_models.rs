use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::api::models::{
    MonitorRecord, MonitorStatus, deserialize_opt_bool_lenient, deserialize_opt_string_lenient,
    deserialize_string_lenient, deserialize_vec_lenient,
};

// ---------------------------------------------------------------------------
// Raw Site24x7 v2.0 RCA Serde Models (lenient via #[serde(default)])
// ---------------------------------------------------------------------------

/// Raw threshold profile entry from `GET /api/threshold_profiles`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawThresholdProfile {
    #[serde(
        default,
        alias = "threshold_profile_id",
        alias = "id",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub profile_id: String,
    #[serde(
        default,
        alias = "display_name",
        alias = "name",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub profile_name: String,
    #[serde(
        default,
        alias = "type",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub monitor_type: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Raw notification profile entry from `GET /api/notification_profiles`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawNotificationProfile {
    #[serde(
        default,
        alias = "notification_profile_id",
        alias = "id",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub profile_id: String,
    #[serde(
        default,
        alias = "display_name",
        alias = "name",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub profile_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub notify_email: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub notify_sms: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub notify_voice: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub notify_push: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub escalation_enabled: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub persistent_alert: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub down_alert_channels: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub trouble_alert_channels: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub user_group_ids: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub third_party_services: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Raw user / alert contact group entry from `GET /api/user_groups`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawUserGroup {
    #[serde(
        default,
        alias = "group_id",
        alias = "id",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub user_group_id: String,
    #[serde(
        default,
        alias = "group_name",
        alias = "name",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub users: Vec<Value>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub email_ids: Vec<String>,
}

/// Raw third-party integration entry from `GET /api/thirdparty_integrations`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawThirdPartyIntegration {
    #[serde(
        default,
        alias = "integration_id",
        alias = "id",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub service_id: String,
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
    pub service_type: String,
    #[serde(default, alias = "service_status")]
    pub status: Value,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub is_enabled: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub mapped_monitors: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub mapped_notification_profiles: Vec<String>,
}

/// Raw alert log entry from `GET /api/reports/alert_logs`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAlertLogItem {
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub alert_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub outage_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(
        default,
        alias = "timestamp",
        alias = "alert_time",
        alias = "triggered_time",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub sent_time: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub severity: Option<String>,
    #[serde(
        default,
        alias = "medium",
        alias = "alert_type",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub channel: Option<String>,
    #[serde(default, alias = "service_status")]
    pub status: Value,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub suppressed_by_maintenance: Option<bool>,
}

/// Wrapper for `/reports/alert_logs` when returned inside an object envelope.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAlertLogsEnvelope {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub alert_logs: Vec<RawAlertLogItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub logs: Vec<RawAlertLogItem>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub report: Vec<RawAlertLogItem>,
}

/// Raw maintenance window entry from `GET /api/maintenance`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawMaintenanceWindow {
    #[serde(default, alias = "id", deserialize_with = "deserialize_string_lenient")]
    pub maintenance_id: String,
    #[serde(
        default,
        alias = "name",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub start_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub end_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub start_date: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub end_date: Option<String>,
    #[serde(
        default,
        alias = "type",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub maintenance_type: Option<String>,
    #[serde(default, alias = "service_status")]
    pub status: Value,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitor_groups: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub selection_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub suppress_alerts: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub description: Option<String>,
}

// ---------------------------------------------------------------------------
// Normalized RCA Output Models (Token-Diet Serde)
// ---------------------------------------------------------------------------

/// Cluster of outages sharing the same hour of day or day of week.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeCluster {
    pub label: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outage_ids: Vec<String>,
}

/// Repeated short outages occurring within 60 minutes of each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlappingEpisode {
    pub start_time: String,
    pub end_time: String,
    pub outage_count: usize,
    pub window_mins: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outage_ids: Vec<String>,
}

/// Parent/dependent outage pair occurring within +-5 minutes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CascadingCorrelation {
    pub parent_outage_id: String,
    pub parent_start_time: String,
    pub dependent_monitor_id: String,
    pub dependent_monitor_name: String,
    pub dependent_outage_id: String,
    pub dependent_start_time: String,
    pub delta_secs: i64,
    pub direction: String,
}

/// Structured pattern classification entry for outage pattern analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutagePattern {
    pub pattern_type: String,
    pub severity: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

/// Output of `analyze_outage_patterns` (Subtask 2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutagePatternAnalysis {
    pub monitor_id: String,
    pub monitor_name: String,
    pub days: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependent_monitor_ids: Vec<String>,
    pub total_outages: usize,
    pub total_downtime_secs: u64,
    pub total_downtime_human: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mttr_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mttr_human: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtbf_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtbf_human: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recurring_hour_clusters: Vec<TimeCluster>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recurring_weekday_clusters: Vec<TimeCluster>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flapping_episodes: Vec<FlappingEpisode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cascading_correlations: Vec<CascadingCorrelation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<OutagePattern>,
    pub probable_root_cause: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

/// Monitor alerting configuration gap detected by `audit_alerting_config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertingGap {
    pub monitor_id: String,
    pub monitor_name: String,
    pub severity: String,
    pub category: String,
    pub detail: String,
    pub remediation: String,
}

/// Threshold profile anomaly detected by `audit_alerting_config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThresholdMisconfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_name: Option<String>,
    pub profile_id: String,
    pub profile_name: String,
    pub severity: String,
    pub field: String,
    pub value: String,
    pub reason: String,
    pub recommendation: String,
}

/// Third-party integration finding detected by `audit_alerting_config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThirdPartyFinding {
    pub integration_id: String,
    pub name: String,
    pub service_type: String,
    pub severity: String,
    pub issue: String,
    pub recommendation: String,
}

/// Outage lacking a corresponding alert log entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissedAlertRecord {
    pub monitor_id: String,
    pub monitor_name: String,
    pub outage_id: String,
    pub outage_start_time: String,
    pub reason: String,
}

/// Output of `audit_alerting_config` (Subtask 3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertingAuditReport {
    pub scope: String,
    pub monitors_audited: usize,
    pub critical_count: usize,
    pub high_count: usize,
    pub medium_count: usize,
    pub low_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<AlertingGap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub misconfigurations: Vec<ThresholdMisconfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub third_party_findings: Vec<ThirdPartyFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed_alerts: Vec<MissedAlertRecord>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

/// Summarized maintenance window entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceWindowSummary {
    pub maintenance_id: String,
    pub display_name: String,
    pub maintenance_type: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
    pub suppress_alerts: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_monitors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_type: Option<String>,
}

/// Outage overlapping a maintenance window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceOutageOverlap {
    pub monitor_id: String,
    pub monitor_name: String,
    pub outage_id: String,
    pub outage_start_time: String,
    pub maintenance_id: String,
    pub maintenance_name: String,
    pub alert_suppressed: bool,
    pub broad_window_risk: bool,
}

/// Explicit action enum for maintenance recommendations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MaintenanceAction {
    AttachToExisting,
    ModifyWindow,
    DeleteStale,
    CreateNew,
}

impl fmt::Display for MaintenanceAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::AttachToExisting => "ATTACH_TO_EXISTING",
            Self::ModifyWindow => "MODIFY_WINDOW",
            Self::DeleteStale => "DELETE_STALE",
            Self::CreateNew => "CREATE_NEW",
        };
        f.write_str(label)
    }
}

/// Actionable maintenance recommendation produced by `audit_maintenance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceRecommendation {
    pub action: MaintenanceAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_monitor_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_id: Option<String>,
    pub rationale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_window: Option<String>,
}

/// Output of `audit_maintenance` (Subtask 5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaintenanceAuditReport {
    pub scope: String,
    pub days: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_windows: Vec<MaintenanceWindowSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upcoming_windows: Vec<MaintenanceWindowSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recurring_windows: Vec<MaintenanceWindowSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stale_expired_windows: Vec<MaintenanceWindowSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suppressed_outages: Vec<MaintenanceOutageOverlap>,
    pub unscheduled_recurring_outages: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommendations: Vec<MaintenanceRecommendation>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

// ---------------------------------------------------------------------------
// Phase 2 RCA Models: Dependency Discovery & Activity/Change Attribution
// ---------------------------------------------------------------------------

/// Raw audit log item returned by `GET /api/audit_logs`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAuditLogItem {
    #[serde(
        default,
        alias = "id",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub audit_id: Option<String>,
    #[serde(
        default,
        alias = "modified_time",
        alias = "time",
        alias = "created_time",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub timestamp: String,
    #[serde(
        default,
        alias = "operation_type",
        alias = "event_type",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub action: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_type: Option<String>,
    #[serde(
        default,
        alias = "monitor_id",
        alias = "entity_id",
        alias = "object_id",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub resource_id: Option<String>,
    #[serde(
        default,
        alias = "monitor_name",
        alias = "entity_name",
        alias = "object_name",
        alias = "resource",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub resource_name: Option<String>,
    #[serde(
        default,
        alias = "user_name",
        alias = "actor",
        alias = "modified_by",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub performed_by: Option<String>,
    #[serde(
        default,
        alias = "changes",
        alias = "details",
        alias = "reason",
        alias = "audit_description",
        alias = "comment",
        alias = "summary",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub description: Option<String>,
}

/// Raw infrastructure event item returned by `GET /api/reports/events`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawInfraEventItem {
    #[serde(
        default,
        alias = "id",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub event_id: Option<String>,
    #[serde(
        default,
        alias = "time",
        alias = "occurred_at",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub timestamp: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub event_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub severity: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub source: Option<String>,
    #[serde(
        default,
        alias = "description",
        alias = "reason",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub message: Option<String>,
}

/// Raw Azure Activity Log item returned by `GET /api/azure/activity_logs`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAzureActivityItem {
    #[serde(
        default,
        alias = "id",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub event_id: Option<String>,
    #[serde(
        default,
        alias = "event_timestamp",
        alias = "time",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub timestamp: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub resource_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub operation_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub caller: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub level: Option<String>,
    #[serde(
        default,
        alias = "message",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub description: Option<String>,
}

/// Dependent monitor enriched with live operational status and response time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DependentMonitorStatus {
    pub monitor_id: String,
    pub monitor_name: String,
    pub monitor_type: String,
    pub status: MonitorStatus,
    pub status_code: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<f64>,
    pub relation: String,
    pub source: String,
}

/// Output of `get_dependency_impact` (Subtask 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DependencyImpactSummary {
    pub root_monitor: MonitorRecord,
    pub source_requested: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_used: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependent_monitors: Vec<DependentMonitorStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_monitors: Vec<DependentMonitorStatus>,
    pub blast_radius_count: usize,
    pub affected_count: usize,
    pub summary: String,
    pub addm_status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

/// Explicit attribution classification for `analyze_activity_changes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChangeAttribution {
    InternalOurEnd,
    ExternalEnd,
    BothInternalAndExternal,
    NoCorrelatedChange,
}

impl fmt::Display for ChangeAttribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::InternalOurEnd => "INTERNAL_OUR_END",
            Self::ExternalEnd => "EXTERNAL_END",
            Self::BothInternalAndExternal => "BOTH_INTERNAL_AND_EXTERNAL",
            Self::NoCorrelatedChange => "NO_CORRELATED_CHANGE",
        };
        f.write_str(label)
    }
}

/// Normalized change or activity event evaluated against an incident timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityChangeEvent {
    pub event_id: String,
    pub timestamp: String,
    pub source: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_from_incident_mins: Option<i64>,
    pub correlated: bool,
}

/// Output of `analyze_activity_changes` (Subtask 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivityAttributionReport {
    pub monitor_id: String,
    pub monitor_name: String,
    pub monitor_type: String,
    pub hours: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_incident_time: Option<String>,
    pub attribution: ChangeAttribution,
    pub confidence: String,
    pub azure_logs_checked: bool,
    pub azure_check_note: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub internal_changes: Vec<ActivityChangeEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_events: Vec<ActivityChangeEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub azure_activity_events: Vec<ActivityChangeEvent>,
    pub verdict_summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

// ---------------------------------------------------------------------------
// Phase 3 RCA Models: IT Automation Audit/KB/Apply & Full RCA Orchestrator
// ---------------------------------------------------------------------------

/// Raw IT Automation action entry returned by `GET /api/it_automation`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawItAutomation {
    #[serde(
        default,
        alias = "automation_id",
        alias = "id",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub action_id: String,
    #[serde(
        default,
        alias = "name",
        alias = "display_name",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub action_name: String,
    #[serde(default)]
    pub action_type: Value,
    #[serde(default)]
    pub status: Value,
    #[serde(default, deserialize_with = "deserialize_opt_bool_lenient")]
    pub is_enabled: Option<bool>,
    #[serde(
        default,
        alias = "mapped_monitors",
        alias = "dependent_monitors",
        deserialize_with = "deserialize_vec_lenient"
    )]
    pub monitors: Vec<String>,
    #[serde(
        default,
        alias = "monitor_type",
        deserialize_with = "deserialize_opt_string_lenient"
    )]
    pub applicable_type: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Normalized existing Site24x7 IT Automation action evaluated for a target monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItAutomationRecord {
    pub action_id: String,
    pub name: String,
    pub action_type: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mapped_monitor_ids: Vec<String>,
    pub mapped_to_target: bool,
    pub applicability_reason: String,
}

/// Knowledge-base recommendation for a missing Site24x7 IT Automation template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KbAutomationRecommendation {
    pub template_id: String,
    pub name: String,
    pub action_type: String,
    pub trigger_condition: String,
    pub rationale: String,
    pub config_template: Value,
}

/// Output of `audit_it_automations` (Subtask 6 — Read-Only Audit).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItAutomationAuditReport {
    pub monitor_id: String,
    pub monitor_name: String,
    pub monitor_type: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_automations: Vec<ItAutomationRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmapped_automations: Vec<ItAutomationRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended_missing_from_kb: Vec<KbAutomationRecommendation>,
    pub remediation_hint: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}

/// Exact HTTP request planned (or executed) by `apply_it_automation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedWriteRequest {
    pub method: String,
    pub path: String,
    pub body: Value,
    pub description: String,
}

/// Output of `apply_it_automation` (Subtask 6 — Create or Reuse + Monitor Mapping).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItAutomationApplyResult {
    pub executed: bool,
    pub dry_run: bool,
    pub confirm: bool,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub destination_monitor_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mapped_monitors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planned_requests: Vec<PlannedWriteRequest>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Unified executive RCA report combining all 6 AIOps subtasks via `run_full_rca`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FullRcaReport {
    pub monitor: MonitorRecord,
    pub days: u32,
    pub activity_hours: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dependency_impact: Option<DependencyImpactSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outage_patterns: Option<OutagePatternAnalysis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alerting_audit: Option<AlertingAuditReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_attribution: Option<ActivityAttributionReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_audit: Option<MaintenanceAuditReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_audit: Option<ItAutomationAuditReport>,
    pub executive_summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommended_next_actions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub cache_hit: bool,
    pub fetched_at: String,
}
