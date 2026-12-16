use crate::error::AppError;

/// Routes a Site24x7 API path (stripped of `/api` prefix, with or without query string)
/// to an embedded Site24x7 v2.0 JSON envelope fixture.
/// Benchmark-only hook (cargo feature `bench-fixtures`, never in release builds): when
/// `S247_BENCH_FIXTURE_DIR` is set, `/current_status`, `/monitors`, and `/monitor_groups`
/// mock responses are read from `<dir>/<name>.json` so large-account scaling can be measured
/// offline. Each file is read once per process and kept for its lifetime.
#[cfg(feature = "bench-fixtures")]
fn bench_fixture_override(normalized: &str) -> Option<&'static str> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static LOADED: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let name = match normalized {
        "/current_status" => "current_status",
        "/monitors" => "monitors",
        "/monitor_groups" => "monitor_groups",
        _ => return None,
    };
    let dir = std::env::var_os("S247_BENCH_FIXTURE_DIR")?;
    let mut map = LOADED
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()?;
    if let Some(body) = map.get(name) {
        return Some(body);
    }
    let raw =
        std::fs::read_to_string(std::path::Path::new(&dir).join(format!("{name}.json"))).ok()?;
    let body: &'static str = Box::leak(raw.into_boxed_str());
    map.insert(name, body);
    Some(body)
}

pub fn response_for_path(path: &str) -> Result<&'static str, AppError> {
    let mut split = path.splitn(2, '?');
    let normalized = split.next().unwrap_or(path).trim_end_matches('/');
    let query = split.next().unwrap_or("");
    let is_long_window = query.contains("period=5") || query.contains("period=25");

    #[cfg(feature = "bench-fixtures")]
    if let Some(body) = bench_fixture_override(normalized) {
        return Ok(body);
    }

    match normalized {
        "/current_status" => Ok(CURRENT_STATUS_JSON),
        "/monitors" => Ok(MONITORS_JSON),
        "/monitor_groups" => Ok(MONITOR_GROUPS_JSON),
        "/threshold_profiles" => Ok(THRESHOLD_PROFILES_JSON),
        "/notification_profiles" => Ok(NOTIFICATION_PROFILES_JSON),
        "/user_groups" => Ok(USER_GROUPS_JSON),
        "/thirdparty_integrations" | "/third_party_services" => Ok(THIRDPARTY_INTEGRATIONS_JSON),
        "/reports/alert_logs" => Ok(ALERT_LOGS_JSON),
        "/maintenance" => Ok(MAINTENANCE_JSON),
        "/audit_logs" => Ok(AUDIT_LOGS_JSON),
        "/reports/events" => Ok(INFRA_EVENTS_JSON),
        "/azure/activity_logs" => Ok(AZURE_ACTIVITY_LOGS_JSON),
        "/it_automation" => Ok(IT_AUTOMATION_JSON),
        "/it_automation/log_report" => Ok(IT_AUTOMATION_LOG_REPORT_JSON),
        "/problems" => Ok(PROBLEMS_JSON),
        "/anomaly_settings" => Ok(ANOMALY_SETTINGS_JSON),
        "/reports/anomaly" => Ok(ANOMALY_REPORT_JSON),
        "/reports/anomaly/count" => Ok(ANOMALY_COUNT_JSON),
        "/reports/ssl_cert/all" => Ok(SSL_CERT_ALL_JSON),
        "/reports/fqdn/ssl_domain_reports" => Ok(FQDN_SSL_DOMAIN_JSON),
        "/reports/website_defacement/all" => Ok(WEBSITE_DEFACEMENT_ALL_JSON),
        "/reports/rbl/all" => Ok(RBL_ALL_JSON),
        "/reports/brand_reputation/all" => Ok(BRAND_REPUTATION_ALL_JSON),
        "/sla_settings" => Ok(SLA_SETTINGS_JSON),
        "/monitors/status/count" => Ok(MONITORS_STATUS_COUNT_JSON),
        "/monitor_types/status/count" => Ok(MONITOR_TYPES_STATUS_COUNT_JSON),
        "/status_dashboards" => Ok(STATUS_DASHBOARDS_JSON),
        "/dashboard_views" => Ok(DASHBOARD_VIEWS_JSON),
        "/tags" => Ok(TAGS_JSON),
        "/rules" => Ok(RULES_JSON),
        "/users" => Ok(USERS_JSON),
        p if p.starts_with("/problems/") && p.ends_with("/causal_paths") => {
            Ok(PROBLEM_CAUSAL_PATHS_JSON)
        }
        p if p.starts_with("/problems/") => Ok(PROBLEM_DETAIL_JSON),
        p if p.starts_with("/monitors/rca/") => Ok(MONITOR_RCA_JSON),
        p if p.starts_with("/monitors/notes/") => {
            let id = p.trim_start_matches("/monitors/notes/");
            if id == "mon-103" || id == "77012000000004049" {
                Ok(MONITOR_NOTES_JSON)
            } else {
                Err(AppError::ApiError {
                    code: 1002,
                    message: "Data not found.".to_string(),
                })
            }
        }
        p if p.starts_with("/reports/top_n/") => Ok(TOP_N_JSON),
        p if p.starts_with("/reports/bottom_n/") => Ok(BOTTOM_N_JSON),
        p if p.starts_with("/reports/trend/") => Ok(TREND_JSON),
        p if p.starts_with("/reports/busy_hours/") => Ok(BUSY_HOURS_JSON),
        p if p.starts_with("/reports/sla_reports/executive_summary/") => Ok(SLA_EXEC_SUMMARY_JSON),
        p if p.starts_with("/monitors/dependency_tree/") => {
            let id = p.trim_start_matches("/monitors/dependency_tree/");
            Ok(dependency_tree_json(id))
        }
        p if p.starts_with("/dependency_tree/") => {
            let id = p.trim_start_matches("/dependency_tree/");
            Ok(dependency_tree_json(id))
        }
        p if p.starts_with("/apm/service_maps/") => {
            let id = p.trim_start_matches("/apm/service_maps/");
            Ok(apm_service_map_json(id))
        }
        p if p.starts_with("/network/layer2_map/") => {
            let id = p.trim_start_matches("/network/layer2_map/");
            Ok(network_layer2_map_json(id))
        }
        p if p.starts_with("/monitors/") => {
            let id = p.trim_start_matches("/monitors/");
            monitor_detail_json(id)
                .ok_or_else(|| AppError::ResourceNotFound(format!("Monitor '{id}' not found")))
        }
        p if p.starts_with("/reports/outages/") => {
            let id = p.trim_start_matches("/reports/outages/");
            Ok(outage_report_json(id, is_long_window))
        }
        p if p.starts_with("/reports/outage/") => {
            let id = p.trim_start_matches("/reports/outage/");
            Ok(outage_report_json(id, is_long_window))
        }
        p if p.starts_with("/reports/availability_summary/group/") => {
            let id = p.trim_start_matches("/reports/availability_summary/group/");
            Ok(availability_group_json(id))
        }
        p if p.starts_with("/reports/availability_summary/") => {
            let id = p.trim_start_matches("/reports/availability_summary/");
            Ok(availability_monitor_json(id))
        }
        p if p.starts_with("/reports/performance/group/") => {
            let id = p.trim_start_matches("/reports/performance/group/");
            Ok(performance_group_json(id))
        }
        p if p.starts_with("/reports/performance/") => {
            let id = p.trim_start_matches("/reports/performance/");
            Ok(performance_monitor_json(id))
        }
        p if p.starts_with("/reports/summary/") => {
            let id = p.trim_start_matches("/reports/summary/");
            Ok(summary_report_json(id))
        }
        p if p.starts_with("/reports/log_reports/") => {
            let id = p.trim_start_matches("/reports/log_reports/");
            Ok(poll_logs_json(id))
        }
        other => Err(AppError::ResourceNotFound(format!(
            "No mock fixture mapped for endpoint '{other}'"
        ))),
    }
}

/// Simulates Site24x7 `POST`, `PUT`, and `DELETE` responses in `--mock` mode without ever
/// mutating live accounts.
pub fn write_response_for_path(
    method: &str,
    path: &str,
    body: Option<&serde_json::Value>,
) -> Result<String, AppError> {
    let normalized = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    match (method, normalized) {
        ("POST", "/it_automation") => {
            let name = body
                .and_then(|b| b.get("action_name"))
                .and_then(|v| v.as_str())
                .unwrap_or("Mock Created Automation");
            let resp = serde_json::json!({
                "code": 0,
                "message": "success",
                "data": {
                    "action_id": "act-mock-999",
                    "action_name": name,
                    "status": 1
                }
            });
            Ok(resp.to_string())
        }
        ("PUT", p) if p.starts_with("/monitors/") => {
            let id = p.trim_start_matches("/monitors/");
            if monitor_detail_json(id).is_none() {
                return Err(AppError::ResourceNotFound(format!(
                    "Monitor '{id}' not found"
                )));
            }
            let action_ids = body
                .and_then(|b| b.get("action_ids"))
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            let resp = serde_json::json!({
                "code": 0,
                "message": "success",
                "data": {
                    "monitor_id": id,
                    "action_ids": action_ids,
                    "updated": true
                }
            });
            Ok(resp.to_string())
        }
        ("DELETE", p) if p.starts_with("/it_automation/") => {
            let id = p.trim_start_matches("/it_automation/");
            let resp = serde_json::json!({
                "code": 0,
                "message": "success",
                "data": {
                    "deleted": true,
                    "action_id": id
                }
            });
            Ok(resp.to_string())
        }
        ("DELETE", p) => {
            let resp = serde_json::json!({
                "code": 0,
                "message": "success",
                "data": {
                    "deleted": true,
                    "path": p
                }
            });
            Ok(resp.to_string())
        }
        _ => Err(AppError::ResourceNotFound(format!(
            "No mock write handler mapped for {method} '{normalized}'"
        ))),
    }
}

