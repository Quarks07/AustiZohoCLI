use serde::de::DeserializeOwned;

use crate::api::client::Site24x7Client;
use crate::api::models::{RawOutageReportData, ReportPeriod};
use crate::api::rca_models::{
    RawAlertLogItem, RawAlertLogsEnvelope, RawAuditLogItem, RawAzureActivityItem,
    RawInfraEventItem, RawItAutomation, RawMaintenanceWindow, RawNotificationProfile,
    RawThirdPartyIntegration, RawThresholdProfile, RawUserGroup,
};
use crate::config::RcaEndpointConfig;
use crate::error::AppError;

/// Centralized path builder and graceful fetcher for Site24x7 RCA endpoints.
///
/// Paths default to standard Site24x7 v2.0 routes and can be overridden in `[rca_endpoints]`
/// inside `config.toml`.
#[derive(Debug, Clone)]
pub struct RcaEndpoints {
    config: RcaEndpointConfig,
}

impl RcaEndpoints {
    pub fn new(config: RcaEndpointConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &RcaEndpointConfig {
        &self.config
    }

    pub fn outage_report_path(&self, monitor_id: &str, period: ReportPeriod) -> String {
        let base = render_monitor_template(&self.config.outage_report_path, monitor_id);
        append_query_param(&base, &format!("period={}", period.code()))
    }

    pub fn threshold_profiles_path(&self) -> &str {
        &self.config.threshold_profiles_path
    }

    pub fn notification_profiles_path(&self) -> &str {
        &self.config.notification_profiles_path
    }

    pub fn user_groups_path(&self) -> &str {
        &self.config.user_groups_path
    }

    pub fn thirdparty_integrations_path(&self) -> &str {
        &self.config.thirdparty_integrations_path
    }

    pub fn alert_logs_path(&self, days: u32, monitor_id: Option<&str>) -> String {
        let period = if days <= 30 {
            ReportPeriod::Last30Days
        } else {
            ReportPeriod::Custom(25)
        };
        let with_period = append_query_param(
            &self.config.alert_logs_path,
            &format!("period={}", period.code()),
        );
        match monitor_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => {
                let encoded: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
                append_query_param(&with_period, &format!("monitor_id={encoded}"))
            }
            None => with_period,
        }
    }

    pub fn maintenance_path(&self) -> &str {
        &self.config.maintenance_path
    }

    pub fn dependency_tree_path(&self, monitor_id: &str) -> String {
        render_monitor_template(&self.config.dependency_tree_path, monitor_id)
    }

    pub fn apm_service_map_path(&self, monitor_id: &str) -> String {
        render_monitor_template(&self.config.apm_service_map_path, monitor_id)
    }

    pub fn network_layer2_map_path(&self, monitor_id: &str) -> String {
        render_monitor_template(&self.config.network_layer2_map_path, monitor_id)
    }

    /// Builds the `/audit_logs` path without appending unsupported query parameters such as
    /// `hours` (which live Site24x7 rejects with `error_code: 1107`). Time-window and
    /// monitor filtering are performed in Rust after fetching.
    pub fn audit_logs_path(&self, monitor_id: Option<&str>) -> String {
        let raw = self.config.audit_logs_path.as_str();
        if raw.contains("{monitor_id}") || raw.contains("{id}") {
            let mid = monitor_id.unwrap_or("").trim();
            render_monitor_template(raw, mid)
        } else {
            raw.to_string()
        }
    }

    pub fn it_automation_path(&self) -> &str {
        &self.config.it_automation_path
    }

    pub fn infra_events_path(&self, hours: u32, monitor_id: &str) -> String {
        let encoded: String = url::form_urlencoded::byte_serialize(monitor_id.as_bytes()).collect();
        let with_mon = append_query_param(
            &self.config.infra_events_path,
            &format!("monitor_id={encoded}"),
        );
        append_query_param(&with_mon, &format!("hours={hours}"))
    }

    pub fn azure_activity_logs_path(&self, hours: u32, monitor_id: &str) -> String {
        let encoded: String = url::form_urlencoded::byte_serialize(monitor_id.as_bytes()).collect();
        let with_mon = append_query_param(
            &self.config.azure_activity_logs_path,
            &format!("monitor_id={encoded}"),
        );
        append_query_param(&with_mon, &format!("hours={hours}"))
    }
}

