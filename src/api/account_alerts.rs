use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::CatalogOperation;
use crate::error::AppError;

/// Structured Account Compatibility Alert surfaced when a Site24x7 endpoint is
/// unavailable due to OAuth scope, portal type (MSP/BU), add-on license/plan,
/// internal-only API restriction, unconfigured resource, or rate limiting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountAlert {
    pub alert: bool,
    pub alert_code: String,
    pub domain: String,
    pub operation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<i64>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_account_type: Option<String>,
    pub remediation: String,
}

impl AccountAlert {
    /// Classifies an HTTP status + Site24x7 JSON body using catalog metadata (when known).
    #[allow(clippy::too_many_arguments)]
    pub fn classify_http(
        op: Option<&CatalogOperation>,
        domain: &str,
        operation_id: &str,
        http_status: Option<u16>,
        raw_body: &str,
    ) -> Self {
        let parsed = serde_json::from_str::<Value>(raw_body).ok();
        let error_code = parsed.as_ref().and_then(|v| {
            v.get("error_code")
                .or_else(|| v.get("code"))
                .and_then(|n| n.as_i64())
        });
        let extracted_msg = parsed
            .as_ref()
            .and_then(|v| v.get("message").and_then(|m| m.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                let clean = raw_body.trim();
                if clean.is_empty() {
                    format!("HTTP {} returned by Site24x7 API", http_status.unwrap_or(0))
                } else if clean.contains('<') && clean.to_ascii_lowercase().contains("html") {
                    "Portal returned an HTML authorization/access page".to_string()
                } else {
                    clean.chars().take(240).collect()
                }
            });

        let acct_req = op
            .map(|o| o.account_requirement.as_str())
            .unwrap_or("standard");
        let scopes_vec: Vec<String> = op.map(|o| o.required_scopes.clone()).unwrap_or_default();
        let required_scope = if scopes_vec.is_empty() {
            None
        } else {
            Some(scopes_vec.join(", "))
        };
        let lower_msg = extracted_msg.to_ascii_lowercase();
        let is_internal = acct_req == "internal"
            || scopes_vec.iter().any(|s| s == "Site24x7.Internal.All")
            || lower_msg.contains("site24x7.internal.all");
        let is_msp_or_bu = acct_req == "msp" || acct_req == "bu" || matches!(domain, "msp" | "bu");

        // 1. Rate Limit
        if http_status == Some(429) || error_code == Some(1115) {
            return Self {
                alert: true,
                alert_code: "RATE_LIMITED".to_string(),
                domain: domain.to_string(),
                operation_id: operation_id.to_string(),
                http_status,
                error_code,
                message: extracted_msg,
                required_scope,
                required_account_type: Some(human_account_type(acct_req, domain)),
                remediation: "Site24x7 API quota/rate limit reached. Wait ~60 seconds before retrying, or omit --refresh to reuse the local cache."
                    .to_string(),
            };
        }

        // 2. MSP / Business Unit Portal Type Mismatch (takes precedence over scope checks for msp/bu domains)
        if is_msp_or_bu
            && (matches!(http_status, Some(400..=404))
                || matches!(error_code, Some(1001 | 1002 | 1009 | 1107 | 1121)))
        {
            let portal_label = if acct_req == "bu" || domain == "bu" {
                "Site24x7 Enterprise Business Unit (BU) Portal"
            } else {
                "Site24x7 Managed Service Provider (MSP) Portal"
            };
            return Self {
                alert: true,
                alert_code: "PORTAL_TYPE_UNSUPPORTED".to_string(),
                domain: domain.to_string(),
                operation_id: operation_id.to_string(),
                http_status,
                error_code,
                message: extracted_msg,
                required_scope,
                required_account_type: Some(portal_label.to_string()),
                remediation: format!(
                    "This operation requires a {portal_label} account (with corresponding Msp/Bu OAuth scopes). If using an MSP/BU account, pass --zaaid <customer_zaaid> for customer-scoped routes."
                ),
            };
        }

        // 3. Internal-only Site24x7 portal endpoint
        if is_internal
            && (matches!(http_status, Some(400 | 401 | 403))
                || matches!(error_code, Some(1121 | 1009)))
        {
            return Self {
                alert: true,
                alert_code: "INTERNAL_API_RESTRICTED".to_string(),
                domain: domain.to_string(),
                operation_id: operation_id.to_string(),
                http_status,
                error_code,
                message: extracted_msg,
                required_scope: required_scope.or_else(|| Some("Site24x7.Internal.All".to_string())),
                required_account_type: Some("Site24x7 First-Party Portal Session".to_string()),
                remediation: "This endpoint uses Site24x7.Internal.All, which Zoho OAuth does not grant to external API clients. Use standard public-scope commands (e.g. 's247 monitors list', 's247 reports ...', 's247 problems list') instead."
                    .to_string(),
            };
        }

        // 4. Missing OAuth Scope (HTTP 401 or Zoho error_code 1121)
        if error_code == Some(1121)
            || http_status == Some(401)
            || lower_msg.contains("oauth scope")
            || lower_msg.contains("not authorized")
        {
            let scope_hint = required_scope
                .clone()
                .unwrap_or_else(|| "additional Site24x7 OAuth scope".to_string());
            return Self {
                alert: true,
                alert_code: "SCOPE_MISSING".to_string(),
                domain: domain.to_string(),
                operation_id: operation_id.to_string(),
                http_status,
                error_code,
                message: extracted_msg,
                required_scope: Some(scope_hint.clone()),
                required_account_type: Some(human_account_type(acct_req, domain)),
                remediation: format!(
                    "Your current OAuth access token does not include '{scope_hint}'. Re-authenticate with the required scope (or run 's247 auth login --write' for write operations)."
                ),
            };
        }

        // 5. Plan / Add-on / License Required (402, 403, 1009/3500, or addon:* + plan keywords)
        let plan_keyword = lower_msg.contains("plan")
            || lower_msg.contains("license")
            || lower_msg.contains("upgrade")
            || lower_msg.contains("subscription")
            || lower_msg.contains("addon")
            || lower_msg.contains("not enabled")
            || lower_msg.contains("unauthorized access");
        if matches!(http_status, Some(402 | 403))
            || matches!(error_code, Some(1009 | 1101 | 1200 | 1201 | 3500))
            || plan_keyword
            || (acct_req.starts_with("addon:") && http_status == Some(400))
        {
            return Self {
                alert: true,
                alert_code: "PLAN_OR_LICENSE_REQUIRED".to_string(),
                domain: domain.to_string(),
                operation_id: operation_id.to_string(),
                http_status,
                error_code,
                message: extracted_msg,
                required_scope,
                required_account_type: Some(human_account_type(acct_req, domain)),
                remediation: format!(
                    "This feature/module ({}) is not enabled or licensed on the current Site24x7 plan/portal. Verify add-on licensing in Site24x7 Admin -> Subscriptions.",
                    human_account_type(acct_req, domain)
                ),
            };
        }

        // 6. Resource / Module Not Configured (HTTP 404 or error_code 1002)
        Self {
            alert: true,
            alert_code: "NOT_CONFIGURED".to_string(),
            domain: domain.to_string(),
            operation_id: operation_id.to_string(),
            http_status,
            error_code,
            message: extracted_msg,
            required_scope,
            required_account_type: Some(human_account_type(acct_req, domain)),
            remediation: "No data or matching resource exists for this operation on the target account. Check monitor/resource IDs and required parameters with 's247 ops describe <operation_id>'."
                .to_string(),
        }
    }

