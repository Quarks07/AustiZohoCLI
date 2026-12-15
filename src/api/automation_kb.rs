use serde_json::json;

use crate::api::models::{MonitorRecord, MonitorStatus};
use crate::api::rca_models::KbAutomationRecommendation;

/// Built-in deterministic IT Automation Knowledge Base (KB).
///
/// Maps monitor types (`URL`, `RESTAPI`, `WEBSITEDEFACEMENT`, `SERVER`, `K8S`, `AZURE*`, `AWS*`,
/// `APM`, `NETWORK`, `SSL_CERT`, `DNS`, `PORT`) and observed failure signals into actionable
/// Site24x7 IT Automation templates with ready-to-use `POST /it_automation` config payloads.
pub fn recommend_for_monitor(monitor: &MonitorRecord) -> Vec<KbAutomationRecommendation> {
    let mtype = monitor.monitor_type.to_ascii_uppercase();
    let reason_lower = monitor
        .outage_reason
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut recs = Vec::new();

    if matches!(mtype.as_str(), "URL" | "RESTAPI")
        || mtype.contains("HTTP")
        || mtype.contains("API")
    {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-url-webhook-diag".to_string(),
            name: format!("{} - Webhook Diagnostics & Auto-Heal", monitor.name),
            action_type: "Invoke REST API / Webhook".to_string(),
            trigger_condition: if reason_lower.contains("502")
                || reason_lower.contains("503")
                || reason_lower.contains("504")
                || reason_lower.contains("500")
            {
                "On Down / Trouble (HTTP 5xx upstream failure)".to_string()
            } else {
                "On Down / Trouble (HTTP check failure or latency spike)".to_string()
            },
            rationale: "Invokes an internal remediation/runbook webhook (e.g., Kubernetes rollout restart, ALB target drain, or Lambda diagnostics) immediately when HTTP/API health fails.".to_string(),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://runbooks.internal.example/site24x7/http-remediate",
                "action_timeout": 15,
                "send_incident_parameters": true,
                "send_in_json_format": true,
                "send_custom_parameters": false
            }),
        });

        if monitor.status == MonitorStatus::Trouble || reason_lower.contains("response time") {
            recs.push(KbAutomationRecommendation {
                template_id: "kb-url-mark-maint-or-cache".to_string(),
                name: format!("{} - Cache Warm / Upstream Failover Webhook", monitor.name),
                action_type: "Invoke URL".to_string(),
                trigger_condition: "On Trouble (Response time threshold exceeded)".to_string(),
                rationale: "Triggers edge cache purge/warm or secondary upstream failover when response latency crosses Trouble threshold.".to_string(),
                config_template: json!({
                    "action_type": 1,
                    "action_method": "P",
                    "action_url": "https://ops.internal.example/failover-or-warm",
                    "action_timeout": 15,
                    "send_incident_parameters": true,
                    "send_in_json_format": true
                }),
            });
        }
    } else if mtype.contains("DEFACEMENT") {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-defacement-lockdown".to_string(),
            name: format!("{} - CDN Maintenance Page & Security Webhook", monitor.name),
            action_type: "Invoke REST API / Webhook".to_string(),
            trigger_condition: "On Trouble / Critical (Website defacement detected)".to_string(),
            rationale: "Automatically shifts traffic to a safe maintenance banner and notifies WAF/SOC automation when unexpected DOM/content tampering occurs.".to_string(),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://waf-ops.internal.example/enable-safe-origin",
                "action_timeout": 15,
                "send_incident_parameters": true,
                "send_in_json_format": true
            }),
        });
    } else if mtype == "SERVER" || mtype.contains("LINUX") || mtype.contains("WINDOWS") {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-server-service-restart".to_string(),
            name: format!("{} - Critical Daemon Auto-Restart", monitor.name),
            action_type: "Service / Process Restart".to_string(),
            trigger_condition: "On Down / Critical (Target service stopped)".to_string(),
            rationale: "Restarts crashed application or database systemd/Windows services automatically before escalating on-call.".to_string(),
            config_template: json!({
                "action_type": 3,
                "service_name": "app-worker.service",
                "action_timeout": 30
            }),
        });
        recs.push(KbAutomationRecommendation {
            template_id: "kb-server-script-cleanup".to_string(),
            name: format!("{} - CPU/Memory/Disk Triage Script", monitor.name),
            action_type: "Server Script Execution".to_string(),
            trigger_condition: if reason_lower.contains("cpu")
                || reason_lower.contains("mem")
                || reason_lower.contains("disk")
            {
                "On Trouble / Critical (Resource utilization spike)".to_string()
            } else {
                "On Trouble (CPU > 85%, Memory > 85%, or Disk > 90%)".to_string()
            },
            rationale: "Executes bounded host cleanup (log rotation, tmp prune, top thread snapshot) during CPU/Memory/Disk saturation.".to_string(),
            config_template: json!({
                "action_type": 2,
                "script_path": "/opt/sre/scripts/host_triage_cleanup.sh",
                "action_timeout": 60
            }),
        });
    } else if mtype.contains("K8S") || mtype.contains("KUBERNETES") {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-k8s-pod-recycle".to_string(),
            name: format!("{} - Kubernetes Pod / Deployment Restart Webhook", monitor.name),
            action_type: "Invoke REST API / Webhook".to_string(),
            trigger_condition: "On Down / Trouble (CrashLoopBackOff or NotReady pods)".to_string(),
            rationale: "Captures pod logs/events and triggers a controlled deployment rollout restart via cluster automation webhook.".to_string(),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://k8s-ops.internal.example/restart-unhealthy",
                "action_timeout": 20,
                "send_incident_parameters": true,
                "send_in_json_format": true
            }),
        });
    } else if mtype.contains("AZURE") {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-azure-vm-action".to_string(),
            name: format!("{} - Azure VM Restart / Scale Automation", monitor.name),
            action_type: "Azure VM Management".to_string(),
            trigger_condition: "On Down (Azure resource unreachable after 2 polls)".to_string(),
            rationale: "Performs controlled Azure VM restart or scale-out via Site24x7 Azure IT Automation integration.".to_string(),
            config_template: json!({
                "action_type": 20,
                "vm_action": "restart",
                "action_timeout": 60
            }),
        });
    } else if mtype.contains("AWS") || mtype.contains("EC2") || mtype.contains("ECS") {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-aws-ec2-action".to_string(),
            name: format!("{} - AWS EC2 / SSM Remediation", monitor.name),
            action_type: "AWS EC2 / Cloud Management".to_string(),
            trigger_condition: "On Down / Trouble (AWS instance health degraded)".to_string(),
            rationale: "Invokes AWS EC2 reboot or Systems Manager (SSM) Run Command to recover unhealthy instances.".to_string(),
            config_template: json!({
                "action_type": 15,
                "aws_action": "reboot",
                "action_timeout": 60
            }),
        });
    } else if mtype.contains("APM") || mtype.contains("INSIGHT") || mtype.contains("APPLICATION") {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-apm-thread-dump".to_string(),
            name: format!("{} - Thread/Heap Dump & Incident Webhook", monitor.name),
            action_type: "Thread / Heap Dump + Webhook".to_string(),
            trigger_condition: "On Trouble / Critical (Apdex drop or slow transaction spike)".to_string(),
            rationale: "Captures diagnostic thread/heap dumps while latency is elevated before pod/process restart destroys evidence.".to_string(),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://apm-ops.internal.example/capture-thread-dump",
                "action_timeout": 20,
                "send_incident_parameters": true,
                "send_in_json_format": true
            }),
        });
    } else if mtype.contains("NETWORK")
        || mtype.contains("ROUTER")
        || mtype.contains("SWITCH")
        || mtype.contains("SNMP")
    {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-network-trap-webhook".to_string(),
            name: format!("{} - Network Diagnostics & NOC Webhook", monitor.name),
            action_type: "Invoke REST API / Webhook".to_string(),
            trigger_condition: "On Down / Trouble (Packet loss or interface down)".to_string(),
            rationale: "Dispatches automated traceroute/BGP state capture and NetOps ticket enrichment on link degradation.".to_string(),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://netops.internal.example/collect-interface-diag",
                "action_timeout": 20,
                "send_incident_parameters": true,
                "send_in_json_format": true
            }),
        });
    } else if mtype == "SSL_CERT" {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-ssl-renew-webhook".to_string(),
            name: format!("{} - ACME / Cert Renewal Webhook", monitor.name),
            action_type: "Invoke REST API / Webhook".to_string(),
            trigger_condition: "On Trouble (Certificate expiring or chain mismatch)".to_string(),
            rationale: "Triggers automated certificate renewal/re-issuance pipeline before TLS expiry causes customer outage.".to_string(),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://cert-ops.internal.example/acme-renew",
                "action_timeout": 30,
                "send_incident_parameters": true,
                "send_in_json_format": true
            }),
        });
    } else {
        // Generic PORT / DNS / REDIS / DB / custom monitors
        recs.push(KbAutomationRecommendation {
            template_id: "kb-generic-incident-webhook".to_string(),
            name: format!("{} - Incident Runbook Webhook", monitor.name),
            action_type: "Invoke REST API / Webhook".to_string(),
            trigger_condition: "On Down / Critical / Trouble".to_string(),
            rationale: format!(
                "Dispatches incident context for {} ({}) to your automated remediation or PagerDuty/Slack runbook endpoint.",
                monitor.name, monitor.monitor_type
            ),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://runbooks.internal.example/site24x7/incident",
                "action_timeout": 15,
                "send_incident_parameters": true,
                "send_in_json_format": true
            }),
        });
    }

    // Universal secondary recommendation when a monitor is in ConfigurationError or maintenance-like flapping
    if monitor.status == MonitorStatus::ConfigurationError {
        recs.push(KbAutomationRecommendation {
            template_id: "kb-config-err-mark-maint".to_string(),
            name: format!("{} - Alert SRE Config Drift Webhook", monitor.name),
            action_type: "Mark as Maintenance / Config Webhook".to_string(),
            trigger_condition: "On ConfigurationError".to_string(),
            rationale:
                "Flags broken monitor configuration / credentials immediately to monitoring owners."
                    .to_string(),
            config_template: json!({
                "action_type": 1,
                "action_method": "P",
                "action_url": "https://ops.internal.example/site24x7/config-error",
                "action_timeout": 15,
                "send_incident_parameters": true,
                "send_in_json_format": true
            }),
        });
    }

    recs
}