/// Future extension hook for Site24x7 Application Discovery & Dependency Mapping (ADDM).
#[allow(dead_code)]
pub trait AddmDependencyProvider: Send + Sync {
    fn status(&self) -> &'static str {
        "planned"
    }

    fn summary_note(&self) -> &'static str {
        "to_be_added_later"
    }
}

/// Default ADDM placeholder until Site24x7 ADDM API discovery is implemented.
#[derive(Debug, Default, Clone, Copy)]
pub struct PlannedAddmProvider;

impl AddmDependencyProvider for PlannedAddmProvider {}

pub fn render_monitor_template(template: &str, monitor_id: &str) -> String {
    if template.contains("{monitor_id}") {
        template.replace("{monitor_id}", monitor_id)
    } else if template.contains("{id}") {
        template.replace("{id}", monitor_id)
    } else {
        format!("{}/{}", template.trim_end_matches('/'), monitor_id)
    }
}

pub fn append_query_param(base: &str, param: &str) -> String {
    if base.contains('?') {
        format!("{base}&{param}")
    } else {
        format!("{base}?{param}")
    }
}

/// Fetches an optional RCA endpoint, degrading HTTP 400/403/404 and endpoint-unavailable
/// API errors into `warnings` instead of failing the caller.
pub async fn fetch_optional<T: DeserializeOwned>(
    client: &Site24x7Client,
    path: &str,
    label: &str,
    warnings: &mut Vec<String>,
) -> Option<T> {
    match client.get::<T>(path).await {
        Ok(val) => Some(val),
        Err(err) if is_graceful_endpoint_error(&err) => {
            warnings.push(format!("{label} ({path}) unavailable: {err}"));
            None
        }
        Err(err) => {
            warnings.push(format!("{label} ({path}) failed: {err}"));
            None
        }
    }
}

/// Fetches outage history for a monitor using the configured path and automatically falling
/// back between `/reports/outages/{id}` and `/reports/outage/{id}` if one returns 404.
pub async fn fetch_outages_with_fallback(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    monitor_id: &str,
    period: ReportPeriod,
    warnings: &mut Vec<String>,
) -> Option<RawOutageReportData> {
    let primary = endpoints.outage_report_path(monitor_id, period);
    match client.get::<RawOutageReportData>(&primary).await {
        Ok(data) => Some(data),
        Err(err) if is_graceful_endpoint_error(&err) => {
            let fallback = if primary.contains("/reports/outages/") {
                Some(primary.replacen("/reports/outages/", "/reports/outage/", 1))
            } else if primary.contains("/reports/outage/") {
                Some(primary.replacen("/reports/outage/", "/reports/outages/", 1))
            } else {
                None
            };

            if let Some(alt_path) = fallback {
                match client.get::<RawOutageReportData>(&alt_path).await {
                    Ok(data) => return Some(data),
                    Err(alt_err) => {
                        warnings.push(format!(
                            "outages for {monitor_id} ({alt_path}) unavailable: {alt_err}"
                        ));
                        return None;
                    }
                }
            }

            warnings.push(format!(
                "outages for {monitor_id} ({primary}) unavailable: {err}"
            ));
            None
        }
        Err(err) => {
            warnings.push(format!(
                "outages for {monitor_id} ({primary}) failed: {err}"
            ));
            None
        }
    }
}

pub async fn fetch_threshold_profiles(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    warnings: &mut Vec<String>,
) -> Vec<RawThresholdProfile> {
    fetch_optional::<Vec<RawThresholdProfile>>(
        client,
        endpoints.threshold_profiles_path(),
        "threshold_profiles",
        warnings,
    )
    .await
    .unwrap_or_default()
}

pub async fn fetch_notification_profiles(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    warnings: &mut Vec<String>,
) -> Vec<RawNotificationProfile> {
    fetch_optional::<Vec<RawNotificationProfile>>(
        client,
        endpoints.notification_profiles_path(),
        "notification_profiles",
        warnings,
    )
    .await
    .unwrap_or_default()
}

pub async fn fetch_user_groups(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    warnings: &mut Vec<String>,
) -> Vec<RawUserGroup> {
    fetch_optional::<Vec<RawUserGroup>>(
        client,
        endpoints.user_groups_path(),
        "user_groups",
        warnings,
    )
    .await
    .unwrap_or_default()
}