    /// Maps an `AppError` returned by existing Site24x7 endpoints into a clean `AccountAlert`
    /// when it represents an account/scope/plan/rate-limit/config condition.
    pub fn from_app_error(err: &AppError, domain: &str, operation_id: &str) -> Option<Self> {
        match err {
            AppError::InsufficientWriteScope {
                status,
                path,
                dc,
                body,
            } => Some(Self {
                alert: true,
                alert_code: "SCOPE_MISSING".to_string(),
                domain: domain.to_string(),
                operation_id: operation_id.to_string(),
                http_status: Some(*status),
                error_code: None,
                message: format!("Write access denied for {path}: {}", body.chars().take(180).collect::<String>()),
                required_scope: Some("Site24x7.Admin.Update / Site24x7.Operations.Create".to_string()),
                required_account_type: Some("Standard / Admin Write Access".to_string()),
                remediation: format!("Run 's247 auth login --write --dc {dc}' to authorize write scopes."),
            }),
            AppError::RateLimited(body) => Some(Self::classify_http(
                None,
                domain,
                operation_id,
                Some(429),
                body,
            )),
            AppError::HttpStatus { status, body } => Some(Self::classify_http(
                None,
                domain,
                operation_id,
                Some(*status),
                body,
            )),
            AppError::ApiError { code, message } => {
                let synthetic = serde_json::json!({
                    "error_code": code,
                    "message": message,
                })
                .to_string();
                Some(Self::classify_http(None, domain, operation_id, None, &synthetic))
            }
            AppError::ResourceNotFound(msg) => Some(Self {
                alert: true,
                alert_code: "NOT_CONFIGURED".to_string(),
                domain: domain.to_string(),
                operation_id: operation_id.to_string(),
                http_status: Some(404),
                error_code: Some(1002),
                message: msg.clone(),
                required_scope: None,
                required_account_type: None,
                remediation: "Verify the target monitor/group ID or confirm this feature is configured on your Site24x7 account."
                    .to_string(),
            }),
            _ => None,
        }
    }