fn monitor_detail_json(id: &str) -> Option<&'static str> {
    match id {
        "mon-101" => Some(MON_101_DETAIL_JSON),
        "mon-102" => Some(MON_102_DETAIL_JSON),
        "mon-103" => Some(MON_103_DETAIL_JSON),
        "mon-104" => Some(MON_104_DETAIL_JSON),
        "mon-105" => Some(MON_105_DETAIL_JSON),
        "mon-106" => Some(MON_106_DETAIL_JSON),
        "mon-107" => Some(MON_107_DETAIL_JSON),
        "mon-108" => Some(MON_108_DETAIL_JSON),
        "mon-109" => Some(MON_109_DETAIL_JSON),
        "mon-110" => Some(MON_110_DETAIL_JSON),
        "mon-111" => Some(MON_111_DETAIL_JSON),
        "mon-112" => Some(MON_112_DETAIL_JSON),
        _ => None,
    }
}

fn outage_report_json(id: &str, long_window: bool) -> &'static str {
    if long_window {
        return match id {
            "mon-103" => OUTAGE_MON_103_RCA_JSON,
            "mon-104" => OUTAGE_MON_104_RCA_JSON,
            "mon-107" => OUTAGE_MON_107_JSON,
            "mon-111" => OUTAGE_MON_111_JSON,
            _ => OUTAGE_EMPTY_JSON,
        };
    }
    match id {
        "mon-103" => OUTAGE_MON_103_JSON,
        "mon-104" => OUTAGE_MON_104_JSON,
        "mon-107" => OUTAGE_MON_107_JSON,
        "mon-111" => OUTAGE_MON_111_JSON,
        _ => OUTAGE_EMPTY_JSON,
    }
}

fn availability_group_json(id: &str) -> &'static str {
    match id {
        "grp_prod_web" => AVAILABILITY_GRP_PROD_WEB_JSON,
        "grp_core_api" => AVAILABILITY_GRP_CORE_API_JSON,
        "grp_db_cache" => AVAILABILITY_GRP_DB_CACHE_JSON,
        "grp_edge_cert" => AVAILABILITY_GRP_EDGE_CERT_JSON,
        _ => AVAILABILITY_GRP_ALL_JSON,
    }
}

fn availability_monitor_json(id: &str) -> &'static str {
    match id {
        "mon-103" => AVAILABILITY_MON_103_JSON,
        "mon-104" => AVAILABILITY_MON_104_JSON,
        "mon-107" => AVAILABILITY_MON_107_JSON,
        "mon-111" => AVAILABILITY_MON_111_JSON,
        _ => AVAILABILITY_MON_DEFAULT_JSON,
    }
}

fn performance_group_json(id: &str) -> &'static str {
    match id {
        "grp_core_api" => PERF_GRP_CORE_API_JSON,
        _ => PERF_GRP_DEFAULT_JSON,
    }
}

fn performance_monitor_json(id: &str) -> &'static str {
    match id {
        "mon-103" => PERF_MON_103_JSON,
        "mon-104" => PERF_MON_104_JSON,
        _ => PERF_MON_DEFAULT_JSON,
    }
}

fn summary_report_json(id: &str) -> &'static str {
    match id {
        "mon-103" => SUMMARY_MON_103_JSON,
        _ => SUMMARY_MON_101_JSON,
    }
}

fn poll_logs_json(id: &str) -> &'static str {
    match id {
        "mon-103" => LOGS_MON_103_JSON,
        _ => LOGS_MON_101_JSON,
    }
}