pub async fn fetch_thirdparty_integrations(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    warnings: &mut Vec<String>,
) -> Vec<RawThirdPartyIntegration> {
    let primary = endpoints.thirdparty_integrations_path();
    let val = match client.get::<serde_json::Value>(primary).await {
        Ok(v) => Some(v),
        Err(err) if is_graceful_endpoint_error(&err) => {
            let fallback = if primary == "/third_party_services" {
                Some("/thirdparty_integrations")
            } else if primary == "/thirdparty_integrations" {
                Some("/third_party_services")
            } else {
                None
            };

            if let Some(alt_path) = fallback {
                match client.get::<serde_json::Value>(alt_path).await {
                    Ok(v) => Some(v),
                    Err(alt_err) => {
                        warnings.push(format!(
                            "thirdparty_integrations ({alt_path}) unavailable: {alt_err}"
                        ));
                        None
                    }
                }
            } else {
                warnings.push(format!(
                    "thirdparty_integrations ({primary}) unavailable: {err}"
                ));
                None
            }
        }
        Err(err) => {
            warnings.push(format!("thirdparty_integrations ({primary}) failed: {err}"));
            None
        }
    };

    let Some(val) = val else {
        return Vec::new();
    };
    extract_vec_from_json(
        val,
        &[
            "third_party_services",
            "thirdparty_integrations",
            "services",
            "integrations",
            "items",
        ],
        "thirdparty_integrations",
        warnings,
    )
}

pub async fn fetch_it_automations(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    warnings: &mut Vec<String>,
) -> Vec<RawItAutomation> {
    let path = endpoints.it_automation_path();
    let Some(val) =
        fetch_optional::<serde_json::Value>(client, path, "it_automation", warnings).await
    else {
        return Vec::new();
    };
    extract_vec_from_json(
        val,
        &["it_automation", "automations", "actions", "items"],
        "it_automation",
        warnings,
    )
}

pub async fn fetch_alert_logs(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    days: u32,
    monitor_id: Option<&str>,
    warnings: &mut Vec<String>,
) -> (Vec<RawAlertLogItem>, bool) {
    let path = endpoints.alert_logs_path(days, monitor_id);
    let Some(val) =
        fetch_optional::<serde_json::Value>(client, &path, "alert_logs", warnings).await
    else {
        return (Vec::new(), false);
    };

    if val.is_array() {
        match serde_json::from_value::<Vec<RawAlertLogItem>>(val) {
            Ok(items) => return (items, true),
            Err(err) => {
                warnings.push(format!("alert_logs parse warning: {err}"));
                return (Vec::new(), false);
            }
        }
    }

    match serde_json::from_value::<RawAlertLogsEnvelope>(val) {
        Ok(env) => {
            let items = if !env.alert_logs.is_empty() {
                env.alert_logs
            } else if !env.logs.is_empty() {
                env.logs
            } else {
                env.report
            };
            (items, true)
        }
        Err(err) => {
            warnings.push(format!("alert_logs parse warning: {err}"));
            (Vec::new(), false)
        }
    }
}

pub async fn fetch_maintenance_windows(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    warnings: &mut Vec<String>,
) -> Vec<RawMaintenanceWindow> {
    fetch_optional::<Vec<RawMaintenanceWindow>>(
        client,
        endpoints.maintenance_path(),
        "maintenance",
        warnings,
    )
    .await
    .unwrap_or_default()
}

/// Fetches Cloud/K8s/Server dependency tree JSON, trying configured `dependency_tree_path`
/// and falling back between `/monitors/dependency_tree/{id}` and `/dependency_tree/{id}`.
pub async fn fetch_dependency_tree_with_fallback(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    monitor_id: &str,
    warnings: &mut Vec<String>,
) -> Option<serde_json::Value> {
    let primary = endpoints.dependency_tree_path(monitor_id);
    match client.get::<serde_json::Value>(&primary).await {
        Ok(val) => Some(val),
        Err(err) if is_graceful_endpoint_error(&err) => {
            let fallback = if primary.contains("/monitors/dependency_tree/") {
                Some(primary.replacen("/monitors/dependency_tree/", "/dependency_tree/", 1))
            } else if primary.contains("/dependency_tree/") {
                Some(primary.replacen("/dependency_tree/", "/monitors/dependency_tree/", 1))
            } else {
                None
            };

            if let Some(alt_path) = fallback {
                match client.get::<serde_json::Value>(&alt_path).await {
                    Ok(val) => return Some(val),
                    Err(alt_err) => {
                        warnings.push(format!(
                            "dependency_tree ({alt_path}) unavailable: {alt_err}"
                        ));
                        return None;
                    }
                }
            }

            warnings.push(format!("dependency_tree ({primary}) unavailable: {err}"));
            None
        }
        Err(err) => {
            warnings.push(format!("dependency_tree ({primary}) failed: {err}"));
            None
        }
    }
}