    /// Formats a clean, secret-free terminal warning panel for `table` output.
    pub fn render_terminal_panel(&self) -> String {
        let mut lines = vec![
            format!(
                "[Account Compatibility Alert: {}] ({})",
                self.alert_code, self.operation_id
            ),
            format!("  Domain:       {}", self.domain),
            format!("  Reason:       {}", self.message),
        ];
        if let Some(ref scope) = self.required_scope {
            lines.push(format!("  Req. Scope:   {scope}"));
        }
        if let Some(ref acct) = self.required_account_type {
            lines.push(format!("  Req. Account: {acct}"));
        }
        lines.push(format!("  Next Step:    {}", self.remediation));
        lines.join("\n")
    }
}

fn human_account_type(acct_req: &str, domain: &str) -> String {
    match acct_req {
        "msp" => "Site24x7 MSP Portal".to_string(),
        "bu" => "Site24x7 Enterprise Business Unit (BU) Portal".to_string(),
        "internal" => "Site24x7 Internal Portal Session".to_string(),
        other if other.starts_with("addon:") => {
            let mod_name = other.trim_start_matches("addon:");
            format!("Site24x7 Add-on Module ({mod_name})")
        }
        _ => match domain {
            "msp" => "Site24x7 MSP Portal".to_string(),
            "bu" => "Site24x7 Enterprise Business Unit (BU) Portal".to_string(),
            _ => "Standard Site24x7 Account".to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::find_operation;

    #[test]
    fn classifies_all_account_compatibility_alert_types() {
        let internal = AccountAlert::classify_http(
            None,
            "core",
            "core.search.list",
            Some(401),
            r#"{"error_code":1121,"message":"Invalid OAuth scope. Required: Site24x7.Internal.All"}"#,
        );
        assert_eq!(internal.alert_code, "INTERNAL_API_RESTRICTED");
        assert!(
            internal
                .render_terminal_panel()
                .contains("INTERNAL_API_RESTRICTED")
        );

        let scope = AccountAlert::classify_http(
            None,
            "core",
            "monitors.suspend",
            Some(401),
            r#"{"error_code":1121,"message":"Invalid OAuth scope. Required: Site24x7.Operations.Update"}"#,
        );
        assert_eq!(scope.alert_code, "SCOPE_MISSING");

        let msp_op = find_operation("msp.customers.list", Some("msp"));
        let portal = AccountAlert::classify_http(
            msp_op,
            "msp",
            "msp.customers.list",
            Some(403),
            r#"{"error_code":1009,"message":"MSP Portal access required"}"#,
        );
        assert_eq!(portal.alert_code, "PORTAL_TYPE_UNSUPPORTED");

        let plan = AccountAlert::classify_http(
            None,
            "netflow",
            "netflow.discovered_devices.list",
            Some(403),
            r#"{"error_code":3500,"message":"Addon license subscription upgrade required"}"#,
        );
        assert_eq!(plan.alert_code, "PLAN_OR_LICENSE_REQUIRED");

        let not_cfg = AccountAlert::classify_http(
            None,
            "servers",
            "servers.inventory.list",
            Some(404),
            r#"{"error_code":1002,"message":"Resource not found"}"#,
        );
        assert_eq!(not_cfg.alert_code, "NOT_CONFIGURED");

        let rl = AccountAlert::classify_http(
            None,
            "core",
            "core.tags.list",
            Some(429),
            "Rate limit exceeded",
        );
        assert_eq!(rl.alert_code, "RATE_LIMITED");
    }
}