const CURRENT_STATUS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitors": [
      {
        "monitor_id": "mon-101",
        "name": "Checkout Web App",
        "monitor_type": "URL",
        "status": 1,
        "attribute_value": 142.5,
        "last_polled_time": "2026-12-09T12:58:00Z",
        "duration": "14d 6h 12m",
        "group_ids": ["grp_prod_web"],
        "location": "US-East"
      },
      {
        "monitor_id": "mon-102",
        "name": "Marketing Landing",
        "monitor_type": "URL",
        "status": 1,
        "attribute_value": 84.2,
        "last_polled_time": "2026-12-09T12:58:10Z",
        "duration": "30d 0h 0m",
        "group_ids": ["grp_prod_web"],
        "location": "EU-West"
      },
      {
        "monitor_id": "mon-103",
        "name": "Payments Gateway API",
        "monitor_type": "RESTAPI",
        "status": 0,
        "attribute_value": 2450.0,
        "last_polled_time": "2026-12-09T12:59:00Z",
        "duration": "24m 15s",
        "group_ids": ["grp_core_api"],
        "outage_reason": "HTTP 502 Bad Gateway from upstream",
        "location": "US-East"
      },
      {
        "monitor_id": "mon-104",
        "name": "Auth Token Service",
        "monitor_type": "RESTAPI",
        "status": 2,
        "attribute_value": 1890.4,
        "last_polled_time": "2026-12-09T12:58:45Z",
        "duration": "12m 40s",
        "group_ids": ["grp_core_api"],
        "outage_reason": "Response time threshold exceeded (>1500ms)",
        "location": "US-West"
      },
      {
        "monitor_id": "mon-105",
        "name": "Orders GraphQL API",
        "monitor_type": "RESTAPI",
        "status": 1,
        "attribute_value": 118.6,
        "last_polled_time": "2026-12-09T12:58:30Z",
        "duration": "9d 4h 11m",
        "group_ids": ["grp_core_api"],
        "location": "EU-Central"
      },
      {
        "monitor_id": "mon-106",
        "name": "Primary Postgres Node",
        "monitor_type": "SERVER",
        "status": 1,
        "attribute_value": 18.4,
        "last_polled_time": "2026-12-09T12:59:05Z",
        "duration": "45d 2h 0m",
        "group_ids": ["grp_db_cache"],
        "location": "Internal-VPC"
      },
      {
        "monitor_id": "mon-107",
        "name": "Redis Session Cluster",
        "monitor_type": "PORT",
        "status": 3,
        "attribute_value": 980.3,
        "last_polled_time": "2026-12-09T12:58:55Z",
        "duration": "38m 10s",
        "group_ids": ["grp_db_cache"],
        "outage_reason": "Memory saturation at 96% critical threshold",
        "location": "Internal-VPC"
      },
      {
        "monitor_id": "mon-108",
        "name": "Analytics Replica DB",
        "monitor_type": "SERVER",
        "status": 7,
        "attribute_value": null,
        "last_polled_time": "2026-12-09T12:30:00Z",
        "duration": "29m 0s",
        "group_ids": ["grp_db_cache"],
        "outage_reason": "Scheduled schema maintenance window",
        "location": "Internal-VPC"
      },
      {
        "monitor_id": "mon-109",
        "name": "Wildcard TLS *.acme.io",
        "monitor_type": "SSL_CERT",
        "status": 1,
        "attribute_value": 36.7,
        "last_polled_time": "2026-12-09T12:55:00Z",
        "duration": "62d 10h 5m",
        "group_ids": ["grp_edge_cert"],
        "location": "Global"
      },
      {
        "monitor_id": "mon-110",
        "name": "Primary Authoritative DNS",
        "monitor_type": "DNS",
        "status": 1,
        "attribute_value": 22.1,
        "last_polled_time": "2026-12-09T12:58:20Z",
        "duration": "90d 1h 12m",
        "group_ids": ["grp_edge_cert"],
        "location": "US-East"
      },
      {
        "monitor_id": "mon-111",
        "name": "Edge CDN Origin Ingress",
        "monitor_type": "PORT",
        "status": 0,
        "attribute_value": null,
        "last_polled_time": "2026-12-09T12:59:10Z",
        "duration": "15m 50s",
        "group_ids": ["grp_prod_web"],
        "outage_reason": "TCP connection refused on port 443",
        "location": "AP-South"
      },
      {
        "monitor_id": "mon-112",
        "name": "Webhook Relay Worker",
        "monitor_type": "RESTAPI",
        "status": 1,
        "attribute_value": 65.9,
        "last_polled_time": "2026-12-09T12:58:50Z",
        "duration": "11d 19h 3m",
        "group_ids": ["grp_core_api"],
        "location": "US-East"
      }
    ],
    "alarms": [
      {
        "event_id": "ev-001",
        "timestamp": "2026-12-09T12:59:10Z",
        "monitor_id": "mon-111",
        "monitor_name": "Edge CDN Origin Ingress",
        "monitor_type": "PORT",
        "severity": "Down",
        "event_type": "Alarm",
        "duration": "15m 50s",
        "reason": "TCP connection refused on port 443",
        "location": "AP-South"
      },
      {
        "event_id": "ev-002",
        "timestamp": "2026-12-09T12:59:00Z",
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "monitor_type": "RESTAPI",
        "severity": "Down",
        "event_type": "Alarm",
        "duration": "24m 15s",
        "reason": "HTTP 502 Bad Gateway from upstream",
        "location": "US-East"
      },
      {
        "event_id": "ev-003",
        "timestamp": "2026-12-09T12:58:55Z",
        "monitor_id": "mon-107",
        "monitor_name": "Redis Session Cluster",
        "monitor_type": "PORT",
        "severity": "Critical",
        "event_type": "Alarm",
        "duration": "38m 10s",
        "reason": "Memory saturation at 96% critical threshold",
        "location": "Internal-VPC"
      },
      {
        "event_id": "ev-004",
        "timestamp": "2026-12-09T12:58:45Z",
        "monitor_id": "mon-104",
        "monitor_name": "Auth Token Service",
        "monitor_type": "RESTAPI",
        "severity": "Trouble",
        "event_type": "Alarm",
        "duration": "12m 40s",
        "reason": "Response time threshold exceeded (>1500ms)",
        "location": "US-West"
      },
      {
        "event_id": "ev-005",
        "timestamp": "2026-12-09T12:30:00Z",
        "monitor_id": "mon-108",
        "monitor_name": "Analytics Replica DB",
        "monitor_type": "SERVER",
        "severity": "Maintenance",
        "event_type": "StatusChange",
        "duration": "29m 0s",
        "reason": "Scheduled schema maintenance window",
        "location": "Internal-VPC"
      },
      {
        "event_id": "ev-006",
        "timestamp": "2026-12-09T11:42:00Z",
        "monitor_id": "mon-105",
        "monitor_name": "Orders GraphQL API",
        "monitor_type": "RESTAPI",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "4m 10s",
        "reason": "Recovered from transient latency spike",
        "location": "EU-Central"
      },
      {
        "event_id": "ev-007",
        "timestamp": "2026-12-09T10:15:00Z",
        "monitor_id": "mon-101",
        "monitor_name": "Checkout Web App",
        "monitor_type": "URL",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "2m 30s",
        "reason": "Recovered after CDN cache purge",
        "location": "US-East"
      },
      {
        "event_id": "ev-008",
        "timestamp": "2026-12-09T09:05:00Z",
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "monitor_type": "RESTAPI",
        "severity": "Trouble",
        "event_type": "StatusChange",
        "duration": "6m 0s",
        "reason": "TLS handshake latency above 1200ms",
        "location": "EU-West"
      },
      {
        "event_id": "ev-009",
        "timestamp": "2026-12-09T07:50:00Z",
        "monitor_id": "mon-112",
        "monitor_name": "Webhook Relay Worker",
        "monitor_type": "RESTAPI",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "1m 45s",
        "reason": "Queue consumer backlog cleared",
        "location": "US-East"
      },
      {
        "event_id": "ev-010",
        "timestamp": "2026-12-09T06:12:00Z",
        "monitor_id": "mon-104",
        "monitor_name": "Auth Token Service",
        "monitor_type": "RESTAPI",
        "severity": "Critical",
        "event_type": "Outage",
        "duration": "18m 20s",
        "reason": "JWT signing key cache miss storm",
        "location": "US-West"
      },
      {
        "event_id": "ev-011",
        "timestamp": "2026-12-09T04:40:00Z",
        "monitor_id": "mon-107",
        "monitor_name": "Redis Session Cluster",
        "monitor_type": "PORT",
        "severity": "Trouble",
        "event_type": "StatusChange",
        "duration": "9m 15s",
        "reason": "Eviction rate elevated above baseline",
        "location": "Internal-VPC"
      },
      {
        "event_id": "ev-012",
        "timestamp": "2026-12-09T03:00:00Z",
        "monitor_id": "mon-102",
        "monitor_name": "Marketing Landing",
        "monitor_type": "URL",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "1m 10s",
        "reason": "Edge node failover completed",
        "location": "EU-West"
      },
      {
        "event_id": "ev-013",
        "timestamp": "2026-12-09T01:25:00Z",
        "monitor_id": "mon-111",
        "monitor_name": "Edge CDN Origin Ingress",
        "monitor_type": "PORT",
        "severity": "Down",
        "event_type": "Outage",
        "duration": "11m 5s",
        "reason": "Origin health check timed out",
        "location": "AP-South"
      },
      {
        "event_id": "ev-014",
        "timestamp": "2026-12-08T22:10:00Z",
        "monitor_id": "mon-106",
        "monitor_name": "Primary Postgres Node",
        "monitor_type": "SERVER",
        "severity": "Trouble",
        "event_type": "StatusChange",
        "duration": "5m 40s",
        "reason": "Checkpoint I/O wait exceeded 70%",
        "location": "Internal-VPC"
      },
      {
        "event_id": "ev-015",
        "timestamp": "2026-12-08T20:05:00Z",
        "monitor_id": "mon-109",
        "monitor_name": "Wildcard TLS *.acme.io",
        "monitor_type": "SSL_CERT",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "0s",
        "reason": "Certificate renewal verified (89 days remaining)",
        "location": "Global"
      },
      {
        "event_id": "ev-016",
        "timestamp": "2026-12-08T18:30:00Z",
        "monitor_id": "mon-110",
        "monitor_name": "Primary Authoritative DNS",
        "monitor_type": "DNS",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "3m 12s",
        "reason": "DNSSEC signature propagation verified",
        "location": "US-East"
      },
      {
        "event_id": "ev-017",
        "timestamp": "2026-12-08T16:15:00Z",
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "monitor_type": "RESTAPI",
        "severity": "Down",
        "event_type": "Outage",
        "duration": "14m 0s",
        "reason": "Upstream processor returned HTTP 503",
        "location": "US-East"
      },
      {
        "event_id": "ev-018",
        "timestamp": "2026-12-08T14:50:00Z",
        "monitor_id": "mon-105",
        "monitor_name": "Orders GraphQL API",
        "monitor_type": "RESTAPI",
        "severity": "Trouble",
        "event_type": "StatusChange",
        "duration": "7m 30s",
        "reason": "Slow resolver query in inventory subgraph",
        "location": "EU-Central"
      },
      {
        "event_id": "ev-019",
        "timestamp": "2026-12-08T12:00:00Z",
        "monitor_id": "mon-108",
        "monitor_name": "Analytics Replica DB",
        "monitor_type": "SERVER",
        "severity": "Maintenance",
        "event_type": "StatusChange",
        "duration": "30m 0s",
        "reason": "Scheduled vacuum and reindex",
        "location": "Internal-VPC"
      },
      {
        "event_id": "ev-020",
        "timestamp": "2026-12-08T09:40:00Z",
        "monitor_id": "mon-101",
        "monitor_name": "Checkout Web App",
        "monitor_type": "URL",
        "severity": "Critical",
        "event_type": "Outage",
        "duration": "8m 45s",
        "reason": "Cart microservice circuit breaker tripped",
        "location": "US-East"
      },
      {
        "event_id": "ev-021",
        "timestamp": "2026-12-07T21:15:00Z",
        "monitor_id": "mon-107",
        "monitor_name": "Redis Session Cluster",
        "monitor_type": "PORT",
        "severity": "Down",
        "event_type": "Outage",
        "duration": "22m 0s",
        "reason": "Primary shard failover triggered",
        "location": "Internal-VPC"
      },
      {
        "event_id": "ev-022",
        "timestamp": "2026-12-07T17:30:00Z",
        "monitor_id": "mon-104",
        "monitor_name": "Auth Token Service",
        "monitor_type": "RESTAPI",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "3m 50s",
        "reason": "Latency returned below SLA threshold",
        "location": "US-West"
      },
      {
        "event_id": "ev-023",
        "timestamp": "2026-12-07T13:10:00Z",
        "monitor_id": "mon-112",
        "monitor_name": "Webhook Relay Worker",
        "monitor_type": "RESTAPI",
        "severity": "Trouble",
        "event_type": "StatusChange",
        "duration": "10m 20s",
        "reason": "Retry queue depth exceeded 5000",
        "location": "US-East"
      },
      {
        "event_id": "ev-024",
        "timestamp": "2026-12-07T08:00:00Z",
        "monitor_id": "mon-102",
        "monitor_name": "Marketing Landing",
        "monitor_type": "URL",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "2m 0s",
        "reason": "Static asset bundle deployment verified",
        "location": "EU-West"
      },
      {
        "event_id": "ev-025",
        "timestamp": "2026-12-06T19:45:00Z",
        "monitor_id": "mon-111",
        "monitor_name": "Edge CDN Origin Ingress",
        "monitor_type": "PORT",
        "severity": "Critical",
        "event_type": "Outage",
        "duration": "16m 10s",
        "reason": "Packet loss exceeded 15% on ingress",
        "location": "AP-South"
      },
      {
        "event_id": "ev-026",
        "timestamp": "2026-12-06T14:20:00Z",
        "monitor_id": "mon-106",
        "monitor_name": "Primary Postgres Node",
        "monitor_type": "SERVER",
        "severity": "Up",
        "event_type": "StatusChange",
        "duration": "4m 0s",
        "reason": "Connection pool saturation cleared",
        "location": "Internal-VPC"
      },
      {
        "event_id": "ev-027",
        "timestamp": "2026-12-06T09:10:00Z",
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "monitor_type": "RESTAPI",
        "severity": "Down",
        "event_type": "Outage",
        "duration": "19m 30s",
        "reason": "Read timeout waiting for settlement backend",
        "location": "US-East"
      },
      {
        "event_id": "ev-028",
        "timestamp": "2026-12-05T15:00:00Z",
        "monitor_id": "mon-110",
        "monitor_name": "Primary Authoritative DNS",
        "monitor_type": "DNS",
        "severity": "Trouble",
        "event_type": "StatusChange",
        "duration": "6m 15s",
        "reason": "ANYCAST PoP latency spike in APAC",
        "location": "AP-South"
      }
    ]
  }
}"#;