pub async fn fetch_apm_service_map(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    monitor_id: &str,
    warnings: &mut Vec<String>,
) -> Option<serde_json::Value> {
    let path = endpoints.apm_service_map_path(monitor_id);
    fetch_optional::<serde_json::Value>(client, &path, "apm_service_maps", warnings).await
}

pub async fn fetch_network_layer2_map(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    monitor_id: &str,
    warnings: &mut Vec<String>,
) -> Option<serde_json::Value> {
    let path = endpoints.network_layer2_map_path(monitor_id);
    fetch_optional::<serde_json::Value>(client, &path, "network_layer2_map", warnings).await
}

pub async fn fetch_audit_logs(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    _hours: u32,
    monitor_id: Option<&str>,
    warnings: &mut Vec<String>,
) -> Vec<RawAuditLogItem> {
    let primary = endpoints.audit_logs_path(monitor_id);
    let val = match client.get::<serde_json::Value>(&primary).await {
        Ok(v) => Some(v),
        Err(err) if is_graceful_endpoint_error(&err) => {
            if let Some((base_only, _)) = primary.split_once('?') {
                match client.get::<serde_json::Value>(base_only).await {
                    Ok(v) => Some(v),
                    Err(alt_err) => {
                        warnings.push(format!("audit_logs ({base_only}) unavailable: {alt_err}"));
                        None
                    }
                }
            } else {
                warnings.push(format!("audit_logs ({primary}) unavailable: {err}"));
                None
            }
        }
        Err(err) => {
            warnings.push(format!("audit_logs ({primary}) failed: {err}"));
            None
        }
    };
    let Some(val) = val else {
        return Vec::new();
    };
    extract_vec_from_json(
        val,
        &["audit_logs", "logs", "audits", "items"],
        "audit_logs",
        warnings,
    )
}

pub async fn fetch_infra_events(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    hours: u32,
    monitor_id: &str,
    warnings: &mut Vec<String>,
) -> Vec<RawInfraEventItem> {
    let path = endpoints.infra_events_path(hours, monitor_id);
    let Some(val) =
        fetch_optional::<serde_json::Value>(client, &path, "infra_events", warnings).await
    else {
        return Vec::new();
    };
    extract_vec_from_json(
        val,
        &["events", "infra_events", "logs", "items"],
        "infra_events",
        warnings,
    )
}

pub async fn fetch_azure_activity_logs(
    client: &Site24x7Client,
    endpoints: &RcaEndpoints,
    hours: u32,
    monitor_id: &str,
    warnings: &mut Vec<String>,
) -> Vec<RawAzureActivityItem> {
    let path = endpoints.azure_activity_logs_path(hours, monitor_id);
    let Some(val) =
        fetch_optional::<serde_json::Value>(client, &path, "azure_activity_logs", warnings).await
    else {
        return Vec::new();
    };
    extract_vec_from_json(
        val,
        &[
            "activity_logs",
            "azure_activity_logs",
            "logs",
            "value",
            "items",
        ],
        "azure_activity_logs",
        warnings,
    )
}

fn extract_vec_from_json<T: DeserializeOwned>(
    val: serde_json::Value,
    candidate_keys: &[&str],
    label: &str,
    warnings: &mut Vec<String>,
) -> Vec<T> {
    if val.is_array() {
        return match serde_json::from_value(val) {
            Ok(items) => items,
            Err(err) => {
                warnings.push(format!("{label} parse warning: {err}"));
                Vec::new()
            }
        };
    }

    if let serde_json::Value::Object(ref map) = val {
        for key in candidate_keys {
            if let Some(sub) = map.get(*key)
                && sub.is_array()
            {
                return match serde_json::from_value(sub.clone()) {
                    Ok(items) => items,
                    Err(err) => {
                        warnings.push(format!("{label}.{key} parse warning: {err}"));
                        Vec::new()
                    }
                };
            }
        }
    }

    Vec::new()
}

fn is_graceful_endpoint_error(err: &AppError) -> bool {
    matches!(
        err,
        AppError::ResourceNotFound(_)
            | AppError::HttpStatus {
                status: 400 | 403 | 404,
                ..
            }
            | AppError::ApiError { .. }
    )
}
