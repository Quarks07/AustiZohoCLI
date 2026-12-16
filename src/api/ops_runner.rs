use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::account_alerts::AccountAlert;
use crate::api::endpoints::Site24x7Service;
use crate::catalog::{CatalogOperation, find_operation, render_request_path};
use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedCatalogRequest {
    pub method: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zaaid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

/// Unified response returned by the 884-operation catalog executor and monitor lifecycle actions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogRunResult {
    pub operation_id: String,
    pub domain: String,
    pub method: String,
    pub path: String,
    pub executed: bool,
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<AccountAlert>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_request: Option<PlannedCatalogRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

impl Site24x7Service {
    /// Executes (or dry-run previews) any of the 884 cataloged Site24x7 API operations.
    ///
    /// Mutating operations (`POST`, `PUT`, `DELETE`, `PATCH`) strictly require
    /// `dry_run == Some(false) && confirm == Some(true)` before sending any HTTP request.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_catalog_operation(
        &self,
        operation_id: &str,
        domain_hint: Option<&str>,
        path_params: &BTreeMap<String, String>,
        query_params: &BTreeMap<String, String>,
        body: Option<&Value>,
        zaaid: Option<&str>,
        dry_run: Option<bool>,
        confirm: Option<bool>,
    ) -> Result<CatalogRunResult, AppError> {
        let op = find_operation(operation_id, domain_hint).ok_or_else(|| {
            AppError::ResourceNotFound(format!(
                "Catalog operation '{operation_id}' not found. Run 's247 ops search <keyword>' to discover operation IDs."
            ))
        })?;
        self.execute_resolved_catalog_operation(
            op,
            path_params,
            query_params,
            body,
            zaaid,
            dry_run,
            confirm,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn execute_resolved_catalog_operation(
        &self,
        op: &CatalogOperation,
        path_params: &BTreeMap<String, String>,
        query_params: &BTreeMap<String, String>,
        body: Option<&Value>,
        zaaid: Option<&str>,
        dry_run: Option<bool>,
        confirm: Option<bool>,
    ) -> Result<CatalogRunResult, AppError> {
        let rendered_path = render_request_path(op, path_params, query_params)?;
        let zaaid_clean = zaaid
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let should_execute = if op.is_write {
            dry_run == Some(false) && confirm == Some(true)
        } else {
            true
        };

        if !should_execute {
            return Ok(CatalogRunResult {
                operation_id: op.id.to_string(),
                domain: op.domain.to_string(),
                method: op.method.to_string(),
                path: rendered_path.clone(),
                executed: false,
                dry_run: true,
                http_status: None,
                data: None,
                alert: None,
                planned_request: Some(PlannedCatalogRequest {
                    method: op.method.to_string(),
                    path: rendered_path,
                    zaaid: zaaid_clean,
                    body: body.cloned(),
                }),
                summary: Some(format!(
                    "Dry-run preview only for mutating operation '{}'. Re-run with --confirm (CLI) or dry_run=false + confirm=true (MCP) to execute.",
                    op.id
                )),
            });
        }

        if self.client().is_mock() {
            return Ok(self.simulate_mock_catalog_call(op, rendered_path, body, zaaid_clean));
        }

        let mut extra_headers: Vec<(&str, &str)> = Vec::new();
        if let Some(ref z) = zaaid_clean {
            extra_headers.push(("zaaid", z.as_str()));
        }

        let (status, raw_body) = match self
            .client()
            .request_raw(op.method, &rendered_path, body, &extra_headers)
            .await
        {
            Ok(pair) => pair,
            Err(err) => {
                if let Some(alert) = AccountAlert::from_app_error(&err, op.domain, op.id) {
                    return Ok(CatalogRunResult {
                        operation_id: op.id.to_string(),
                        domain: op.domain.to_string(),
                        method: op.method.to_string(),
                        path: rendered_path,
                        executed: false,
                        dry_run: false,
                        http_status: alert.http_status,
                        data: None,
                        alert: Some(alert),
                        planned_request: None,
                        summary: None,
                    });
                }
                return Err(err);
            }
        };

        Ok(classify_raw_http_response(
            Some(op),
            op.domain,
            op.id,
            op.method,
            &rendered_path,
            status,
            &raw_body,
        ))
    }

    /// Suspends a monitor via `PUT /monitors/suspend/{monitor_id}` (dry-run unless `--confirm`).
    pub async fn suspend_monitor(
        &self,
        id_or_name: &str,
        confirm: bool,
    ) -> Result<CatalogRunResult, AppError> {
        self.execute_monitor_lifecycle(
            "monitors.suspend",
            "PUT",
            "/monitors/suspend/{monitor_id}",
            id_or_name,
            confirm,
            false,
        )
        .await
    }

    /// Activates a suspended monitor via `PUT /monitors/activate/{monitor_id}` (dry-run unless `--confirm`).
    pub async fn activate_monitor(
        &self,
        id_or_name: &str,
        confirm: bool,
    ) -> Result<CatalogRunResult, AppError> {
        self.execute_monitor_lifecycle(
            "monitors.activate",
            "PUT",
            "/monitors/activate/{monitor_id}",
            id_or_name,
            confirm,
            false,
        )
        .await
    }

    /// Triggers an immediate on-demand poll via `GET /monitors/poll_now/{monitor_id}` (dry-run unless `--confirm`).
    pub async fn poll_now_monitor(
        &self,
        id_or_name: &str,
        confirm: bool,
    ) -> Result<CatalogRunResult, AppError> {
        self.execute_monitor_lifecycle(
            "monitors.poll_now",
            "GET",
            "/monitors/poll_now/{monitor_id}",
            id_or_name,
            confirm,
            true,
        )
        .await
    }

    async fn execute_monitor_lifecycle(
        &self,
        op_id: &str,
        method: &str,
        template_path: &str,
        id_or_name: &str,
        confirm: bool,
        allow_mock_write_preview_only: bool,
    ) -> Result<CatalogRunResult, AppError> {
        let trimmed = id_or_name.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidArgument(
                "Monitor ID or name cannot be empty".to_string(),
            ));
        }
        let monitor_id = if trimmed.chars().all(|c| c.is_ascii_digit()) {
            trimmed.to_string()
        } else {
            self.get_monitor(trimmed).await?.summary.monitor_id
        };
        let path = template_path.replace("{monitor_id}", &monitor_id);

        if !confirm {
            let _ = allow_mock_write_preview_only;
            return Ok(CatalogRunResult {
                operation_id: op_id.to_string(),
                domain: "crud".to_string(),
                method: method.to_string(),
                path: path.clone(),
                executed: false,
                dry_run: true,
                http_status: None,
                data: None,
                alert: None,
                planned_request: Some(PlannedCatalogRequest {
                    method: method.to_string(),
                    path,
                    zaaid: None,
                    body: None,
                }),
                summary: Some(format!(
                    "Dry-run preview for '{op_id}' on monitor '{monitor_id}'. Pass --confirm to execute."
                )),
            });
        }

        if self.client().is_mock() {
            return Ok(CatalogRunResult {
                operation_id: op_id.to_string(),
                domain: "crud".to_string(),
                method: method.to_string(),
                path,
                executed: true,
                dry_run: false,
                http_status: Some(200),
                data: Some(serde_json::json!({
                    "monitor_id": monitor_id,
                    "action": op_id,
                    "status": "simulated_ok"
                })),
                alert: None,
                planned_request: None,
                summary: Some(format!("Simulated {op_id} for monitor {monitor_id}")),
            });
        }

        let (status, raw_body) = self.client().request_raw(method, &path, None, &[]).await?;
        Ok(classify_raw_http_response(
            None, "crud", op_id, method, &path, status, &raw_body,
        ))
    }

    fn simulate_mock_catalog_call(
        &self,
        op: &CatalogOperation,
        rendered_path: String,
        body: Option<&Value>,
        zaaid: Option<String>,
    ) -> CatalogRunResult {
        // First check if mock_data has an existing fixture for this GET path
        if op.method == "GET"
            && let Ok(raw_json) = crate::api::mock_data::response_for_path(&rendered_path)
            && let Ok(parsed) = serde_json::from_str::<Value>(raw_json)
        {
            let unwrapped = match parsed {
                Value::Object(mut map) => map.remove("data").unwrap_or(Value::Object(map)),
                other => other,
            };
            return CatalogRunResult {
                operation_id: op.id.to_string(),
                domain: op.domain.to_string(),
                method: op.method.to_string(),
                path: rendered_path,
                executed: true,
                dry_run: false,
                http_status: Some(200),
                data: Some(unwrapped),
                alert: None,
                planned_request: None,
                summary: Some(format!("Mock response for {}", op.id)),
            };
        }

        // Simulate realistic Account Compatibility Alerts in --mock mode for restricted tiers
        if matches!(op.domain, "msp" | "bu") && zaaid.is_none() {
            let alert = AccountAlert::classify_http(
                Some(op),
                op.domain,
                op.id,
                Some(403),
                r#"{"error_code":1009,"message":"Unauthorized access: account is not an MSP/Business Unit portal."}"#,
            );
            return CatalogRunResult {
                operation_id: op.id.to_string(),
                domain: op.domain.to_string(),
                method: op.method.to_string(),
                path: rendered_path,
                executed: false,
                dry_run: false,
                http_status: Some(403),
                data: None,
                alert: Some(alert),
                planned_request: None,
                summary: None,
            };
        }

        let is_addon_domain = matches!(
            op.domain,
            "servers"
                | "cloud"
                | "network"
                | "ncm"
                | "netflow"
                | "ipam"
                | "rum"
                | "apm"
                | "applogs"
                | "pollers"
                | "tickets"
        );
        if op.account_requirement == "internal" && !is_addon_domain {
            let alert = AccountAlert::classify_http(
                Some(op),
                op.domain,
                op.id,
                Some(401),
                r#"{"error_code":1121,"message":"The OAuth Scope associated with this OAuth Access Token is not authorized for Site24x7.Internal.All."}"#,
            );
            return CatalogRunResult {
                operation_id: op.id.to_string(),
                domain: op.domain.to_string(),
                method: op.method.to_string(),
                path: rendered_path,
                executed: false,
                dry_run: false,
                http_status: Some(401),
                data: None,
                alert: Some(alert),
                planned_request: None,
                summary: None,
            };
        }

        if op.account_requirement.starts_with("addon:") || is_addon_domain {
            let data = serde_json::json!({
                "simulated": true,
                "operation_id": op.id,
                "domain": op.domain,
                "path": &rendered_path,
                "account_requirement": op.account_requirement,
                "items": []
            });
            return CatalogRunResult {
                operation_id: op.id.to_string(),
                domain: op.domain.to_string(),
                method: op.method.to_string(),
                path: rendered_path,
                executed: true,
                dry_run: false,
                http_status: Some(200),
                data: Some(data),
                alert: None,
                planned_request: None,
                summary: Some(format!("Simulated domain mock response for {}", op.id)),
            };
        }

        let data = serde_json::json!({
            "simulated": true,
            "operation_id": op.id,
            "method": op.method,
            "path": &rendered_path,
            "zaaid": zaaid,
            "request_body": body,
        });
        CatalogRunResult {
            operation_id: op.id.to_string(),
            domain: op.domain.to_string(),
            method: op.method.to_string(),
            path: rendered_path,
            executed: true,
            dry_run: false,
            http_status: Some(200),
            data: Some(data),
            alert: None,
            planned_request: None,
            summary: Some(format!("Simulated execution of {}", op.id)),
        }
    }
}