/// Checks whether an existing org IT Automation likely satisfies a KB recommendation.
pub fn kb_matches_existing(
    rec: &KbAutomationRecommendation,
    existing_name: &str,
    existing_type: &str,
) -> bool {
    let ename = existing_name.to_ascii_lowercase();
    let etype = existing_type.to_ascii_lowercase();
    let rtype = rec.action_type.to_ascii_lowercase();

    if rec.template_id.contains("webhook") || rec.template_id.contains("lockdown") {
        return etype.contains("url")
            || etype.contains("webhook")
            || etype.contains("rest api")
            || etype.contains("restapi")
            || ename.contains("webhook")
            || ename.contains("restart")
            || ename.contains("remediate");
    }
    if rec.template_id.contains("service-restart") {
        return etype.contains("service") || ename.contains("service") || ename.contains("restart");
    }
    if rec.template_id.contains("script") {
        return etype.contains("script") || ename.contains("cleanup") || ename.contains("script");
    }
    if rec.template_id.contains("azure") {
        return etype.contains("azure") || ename.contains("azure");
    }
    if rec.template_id.contains("aws") {
        return etype.contains("aws") || ename.contains("ec2") || ename.contains("aws");
    }
    if rec.template_id.contains("thread-dump") {
        return etype.contains("dump") || ename.contains("dump");
    }
    etype.contains(&rtype)
}