const MONITORS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {"monitor_id": "mon-101", "display_name": "Checkout Web App", "type": "URL", "website": "https://checkout.acme.io/health", "check_frequency": 1, "timeout": 15, "monitor_groups": ["grp_prod_web"], "locations": ["US-East", "EU-West"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-102", "display_name": "Marketing Landing", "type": "URL", "website": "https://www.acme.io", "check_frequency": 5, "timeout": 15, "monitor_groups": ["grp_prod_web"], "locations": ["US-East", "EU-West"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-103", "display_name": "Payments Gateway API", "type": "RESTAPI", "website": "https://api.acme.io/v2/payments/health", "check_frequency": 1, "timeout": 10, "monitor_groups": ["grp_core_api"], "locations": ["US-East", "EU-Central"], "threshold_profile_id": "tp-api-tight", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-104", "display_name": "Auth Token Service", "type": "RESTAPI", "website": "https://auth.acme.io/oauth/health", "check_frequency": 1, "timeout": 10, "monitor_groups": ["grp_core_api"], "locations": ["US-West", "US-East"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-silent", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-105", "display_name": "Orders GraphQL API", "type": "RESTAPI", "website": "https://api.acme.io/graphql", "check_frequency": 1, "timeout": 15, "monitor_groups": ["grp_core_api"], "locations": ["EU-Central"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-106", "display_name": "Primary Postgres Node", "type": "SERVER", "host_name": "pg-primary-01.internal", "check_frequency": 1, "timeout": 20, "monitor_groups": ["grp_db_cache"], "locations": ["Internal-VPC"], "threshold_profile_id": "tp-server-bad", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-empty"]},
    {"monitor_id": "mon-107", "display_name": "Redis Session Cluster", "type": "PORT", "host_name": "redis-01.internal", "ip_address": "10.20.4.15", "check_frequency": 1, "timeout": 10, "monitor_groups": ["grp_db_cache"], "locations": ["Internal-VPC"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-108", "display_name": "Analytics Replica DB", "type": "SERVER", "host_name": "pg-analytics-02.internal", "check_frequency": 5, "timeout": 20, "monitor_groups": ["grp_db_cache"], "locations": ["Internal-VPC"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-109", "display_name": "Wildcard TLS *.acme.io", "type": "SSL_CERT", "domain_name": "www.acme.io", "check_frequency": 60, "timeout": 15, "monitor_groups": ["grp_edge_cert"], "locations": ["Global"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-110", "display_name": "Primary Authoritative DNS", "type": "DNS", "domain_name": "ns1.acme.io", "check_frequency": 5, "timeout": 10, "monitor_groups": ["grp_edge_cert"], "locations": ["US-East", "EU-West"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]},
    {"monitor_id": "mon-111", "display_name": "Edge CDN Origin Ingress", "type": "PORT", "host_name": "edge-origin.acme.io", "check_frequency": 1, "timeout": 10, "monitor_groups": ["grp_prod_web"], "locations": ["AP-South", "US-East"]},
    {"monitor_id": "mon-112", "display_name": "Webhook Relay Worker", "type": "RESTAPI", "website": "https://hooks.acme.io/ping", "check_frequency": 1, "timeout": 10, "monitor_groups": ["grp_core_api"], "locations": ["US-East"], "threshold_profile_id": "tp-web-ok", "notification_profile_id": "np-ops-ok", "user_group_ids": ["ug-sre"]}
  ]
}"#;

const MONITOR_GROUPS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "group_id": "grp_prod_web",
      "display_name": "Production Web",
      "description": "Public storefront and web ingress endpoints",
      "monitors": ["mon-101", "mon-102", "mon-111"]
    },
    {
      "group_id": "grp_core_api",
      "display_name": "Core APIs",
      "description": "Customer-facing transactional REST and GraphQL APIs",
      "monitors": ["mon-103", "mon-104", "mon-105", "mon-112"]
    },
    {
      "group_id": "grp_db_cache",
      "display_name": "Databases & Cache",
      "description": "Primary Postgres and Redis cluster nodes",
      "monitors": ["mon-106", "mon-107", "mon-108"]
    },
    {
      "group_id": "grp_edge_cert",
      "display_name": "Edge & Certificates",
      "description": "Authoritative DNS and TLS certificate checks",
      "monitors": ["mon-109", "mon-110"]
    }
  ]
}"#;

const MON_101_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-101","display_name":"Checkout Web App","type":"URL","website":"https://checkout.acme.io/health","check_frequency":1,"timeout":15,"monitor_groups":["grp_prod_web"],"locations":["US-East","EU-West"],"http_method":"GET","dependency_resource_ids":["mon-103"]}}"#;
const MON_102_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-102","display_name":"Marketing Landing","type":"URL","website":"https://www.acme.io","check_frequency":5,"timeout":15,"monitor_groups":["grp_prod_web"],"locations":["US-East","EU-West"],"http_method":"GET"}}"#;
const MON_103_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-103","display_name":"Payments Gateway API","type":"RESTAPI","website":"https://api.acme.io/v2/payments/health","check_frequency":1,"timeout":10,"monitor_groups":["grp_core_api"],"locations":["US-East","EU-Central"],"http_method":"GET","response_time_threshold_ms":1500,"dependency_resource_ids":["mon-101","mon-104","mon-107","mon-106"]}}"#;
const MON_104_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-104","display_name":"Auth Token Service","type":"RESTAPI","website":"https://auth.acme.io/oauth/health","check_frequency":1,"timeout":10,"monitor_groups":["grp_core_api"],"locations":["US-West","US-East"],"http_method":"POST"}}"#;
const MON_105_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-105","display_name":"Orders GraphQL API","type":"RESTAPI","website":"https://api.acme.io/graphql","check_frequency":1,"timeout":15,"monitor_groups":["grp_core_api"],"locations":["EU-Central"],"http_method":"POST"}}"#;
const MON_106_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-106","display_name":"Primary Postgres Node","type":"SERVER","host_name":"pg-primary-01.internal","check_frequency":1,"timeout":20,"monitor_groups":["grp_db_cache"],"locations":["Internal-VPC"],"os":"Linux"}}"#;
const MON_107_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-107","display_name":"Redis Session Cluster","type":"PORT","host_name":"redis-01.internal","ip_address":"10.20.4.15","port":6379,"check_frequency":1,"timeout":10,"monitor_groups":["grp_db_cache"],"locations":["Internal-VPC"]}}"#;
const MON_108_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-108","display_name":"Analytics Replica DB","type":"SERVER","host_name":"pg-analytics-02.internal","check_frequency":5,"timeout":20,"monitor_groups":["grp_db_cache"],"locations":["Internal-VPC"],"os":"Linux"}}"#;
const MON_109_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-109","display_name":"Wildcard TLS *.acme.io","type":"SSL_CERT","domain_name":"www.acme.io","port":443,"check_frequency":60,"timeout":15,"monitor_groups":["grp_edge_cert"],"locations":["Global"],"days_to_expire":89}}"#;
const MON_110_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-110","display_name":"Primary Authoritative DNS","type":"DNS","domain_name":"ns1.acme.io","check_frequency":5,"timeout":10,"monitor_groups":["grp_edge_cert"],"locations":["US-East","EU-West"],"record_type":"A"}}"#;
const MON_111_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-111","display_name":"Edge CDN Origin Ingress","type":"PORT","host_name":"edge-origin.acme.io","port":443,"check_frequency":1,"timeout":10,"monitor_groups":["grp_prod_web"],"locations":["AP-South","US-East"]}}"#;
const MON_112_DETAIL_JSON: &str = r#"{"code":0,"message":"success","data":{"monitor_id":"mon-112","display_name":"Webhook Relay Worker","type":"RESTAPI","website":"https://hooks.acme.io/ping","check_frequency":1,"timeout":10,"monitor_groups":["grp_core_api"],"locations":["US-East"]}}"#;

const OUTAGE_MON_103_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-103",
    "monitor_name": "Payments Gateway API",
    "outages": [
      {
        "outage_id": "out-103-1",
        "start_time": "2026-12-09T12:34:45Z",
        "end_time": null,
        "duration_secs": 1455,
        "duration": "24m 15s",
        "reason": "HTTP 502 Bad Gateway from upstream",
        "status": "Ongoing"
      },
      {
        "outage_id": "out-103-2",
        "start_time": "2026-12-08T16:15:00Z",
        "end_time": "2026-12-08T16:29:00Z",
        "duration_secs": 840,
        "duration": "14m",
        "reason": "Upstream processor returned HTTP 503",
        "status": "Resolved"
      }
    ]
  }
}"#;