fn classify_raw_http_response(
    op: Option<&CatalogOperation>,
    domain: &str,
    op_id: &str,
    method: &str,
    path: &str,
    status: u16,
    raw_body: &str,
) -> CatalogRunResult {
    if !(200..300).contains(&status) {
        let alert = AccountAlert::classify_http(op, domain, op_id, Some(status), raw_body);
        return CatalogRunResult {
            operation_id: op_id.to_string(),
            domain: domain.to_string(),
            method: method.to_string(),
            path: path.to_string(),
            executed: false,
            dry_run: false,
            http_status: Some(status),
            data: None,
            alert: Some(alert),
            planned_request: None,
            summary: None,
        };
    }

    if let Ok(parsed) = serde_json::from_str::<Value>(raw_body) {
        let err_code = parsed
            .get("error_code")
            .and_then(|c| c.as_i64())
            .or_else(|| {
                parsed
                    .get("code")
                    .and_then(|c| c.as_i64())
                    .filter(|c| *c != 0)
            });
        if err_code.is_some() {
            let alert = AccountAlert::classify_http(op, domain, op_id, Some(status), raw_body);
            return CatalogRunResult {
                operation_id: op_id.to_string(),
                domain: domain.to_string(),
                method: method.to_string(),
                path: path.to_string(),
                executed: false,
                dry_run: false,
                http_status: Some(status),
                data: None,
                alert: Some(alert),
                planned_request: None,
                summary: None,
            };
        }
        let data = match parsed {
            Value::Object(mut map) => map.remove("data").unwrap_or(Value::Object(map)),
            other => other,
        };
        return CatalogRunResult {
            operation_id: op_id.to_string(),
            domain: domain.to_string(),
            method: method.to_string(),
            path: path.to_string(),
            executed: true,
            dry_run: false,
            http_status: Some(status),
            data: Some(data),
            alert: None,
            planned_request: None,
            summary: None,
        };
    }

    CatalogRunResult {
        operation_id: op_id.to_string(),
        domain: domain.to_string(),
        method: method.to_string(),
        path: path.to_string(),
        executed: true,
        dry_run: false,
        http_status: Some(status),
        data: Some(Value::String(raw_body.to_string())),
        alert: None,
        planned_request: None,
        summary: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::client::Site24x7Client;

    #[tokio::test]
    async fn mutating_catalog_operations_strictly_require_confirm() {
        let svc = Site24x7Service::new(Site24x7Client::mock());
        let mut pp = BTreeMap::new();
        pp.insert("monitor_id".to_string(), "mon-103".to_string());

        // Find a write operation taking {monitor_id} or tags create
        let dry = svc
            .execute_catalog_operation(
                "org.tags.create",
                None,
                &BTreeMap::new(),
                &BTreeMap::new(),
                Some(&serde_json::json!({"tag_name": "prod"})),
                None,
                None,
                None,
            )
            .await
            .expect("dry run succeeds");
        assert!(!dry.executed);
        assert!(dry.dry_run);
        assert!(dry.planned_request.is_some());

        // Even with dry_run=false and confirm=false, still refuses execution
        let refused = svc
            .execute_catalog_operation(
                "org.tags.create",
                None,
                &BTreeMap::new(),
                &BTreeMap::new(),
                None,
                None,
                Some(false),
                Some(false),
            )
            .await
            .expect("refused write returns dry run");
        assert!(!refused.executed);
        assert!(refused.dry_run);

        // Only dry_run=false + confirm=true executes
        let exec = svc
            .execute_catalog_operation(
                "org.tags.create",
                None,
                &BTreeMap::new(),
                &BTreeMap::new(),
                Some(&serde_json::json!({"tag_name": "prod"})),
                None,
                Some(false),
                Some(true),
            )
            .await
            .expect("confirmed write succeeds in mock");
        assert!(exec.executed);
        assert!(!exec.dry_run);
        assert_eq!(exec.http_status, Some(200));
    }

    #[tokio::test]
    async fn monitor_lifecycle_shortcuts_and_account_alerts_work_in_mock() {
        let svc = Site24x7Service::new(Site24x7Client::mock());

        let susp_dry = svc
            .suspend_monitor("mon-103", false)
            .await
            .expect("suspend dry");
        assert!(!susp_dry.executed);
        assert!(susp_dry.dry_run);

        let susp_ok = svc
            .suspend_monitor("mon-103", true)
            .await
            .expect("suspend ok");
        assert!(susp_ok.executed);

        let act_ok = svc
            .activate_monitor("mon-103", true)
            .await
            .expect("activate ok");
        assert!(act_ok.executed);

        let poll_ok = svc
            .poll_now_monitor("mon-103", true)
            .await
            .expect("poll ok");
        assert!(poll_ok.executed);

        let msp = svc
            .execute_catalog_operation(
                "msp.customers.list",
                Some("msp"),
                &BTreeMap::new(),
                &BTreeMap::new(),
                None,
                None,
                None,
                None,
            )
            .await
            .expect("msp alert in mock");
        assert!(!msp.executed);
        let alert = msp.alert.expect("account alert");
        assert_eq!(alert.alert_code, "PORTAL_TYPE_UNSUPPORTED");

        let net = svc
            .execute_catalog_operation(
                "network.device_list.list",
                Some("network"),
                &BTreeMap::new(),
                &BTreeMap::new(),
                None,
                None,
                None,
                None,
            )
            .await
            .expect("network list ok");
        assert!(net.executed);
        assert!(net.alert.is_none());
    }
}