/// Determines whether an existing IT Automation is directly applicable to resolve issues
/// on `monitor` (even if not yet mapped to it).
pub fn applicability_reason(
    action_name: &str,
    action_type: &str,
    applicable_type: Option<&str>,
    monitor: &MonitorRecord,
) -> Option<String> {
    let mtype = monitor.monitor_type.to_ascii_uppercase();
    let name_l = action_name.to_ascii_lowercase();
    let type_l = action_type.to_ascii_lowercase();

    if let Some(app_type) = applicable_type.map(str::trim).filter(|s| !s.is_empty())
        && (app_type.eq_ignore_ascii_case(&mtype) || mtype.contains(&app_type.to_ascii_uppercase()))
    {
        return Some(format!(
            "Matches monitor type {mtype} (applicable_type={app_type})"
        ));
    }

    if (type_l.contains("url")
        || type_l.contains("webhook")
        || type_l.contains("rest api")
        || type_l.contains("restapi"))
        && (matches!(
            mtype.as_str(),
            "URL" | "RESTAPI" | "WEBSITEDEFACEMENT" | "PORT" | "SSL_CERT" | "DNS"
        ) || mtype.contains("K8S")
            || mtype.contains("APM")
            || mtype.contains("NETWORK"))
    {
        return Some(format!(
            "Webhook/URL automation is applicable to {mtype} incidents"
        ));
    }

    if (type_l.contains("service") || type_l.contains("script") || name_l.contains("script"))
        && (mtype == "SERVER" || mtype.contains("LINUX") || mtype.contains("WINDOWS"))
    {
        return Some("Host script/service automation applies to SERVER monitors".to_string());
    }

    if type_l.contains("azure") && mtype.contains("AZURE") {
        return Some("Azure VM automation applies to Azure monitors".to_string());
    }

    if type_l.contains("aws") && (mtype.contains("AWS") || mtype.contains("EC2")) {
        return Some("AWS EC2 automation applies to AWS monitors".to_string());
    }

    if (name_l.contains("redis") && monitor.name.to_ascii_lowercase().contains("redis"))
        || (name_l.contains("postgres") && monitor.name.to_ascii_lowercase().contains("postgres"))
        || (name_l.contains("payment") && monitor.name.to_ascii_lowercase().contains("payment"))
    {
        return Some("Name keyword matches target monitor".to_string());
    }

    None
}

/// Converts Site24x7 integer or string `action_type` into a readable label.
pub fn normalize_action_type_label(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) if !s.trim().is_empty() => {
            let trimmed = s.trim();
            if let Ok(code) = trimmed.parse::<u32>() {
                code_to_action_label(code).unwrap_or_else(|| trimmed.to_string())
            } else {
                trimmed.to_string()
            }
        }
        serde_json::Value::Number(n) => n
            .as_u64()
            .and_then(|c| u32::try_from(c).ok())
            .and_then(code_to_action_label)
            .unwrap_or_else(|| n.to_string()),
        _ => "Unknown".to_string(),
    }
}

fn code_to_action_label(code: u32) -> Option<String> {
    let label = match code {
        1 => "Invoke URL / Webhook",
        2 => "Server Script Execution",
        3 => "Service / Process Restart",
        10 => "Mark as Maintenance",
        15 => "AWS EC2 Management",
        20 => "Azure VM Management",
        _ => return None,
    };
    Some(label.to_string())
}