const OUTAGE_MON_104_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-104",
    "monitor_name": "Auth Token Service",
    "outages": [
      {
        "outage_id": "out-104-1",
        "start_time": "2026-12-09T06:12:00Z",
        "end_time": "2026-12-09T06:30:20Z",
        "duration_secs": 1100,
        "duration": "18m 20s",
        "reason": "JWT signing key cache miss storm",
        "status": "Resolved"
      }
    ]
  }
}"#;

const OUTAGE_MON_107_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-107",
    "monitor_name": "Redis Session Cluster",
    "outages": [
      {
        "outage_id": "out-107-1",
        "start_time": "2026-12-07T21:15:00Z",
        "end_time": "2026-12-07T21:37:00Z",
        "duration_secs": 1320,
        "duration": "22m",
        "reason": "Primary shard failover triggered",
        "status": "Resolved"
      }
    ]
  }
}"#;

const OUTAGE_MON_111_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-111",
    "monitor_name": "Edge CDN Origin Ingress",
    "outages": [
      {
        "outage_id": "out-111-1",
        "start_time": "2026-12-09T12:43:20Z",
        "end_time": null,
        "duration_secs": 950,
        "duration": "15m 50s",
        "reason": "TCP connection refused on port 443",
        "status": "Ongoing"
      }
    ]
  }
}"#;

const OUTAGE_EMPTY_JSON: &str = r#"{"code":0,"message":"success","data":{"outages":[]}}"#;

const AVAILABILITY_MON_103_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "info": {
      "monitor_id": "mon-103",
      "monitor_name": "Payments Gateway API",
      "monitor_type": "RESTAPI",
      "availability_percentage": 96.42,
      "downtime_duration": "38m 15s",
      "downtime_secs": 2295,
      "outage_count": 2,
      "mttr_secs": 1147,
      "mtbf_secs": 42052
    }
  }
}"#;

const AVAILABILITY_MON_104_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "info": {
      "monitor_id": "mon-104",
      "monitor_name": "Auth Token Service",
      "monitor_type": "RESTAPI",
      "availability_percentage": 98.73,
      "downtime_duration": "18m 20s",
      "downtime_secs": 1100,
      "outage_count": 1,
      "mttr_secs": 1100,
      "mtbf_secs": 85300
    }
  }
}"#;

const AVAILABILITY_MON_107_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "info": {
      "monitor_id": "mon-107",
      "monitor_name": "Redis Session Cluster",
      "monitor_type": "PORT",
      "availability_percentage": 99.15,
      "downtime_duration": "22m 0s",
      "downtime_secs": 1320,
      "outage_count": 1,
      "mttr_secs": 1320,
      "mtbf_secs": 154000
    }
  }
}"#;

const AVAILABILITY_MON_111_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "info": {
      "monitor_id": "mon-111",
      "monitor_name": "Edge CDN Origin Ingress",
      "monitor_type": "PORT",
      "availability_percentage": 97.78,
      "downtime_duration": "26m 55s",
      "downtime_secs": 1615,
      "outage_count": 2,
      "mttr_secs": 807,
      "mtbf_secs": 42392
    }
  }
}"#;

const AVAILABILITY_MON_DEFAULT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "info": {
      "monitor_id": "mon-101",
      "monitor_name": "Checkout Web App",
      "monitor_type": "URL",
      "availability_percentage": 99.98,
      "downtime_duration": "18s",
      "downtime_secs": 18,
      "outage_count": 0,
      "mttr_secs": 0,
      "mtbf_secs": 86400
    }
  }
}"#;

const AVAILABILITY_GRP_PROD_WEB_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitors": [
      {"monitor_id": "mon-101", "monitor_name": "Checkout Web App", "monitor_type": "URL", "availability_percentage": 99.98, "downtime_duration": "18s", "downtime_secs": 18, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400},
      {"monitor_id": "mon-102", "monitor_name": "Marketing Landing", "monitor_type": "URL", "availability_percentage": 100.0, "downtime_duration": "0s", "downtime_secs": 0, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400},
      {"monitor_id": "mon-111", "monitor_name": "Edge CDN Origin Ingress", "monitor_type": "PORT", "availability_percentage": 97.78, "downtime_duration": "26m 55s", "downtime_secs": 1615, "outage_count": 2, "mttr_secs": 807, "mtbf_secs": 42392}
    ]
  }
}"#;

const AVAILABILITY_GRP_CORE_API_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitors": [
      {"monitor_id": "mon-103", "monitor_name": "Payments Gateway API", "monitor_type": "RESTAPI", "availability_percentage": 96.42, "downtime_duration": "38m 15s", "downtime_secs": 2295, "outage_count": 2, "mttr_secs": 1147, "mtbf_secs": 42052},
      {"monitor_id": "mon-104", "monitor_name": "Auth Token Service", "monitor_type": "RESTAPI", "availability_percentage": 98.73, "downtime_duration": "18m 20s", "downtime_secs": 1100, "outage_count": 1, "mttr_secs": 1100, "mtbf_secs": 85300},
      {"monitor_id": "mon-105", "monitor_name": "Orders GraphQL API", "monitor_type": "RESTAPI", "availability_percentage": 99.92, "downtime_duration": "1m 10s", "downtime_secs": 70, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400},
      {"monitor_id": "mon-112", "monitor_name": "Webhook Relay Worker", "monitor_type": "RESTAPI", "availability_percentage": 99.95, "downtime_duration": "45s", "downtime_secs": 45, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400}
    ]
  }
}"#;

const AVAILABILITY_GRP_DB_CACHE_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitors": [
      {"monitor_id": "mon-106", "monitor_name": "Primary Postgres Node", "monitor_type": "SERVER", "availability_percentage": 100.0, "downtime_duration": "0s", "downtime_secs": 0, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400},
      {"monitor_id": "mon-107", "monitor_name": "Redis Session Cluster", "monitor_type": "PORT", "availability_percentage": 99.15, "downtime_duration": "22m 0s", "downtime_secs": 1320, "outage_count": 1, "mttr_secs": 1320, "mtbf_secs": 154000},
      {"monitor_id": "mon-108", "monitor_name": "Analytics Replica DB", "monitor_type": "SERVER", "availability_percentage": 99.99, "downtime_duration": "10s", "downtime_secs": 10, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400}
    ]
  }
}"#;

const AVAILABILITY_GRP_EDGE_CERT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitors": [
      {"monitor_id": "mon-109", "monitor_name": "Wildcard TLS *.acme.io", "monitor_type": "SSL_CERT", "availability_percentage": 100.0, "downtime_duration": "0s", "downtime_secs": 0, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400},
      {"monitor_id": "mon-110", "monitor_name": "Primary Authoritative DNS", "monitor_type": "DNS", "availability_percentage": 100.0, "downtime_duration": "0s", "downtime_secs": 0, "outage_count": 0, "mttr_secs": 0, "mtbf_secs": 86400}
    ]
  }
}"#;

const AVAILABILITY_GRP_ALL_JSON: &str = AVAILABILITY_GRP_CORE_API_JSON;

const PERF_MON_103_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "attribute": "response_time",
    "unit": "ms",
    "series": [
      {
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "attribute": "response_time",
        "unit": "ms",
        "min_value": 92.4,
        "avg_value": 745.8,
        "max_value": 2450.0,
        "latest_value": 2450.0,
        "sample_count": 24
      }
    ]
  }
}"#;

const PERF_MON_104_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "attribute": "response_time",
    "unit": "ms",
    "series": [
      {
        "monitor_id": "mon-104",
        "monitor_name": "Auth Token Service",
        "attribute": "response_time",
        "unit": "ms",
        "min_value": 41.0,
        "avg_value": 512.3,
        "max_value": 1890.4,
        "latest_value": 1890.4,
        "sample_count": 24
      }
    ]
  }
}"#;

const PERF_MON_DEFAULT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "attribute": "response_time",
    "unit": "ms",
    "series": [
      {
        "monitor_id": "mon-101",
        "monitor_name": "Checkout Web App",
        "attribute": "response_time",
        "unit": "ms",
        "min_value": 78.2,
        "avg_value": 134.6,
        "max_value": 265.1,
        "latest_value": 142.5,
        "sample_count": 24
      }
    ]
  }
}"#;

const PERF_GRP_CORE_API_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "attribute": "response_time",
    "unit": "ms",
    "series": [
      {"monitor_id": "mon-103", "monitor_name": "Payments Gateway API", "attribute": "response_time", "unit": "ms", "min_value": 92.4, "avg_value": 745.8, "max_value": 2450.0, "latest_value": 2450.0, "sample_count": 24},
      {"monitor_id": "mon-104", "monitor_name": "Auth Token Service", "attribute": "response_time", "unit": "ms", "min_value": 41.0, "avg_value": 512.3, "max_value": 1890.4, "latest_value": 1890.4, "sample_count": 24},
      {"monitor_id": "mon-105", "monitor_name": "Orders GraphQL API", "attribute": "response_time", "unit": "ms", "min_value": 64.1, "avg_value": 112.9, "max_value": 210.0, "latest_value": 118.6, "sample_count": 24},
      {"monitor_id": "mon-112", "monitor_name": "Webhook Relay Worker", "attribute": "response_time", "unit": "ms", "min_value": 31.2, "avg_value": 61.4, "max_value": 119.5, "latest_value": 65.9, "sample_count": 24}
    ]
  }
}"#;

