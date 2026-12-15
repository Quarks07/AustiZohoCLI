use comfy_table::{ContentArrangement, Table, presets::UTF8_FULL_CONDENSED};

use crate::api::phase1_models::{
    AnomalyCountSummary, AnomalyItemRecord, AnomalyListReport, AnomalySettingRecord,
    BrandReputationItemRecord, BrandReputationReport, BusyHoursReport, ConfigRuleRecord,
    DashboardViewRecord, DefacementItemRecord, DefacementReport, FleetStatusCountsReport,
    ItAutomationLogRecord, NativeMonitorRcaReport, OrgContextReport, ProblemDetailReport,
    ProblemsListReport, RankedPerformanceItem, RankedPerformanceReport, RblReport,
    SecurityPostureReport, SlaExecutiveComposite, SslCertSecurityRecord, SslSecurityReport,
    StatusDashboardRecord, TagRecord, TrendReport, UserRecord,
};
use crate::cli::args::OutputFormat;
use crate::cli::format::{Tabular, print_rows, write_json_stdout, write_stdout, write_stdout_line};
use crate::error::AppError;

// ---------------------------------------------------------------------------
// Tabular implementations for list-like Phase 1 models
// ---------------------------------------------------------------------------

impl Tabular for AnomalySettingRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "attribute_group_id",
            "attribute_group_name",
            "enable_scoring",
            "enable_alerting",
            "l1",
            "l2",
            "l3",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        Self::all_columns()
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "attribute_group_id" => self.attribute_group_id.clone(),
            "attribute_group_name" => self.attribute_group_name.clone(),
            "enable_scoring" => self.enable_scoring.to_string(),
            "enable_alerting" => self.enable_alerting.to_string(),
            "l1" => opt_num(self.l1),
            "l2" => opt_num(self.l2),
            "l3" => opt_num(self.l3),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for AnomalyItemRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "monitor_id",
            "monitor_name",
            "attribute_name",
            "severity",
            "anomaly_score",
            "occurred_time",
            "detail",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "monitor_name",
            "attribute_name",
            "severity",
            "anomaly_score",
            "occurred_time",
        ]
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "attribute_name" => self.attribute_name.clone(),
            "severity" => self.severity.clone(),
            "anomaly_score" => opt_num(self.anomaly_score),
            "occurred_time" => self
                .occurred_time
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            "detail" => self.detail.clone().unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for RankedPerformanceItem {
    fn all_columns() -> &'static [&'static str] {
        &[
            "rank",
            "monitor_id",
            "monitor_name",
            "avg_response_time_ms",
            "min_response_time_ms",
            "max_response_time_ms",
            "avg_throughput_kbps",
            "avg_firstbyte_ms",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "rank",
            "monitor_id",
            "monitor_name",
            "avg_response_time_ms",
            "min_response_time_ms",
            "max_response_time_ms",
        ]
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "rank" => self.rank.to_string(),
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "avg_response_time_ms" => opt_ms(self.avg_response_time_ms),
            "min_response_time_ms" => opt_ms(self.min_response_time_ms),
            "max_response_time_ms" => opt_ms(self.max_response_time_ms),
            "avg_throughput_kbps" => opt_num(self.avg_throughput_kbps),
            "avg_firstbyte_ms" => opt_ms(self.avg_firstbyte_ms),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for TagRecord {
    fn all_columns() -> &'static [&'static str] {
        &["tag_id", "tag_name", "tag_value", "tag_type", "tag_color"]
    }
    fn default_columns() -> &'static [&'static str] {
        &["tag_id", "tag_name", "tag_value", "tag_color"]
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "tag_id" => self.tag_id.clone(),
            "tag_name" => self.tag_name.clone(),
            "tag_value" => self.tag_value.clone().unwrap_or_else(|| "-".to_string()),
            "tag_type" => self
                .tag_type
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".to_string()),
            "tag_color" => self.tag_color.clone().unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for ConfigRuleRecord {
    fn all_columns() -> &'static [&'static str] {
        &["rule_id", "rule_name", "description"]
    }
    fn default_columns() -> &'static [&'static str] {
        Self::all_columns()
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "rule_id" => self.rule_id.clone(),
            "rule_name" => self.rule_name.clone(),
            "description" => self.description.clone().unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for UserRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "zuid",
            "display_name",
            "email_address",
            "user_role",
            "org_role",
            "is_account_contact",
            "last_login_time",
        ]
    }
    fn default_columns() -> &'static [&'static str] {
        &[
            "zuid",
            "display_name",
            "email_address",
            "user_role",
            "is_account_contact",
            "last_login_time",
        ]
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "zuid" => self.zuid.clone(),
            "display_name" => self.display_name.clone(),
            "email_address" => self
                .email_address
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            "user_role" => self
                .user_role
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".to_string()),
            "org_role" => self
                .org_role
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".to_string()),
            "is_account_contact" => self.is_account_contact.to_string(),
            "last_login_time" => self
                .last_login_time
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for StatusDashboardRecord {
    fn all_columns() -> &'static [&'static str] {
        &["status_viewid", "display_name", "status_page_type"]
    }
    fn default_columns() -> &'static [&'static str] {
        Self::all_columns()
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "status_viewid" => self.status_viewid.clone(),
            "display_name" => self.display_name.clone(),
            "status_page_type" => self
                .status_page_type
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for DashboardViewRecord {
    fn all_columns() -> &'static [&'static str] {
        &["dashboard_viewid", "display_name", "permalink"]
    }
    fn default_columns() -> &'static [&'static str] {
        Self::all_columns()
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "dashboard_viewid" => self.dashboard_viewid.clone(),
            "display_name" => self.display_name.clone(),
            "permalink" => self.permalink.clone().unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for ItAutomationLogRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "executed_time",
            "action_id",
            "action_name",
            "action_type",
            "action_status",
            "monitor_name",
            "action_reason",
            "incident_reason",
        ]
    }
    fn default_columns() -> &'static [&'static str] {
        &[
            "executed_time",
            "action_name",
            "action_type",
            "action_status",
            "monitor_name",
            "incident_reason",
        ]
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "executed_time" => self
                .executed_time
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            "action_id" => self.action_id.clone(),
            "action_name" => self.action_name.clone(),
            "action_type" => self.action_type.clone().unwrap_or_else(|| "-".to_string()),
            "action_status" => self
                .action_status
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            "monitor_name" => self.monitor_name.clone().unwrap_or_else(|| "-".to_string()),
            "action_reason" => self
                .action_reason
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            "incident_reason" => self
                .incident_reason
                .clone()
                .unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for SslCertSecurityRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "monitor_or_host",
            "grade",
            "ssl_expiry_days",
            "domain_expiry_days",
            "vulnerabilities",
            "status_label",
            "expiry_date",
        ]
    }
    fn default_columns() -> &'static [&'static str] {
        &[
            "monitor_or_host",
            "grade",
            "ssl_expiry_days",
            "domain_expiry_days",
            "vulnerabilities",
            "status_label",
        ]
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "monitor_or_host" => self.monitor_or_host.clone(),
            "grade" => self.grade.clone().unwrap_or_else(|| "-".to_string()),
            "ssl_expiry_days" => self
                .ssl_expiry_days
                .map(|d| format!("{d}d"))
                .unwrap_or_else(|| "-".to_string()),
            "domain_expiry_days" => self
                .domain_expiry_days
                .map(|d| format!("{d}d"))
                .unwrap_or_else(|| "-".to_string()),
            "vulnerabilities" => self.vulnerabilities.to_string(),
            "status_label" => self.status_label.clone(),
            "expiry_date" => self.expiry_date.clone().unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for DefacementItemRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "monitor_id",
            "monitor_name",
            "url",
            "status_label",
            "links_count",
            "defaced_links_count",
        ]
    }
    fn default_columns() -> &'static [&'static str] {
        Self::all_columns()
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "url" => self.url.clone().unwrap_or_else(|| "-".to_string()),
            "status_label" => self.status_label.clone(),
            "links_count" => self.links_count.to_string(),
            "defaced_links_count" => self.defaced_links_count.to_string(),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for BrandReputationItemRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "url",
            "clean",
            "is_malware",
            "is_phishing",
            "is_unwanted_software",
            "threat_info",
        ]
    }
    fn default_columns() -> &'static [&'static str] {
        &["url", "clean", "is_malware", "is_phishing", "threat_info"]
    }
    fn cell_value(&self, col: &str) -> String {
        match col {
            "url" => self.url.clone(),
            "clean" => self.clean.to_string(),
            "is_malware" => self.is_malware.to_string(),
            "is_phishing" => self.is_phishing.to_string(),
            "is_unwanted_software" => self.is_unwanted_software.to_string(),
            "threat_info" => self.threat_info.clone().unwrap_or_else(|| "-".to_string()),
            _ => "-".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Specialized Print Functions
// ---------------------------------------------------------------------------

pub fn print_problems_list(
    report: &ProblemsListReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "problem_id",
                "title",
                "status",
                "rca_status",
                "issue_type",
                "smart_group_name",
                "start_time",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            for p in &report.problems {
                wtr.write_record([
                    p.problem_id.as_str(),
                    p.title.as_str(),
                    p.status.as_str(),
                    p.rca_status.as_deref().unwrap_or("-"),
                    p.issue_type.as_deref().unwrap_or("-"),
                    p.smart_group_name.as_deref().unwrap_or("-"),
                    p.start_time.as_deref().unwrap_or("-"),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "AIOps Problems ({}) — Total: {}",
                report.period, report.total_count
            ))?;
            if report.problems.is_empty() {
                return write_stdout_line("No problems found in this period.");
            }
            let mut t = new_table(&["ID", "TITLE", "STATUS", "RCA", "GROUP", "START TIME"]);
            for p in &report.problems {
                t.add_row(vec![
                    p.problem_id.as_str(),
                    p.title.as_str(),
                    p.status.as_str(),
                    p.rca_status.as_deref().unwrap_or("-"),
                    p.smart_group_name.as_deref().unwrap_or("-"),
                    p.start_time.as_deref().unwrap_or("-"),
                ]);
            }
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_problem_detail(
    detail: &ProblemDetailReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(detail),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "problem_id",
                "title",
                "status",
                "rca_status",
                "causal_paths_count",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            wtr.write_record([
                detail.problem.problem_id.as_str(),
                detail.problem.title.as_str(),
                detail.problem.status.as_str(),
                detail.problem.rca_status.as_deref().unwrap_or("-"),
                &detail.causal_paths.len().to_string(),
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            let mut t = new_table(&["FIELD", "VALUE"]);
            t.add_row(vec!["Problem ID", detail.problem.problem_id.as_str()]);
            t.add_row(vec!["Title", detail.problem.title.as_str()]);
            t.add_row(vec!["Status", detail.problem.status.as_str()]);
            t.add_row(vec![
                "RCA Status",
                detail.problem.rca_status.as_deref().unwrap_or("-"),
            ]);
            t.add_row(vec!["Causal Paths", &detail.causal_paths.len().to_string()]);
            t.add_row(vec![
                "Description",
                detail.problem.description.as_deref().unwrap_or("-"),
            ]);
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_native_monitor_rca(
    report: &NativeMonitorRcaReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "monitor_id",
                "monitor_name",
                "available",
                "outage_id",
                "downtime_start",
                "down_duration",
                "location_name",
                "reason",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            wtr.write_record([
                report.monitor_id.as_str(),
                report.monitor_name.as_str(),
                &report.available.to_string(),
                report.outage_id.as_deref().unwrap_or("-"),
                report.downtime_start.as_deref().unwrap_or("-"),
                report.down_duration.as_deref().unwrap_or("-"),
                report.location_name.as_deref().unwrap_or("-"),
                report
                    .reason
                    .as_deref()
                    .or(report.note.as_deref())
                    .unwrap_or("-"),
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            let mut t = new_table(&["FIELD", "VALUE"]);
            let mon_display = if report.monitor_name.trim().is_empty()
                || report.monitor_name.trim() == report.monitor_id.trim()
            {
                report.monitor_id.clone()
            } else {
                format!("{} ({})", report.monitor_name, report.monitor_id)
            };
            t.add_row(vec!["Monitor", &mon_display]);
            t.add_row(vec!["RCA Available", &report.available.to_string()]);
            t.add_row(vec![
                "Outage ID",
                report.outage_id.as_deref().unwrap_or("-"),
            ]);
            t.add_row(vec![
                "Downtime Start",
                report.downtime_start.as_deref().unwrap_or("-"),
            ]);
            t.add_row(vec![
                "Duration",
                report.down_duration.as_deref().unwrap_or("-"),
            ]);
            t.add_row(vec![
                "Location",
                report.location_name.as_deref().unwrap_or("-"),
            ]);
            t.add_row(vec![
                "Reason / Note",
                report
                    .reason
                    .as_deref()
                    .or(report.note.as_deref())
                    .unwrap_or("-"),
            ]);
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_anomaly_list(
    report: &AnomalyListReport,
    format: OutputFormat,
    cols: Option<&[String]>,
) -> Result<(), AppError> {
    if format == OutputFormat::Json && cols.is_none() {
        return write_json_stdout(report);
    }
    print_rows(&report.items, format, cols)
}

pub fn print_anomaly_count(
    counts: &AnomalyCountSummary,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(counts),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "period",
                "likely_count",
                "confirmed_count",
                "info_count",
                "total_anomalies",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            wtr.write_record([
                counts.period.as_str(),
                &counts.likely_count.to_string(),
                &counts.confirmed_count.to_string(),
                &counts.info_count.to_string(),
                &counts.total_anomalies.to_string(),
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            let mut t = new_table(&["PERIOD", "LIKELY", "CONFIRMED", "INFO", "TOTAL"]);
            t.add_row(vec![
                counts.period.clone(),
                counts.likely_count.to_string(),
                counts.confirmed_count.to_string(),
                counts.info_count.to_string(),
                counts.total_anomalies.to_string(),
            ]);
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_security_posture(
    report: &SecurityPostureReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "overall_risk_level",
                "total_ssl_certs",
                "expiring_soon_count",
                "weak_or_vulnerable_ssl_count",
                "total_defaced_links",
                "blacklisted_count",
                "reputation_threats_count",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            wtr.write_record([
                report.overall_risk_level.as_str(),
                &report.total_ssl_certs.to_string(),
                &report.expiring_soon_count.to_string(),
                &report.weak_or_vulnerable_ssl_count.to_string(),
                &report.total_defaced_links.to_string(),
                &report.blacklisted_count.to_string(),
                &report.reputation_threats_count.to_string(),
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Security Posture Summary — Overall Risk: {}",
                report.overall_risk_level
            ))?;
            let mut t = new_table(&["CHECK DOMAIN", "ITEMS", "FINDINGS / ALERTS"]);
            t.add_row(vec![
                "SSL / FQDN Expiry & Grades".to_string(),
                report.total_ssl_certs.to_string(),
                format!(
                    "{} expiring soon, {} weak/vuln",
                    report.expiring_soon_count, report.weak_or_vulnerable_ssl_count
                ),
            ]);
            t.add_row(vec![
                "Website Defacement".to_string(),
                report.defacement.monitor_count.to_string(),
                format!(
                    "{} defaced links (out of {})",
                    report.total_defaced_links, report.defacement.total_links_count
                ),
            ]);
            t.add_row(vec![
                "RBL IP/Domain Blocklist".to_string(),
                (report.rbl.total_domains + report.rbl.total_ips).to_string(),
                format!("{} blacklisted", report.blacklisted_count),
            ]);
            t.add_row(vec![
                "Brand Reputation (GSB)".to_string(),
                report.brand_reputation.total_urls.to_string(),
                format!("{} threats", report.reputation_threats_count),
            ]);
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_ssl_report(
    report: &SslSecurityReport,
    format: OutputFormat,
    cols: Option<&[String]>,
) -> Result<(), AppError> {
    if format == OutputFormat::Json && cols.is_none() {
        return write_json_stdout(report);
    }
    print_rows(&report.items, format, cols)
}

pub fn print_defacement_report(
    report: &DefacementReport,
    format: OutputFormat,
    cols: Option<&[String]>,
) -> Result<(), AppError> {
    if format == OutputFormat::Json && cols.is_none() {
        return write_json_stdout(report);
    }
    print_rows(&report.items, format, cols)
}

pub fn print_rbl_report(report: &RblReport, format: OutputFormat) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "total_domains",
                "total_ips",
                "blacklisted_domain_count",
                "blacklisted_ip_count",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            wtr.write_record([
                &report.total_domains.to_string(),
                &report.total_ips.to_string(),
                &report.blacklisted_domain_count.to_string(),
                &report.blacklisted_ip_count.to_string(),
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            let mut t = new_table(&["TOTAL DOMAINS", "TOTAL IPS", "BL DOMAINS", "BL IPS"]);
            t.add_row(vec![
                report.total_domains.to_string(),
                report.total_ips.to_string(),
                report.blacklisted_domain_count.to_string(),
                report.blacklisted_ip_count.to_string(),
            ]);
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_brand_reputation_report(
    report: &BrandReputationReport,
    format: OutputFormat,
    cols: Option<&[String]>,
) -> Result<(), AppError> {
    if format == OutputFormat::Json && cols.is_none() {
        return write_json_stdout(report);
    }
    print_rows(&report.items, format, cols)
}

pub fn print_ranked_report(
    report: &RankedPerformanceReport,
    format: OutputFormat,
    cols: Option<&[String]>,
) -> Result<(), AppError> {
    if format == OutputFormat::Json && cols.is_none() {
        return write_json_stdout(report);
    }
    print_rows(&report.items, format, cols)
}

pub fn print_trend_report(report: &TrendReport, format: OutputFormat) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "year",
                "month",
                "alarm_count",
                "down_count",
                "attribute_value",
                "availability_percentage",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            for pt in &report.points {
                wtr.write_record([
                    &pt.year.to_string(),
                    &pt.month.to_string(),
                    &pt.alarm_count.to_string(),
                    &pt.down_count.to_string(),
                    &opt_num(pt.attribute_value),
                    &opt_num(pt.availability_percentage),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Monthly Trend: {} ({})",
                report.monitor_name, report.monitor_id
            ))?;
            let mut t = new_table(&[
                "YEAR-MONTH",
                "ALARMS",
                "DOWNS",
                "ATTRIBUTE",
                "AVAILABILITY (%)",
            ]);
            for pt in &report.points {
                t.add_row(vec![
                    format!("{:04}-{:02}", pt.year, pt.month),
                    pt.alarm_count.to_string(),
                    pt.down_count.to_string(),
                    opt_num(pt.attribute_value),
                    opt_num(pt.availability_percentage),
                ]);
            }
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_busy_hours_report(
    report: &BusyHoursReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record(["bucket", "label", "value", "unit"])
                .map_err(|e| AppError::Other(e.into()))?;
            let unit = report.unit.as_deref().unwrap_or("");
            for b in &report.buckets {
                wtr.write_record([
                    &b.bucket.to_string(),
                    b.label.as_str(),
                    &opt_num(b.value),
                    unit,
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Busy Hours ({}) — Monitor {} | Segment: {}",
                report.period, report.monitor_id, report.segment_type_name
            ))?;
            if let Some(ref peak) = report.peak_bucket {
                write_stdout_line(&format!(
                    "Peak Bucket: {} ({})",
                    peak.label,
                    opt_num(peak.value)
                ))?;
            }
            let mut t = new_table(&["BUCKET", "VALUE"]);
            for b in &report.buckets {
                t.add_row(vec![b.label.clone(), opt_num(b.value)]);
            }
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_sla_composite(
    report: &SlaExecutiveComposite,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "monitor_id",
                "name",
                "availability_pct",
                "response_time_ms",
                "availability_status",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            if let Some(ref exec) = report.executive_summary {
                for row in &exec.items {
                    wtr.write_record([
                        row.monitor_id.as_str(),
                        row.name.as_str(),
                        &opt_num(row.availability_pct),
                        &opt_ms(row.response_time_ms),
                        row.availability_status.as_deref().unwrap_or("-"),
                    ])
                    .map_err(|e| AppError::Other(e.into()))?;
                }
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "SLA Executive Report ({}) — Configured Policies: {}",
                report.period, report.settings_count
            ))?;
            if let Some(ref exec) = report.executive_summary {
                write_stdout_line(&format!(
                    "Group: {} ({}) | Best RT: {}",
                    exec.group_name,
                    exec.group_id,
                    opt_ms(exec.best_response_time_ms)
                ))?;
                let has_rt = exec.items.iter().any(|r| r.response_time_ms.is_some());
                let has_status = exec.items.iter().any(|r| {
                    r.availability_status
                        .as_deref()
                        .is_some_and(|s| !s.is_empty() && s != "-")
                });
                let mut headers = vec!["MONITOR ID", "NAME", "AVAILABILITY (%)"];
                if has_rt {
                    headers.push("RT (MS)");
                }
                if has_status {
                    headers.push("STATUS");
                }
                let mut t = new_table(&headers);
                for row in &exec.items {
                    let mut cells = vec![
                        row.monitor_id.clone(),
                        row.name.clone(),
                        opt_num(row.availability_pct),
                    ];
                    if has_rt {
                        cells.push(opt_ms(row.response_time_ms));
                    }
                    if has_status {
                        cells.push(
                            row.availability_status
                                .clone()
                                .unwrap_or_else(|| "-".to_string()),
                        );
                    }
                    t.add_row(cells);
                }
                write_stdout_line(&t.to_string())?;
            }
            Ok(())
        }
    }
}

pub fn print_fleet_counts(
    report: &FleetStatusCountsReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "monitor_type",
                "display_name",
                "total",
                "up",
                "down",
                "trouble",
                "critical",
                "maintenance",
                "suspended",
                "configuration_error",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            for row in &report.by_type {
                wtr.write_record([
                    row.monitor_type.as_str(),
                    row.display_name.as_str(),
                    &row.total.to_string(),
                    &row.up.to_string(),
                    &row.down.to_string(),
                    &row.trouble.to_string(),
                    &row.critical.to_string(),
                    &row.maintenance.to_string(),
                    &row.suspended.to_string(),
                    &row.configuration_error.to_string(),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Fleet Counts — Total: {} | Up: {} | Down: {} | Trouble: {} | Critical: {} | ConfigErr: {} | Suspended: {}",
                report.total,
                report.up,
                report.down,
                report.trouble,
                report.critical,
                report.configuration_error,
                report.suspended
            ))?;
            let mut t = new_table(&[
                "TYPE",
                "DISPLAY NAME",
                "TOTAL",
                "UP",
                "DOWN",
                "TROUBLE",
                "CRITICAL",
                "CFG_ERR",
                "SUSPENDED",
            ]);
            for row in &report.by_type {
                t.add_row(vec![
                    row.monitor_type.clone(),
                    row.display_name.clone(),
                    row.total.to_string(),
                    row.up.to_string(),
                    row.down.to_string(),
                    row.trouble.to_string(),
                    row.critical.to_string(),
                    row.configuration_error.to_string(),
                    row.suspended.to_string(),
                ]);
            }
            write_stdout_line(&t.to_string())
        }
    }
}

pub fn print_org_context(report: &OrgContextReport, format: OutputFormat) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record(["resource", "count"])
                .map_err(|e| AppError::Other(e.into()))?;
            for (k, v) in [
                ("tags", report.tags_count),
                ("rules", report.rules_count),
                ("users", report.users_count),
                ("status_dashboards", report.status_dashboards_count),
                ("dashboard_views", report.dashboard_views_count),
                ("automation_logs", report.automation_logs_count),
                ("monitor_notes", report.monitor_notes.len()),
            ] {
                wtr.write_record([k, &v.to_string()])
                    .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            let mut t = new_table(&["ORG RESOURCE", "COUNT"]);
            for (k, v) in [
                ("Tags", report.tags_count),
                ("Configuration Rules", report.rules_count),
                ("Users", report.users_count),
                ("Status Dashboards", report.status_dashboards_count),
                ("Dashboard Views", report.dashboard_views_count),
                ("IT Automation Logs (Date)", report.automation_logs_count),
                ("Monitor Notes", report.monitor_notes.len()),
            ] {
                t.add_row(vec![k.to_string(), v.to_string()]);
            }
            write_stdout_line(&t.to_string())
        }
    }
}

fn new_table(headers: &[&str]) -> Table {
    let mut t = Table::new();
    t.load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(headers);
    t
}

fn opt_num(val: Option<f64>) -> String {
    val.map(|v| format!("{v:.2}"))
        .unwrap_or_else(|| "-".to_string())
}

fn opt_ms(val: Option<f64>) -> String {
    val.map(|v| format!("{v:.1} ms"))
        .unwrap_or_else(|| "-".to_string())
}
