use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::api::models::{
    deserialize_opt_f64, deserialize_opt_string_lenient, deserialize_string_lenient,
    deserialize_vec_lenient,
};

fn deserialize_opt_i64_lenient<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    let val: Option<Value> = Option::deserialize(deserializer)?;
    Ok(match val {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    })
}

// ---------------------------------------------------------------------------
// 1. Problems & Native Monitor RCA
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawProblemsData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub problems: Vec<RawProblemItem>,
    #[serde(
        default,
        rename = "totalCount",
        alias = "total_count",
        deserialize_with = "deserialize_opt_i64_lenient"
    )]
    pub total_count: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawProblemItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub problem_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub problem_title: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub problem_status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub rca_status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub issue_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub smart_group_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub start_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub end_time: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProblemSummary {
    pub problem_id: String,
    pub title: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rca_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_group_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawCausalPathItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub causal_path_id: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub detection_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub root_cause_reason: Option<String>,
    #[serde(default)]
    pub source_attribute_detail: Value,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProblemsListReport {
    pub period: String,
    pub total_count: usize,
    pub problems: Vec<ProblemSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProblemDetailReport {
    pub problem: ProblemSummary,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causal_paths: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_monitor_rca: Option<NativeMonitorRcaReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProblemsCompositeReport {
    pub period: String,
    pub total_count: usize,
    pub problems: Vec<ProblemSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem_detail: Option<ProblemDetailReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_monitor_rca: Option<NativeMonitorRcaReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawMonitorRcaData {
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub outage_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub website: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub domain_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub downtime_start: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub downtime_end: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub down_duration: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub location_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub reason: Option<String>,
    #[serde(default)]
    pub dig_output: Value,
    #[serde(default)]
    pub mtr_net_path: Value,
    #[serde(default)]
    pub previous_polls: Value,
    #[serde(default)]
    pub location_rca_details: Value,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeMonitorRcaReport {
    pub monitor_id: String,
    pub monitor_name: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outage_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downtime_start: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downtime_end: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub down_duration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub location_rca_details: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub network_diagnostics: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

// ---------------------------------------------------------------------------
// 2. Anomalies
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnomalySettingRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub attribute_group_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub attribute_group_name: String,
    #[serde(default)]
    pub enable_scoring: bool,
    #[serde(default)]
    pub enable_alerting: bool,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub l1: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub l2: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub l3: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawAnomalySummaryBucket {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitors: Vec<Value>,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monitor_groups: Vec<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawAnomalyReportData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub monthly_anomaly_data: Vec<Value>,
    #[serde(default)]
    pub anomaly_summary: RawAnomalySummaryBucket,
    #[serde(default)]
    pub info: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawAnomalyCountEntry {
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub count: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawAnomalyCountData {
    #[serde(default)]
    pub likely: RawAnomalyCountEntry,
    #[serde(default)]
    pub confirmed: RawAnomalyCountEntry,
    #[serde(default)]
    pub info: RawAnomalyCountEntry,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnomalyCountSummary {
    pub period: String,
    pub likely_count: usize,
    pub confirmed_count: usize,
    pub info_count: usize,
    pub total_anomalies: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnomalyItemRecord {
    pub monitor_id: String,
    pub monitor_name: String,
    pub attribute_name: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnomalyListReport {
    pub period: String,
    pub total_items: usize,
    pub items: Vec<AnomalyItemRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monitor_group_anomalies: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnomalyInsightsReport {
    pub period: String,
    pub counts: AnomalyCountSummary,
    pub total_anomalies: usize,
    pub items: Vec<AnomalyItemRecord>,
    pub settings: Vec<AnomalySettingRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// 3. Security Posture
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSslCertReportData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub ssl_cert_report: Vec<RawSslCertItem>,
    #[serde(default)]
    pub info: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSslCertItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub host_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub grade: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub expire: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub expiry_date: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub issued_date: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub vuln: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub status: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawFqdnReportData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub fqdn_details: Vec<RawFqdnItem>,
    #[serde(default)]
    pub info: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawFqdnItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub ssl_expiry_days: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub domain_expiry_days: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SslCertSecurityRecord {
    pub monitor_or_host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssl_expiry_days: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain_expiry_days: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry_date: Option<String>,
    pub vulnerabilities: i64,
    pub status_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SslSecurityReport {
    pub total_items: usize,
    pub expiring_soon_count: usize,
    pub weak_or_vulnerable_count: usize,
    pub items: Vec<SslCertSecurityRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawDefacementReportData {
    #[serde(default)]
    pub report_details: Value,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub website_defacement_report: Vec<RawDefacementItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawDefacementItem {
    #[serde(
        default,
        rename = "monitorId",
        alias = "monitor_id",
        deserialize_with = "deserialize_string_lenient"
    )]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub status: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub links_count: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub defaced_links_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DefacementItemRecord {
    pub monitor_id: String,
    pub monitor_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub status_label: String,
    pub links_count: i64,
    pub defaced_links_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DefacementReport {
    pub monitor_count: usize,
    pub total_links_count: i64,
    pub total_defaced_links_count: i64,
    pub items: Vec<DefacementItemRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawRblReportData {
    #[serde(default)]
    pub report_details: Value,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub rbl_ip_report: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RblReport {
    pub total_domains: i64,
    pub total_ips: i64,
    pub blacklisted_domain_count: i64,
    pub blacklisted_ip_count: i64,
    pub items: Vec<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawBrandReputationData {
    #[serde(default)]
    pub report_details: Value,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub brand_reputation_report: Vec<RawBrandReputationItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawBrandReputationItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub url: String,
    #[serde(default)]
    pub is_malware: bool,
    #[serde(default)]
    pub is_phishing: bool,
    #[serde(default)]
    pub is_unwanted_software: bool,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub gsb_threat_info: Option<String>,
    #[serde(default)]
    pub status: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrandReputationItemRecord {
    pub url: String,
    pub clean: bool,
    pub is_malware: bool,
    pub is_phishing: bool,
    pub is_unwanted_software: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threat_info: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrandReputationReport {
    pub total_urls: usize,
    pub malware_count: i64,
    pub phishing_count: i64,
    pub unwanted_software_count: i64,
    pub items: Vec<BrandReputationItemRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityPostureReport {
    pub overall_risk_level: String,
    pub total_ssl_certs: usize,
    pub expiring_soon_count: usize,
    pub weak_or_vulnerable_ssl_count: usize,
    pub total_defaced_links: i64,
    pub blacklisted_count: i64,
    pub reputation_threats_count: i64,
    pub ssl: SslSecurityReport,
    pub defacement: DefacementReport,
    pub rbl: RblReport,
    pub brand_reputation: BrandReputationReport,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// 4. Performance Rankings, Trends & Busy Hours
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawRankedMetricStats {
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub average: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub min: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawRankedReportItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_name: String,
    #[serde(default)]
    pub responsetime: RawRankedMetricStats,
    #[serde(default)]
    pub throughput: RawRankedMetricStats,
    #[serde(default)]
    pub firstbyte_time: RawRankedMetricStats,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawRankedReportData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub report: Vec<RawRankedReportItem>,
    #[serde(default)]
    pub info: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedPerformanceItem {
    pub rank: usize,
    pub monitor_id: String,
    pub monitor_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_throughput_kbps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_firstbyte_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedPerformanceReport {
    pub direction: String,
    pub monitor_type: String,
    pub period: String,
    pub limit: usize,
    pub items: Vec<RankedPerformanceItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawTrendPoint {
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub year: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub month: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub alarm_count: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub down_count: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub attribute_value: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub availability_percentage: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawTrendData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub trend: Vec<RawTrendPoint>,
    #[serde(default)]
    pub info: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendPointRecord {
    pub year: i64,
    pub month: i64,
    pub alarm_count: i64,
    pub down_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute_value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_percentage: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendReport {
    pub monitor_id: String,
    pub monitor_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub points: Vec<TrendPointRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawBusyHourPoint {
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub period: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub value: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawBusyHoursData {
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub busy_hours: Vec<RawBusyHourPoint>,
    #[serde(default)]
    pub info: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusyHourBucketRecord {
    pub bucket: i64,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BusyHoursReport {
    pub monitor_id: String,
    pub period: String,
    pub segment_type: u32,
    pub segment_type_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_bucket: Option<BusyHourBucketRecord>,
    pub buckets: Vec<BusyHourBucketRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerformanceRankingsComposite {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_n: Option<RankedPerformanceReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_n: Option<RankedPerformanceReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trend: Option<TrendReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_hours: Option<BusyHoursReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// 5. Executive SLA & Fleet Counts
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSlaSetting {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub sla_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub sla_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub availability_sla: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_opt_f64")]
    pub response_time_sla: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlaSettingRecord {
    pub sla_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_target_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_target_ms: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSlaExecutiveSummaryData {
    #[serde(default)]
    pub summary: Value,
    #[serde(default, deserialize_with = "deserialize_vec_lenient")]
    pub sla_details: Vec<RawSlaDetailItem>,
    #[serde(default)]
    pub info: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSlaDetailItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub name: String,
    #[serde(default)]
    pub availability: Value,
    #[serde(default)]
    pub response_time: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlaMonitorRow {
    pub monitor_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlaExecutiveSummaryReport {
    pub group_id: String,
    pub group_name: String,
    pub period: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_response_time_ms: Option<f64>,
    pub total_monitors: usize,
    pub items: Vec<SlaMonitorRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlaExecutiveComposite {
    pub period: String,
    pub settings_count: usize,
    pub sla_settings: Vec<SlaSettingRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executive_summary: Option<SlaExecutiveSummaryReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawCountBucket {
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub count: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub error_count: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawMonitorsStatusCountData {
    #[serde(default)]
    pub down: RawCountBucket,
    #[serde(default)]
    pub critical: RawCountBucket,
    #[serde(default)]
    pub trouble: RawCountBucket,
    #[serde(default)]
    pub up: RawCountBucket,
    #[serde(default)]
    pub suspended: RawCountBucket,
    #[serde(default)]
    pub maintenance: RawCountBucket,
    #[serde(default)]
    pub discovery: RawCountBucket,
    #[serde(default)]
    pub configuration_error: RawCountBucket,
    #[serde(default)]
    pub total: RawCountBucket,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawMonitorTypeStatusCountItem {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_type: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub monitor_type_name: String,
    #[serde(default)]
    pub down: RawCountBucket,
    #[serde(default)]
    pub critical: RawCountBucket,
    #[serde(default)]
    pub trouble: RawCountBucket,
    #[serde(default)]
    pub up: RawCountBucket,
    #[serde(default)]
    pub suspended: RawCountBucket,
    #[serde(default)]
    pub maintenance: RawCountBucket,
    #[serde(default)]
    pub configuration_error: RawCountBucket,
    #[serde(default)]
    pub total: RawCountBucket,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorTypeStatusCountRecord {
    pub monitor_type: String,
    pub display_name: String,
    pub total: usize,
    pub up: usize,
    pub down: usize,
    pub trouble: usize,
    pub critical: usize,
    pub maintenance: usize,
    pub suspended: usize,
    pub configuration_error: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetStatusCountsReport {
    pub total: usize,
    pub up: usize,
    pub down: usize,
    pub trouble: usize,
    pub critical: usize,
    pub maintenance: usize,
    pub suspended: usize,
    pub discovery: usize,
    pub configuration_error: usize,
    pub by_type: Vec<MonitorTypeStatusCountRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// 6. Org Context, IT Automation Execution Logs & Monitor Notes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TagRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub tag_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub tag_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub tag_value: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub tag_type: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub tag_color: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigRuleRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub rule_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub rule_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub description: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub zuid: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub email_address: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub user_role: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub org_role: Option<i64>,
    #[serde(default)]
    pub is_account_contact: bool,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub last_login_time: Option<String>,
    #[serde(flatten, skip_serializing)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StatusDashboardRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub status_viewid: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_i64_lenient")]
    pub status_page_type: Option<i64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DashboardViewRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub dashboard_viewid: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub permalink: Option<String>,
    #[serde(flatten, skip_serializing)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ItAutomationLogRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub action_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub action_name: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub action_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub action_status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub action_reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub incident_reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub executed_time: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub monitor_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MonitorNoteRecord {
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub note_id: String,
    #[serde(default, deserialize_with = "deserialize_string_lenient")]
    pub note: String,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub user_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_string_lenient")]
    pub updated_time: Option<String>,
    #[serde(flatten, skip_serializing)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrgContextReport {
    pub tags_count: usize,
    pub rules_count: usize,
    pub users_count: usize,
    pub status_dashboards_count: usize,
    pub dashboard_views_count: usize,
    pub automation_logs_count: usize,
    pub tags: Vec<TagRecord>,
    pub rules: Vec<ConfigRuleRecord>,
    pub users: Vec<UserRecord>,
    pub status_dashboards: Vec<StatusDashboardRecord>,
    pub dashboard_views: Vec<DashboardViewRecord>,
    pub automation_logs: Vec<ItAutomationLogRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monitor_notes: Vec<MonitorNoteRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}