const PERF_GRP_DEFAULT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "attribute": "response_time",
    "unit": "ms",
    "series": [
      {"monitor_id": "mon-101", "monitor_name": "Checkout Web App", "attribute": "response_time", "unit": "ms", "min_value": 78.2, "avg_value": 134.6, "max_value": 265.1, "latest_value": 142.5, "sample_count": 24},
      {"monitor_id": "mon-102", "monitor_name": "Marketing Landing", "attribute": "response_time", "unit": "ms", "min_value": 49.0, "avg_value": 81.2, "max_value": 140.8, "latest_value": 84.2, "sample_count": 24}
    ]
  }
}"#;

const SUMMARY_MON_103_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-103",
    "monitor_name": "Payments Gateway API",
    "monitor_type": "RESTAPI",
    "availability_percentage": 96.42,
    "downtime_duration": "38m 15s",
    "outage_count": 2,
    "avg_response_time_ms": 745.8,
    "min_response_time_ms": 92.4,
    "max_response_time_ms": 2450.0
  }
}"#;

const SUMMARY_MON_101_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-101",
    "monitor_name": "Checkout Web App",
    "monitor_type": "URL",
    "availability_percentage": 99.98,
    "downtime_duration": "18s",
    "outage_count": 0,
    "avg_response_time_ms": 134.6,
    "min_response_time_ms": 78.2,
    "max_response_time_ms": 265.1
  }
}"#;

const LOGS_MON_103_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-103",
    "monitor_name": "Payments Gateway API",
    "logs": [
      {"timestamp": "2026-12-09T12:59:00Z", "location": "US-East", "status": 0, "response_time_ms": 2450.0, "detail": "HTTP 502 Bad Gateway from upstream"},
      {"timestamp": "2026-12-09T12:58:00Z", "location": "EU-Central", "status": 0, "response_time_ms": 2380.0, "detail": "HTTP 502 Bad Gateway from upstream"},
      {"timestamp": "2026-12-09T12:57:00Z", "location": "US-East", "status": 0, "response_time_ms": 2410.0, "detail": "HTTP 502 Bad Gateway from upstream"},
      {"timestamp": "2026-12-09T12:34:00Z", "location": "US-East", "status": 1, "response_time_ms": 148.2, "detail": "HTTP 200 OK"}
    ]
  }
}"#;

const LOGS_MON_101_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-101",
    "monitor_name": "Checkout Web App",
    "logs": [
      {"timestamp": "2026-12-09T12:58:00Z", "location": "US-East", "status": 1, "response_time_ms": 142.5, "detail": "HTTP 200 OK"},
      {"timestamp": "2026-12-09T12:57:00Z", "location": "EU-West", "status": 1, "response_time_ms": 156.1, "detail": "HTTP 200 OK"},
      {"timestamp": "2026-12-09T12:56:00Z", "location": "US-East", "status": 1, "response_time_ms": 129.8, "detail": "HTTP 200 OK"}
    ]
  }
}"#;

const OUTAGE_MON_103_RCA_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-103",
    "monitor_name": "Payments Gateway API",
    "outages": [
      {
        "outage_id": "out-103-1",
        "start_time": "2026-12-09T12:34:45Z",
        "end_time": null,
        "duration_secs": 1455,
        "duration": "24m 15s",
        "reason": "HTTP 502 Bad Gateway from upstream",
        "status": "Ongoing"
      },
      {
        "outage_id": "out-103-2",
        "start_time": "2026-12-08T16:15:00Z",
        "end_time": "2026-12-08T16:29:00Z",
        "duration_secs": 840,
        "duration": "14m",
        "reason": "Upstream processor returned HTTP 503",
        "status": "Resolved"
      },
      {
        "outage_id": "out-103-3",
        "start_time": "2026-12-01T16:10:00Z",
        "end_time": "2026-12-01T16:22:00Z",
        "duration_secs": 720,
        "duration": "12m",
        "reason": "Settlement batch job connection pool spike",
        "status": "Resolved"
      },
      {
        "outage_id": "out-103-4",
        "start_time": "2026-11-24T16:20:00Z",
        "end_time": "2026-11-24T16:28:00Z",
        "duration_secs": 480,
        "duration": "8m",
        "reason": "Settlement batch job connection pool spike",
        "status": "Resolved"
      },
      {
        "outage_id": "out-103-5",
        "start_time": "2026-11-24T16:45:00Z",
        "end_time": "2026-11-24T16:50:00Z",
        "duration_secs": 300,
        "duration": "5m",
        "reason": "Upstream TLS handshake flap after restart",
        "status": "Resolved"
      }
    ]
  }
}"#;

const OUTAGE_MON_104_RCA_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monitor_id": "mon-104",
    "monitor_name": "Auth Token Service",
    "outages": [
      {
        "outage_id": "out-104-1",
        "start_time": "2026-12-09T06:12:00Z",
        "end_time": "2026-12-09T06:30:20Z",
        "duration_secs": 1100,
        "duration": "18m 20s",
        "reason": "JWT signing key cache miss storm",
        "status": "Resolved"
      },
      {
        "outage_id": "out-104-2",
        "start_time": "2026-12-09T12:36:30Z",
        "end_time": "2026-12-09T12:48:00Z",
        "duration_secs": 690,
        "duration": "11m 30s",
        "reason": "Downstream timeout waiting for Payments Gateway",
        "status": "Resolved"
      }
    ]
  }
}"#;

const THRESHOLD_PROFILES_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "profile_id": "tp-web-ok",
      "profile_name": "Standard Web & API Threshold",
      "type": "URL",
      "response_time_trouble": 1500,
      "response_time_critical": 4000,
      "poll_count": 2
    },
    {
      "profile_id": "tp-server-bad",
      "profile_name": "Postgres Host Threshold (Misconfigured)",
      "type": "SERVER",
      "cpu_util_trouble": 5,
      "cpu_util_critical": 90,
      "mem_util_trouble": 92,
      "mem_util_critical": 85,
      "poll_count": 1
    },
    {
      "profile_id": "tp-api-tight",
      "profile_name": "Payments Strict Latency Threshold",
      "type": "RESTAPI",
      "response_time_trouble": 30,
      "response_time_critical": 2500,
      "poll_count": 1
    }
  ]
}"#;

const NOTIFICATION_PROFILES_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "profile_id": "np-ops-ok",
      "profile_name": "Primary SRE On-Call",
      "notify_email": true,
      "notify_sms": true,
      "notify_voice": false,
      "notify_push": true,
      "escalation_enabled": true,
      "persistent_alert": true,
      "down_alert_channels": ["email", "sms", "push"],
      "user_group_ids": ["ug-sre"],
      "third_party_services": ["tp-slack-ops"]
    },
    {
      "profile_id": "np-silent",
      "profile_name": "Silent Legacy Profile",
      "notify_email": false,
      "notify_sms": false,
      "notify_voice": false,
      "notify_push": false,
      "escalation_enabled": false,
      "persistent_alert": false,
      "down_alert_channels": [],
      "user_group_ids": ["ug-sre"]
    }
  ]
}"#;

const USER_GROUPS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "user_group_id": "ug-sre",
      "display_name": "SRE Primary Rotation",
      "users": [{"user_id": "u-1", "name": "On-Call SRE"}],
      "email_ids": ["oncall@acme.io"]
    },
    {
      "user_group_id": "ug-empty",
      "display_name": "Unstaffed DBA Group",
      "users": [],
      "email_ids": []
    }
  ]
}"#;

const THIRDPARTY_INTEGRATIONS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "service_id": "tp-slack-ops",
      "name": "Slack #prod-alerts",
      "type": "SLACK",
      "status": "Active",
      "is_enabled": true,
      "mapped_notification_profiles": ["np-ops-ok"]
    },
    {
      "service_id": "tp-pagerduty-unmapped",
      "name": "PagerDuty Payments Escalation",
      "type": "PAGERDUTY",
      "status": "Active",
      "is_enabled": true
    },
    {
      "service_id": "tp-opsgenie-broken",
      "name": "Opsgenie Legacy Webhook",
      "type": "OPSGENIE",
      "status": "Inactive",
      "is_enabled": false
    }
  ]
}"#;

const ALERT_LOGS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "alert_logs": [
      {
        "alert_id": "al-103-2",
        "outage_id": "out-103-2",
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "sent_time": "2026-12-08T16:15:30Z",
        "severity": "Down",
        "channel": "Email/Slack",
        "status": "Sent"
      },
      {
        "alert_id": "al-107-1",
        "outage_id": "out-107-1",
        "monitor_id": "mon-107",
        "monitor_name": "Redis Session Cluster",
        "sent_time": "2026-12-07T21:15:20Z",
        "severity": "Critical",
        "channel": "Email",
        "status": "Sent"
      }
    ]
  }
}"#;

const MAINTENANCE_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "maintenance_id": "maint-108",
      "display_name": "Analytics DB Weekly Vacuum",
      "type": "once",
      "status": "Active",
      "start_time": "2026-12-09T12:30:00Z",
      "end_time": "2026-12-09T14:00:00Z",
      "monitors": ["mon-108"],
      "suppress_alerts": true,
      "selection_type": "monitors"
    },
    {
      "maintenance_id": "maint-upcoming",
      "display_name": "Planned TLS Rotation",
      "type": "once",
      "start_time": "2099-12-15T02:00:00Z",
      "end_time": "2099-12-15T03:00:00Z",
      "monitors": ["mon-109"],
      "suppress_alerts": true,
      "selection_type": "monitors"
    },
    {
      "maintenance_id": "maint-nightly-broad",
      "display_name": "Broad All-Monitor Nightly Window",
      "type": "recurring",
      "start_time": "06:00:00",
      "end_time": "06:35:00",
      "monitors": [],
      "suppress_alerts": true,
      "selection_type": "all"
    },
    {
      "maintenance_id": "maint-stale",
      "display_name": "October Legacy Migration",
      "type": "once",
      "status": "Expired",
      "start_time": "2026-10-01T01:00:00Z",
      "end_time": "2026-10-01T03:00:00Z",
      "monitors": ["mon-102"],
      "suppress_alerts": true,
      "selection_type": "monitors"
    }
  ]
}"#;

fn dependency_tree_json(id: &str) -> &'static str {
    match id {
        "mon-103" => DEP_TREE_MON_103_JSON,
        "mon-106" => DEP_TREE_MON_106_JSON,
        _ => DEP_TREE_EMPTY_JSON,
    }
}

fn apm_service_map_json(_id: &str) -> &'static str {
    APM_SERVICE_MAP_JSON
}

fn network_layer2_map_json(_id: &str) -> &'static str {
    NETWORK_L2_MAP_JSON
}

const DEP_TREE_MON_103_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "root_monitor_id": "mon-103",
    "upstream": [
      {"monitor_id": "mon-101", "relation": "upstream"}
    ],
    "downstream": [
      {"monitor_id": "mon-104", "relation": "downstream"},
      {"monitor_id": "mon-107", "relation": "downstream"},
      {"monitor_id": "mon-106", "relation": "downstream"}
    ]
  }
}"#;

const DEP_TREE_MON_106_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "root_monitor_id": "mon-106",
    "downstream": [
      {"monitor_id": "mon-107"},
      {"monitor_id": "mon-108"}
    ]
  }
}"#;

const DEP_TREE_EMPTY_JSON: &str =
    r#"{"code":0,"message":"success","data":{"dependent_monitors":[]}}"#;

const APM_SERVICE_MAP_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "service_map": {
      "nodes": [
        {"service_id": "mon-103"},
        {"service_id": "mon-104"},
        {"service_id": "mon-105"}
      ],
      "edges": [
        {"source": "mon-103", "target": "mon-104"},
        {"source": "mon-104", "target": "mon-107"}
      ]
    }
  }
}"#;

const NETWORK_L2_MAP_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "nodes": [
      {"node_id": "mon-111"},
      {"node_id": "mon-110"}
    ],
    "links": [
      {"from": "mon-111", "to": "mon-101"}
    ]
  }
}"#;

const AUDIT_LOGS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "audit_logs": [
      {
        "audit_id": "aud-901",
        "timestamp": "2026-12-09T12:22:00Z",
        "action": "UPDATE_THRESHOLD",
        "resource_type": "THRESHOLD_PROFILE",
        "resource_id": "tp-api-tight",
        "performed_by": "ops-admin@acme.io",
        "description": "Lowered response_time_trouble from 1200ms to 30ms for Payments Gateway API"
      },
      {
        "audit_id": "aud-902",
        "timestamp": "2026-12-09T12:20:00Z",
        "action": "UPDATE_NOTIFICATION_PROFILE",
        "resource_type": "MONITOR",
        "resource_id": "mon-104",
        "resource_name": "Auth Token Service",
        "performed_by": "ops-admin@acme.io",
        "description": "Switched notification profile to np-silent during test"
      }
    ]
  }
}"#;

const INFRA_EVENTS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "events": [
      {
        "event_id": "inf-501",
        "timestamp": "2026-12-09T12:33:00Z",
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "event_type": "UPSTREAM_LB_RESET",
        "severity": "Critical",
        "source": "aws-alb-prod",
        "message": "Upstream target group healthy host count dropped below threshold"
      },
      {
        "event_id": "inf-502",
        "timestamp": "2026-12-07T21:14:00Z",
        "monitor_id": "mon-107",
        "monitor_name": "Redis Session Cluster",
        "event_type": "OOM_KILL",
        "severity": "Critical",
        "source": "redis-01.internal",
        "message": "Kernel OOM killer terminated replica sync process"
      }
    ]
  }
}"#;

const AZURE_ACTIVITY_LOGS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "activity_logs": [
      {
        "event_id": "az-101",
        "timestamp": "2026-12-09T12:30:00Z",
        "operation_name": "Microsoft.Compute/virtualMachines/deallocate/action",
        "status": "Succeeded",
        "caller": "azure-autoscale-service",
        "level": "Informational",
        "description": "Azure VM scale event initiated"
      }
    ]
  }
}"#;

const IT_AUTOMATION_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "it_automation": [
      {
        "action_id": "act-201",
        "action_name": "Upstream Pool Auto-Drain Webhook",
        "action_type": 1,
        "status": 1,
        "applicable_type": "RESTAPI",
        "monitors": []
      },
      {
        "action_id": "act-202",
        "action_name": "Systemd App Service Auto-Restart",
        "action_type": 3,
        "status": 1,
        "applicable_type": "SERVER",
        "monitors": ["mon-106"]
      },
      {
        "action_id": "act-203",
        "action_name": "Legacy Disk Cleanup Script",
        "action_type": 2,
        "status": 1,
        "applicable_type": "SERVER",
        "monitors": []
      }
    ]
  }
}"#;

const PROBLEMS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "totalCount": 2,
    "problems": [
      {
        "problem_id": "prob-9001",
        "problem_title": "Checkout API latency spike and upstream payment timeout",
        "problem_status": "OPEN",
        "rca_status": "COMPLETED",
        "issue_type": "CONTRIBUTION",
        "smart_group_name": "Core Checkout Cluster",
        "start_time": "2099-12-15T10:15:00Z",
        "description": "Correlated HTTP 504 errors across Payments Gateway API and Redis Session Cluster."
      },
      {
        "problem_id": "prob-9002",
        "problem_title": "Elevated SSL handshake latency on edge ingress",
        "problem_status": "CLOSED",
        "rca_status": "COMPLETED",
        "issue_type": "ANOMALY",
        "smart_group_name": "Edge TLS Pool",
        "start_time": "2099-12-14T04:10:00Z",
        "end_time": "2099-12-14T04:22:00Z",
        "description": "Transient TLS handshake regression resolved after edge reload."
      }
    ]
  }
}"#;

const PROBLEM_DETAIL_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "problem_id": "prob-9001",
    "problem_title": "Checkout API latency spike and upstream payment timeout",
    "problem_status": "OPEN",
    "rca_status": "COMPLETED",
    "issue_type": "CONTRIBUTION",
    "smart_group_name": "Core Checkout Cluster",
    "start_time": "2099-12-15T10:15:00Z",
    "description": "Correlated HTTP 504 errors across Payments Gateway API and Redis Session Cluster."
  }
}"#;

const PROBLEM_CAUSAL_PATHS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "causal_path_id": "cp-1",
      "detection_type": "CORRELATION",
      "root_cause_reason": "Upstream connection pool saturation on Payments Gateway API",
      "source_attribute_detail": {
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "attribute_name": "Response Time",
        "severity": "Critical"
      }
    }
  ]
}"#;

const MONITOR_RCA_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "outage_id": "out-rca-103",
    "monitor_id": "mon-103",
    "display_name": "Payments Gateway API",
    "website": "https://api.example.com/v1/payments",
    "downtime_start": "2099-12-15T10:15:00Z",
    "downtime_end": "2099-12-15T10:25:00Z",
    "down_duration": "10 Mins",
    "location_name": "Virginia - US",
    "status": "0",
    "reason": "HTTP 504 Gateway Timeout from origin upstream",
    "dig_output": {"answer": "203.0.113.42"},
    "mtr_net_path": {"hops": 9, "packet_loss_pct": 0.0},
    "location_rca_details": {"failed_locations": ["Virginia - US", "Frankfurt - DE"]}
  }
}"#;

const MONITOR_NOTES_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "note_id": "note-103-1",
      "note": "Primary payments upstream uses circuit-breaker fallback on eu-west.",
      "user_name": "sre-oncall@example.com",
      "updated_time": "2099-12-10T08:00:00Z"
    }
  ]
}"#;

const ANOMALY_SETTINGS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "attribute_group_id": "ag-all",
      "attribute_group_name": "All Attributes",
      "enable_scoring": true,
      "enable_alerting": true,
      "l1": 20,
      "l2": 50,
      "l3": 80
    }
  ]
}"#;

const ANOMALY_COUNT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "likely": { "count": 2, "name": "Likely Anomalies" },
    "confirmed": { "count": 1, "name": "Confirmed Anomalies" },
    "info": { "count": 3, "name": "Informational" }
  }
}"#;

const ANOMALY_REPORT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "monthly_anomaly_data": [],
    "anomaly_summary": {
      "monitors": [
        {
          "monitor_id": "mon-103",
          "monitor_name": "Payments Gateway API",
          "attribute_name": "Response Time",
          "severity": "Confirmed",
          "anomaly_score": 86.5,
          "occurred_time": "2099-12-15T09:40:00Z",
          "reason": "Response time 2450ms exceeded baseline 310ms (+690%)"
        },
        {
          "monitor_id": "mon-106",
          "monitor_name": "App Server Worker 02",
          "attribute_name": "CPU Utilization",
          "severity": "Likely",
          "anomaly_score": 58.0,
          "occurred_time": "2099-12-15T08:15:00Z",
          "reason": "Sustained CPU spike above weekday baseline"
        }
      ],
      "monitor_groups": []
    }
  }
}"#;

const SSL_CERT_ALL_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "ssl_cert_report": [
      {
        "no": 1,
        "host_name": "api.example.com",
        "grade": "A+",
        "expire": "68",
        "expiry_date": "2099-02-21T16:54:51Z",
        "issued_date": "2098-11-23T16:54:52Z",
        "vuln": 0,
        "status": 1
      },
      {
        "no": 2,
        "host_name": "legacy-edge.example.com",
        "grade": "B",
        "expire": "14",
        "expiry_date": "2099-01-01T00:00:00Z",
        "issued_date": "2098-01-01T00:00:00Z",
        "vuln": 1,
        "status": 2
      }
    ]
  }
}"#;

const FQDN_SSL_DOMAIN_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "fqdn_details": [
      {
        "name": "SSL - api.example.com",
        "monitor_type": "SSL_CERT",
        "ssl_expiry_days": 68,
        "domain_expiry_days": 240
      },
      {
        "name": "SSL - legacy-edge.example.com",
        "monitor_type": "SSL_CERT",
        "ssl_expiry_days": 14,
        "domain_expiry_days": "-"
      }
    ]
  }
}"#;

const WEBSITE_DEFACEMENT_ALL_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "report_details": {
      "monitor_count": 1,
      "total_links_count": 24,
      "total_defaced_links_count": 0
    },
    "website_defacement_report": [
      {
        "monitorId": "mon-101",
        "display_name": "Production Web Storefront",
        "url": "https://shop.example.com",
        "status": 1,
        "links_count": 24,
        "defaced_links_count": 0
      }
    ]
  }
}"#;

const RBL_ALL_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "report_details": {
      "totalDomains": "2",
      "totalIps": "2",
      "blDomainCount": "0",
      "blIpCount": "0"
    },
    "rbl_ip_report": []
  }
}"#;

const BRAND_REPUTATION_ALL_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "report_details": {
      "total_url": 2,
      "malware_count": "0",
      "phishing_count": "0",
      "unwanted_software_count": "0",
      "threat_type": "ALL"
    },
    "brand_reputation_report": [
      {
        "url": "https://shop.example.com",
        "status": true,
        "is_malware": false,
        "is_phishing": false,
        "is_unwanted_software": false,
        "gsb_threat_info": ""
      },
      {
        "url": "https://api.example.com",
        "status": true,
        "is_malware": false,
        "is_phishing": false,
        "is_unwanted_software": false,
        "gsb_threat_info": ""
      }
    ]
  }
}"#;

const TOP_N_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "report": [
      {
        "monitor_id": "mon-103",
        "monitor_name": "Payments Gateway API",
        "responsetime": { "average": 2450.0, "min": 420.0, "max": 4890.0 },
        "throughput": { "average": 14.2, "min": 8.0, "max": 22.0 },
        "firstbyte_time": { "average": 1820.0, "min": 290.0, "max": 3910.0 }
      },
      {
        "monitor_id": "mon-104",
        "monitor_name": "Auth Token Service",
        "responsetime": { "average": 890.0, "min": 180.0, "max": 1950.0 },
        "throughput": { "average": 28.4, "min": 12.0, "max": 41.0 },
        "firstbyte_time": { "average": 610.0, "min": 120.0, "max": 1220.0 }
      }
    ],
    "info": { "period": 1 }
  }
}"#;

const BOTTOM_N_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "report": [
      {
        "monitor_id": "mon-101",
        "monitor_name": "Production Web Storefront",
        "responsetime": { "average": 92.0, "min": 45.0, "max": 210.0 },
        "throughput": { "average": 95.0, "min": 60.0, "max": 130.0 },
        "firstbyte_time": { "average": 54.0, "min": 28.0, "max": 140.0 }
      }
    ],
    "info": { "period": 1 }
  }
}"#;

const TREND_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "trend": [
      {
        "year": 2099,
        "month": 11,
        "alarm_count": 1,
        "down_count": 0,
        "attribute_value": 410.0,
        "availability_percentage": 99.98
      },
      {
        "year": 2099,
        "month": 12,
        "alarm_count": 4,
        "down_count": 2,
        "attribute_value": 2450.0,
        "availability_percentage": 98.45
      }
    ],
    "info": {
      "resource_name": "Payments Gateway API",
      "attribute_name": "Response Time",
      "unit": "ms"
    }
  }
}"#;

const BUSY_HOURS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "busy_hours": [
      { "period": 0, "value": 185.0 },
      { "period": 9, "value": 740.0 },
      { "period": 14, "value": 1420.0 },
      { "period": 18, "value": 620.0 }
    ],
    "info": {
      "segment_type": 1,
      "segment_type_name": "Hour of Day",
      "unit": "ms"
    }
  }
}"#;

const SLA_SETTINGS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "sla_id": "sla-999",
      "sla_name": "Tier-1 Production SLA",
      "availability_sla": 99.9,
      "response_time_sla": 1000.0
    }
  ]
}"#;

const SLA_EXEC_SUMMARY_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "summary": {
      "best_response_time": { "time": 92.0 }
    },
    "sla_details": [
      {
        "id": "mon-101",
        "name": "Production Web Storefront",
        "availability": { "availability": "99.98", "status": "met" },
        "response_time": { "average": 92.0 }
      },
      {
        "id": "mon-103",
        "name": "Payments Gateway API",
        "availability": { "availability": "98.45", "status": "failed" },
        "response_time": { "average": 2450.0 }
      }
    ],
    "info": {
      "resource_name": "Production Web",
      "period_name": "Last 7 days"
    }
  }
}"#;

const MONITORS_STATUS_COUNT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": {
    "down": { "count": 2 },
    "critical": { "count": 1 },
    "trouble": { "count": 1 },
    "up": { "count": 7 },
    "suspended": { "count": 0 },
    "maintenance": { "count": 1 },
    "discovery": { "count": 0 },
    "configuration_error": { "count": 0 },
    "total": { "count": 12 }
  }
}"#;

const MONITOR_TYPES_STATUS_COUNT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "monitor_type": "URL",
      "monitor_type_name": "Website",
      "up": { "count": 3 },
      "down": { "count": 1 },
      "trouble": { "count": 0 },
      "critical": { "count": 0 },
      "maintenance": { "count": 0 },
      "suspended": { "count": 0 },
      "configuration_error": { "count": 0 },
      "total": { "count": 4 }
    },
    {
      "monitor_type": "RESTAPI",
      "monitor_type_name": "REST API",
      "up": { "count": 2 },
      "down": { "count": 1 },
      "trouble": { "count": 1 },
      "critical": { "count": 0 },
      "maintenance": { "count": 0 },
      "suspended": { "count": 0 },
      "configuration_error": { "count": 0 },
      "total": { "count": 4 }
    }
  ]
}"#;

const STATUS_DASHBOARDS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "status_viewid": "sp-101",
      "display_name": "External Customer Status",
      "status_page_type": 1
    }
  ]
}"#;

const DASHBOARD_VIEWS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "dashboard_viewid": "dv-101",
      "display_name": "NOC Primary Overview",
      "permalink": "https://status.example.com/dv/noc"
    }
  ]
}"#;

const TAGS_JSON: &str = r##"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "tag_id": "tag-prod",
      "tag_name": "env",
      "tag_value": "production",
      "tag_type": 1,
      "tag_color": "#0ea5e9"
    }
  ]
}"##;

const RULES_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "rule_id": "rule-1",
      "rule_name": "Auto-attach Tier-1 Thresholds on RESTAPI",
      "description": "Applies Tier-1 threshold profile to new production RESTAPI monitors"
    }
  ]
}"#;

const USERS_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "zuid": "100001",
      "user_id": "100001",
      "display_name": "sre-admin",
      "email_address": "sre-admin@example.com",
      "user_role": 1,
      "org_role": 2,
      "is_account_contact": true,
      "last_login_time": "2099-12-15T06:00:00Z"
    }
  ]
}"#;

const IT_AUTOMATION_LOG_REPORT_JSON: &str = r#"{
  "code": 0,
  "message": "success",
  "data": [
    {
      "action_id": "act-202",
      "action_name": "Systemd App Service Auto-Restart",
      "action_type": "Server Script",
      "action_status": "Success",
      "action_reason": "Triggered on Critical threshold breach",
      "incident_reason": "CPU > 95%",
      "executed_time": "2099-12-15T08:20:00Z",
      "monitor_name": "App Server Worker 02"
    }
  ]
}"#;
