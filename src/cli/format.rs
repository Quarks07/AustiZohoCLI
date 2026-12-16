use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};

use comfy_table::{ContentArrangement, Table, presets::UTF8_FULL_CONDENSED};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::api::models::{
    AvailabilityReportRow, DashboardGroupSummary, DashboardOverview, EventRecord, MonitorDetail,
    MonitorGroupRecord, MonitorRecord, OutageRecord, PerformanceReportRow, PollLogRecord,
    SummaryReport,
};
use crate::api::query::PaginatedResult;
use crate::api::rca_models::{
    ActivityAttributionReport, AlertingAuditReport, DependencyImpactSummary, FullRcaReport,
    ItAutomationApplyResult, ItAutomationAuditReport, MaintenanceAuditReport,
    OutagePatternAnalysis,
};
use crate::cli::args::OutputFormat;
use crate::error::AppError;

/// Trait enabling dynamic column projection and rendering across Table, CSV, and JSON.
pub trait Tabular: Serialize {
    fn all_columns() -> &'static [&'static str];
    fn default_columns() -> &'static [&'static str];

    fn resolve_column_alias(col: &str) -> &str {
        col
    }

    fn cell_value(&self, col: &str) -> String;

    /// Maps a canonical tabular column key to its JSON field name on `Self` when they differ.
    fn json_field_key(col: &str) -> &str {
        col
    }
}

impl Tabular for MonitorRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "monitor_id",
            "name",
            "type",
            "status",
            "status_code",
            "response_time_ms",
            "last_polled",
            "duration",
            "groups",
            "group_ids",
            "target",
            "outage_reason",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "monitor_id",
            "name",
            "type",
            "status",
            "response_time_ms",
            "duration",
            "groups",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "monitor_id",
            "monitor" => "name",
            "monitor_type" => "type",
            "rt" | "response_time" | "latency" => "response_time_ms",
            "polled" | "time" => "last_polled",
            "group" | "group_names" => "groups",
            "reason" => "outage_reason",
            other => other,
        }
    }

    fn json_field_key(col: &str) -> &str {
        match col {
            "type" => "monitor_type",
            "groups" => "group_names",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "monitor_id" => self.monitor_id.clone(),
            "name" => self.name.clone(),
            "type" => self.monitor_type.clone(),
            "status" => self.status.to_string(),
            "status_code" => self.status_code.to_string(),
            "response_time_ms" => format_opt_ms(self.response_time_ms),
            "last_polled" => opt_str(&self.last_polled),
            "duration" => opt_str(&self.duration),
            "groups" => join_or_dash(&self.group_names),
            "group_ids" => join_or_dash(&self.group_ids),
            "target" => opt_str(&self.target),
            "outage_reason" => opt_str(&self.outage_reason),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for MonitorGroupRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "group_id",
            "display_name",
            "description",
            "total_monitors",
            "up",
            "down",
            "trouble",
            "critical",
            "maintenance",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "group_id",
            "display_name",
            "total_monitors",
            "up",
            "down",
            "trouble",
            "critical",
            "maintenance",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "group_id",
            "name" | "group" => "display_name",
            "total" | "count" => "total_monitors",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "group_id" => self.group_id.clone(),
            "display_name" => self.display_name.clone(),
            "description" => opt_str(&self.description),
            "total_monitors" => self.total_monitors.to_string(),
            "up" => self.up.to_string(),
            "down" => self.down.to_string(),
            "trouble" => self.trouble.to_string(),
            "critical" => self.critical.to_string(),
            "maintenance" => self.maintenance.to_string(),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for DashboardGroupSummary {
    fn all_columns() -> &'static [&'static str] {
        &[
            "bucket_id",
            "bucket_name",
            "total",
            "up",
            "down",
            "trouble",
            "critical",
            "maintenance",
            "health_pct",
            "avg_response_time_ms",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "bucket_name",
            "total",
            "up",
            "down",
            "trouble",
            "critical",
            "maintenance",
            "health_pct",
            "avg_response_time_ms",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "bucket_id",
            "name" | "group" | "type" => "bucket_name",
            "health" => "health_pct",
            "rt" | "response_time" => "avg_response_time_ms",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "bucket_id" => self.bucket_id.clone(),
            "bucket_name" => self.bucket_name.clone(),
            "total" => self.total.to_string(),
            "up" => self.up.to_string(),
            "down" => self.down.to_string(),
            "trouble" => self.trouble.to_string(),
            "critical" => self.critical.to_string(),
            "maintenance" => self.maintenance.to_string(),
            "health_pct" => format!("{:.2}%", self.health_pct),
            "avg_response_time_ms" => format_opt_ms(self.avg_response_time_ms),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for EventRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "event_id",
            "timestamp",
            "monitor_id",
            "monitor_name",
            "monitor_type",
            "severity",
            "event_type",
            "duration",
            "reason",
            "location",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "timestamp",
            "monitor_name",
            "severity",
            "event_type",
            "duration",
            "reason",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "event_id",
            "time" => "timestamp",
            "monitor" | "name" => "monitor_name",
            "type" => "monitor_type",
            "status" => "severity",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "event_id" => self.event_id.clone(),
            "timestamp" => self.timestamp.clone(),
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "monitor_type" => self.monitor_type.clone(),
            "severity" => self.severity.clone(),
            "event_type" => self.event_type.clone(),
            "duration" => opt_str(&self.duration),
            "reason" => {
                if self.reason.is_empty() {
                    "-".to_string()
                } else {
                    self.reason.clone()
                }
            }
            "location" => opt_str(&self.location),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for OutageRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "outage_id",
            "monitor_id",
            "monitor_name",
            "start_time",
            "end_time",
            "duration_secs",
            "duration_human",
            "status",
            "reason",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "monitor_name",
            "start_time",
            "end_time",
            "duration_human",
            "status",
            "reason",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "outage_id",
            "monitor" | "name" => "monitor_name",
            "duration" => "duration_human",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "outage_id" => self.outage_id.clone(),
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "start_time" => self.start_time.clone(),
            "end_time" => opt_str(&self.end_time),
            "duration_secs" => self.duration_secs.to_string(),
            "duration_human" => self.duration_human.clone(),
            "status" => self.status.clone(),
            "reason" => {
                if self.reason.is_empty() {
                    "-".to_string()
                } else {
                    self.reason.clone()
                }
            }
            _ => "-".to_string(),
        }
    }
}

impl Tabular for AvailabilityReportRow {
    fn all_columns() -> &'static [&'static str] {
        &[
            "monitor_id",
            "monitor_name",
            "monitor_type",
            "period",
            "availability_pct",
            "downtime_duration",
            "downtime_secs",
            "outage_count",
            "mttr_secs",
            "mtbf_secs",
            "sla_target_pct",
            "sla_breached",
            "sla_margin_pct",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "monitor_name",
            "monitor_type",
            "period",
            "availability_pct",
            "downtime_duration",
            "outage_count",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "monitor_id",
            "name" | "monitor" => "monitor_name",
            "type" => "monitor_type",
            "availability" | "uptime" => "availability_pct",
            "downtime" => "downtime_duration",
            "outages" => "outage_count",
            "sla_target" => "sla_target_pct",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "monitor_type" => self.monitor_type.clone(),
            "period" => self.period.clone(),
            "availability_pct" => format!("{:.2}%", self.availability_pct),
            "downtime_duration" => self.downtime_duration.clone(),
            "downtime_secs" => self.downtime_secs.to_string(),
            "outage_count" => self.outage_count.to_string(),
            "mttr_secs" => self
                .mttr_secs
                .map(|v| format!("{v}s"))
                .unwrap_or_else(|| "-".to_string()),
            "mtbf_secs" => self
                .mtbf_secs
                .map(|v| format!("{v}s"))
                .unwrap_or_else(|| "-".to_string()),
            "sla_target_pct" => format!("{:.2}%", self.sla_target_pct),
            "sla_breached" => self.sla_breached.to_string(),
            "sla_margin_pct" => format!("{:+.4}%", self.sla_margin_pct),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for PerformanceReportRow {
    fn all_columns() -> &'static [&'static str] {
        &[
            "monitor_id",
            "monitor_name",
            "attribute",
            "unit",
            "period",
            "min_value",
            "avg_value",
            "max_value",
            "latest_value",
            "sample_count",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "monitor_name",
            "attribute",
            "period",
            "min_value",
            "avg_value",
            "max_value",
            "latest_value",
            "sample_count",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "monitor_id",
            "name" | "monitor" => "monitor_name",
            "min" => "min_value",
            "avg" => "avg_value",
            "max" => "max_value",
            "latest" => "latest_value",
            "samples" => "sample_count",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "attribute" => self.attribute.clone(),
            "unit" => self.unit.clone(),
            "period" => self.period.clone(),
            "min_value" => format_opt_unit(self.min_value, &self.unit),
            "avg_value" => format_opt_unit(self.avg_value, &self.unit),
            "max_value" => format_opt_unit(self.max_value, &self.unit),
            "latest_value" => format_opt_unit(self.latest_value, &self.unit),
            "sample_count" => self.sample_count.to_string(),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for SummaryReport {
    fn all_columns() -> &'static [&'static str] {
        &[
            "monitor_id",
            "monitor_name",
            "monitor_type",
            "period",
            "availability_pct",
            "downtime_duration",
            "outage_count",
            "avg_response_time_ms",
            "min_response_time_ms",
            "max_response_time_ms",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "monitor_name",
            "monitor_type",
            "period",
            "availability_pct",
            "downtime_duration",
            "outage_count",
            "avg_response_time_ms",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "id" => "monitor_id",
            "name" | "monitor" => "monitor_name",
            "type" => "monitor_type",
            "availability" | "uptime" => "availability_pct",
            "downtime" => "downtime_duration",
            "outages" => "outage_count",
            "rt" | "avg_rt" | "response_time" => "avg_response_time_ms",
            "min_rt" => "min_response_time_ms",
            "max_rt" => "max_response_time_ms",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "monitor_type" => self.monitor_type.clone(),
            "period" => self.period.clone(),
            "availability_pct" => format!("{:.2}%", self.availability_pct),
            "downtime_duration" => self.downtime_duration.clone(),
            "outage_count" => self.outage_count.to_string(),
            "avg_response_time_ms" => format_opt_ms(self.avg_response_time_ms),
            "min_response_time_ms" => format_opt_ms(self.min_response_time_ms),
            "max_response_time_ms" => format_opt_ms(self.max_response_time_ms),
            _ => "-".to_string(),
        }
    }
}

impl Tabular for PollLogRecord {
    fn all_columns() -> &'static [&'static str] {
        &[
            "timestamp",
            "monitor_id",
            "monitor_name",
            "location",
            "status",
            "response_time_ms",
            "detail",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "timestamp",
            "location",
            "status",
            "response_time_ms",
            "detail",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "time" => "timestamp",
            "id" => "monitor_id",
            "name" | "monitor" => "monitor_name",
            "rt" | "response_time" => "response_time_ms",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "timestamp" => self.timestamp.clone(),
            "monitor_id" => self.monitor_id.clone(),
            "monitor_name" => self.monitor_name.clone(),
            "location" => self.location.clone(),
            "status" => self.status.to_string(),
            "response_time_ms" => format_opt_ms(self.response_time_ms),
            "detail" => self.detail.clone(),
            _ => "-".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Column projection & validation
// ---------------------------------------------------------------------------

/// Resolves and validates `--columns` against `T::all_columns()`, preserving requested order.
pub fn resolve_columns<T: Tabular>(requested: Option<&[String]>) -> Result<Vec<String>, AppError> {
    let Some(cols) = requested else {
        return Ok(T::default_columns()
            .iter()
            .map(|s| (*s).to_string())
            .collect());
    };
    if cols.is_empty() {
        return Ok(T::default_columns()
            .iter()
            .map(|s| (*s).to_string())
            .collect());
    }

    let valid = T::all_columns();
    let mut resolved = Vec::with_capacity(cols.len());
    for raw in cols {
        let lower = raw.trim().to_ascii_lowercase();
        let canonical = T::resolve_column_alias(&lower);
        if !valid.contains(&canonical) {
            return Err(AppError::InvalidArgument(format!(
                "Unknown column '{raw}'. Valid columns: {}",
                valid.join(", ")
            )));
        }
        resolved.push(canonical.to_string());
    }
    Ok(resolved)
}

// ---------------------------------------------------------------------------
// Rendering engine
// ---------------------------------------------------------------------------

static FORCE_PRETTY_JSON: AtomicBool = AtomicBool::new(false);

/// Configures whether `--pretty` was requested globally.
pub fn set_force_pretty_json(pretty: bool) {
    FORCE_PRETTY_JSON.store(pretty, Ordering::Relaxed);
}

/// Returns `true` when JSON output should be pretty-printed (TTY or `--pretty`).
pub fn should_pretty_json() -> bool {
    FORCE_PRETTY_JSON.load(Ordering::Relaxed) || std::io::stdout().is_terminal()
}

/// Streams a value as JSON directly to buffered `stdout` (compact when piped unless `--pretty`).
pub fn write_json_stdout<T: Serialize + ?Sized>(value: &T) -> Result<(), AppError> {
    use std::io::{BufWriter, Write};
    let stdout = std::io::stdout().lock();
    let mut out = BufWriter::new(stdout);
    if should_pretty_json() {
        serde_json::to_writer_pretty(&mut out, value)?;
    } else {
        serde_json::to_writer(&mut out, value)?;
    }
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn serialize_json_string<T: Serialize + ?Sized>(value: &T) -> Result<String, AppError> {
    let mut out = if should_pretty_json() {
        serde_json::to_string_pretty(value)?
    } else {
        serde_json::to_string(value)?
    };
    out.push('\n');
    Ok(out)
}

/// Writes text to buffered `stdout` without panicking on `BrokenPipe`.
pub fn write_stdout(text: &str) -> Result<(), AppError> {
    use std::io::{BufWriter, Write};
    let stdout = std::io::stdout().lock();
    let mut out = BufWriter::new(stdout);
    out.write_all(text.as_bytes())?;
    out.flush()?;
    Ok(())
}

/// Writes a line to buffered `stdout` without panicking on `BrokenPipe`.
pub fn write_stdout_line(text: &str) -> Result<(), AppError> {
    use std::io::{BufWriter, Write};
    let stdout = std::io::stdout().lock();
    let mut out = BufWriter::new(stdout);
    out.write_all(text.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

/// Prints a slice of `Tabular` rows to `stdout`.
pub fn print_rows<T: Tabular>(
    rows: &[T],
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<(), AppError> {
    if format == OutputFormat::Json && columns.is_none() {
        return write_json_stdout(rows);
    }
    let rendered = render_rows_string(rows, format, columns)?;
    write_stdout(&rendered)
}

/// Prints a `PaginatedResult<T>` to `stdout` and any pagination footer to `stderr`.
pub fn print_paginated<T: Tabular>(
    page_result: &PaginatedResult<T>,
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<(), AppError> {
    if format == OutputFormat::Json && columns.is_none() {
        return write_json_stdout(page_result);
    }
    let rendered = render_paginated_string(page_result, format, columns)?;
    write_stdout(&rendered)?;

    if format == OutputFormat::Table && page_result.total_items > 0 {
        let footer = format_pagination_footer(page_result);
        eprintln!("{footer}");
    }
    Ok(())
}

/// Renders rows into a formatted `String` (Table, CSV, or JSON).
pub fn render_rows_string<T: Tabular>(
    rows: &[T],
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<String, AppError> {
    let projected = resolve_columns::<T>(columns)?;
    match format {
        OutputFormat::Table => Ok(render_table(rows, &projected)),
        OutputFormat::Csv => render_csv(rows, &projected),
        OutputFormat::Json => {
            if columns.is_none() {
                serialize_json_string(rows)
            } else {
                let projected_vals: Vec<Value> = rows
                    .iter()
                    .map(|row| project_json_object(row, &projected))
                    .collect::<Result<Vec<_>, _>>()?;
                serialize_json_string(&projected_vals)
            }
        }
    }
}

/// Renders a `PaginatedResult<T>` into a formatted `String` (Table, CSV, or JSON).
pub fn render_paginated_string<T: Tabular>(
    page_result: &PaginatedResult<T>,
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<String, AppError> {
    match format {
        OutputFormat::Table | OutputFormat::Csv => {
            render_rows_string(&page_result.items, format, columns)
        }
        OutputFormat::Json => {
            if columns.is_none() {
                serialize_json_string(page_result)
            } else {
                let projected = resolve_columns::<T>(columns)?;
                let projected_items: Vec<Value> = page_result
                    .items
                    .iter()
                    .map(|row| project_json_object(row, &projected))
                    .collect::<Result<Vec<_>, _>>()?;
                let wrapper = serde_json::json!({
                    "items": projected_items,
                    "page": page_result.page,
                    "limit": page_result.limit,
                    "total_items": page_result.total_items,
                    "total_pages": page_result.total_pages,
                });
                serialize_json_string(&wrapper)
            }
        }
    }
}

/// Renders a single `MonitorDetail` (`s247 monitors get`) to `stdout`.
pub fn print_monitor_detail(
    detail: &MonitorDetail,
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(detail)?;
        }
        OutputFormat::Csv => {
            let single = std::slice::from_ref(&detail.summary);
            print_rows(single, OutputFormat::Csv, columns)?;
        }
        OutputFormat::Table => {
            let s = &detail.summary;
            let mut table = Table::new();
            table
                .load_style(UTF8_FULL_CONDENSED)
                .set_content_arrangement(ContentArrangement::Dynamic)
                .set_header(vec!["FIELD", "VALUE"]);

            table.add_row(vec!["Monitor ID", &s.monitor_id]);
            table.add_row(vec!["Name", &s.name]);
            table.add_row(vec!["Type", &s.monitor_type]);
            table.add_row(vec!["Status", &format!("{} ({})", s.status, s.status_code)]);
            table.add_row(vec!["Response Time", &format_opt_ms(s.response_time_ms)]);
            table.add_row(vec!["Target", &opt_str(&s.target)]);
            table.add_row(vec!["Groups", &join_or_dash(&s.group_names)]);
            table.add_row(vec![
                "Poll Frequency",
                &detail
                    .poll_frequency_mins
                    .map(|m| format!("{m} min"))
                    .unwrap_or_else(|| "-".to_string()),
            ]);
            table.add_row(vec![
                "Timeout",
                &detail
                    .timeout_secs
                    .map(|t| format!("{t}s"))
                    .unwrap_or_else(|| "-".to_string()),
            ]);
            table.add_row(vec!["Locations", &join_or_dash(&detail.locations)]);
            table.add_row(vec!["Last Polled", &opt_str(&s.last_polled)]);
            table.add_row(vec!["Duration", &opt_str(&s.duration)]);
            table.add_row(vec!["Outage Reason", &opt_str(&s.outage_reason)]);
            table.add_row(vec!["Notes Count", &detail.notes.len().to_string()]);

            write_stdout_line(&table.to_string())?;
            if !detail.notes.is_empty() {
                write_stdout_line("\nMonitor Notes:")?;
                for n in &detail.notes {
                    let who = n.user_name.as_deref().unwrap_or("-");
                    let ts = n.updated_time.as_deref().unwrap_or("-");
                    write_stdout_line(&format!("  - [{} | {}] {}", ts, who, n.note))?;
                }
            }
        }
    }
    Ok(())
}

/// Renders `DashboardOverview` (`s247 dashboard overview`) to `stdout`.
pub fn print_dashboard_overview(
    overview: &DashboardOverview,
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(overview)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "total_monitors",
                "up",
                "down",
                "trouble",
                "critical",
                "maintenance",
                "suspended",
                "health_pct",
                "avg_response_time_ms",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            wtr.write_record([
                overview.total_monitors.to_string(),
                overview.up.to_string(),
                overview.down.to_string(),
                overview.trouble.to_string(),
                overview.critical.to_string(),
                overview.maintenance.to_string(),
                overview.suspended.to_string(),
                format!("{:.2}", overview.health_pct),
                overview
                    .avg_response_time_ms
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_default(),
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            let mut kpi = Table::new();
            kpi.load_style(UTF8_FULL_CONDENSED)
                .set_content_arrangement(ContentArrangement::Dynamic)
                .set_header(vec![
                    "TOTAL",
                    "UP",
                    "DOWN",
                    "TROUBLE",
                    "CRITICAL",
                    "MAINT",
                    "SUSPENDED",
                    "HEALTH %",
                    "AVG RT",
                ]);
            kpi.add_row(vec![
                overview.total_monitors.to_string(),
                overview.up.to_string(),
                overview.down.to_string(),
                overview.trouble.to_string(),
                overview.critical.to_string(),
                overview.maintenance.to_string(),
                overview.suspended.to_string(),
                format!("{:.2}%", overview.health_pct),
                format_opt_ms(overview.avg_response_time_ms),
            ]);

            write_stdout_line("Dashboard Health Overview")?;
            write_stdout_line(&format!("{kpi}"))?;
            if let (Some(p50), Some(p95), Some(p99)) = (
                overview.p50_response_time_ms,
                overview.p95_response_time_ms,
                overview.p99_response_time_ms,
            ) {
                write_stdout_line(&format!(
                    "Latency Percentiles: p50={p50:.1} ms | p95={p95:.1} ms | p99={p99:.1} ms | outliers={}",
                    overview.outliers.len()
                ))?;
            }
            write_stdout_line("")?;

            write_stdout_line(&format!(
                "Failing Monitors ({})",
                overview.failing_monitors.len()
            ))?;
            print_rows(&overview.failing_monitors, OutputFormat::Table, columns)?;

            write_stdout_line(&format!(
                "\nSlowest Monitors (Top {})",
                overview.slowest_monitors.len()
            ))?;
            print_rows(&overview.slowest_monitors, OutputFormat::Table, columns)?;
        }
    }
    Ok(())
}

/// Renders `OutagePatternAnalysis` (`s247 rca outages`) across `table`, `json`, and `csv`.
pub fn print_outage_pattern_analysis(
    analysis: &OutagePatternAnalysis,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(analysis)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record(["pattern_type", "severity", "summary", "evidence"])
                .map_err(|e| AppError::Other(e.into()))?;
            for p in &analysis.patterns {
                wtr.write_record([
                    p.pattern_type.as_str(),
                    p.severity.as_str(),
                    p.summary.as_str(),
                    &p.evidence.join(";"),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Outage Pattern Analysis: {} ({}) [{}d]",
                analysis.monitor_name, analysis.monitor_id, analysis.days
            ))?;
            write_stdout_line(&format!(
                "Outages: {} | Total Downtime: {} | MTTR: {} | MTBF: {}",
                analysis.total_outages,
                analysis.total_downtime_human,
                analysis.mttr_human.as_deref().unwrap_or("-"),
                analysis.mtbf_human.as_deref().unwrap_or("-")
            ))?;
            write_stdout_line(&format!(
                "Probable Root Cause: {}\n",
                analysis.probable_root_cause
            ))?;

            if !analysis.patterns.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["PATTERN", "SEVERITY", "SUMMARY", "EVIDENCE"]);
                for p in &analysis.patterns {
                    t.add_row(vec![
                        p.pattern_type.clone(),
                        p.severity.clone(),
                        p.summary.clone(),
                        join_or_dash(&p.evidence),
                    ]);
                }
                write_stdout_line(&format!("{t}\n"))?;
            }

            if !analysis.cascading_correlations.is_empty() {
                let mut ct = Table::new();
                ct.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec![
                        "PARENT OUTAGE",
                        "DEPENDENT",
                        "DEP OUTAGE",
                        "DELTA (S)",
                        "DIRECTION",
                    ]);
                for c in &analysis.cascading_correlations {
                    ct.add_row(vec![
                        c.parent_outage_id.clone(),
                        format!("{} ({})", c.dependent_monitor_name, c.dependent_monitor_id),
                        c.dependent_outage_id.clone(),
                        c.delta_secs.to_string(),
                        c.direction.clone(),
                    ]);
                }
                write_stdout_line(&format!("Cascading Correlations:\n{ct}\n"))?;
            }

            print_rca_warnings(&analysis.warnings)?;
        }
    }
    Ok(())
}

/// Renders `AlertingAuditReport` (`s247 rca alerting`) across `table`, `json`, and `csv`.
pub fn print_alerting_audit_report(
    report: &AlertingAuditReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(report)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record(["kind", "monitor_id", "severity", "detail"])
                .map_err(|e| AppError::Other(e.into()))?;
            for g in &report.gaps {
                wtr.write_record(["gap", &g.monitor_id, &g.severity, &g.detail])
                    .map_err(|e| AppError::Other(e.into()))?;
            }
            for m in &report.misconfigurations {
                wtr.write_record([
                    "threshold",
                    m.monitor_id.as_deref().unwrap_or("-"),
                    &m.severity,
                    &m.reason,
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            for f in &report.third_party_findings {
                wtr.write_record(["third_party", &f.integration_id, &f.severity, &f.issue])
                    .map_err(|e| AppError::Other(e.into()))?;
            }
            for a in &report.missed_alerts {
                wtr.write_record(["missed_alert", &a.monitor_id, "high", &a.reason])
                    .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Alerting Audit (scope: {}, monitors: {})",
                report.scope, report.monitors_audited
            ))?;
            write_stdout_line(&format!("{}\n", report.summary))?;

            if !report.gaps.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["MONITOR", "SEVERITY", "CATEGORY", "DETAIL"]);
                for g in &report.gaps {
                    t.add_row(vec![
                        format!("{} ({})", g.monitor_name, g.monitor_id),
                        g.severity.clone(),
                        g.category.clone(),
                        g.detail.clone(),
                    ]);
                }
                write_stdout_line(&format!("Configuration Gaps:\n{t}\n"))?;
            }

            if !report.misconfigurations.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["PROFILE", "FIELD", "VALUE", "SEVERITY", "REASON"]);
                for m in &report.misconfigurations {
                    t.add_row(vec![
                        format!("{} ({})", m.profile_name, m.profile_id),
                        m.field.clone(),
                        m.value.clone(),
                        m.severity.clone(),
                        m.reason.clone(),
                    ]);
                }
                write_stdout_line(&format!("Threshold Misconfigurations:\n{t}\n"))?;
            }

            if !report.third_party_findings.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["INTEGRATION", "TYPE", "SEVERITY", "ISSUE"]);
                for f in &report.third_party_findings {
                    t.add_row(vec![
                        format!("{} ({})", f.name, f.integration_id),
                        f.service_type.clone(),
                        f.severity.clone(),
                        f.issue.clone(),
                    ]);
                }
                write_stdout_line(&format!("Third-Party Integrations:\n{t}\n"))?;
            }

            if !report.missed_alerts.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["MONITOR", "OUTAGE ID", "START TIME", "REASON"]);
                for a in &report.missed_alerts {
                    t.add_row(vec![
                        format!("{} ({})", a.monitor_name, a.monitor_id),
                        a.outage_id.clone(),
                        a.outage_start_time.clone(),
                        a.reason.clone(),
                    ]);
                }
                write_stdout_line(&format!("Missed Alerts:\n{t}\n"))?;
            }

            print_rca_warnings(&report.warnings)?;
        }
    }
    Ok(())
}

/// Renders `MaintenanceAuditReport` (`s247 rca maintenance`) across `table`, `json`, and `csv`.
pub fn print_maintenance_audit_report(
    report: &MaintenanceAuditReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(report)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "action",
                "target_monitor_id",
                "maintenance_id",
                "rationale",
                "suggested_window",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            for r in &report.recommendations {
                wtr.write_record([
                    &r.action.to_string(),
                    r.target_monitor_id.as_deref().unwrap_or("-"),
                    r.maintenance_id.as_deref().unwrap_or("-"),
                    &r.rationale,
                    r.suggested_window.as_deref().unwrap_or("-"),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Maintenance Audit (scope: {}, {}d)",
                report.scope, report.days
            ))?;
            write_stdout_line(&format!("{}\n", report.summary))?;

            let all_windows: Vec<_> = report
                .active_windows
                .iter()
                .chain(&report.upcoming_windows)
                .chain(&report.recurring_windows)
                .chain(&report.stale_expired_windows)
                .collect();
            if !all_windows.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["ID", "NAME", "TYPE", "STATE", "SUPPRESS"]);
                for w in all_windows {
                    t.add_row(vec![
                        w.maintenance_id.clone(),
                        w.display_name.clone(),
                        w.maintenance_type.clone(),
                        w.state.clone(),
                        w.suppress_alerts.to_string(),
                    ]);
                }
                write_stdout_line(&format!("Maintenance Windows:\n{t}\n"))?;
            }

            if !report.suppressed_outages.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec![
                        "MONITOR",
                        "OUTAGE",
                        "WINDOW",
                        "SUPPRESSED",
                        "BROAD RISK",
                    ]);
                for s in &report.suppressed_outages {
                    t.add_row(vec![
                        format!("{} ({})", s.monitor_name, s.monitor_id),
                        s.outage_id.clone(),
                        format!("{} ({})", s.maintenance_name, s.maintenance_id),
                        s.alert_suppressed.to_string(),
                        s.broad_window_risk.to_string(),
                    ]);
                }
                write_stdout_line(&format!("Overlapping / Suppressed Outages:\n{t}\n"))?;
            }

            if !report.recommendations.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["ACTION", "TARGET", "WINDOW", "RATIONALE"]);
                for r in &report.recommendations {
                    t.add_row(vec![
                        r.action.to_string(),
                        r.target_monitor_id.as_deref().unwrap_or("-").to_string(),
                        r.maintenance_id.as_deref().unwrap_or("-").to_string(),
                        r.rationale.clone(),
                    ]);
                }
                write_stdout_line(&format!("Recommendations:\n{t}\n"))?;
            }

            print_rca_warnings(&report.warnings)?;
        }
    }
    Ok(())
}

fn print_rca_warnings(warnings: &[String]) -> Result<(), AppError> {
    if !warnings.is_empty() {
        write_stdout_line("Warnings:")?;
        for w in warnings {
            write_stdout_line(&format!("  - {w}"))?;
        }
    }
    Ok(())
}

/// Renders `DependencyImpactSummary` (`s247 rca deps`) across `table`, `json`, and `csv`.
pub fn print_dependency_impact_summary(
    impact: &DependencyImpactSummary,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(impact)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "monitor_id",
                "monitor_name",
                "monitor_type",
                "status",
                "response_time_ms",
                "relation",
                "source",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            for dep in &impact.dependent_monitors {
                wtr.write_record([
                    dep.monitor_id.as_str(),
                    dep.monitor_name.as_str(),
                    dep.monitor_type.as_str(),
                    dep.status.label(),
                    &dep.response_time_ms
                        .map(|v| format!("{v:.1}"))
                        .unwrap_or_default(),
                    dep.relation.as_str(),
                    dep.source.as_str(),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Dependency Impact: {} ({}) [{}]",
                impact.root_monitor.name,
                impact.root_monitor.monitor_id,
                impact.root_monitor.monitor_type
            ))?;
            write_stdout_line(&format!(
                "{} | Blast Radius: {} ({} unhealthy)\n",
                impact.summary, impact.blast_radius_count, impact.affected_count
            ))?;

            if !impact.dependent_monitors.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec![
                        "MONITOR ID",
                        "NAME",
                        "TYPE",
                        "STATUS",
                        "RT (MS)",
                        "RELATION",
                        "SOURCE",
                    ]);
                for dep in &impact.dependent_monitors {
                    t.add_row(vec![
                        dep.monitor_id.clone(),
                        dep.monitor_name.clone(),
                        dep.monitor_type.clone(),
                        dep.status.label().to_string(),
                        format_opt_ms(dep.response_time_ms),
                        dep.relation.clone(),
                        dep.source.clone(),
                    ]);
                }
                write_stdout_line(&format!("{t}\n"))?;
            } else {
                write_stdout_line("No dependent monitors discovered.\n")?;
            }

            print_rca_warnings(&impact.warnings)?;
        }
    }
    Ok(())
}

/// Renders `ActivityAttributionReport` (`s247 rca activity`) across `table`, `json`, and `csv`.
pub fn print_activity_attribution_report(
    report: &ActivityAttributionReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(report)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "source",
                "timestamp",
                "action",
                "actor",
                "correlated",
                "delta_mins",
                "description",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            for ev in report
                .internal_changes
                .iter()
                .chain(&report.external_events)
                .chain(&report.azure_activity_events)
            {
                wtr.write_record([
                    ev.source.as_str(),
                    ev.timestamp.as_str(),
                    ev.action.as_str(),
                    ev.actor.as_deref().unwrap_or("-"),
                    &ev.correlated.to_string(),
                    &ev.delta_from_incident_mins
                        .map(|d| d.to_string())
                        .unwrap_or_default(),
                    ev.description.as_str(),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Change Attribution: {} ({}) [{}h]",
                report.monitor_name, report.monitor_id, report.hours
            ))?;
            write_stdout_line(&format!(
                "Attribution: {} (confidence: {}) | Azure Check: {}",
                report.attribution, report.confidence, report.azure_check_note
            ))?;
            write_stdout_line(&format!("{}\n", report.verdict_summary))?;

            let all_events: Vec<_> = report
                .internal_changes
                .iter()
                .chain(&report.external_events)
                .chain(&report.azure_activity_events)
                .collect();
            if !all_events.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec![
                        "SOURCE",
                        "TIMESTAMP",
                        "ACTION",
                        "CORRELATED",
                        "DELTA (M)",
                        "DESCRIPTION",
                    ]);
                for ev in all_events {
                    t.add_row(vec![
                        ev.source.clone(),
                        ev.timestamp.clone(),
                        ev.action.clone(),
                        ev.correlated.to_string(),
                        ev.delta_from_incident_mins
                            .map(|d| d.to_string())
                            .unwrap_or_else(|| "-".to_string()),
                        ev.description.clone(),
                    ]);
                }
                write_stdout_line(&format!("{t}\n"))?;
            } else {
                write_stdout_line(
                    "No activity or change events found within the lookback window.\n",
                )?;
            }

            print_rca_warnings(&report.warnings)?;
        }
    }
    Ok(())
}

/// Renders `ItAutomationAuditReport` (`s247 rca automation audit`) across `table`, `json`, and `csv`.
pub fn print_it_automation_audit_report(
    report: &ItAutomationAuditReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(report)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "bucket",
                "id",
                "name",
                "action_type",
                "status_or_trigger",
                "mapped_to_target",
                "detail",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            for a in &report.available_automations {
                wtr.write_record([
                    "available",
                    a.action_id.as_str(),
                    a.name.as_str(),
                    a.action_type.as_str(),
                    a.status.as_str(),
                    &a.mapped_to_target.to_string(),
                    a.applicability_reason.as_str(),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            for u in &report.unmapped_automations {
                wtr.write_record([
                    "unmapped",
                    u.action_id.as_str(),
                    u.name.as_str(),
                    u.action_type.as_str(),
                    u.status.as_str(),
                    "false",
                    u.applicability_reason.as_str(),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            for kb in &report.recommended_missing_from_kb {
                wtr.write_record([
                    "kb_missing",
                    kb.template_id.as_str(),
                    kb.name.as_str(),
                    kb.action_type.as_str(),
                    kb.trigger_condition.as_str(),
                    "false",
                    kb.rationale.as_str(),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "IT Automation Audit: {} ({}) [{}]",
                report.monitor_name, report.monitor_id, report.monitor_type
            ))?;
            write_stdout_line(&format!("Hint: {}\n", report.remediation_hint))?;

            if !report.available_automations.is_empty() {
                write_stdout_line("Available / Applicable Automations:")?;
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["ACTION ID", "NAME", "TYPE", "MAPPED", "REASON"]);
                for a in &report.available_automations {
                    t.add_row(vec![
                        a.action_id.clone(),
                        a.name.clone(),
                        a.action_type.clone(),
                        a.mapped_to_target.to_string(),
                        a.applicability_reason.clone(),
                    ]);
                }
                write_stdout_line(&format!("{t}\n"))?;
            }

            if !report.unmapped_automations.is_empty() {
                write_stdout_line("Unmapped Org Automations (0 monitors):")?;
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["ACTION ID", "NAME", "TYPE", "STATUS"]);
                for u in &report.unmapped_automations {
                    t.add_row(vec![
                        u.action_id.clone(),
                        u.name.clone(),
                        u.action_type.clone(),
                        u.status.clone(),
                    ]);
                }
                write_stdout_line(&format!("{t}\n"))?;
            }

            if !report.recommended_missing_from_kb.is_empty() {
                write_stdout_line("Missing KB Recommendations:")?;
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec![
                        "TEMPLATE ID",
                        "NAME",
                        "ACTION TYPE",
                        "TRIGGER",
                        "RATIONALE",
                    ]);
                for kb in &report.recommended_missing_from_kb {
                    t.add_row(vec![
                        kb.template_id.clone(),
                        kb.name.clone(),
                        kb.action_type.clone(),
                        kb.trigger_condition.clone(),
                        kb.rationale.clone(),
                    ]);
                }
                write_stdout_line(&format!("{t}\n"))?;
            }

            print_rca_warnings(&report.warnings)?;
        }
    }
    Ok(())
}

/// Renders `ItAutomationApplyResult` (`s247 rca automation apply`) across `table`, `json`, and `csv`.
pub fn print_it_automation_apply_result(
    res: &ItAutomationApplyResult,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(res)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record(["executed", "mode", "method", "path", "description"])
                .map_err(|e| AppError::Other(e.into()))?;
            for req in &res.planned_requests {
                wtr.write_record([
                    &res.executed.to_string(),
                    res.mode.as_str(),
                    req.method.as_str(),
                    req.path.as_str(),
                    req.description.as_str(),
                ])
                .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "IT Automation Apply [mode={} | executed={} | dry_run={} | confirm={}]",
                res.mode, res.executed, res.dry_run, res.confirm
            ))?;
            write_stdout_line(&format!("{}\n", res.summary))?;
            if !res.planned_requests.is_empty() {
                let mut t = Table::new();
                t.load_style(UTF8_FULL_CONDENSED)
                    .set_content_arrangement(ContentArrangement::Dynamic)
                    .set_header(vec!["METHOD", "PATH", "BODY", "DESCRIPTION"]);
                for req in &res.planned_requests {
                    t.add_row(vec![
                        req.method.clone(),
                        req.path.clone(),
                        req.body.to_string(),
                        req.description.clone(),
                    ]);
                }
                write_stdout_line(&format!("{t}\n"))?;
            }
            print_rca_warnings(&res.warnings)?;
        }
    }
    Ok(())
}

/// Renders `FullRcaReport` (`s247 rca full`) across `table`, `json`, and `csv`.
pub fn print_full_rca_report(report: &FullRcaReport, format: OutputFormat) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => {
            write_json_stdout(report)?;
        }
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record(["priority", "next_action"])
                .map_err(|e| AppError::Other(e.into()))?;
            for (idx, action) in report.recommended_next_actions.iter().enumerate() {
                wtr.write_record([&(idx + 1).to_string(), action.as_str()])
                    .map_err(|e| AppError::Other(e.into()))?;
            }
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Full AIOps RCA: {} ({}) [{} | {}]",
                report.monitor.name,
                report.monitor.monitor_id,
                report.monitor.monitor_type,
                report.monitor.status.label()
            ))?;
            write_stdout_line(&format!(
                "Executive Summary: {}\n",
                report.executive_summary
            ))?;

            let mut t = Table::new();
            t.load_style(UTF8_FULL_CONDENSED)
                .set_content_arrangement(ContentArrangement::Dynamic)
                .set_header(vec!["SUBTASK", "KEY RESULT"]);
            if let Some(ref d) = report.dependency_impact {
                t.add_row(vec!["1. Dependencies".to_string(), d.summary.clone()]);
            }
            if let Some(ref o) = report.outage_patterns {
                t.add_row(vec![
                    "2. Outage Patterns".to_string(),
                    o.probable_root_cause.clone(),
                ]);
            }
            if let Some(ref a) = report.alerting_audit {
                t.add_row(vec!["3. Alerting Audit".to_string(), a.summary.clone()]);
            }
            if let Some(ref act) = report.activity_attribution {
                t.add_row(vec![
                    "4. Change Attribution".to_string(),
                    act.verdict_summary.clone(),
                ]);
            }
            if let Some(ref m) = report.maintenance_audit {
                t.add_row(vec!["5. Maintenance Audit".to_string(), m.summary.clone()]);
            }
            if let Some(ref auto) = report.automation_audit {
                t.add_row(vec![
                    "6. IT Automation".to_string(),
                    auto.remediation_hint.clone(),
                ]);
            }
            write_stdout_line(&format!("{t}\n"))?;

            if !report.recommended_next_actions.is_empty() {
                write_stdout_line("Recommended Next Actions:")?;
                for (idx, action) in report.recommended_next_actions.iter().enumerate() {
                    write_stdout_line(&format!("  {}. {action}", idx + 1))?;
                }
                write_stdout_line("")?;
            }

            print_rca_warnings(&report.warnings)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn render_table<T: Tabular>(rows: &[T], columns: &[String]) -> String {
    if rows.is_empty() {
        return "No records found matching your filters.\n".to_string();
    }

    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic);

    let mut headers = Vec::with_capacity(columns.len());
    for c in columns {
        headers.push(humanize_header(c));
    }
    table.set_header(headers);

    for row in rows {
        let mut cells = Vec::with_capacity(columns.len());
        for c in columns {
            cells.push(row.cell_value(c));
        }
        table.add_row(cells);
    }

    format!("{table}\n")
}

fn render_csv<T: Tabular>(rows: &[T], columns: &[String]) -> Result<String, AppError> {
    let buf = Vec::with_capacity(rows.len().saturating_mul(columns.len() * 16).max(256));
    let mut wtr = csv::Writer::from_writer(buf);
    wtr.write_record(columns)
        .map_err(|e| AppError::Other(e.into()))?;

    let mut cells = Vec::with_capacity(columns.len());
    for row in rows {
        cells.clear();
        for c in columns {
            cells.push(row.cell_value(c));
        }
        wtr.write_record(&cells)
            .map_err(|e| AppError::Other(e.into()))?;
    }

    let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn project_json_object<T: Tabular>(row: &T, columns: &[String]) -> Result<Value, AppError> {
    let full = serde_json::to_value(row)?;
    let source_map = full.as_object();

    let mut projected = Map::new();
    for col in columns {
        let field_key = T::json_field_key(col);
        let val = source_map
            .and_then(|m| m.get(col).or_else(|| m.get(field_key)))
            .cloned()
            .unwrap_or_else(|| Value::String(row.cell_value(col)));
        projected.insert(col.clone(), val);
    }
    Ok(Value::Object(projected))
}

fn humanize_header(col: &str) -> String {
    match col {
        "response_time_ms" => "RESPONSE TIME (MS)".to_string(),
        "avg_response_time_ms" => "AVG RESPONSE TIME (MS)".to_string(),
        "min_response_time_ms" => "MIN RESPONSE TIME (MS)".to_string(),
        "max_response_time_ms" => "MAX RESPONSE TIME (MS)".to_string(),
        "availability_pct" => "AVAILABILITY (%)".to_string(),
        "health_pct" => "HEALTH (%)".to_string(),
        other => other.replace('_', " ").to_ascii_uppercase(),
    }
}

fn format_pagination_footer<T>(page_result: &PaginatedResult<T>) -> String {
    if page_result.items.is_empty() {
        format!(
            "Showing 0 of {} records (page {}/{})",
            page_result.total_items, page_result.page, page_result.total_pages
        )
    } else {
        let start = (page_result.page - 1)
            .saturating_mul(page_result.limit)
            .saturating_add(1);
        let end = start + page_result.items.len().saturating_sub(1);
        format!(
            "Showing {start}-{end} of {} records (page {}/{})",
            page_result.total_items, page_result.page, page_result.total_pages
        )
    }
}

fn format_opt_ms(val: Option<f64>) -> String {
    val.map(|v| format!("{v:.1} ms"))
        .unwrap_or_else(|| "-".to_string())
}

fn format_opt_unit(val: Option<f64>, unit: &str) -> String {
    match val {
        Some(v) if unit.trim().is_empty() => format!("{v:.1}"),
        Some(v) => format!("{v:.1} {unit}"),
        None => "-".to_string(),
    }
}

fn opt_str(val: &Option<String>) -> String {
    val.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("-")
        .to_string()
}

fn join_or_dash(items: &[String]) -> String {
    if items.is_empty() {
        "-".to_string()
    } else {
        items.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::MonitorStatus;

    fn sample_monitors() -> Vec<MonitorRecord> {
        vec![
            MonitorRecord {
                monitor_id: "mon-103".to_string(),
                name: "Payments Gateway API".to_string(),
                monitor_type: "RESTAPI".to_string(),
                status: MonitorStatus::Down,
                status_code: 0,
                response_time_ms: Some(2450.0),
                last_polled: Some("2026-12-09T12:59:00Z".to_string()),
                duration: Some("24m 15s".to_string()),
                group_ids: vec!["grp_core_api".to_string()],
                group_names: vec!["Core APIs".to_string()],
                outage_reason: Some("HTTP 502".to_string()),
                target: Some("https://api.acme.io/v2/payments".to_string()),
            },
            MonitorRecord {
                monitor_id: "mon-108".to_string(),
                name: "Analytics Replica DB".to_string(),
                monitor_type: "SERVER".to_string(),
                status: MonitorStatus::Maintenance,
                status_code: 7,
                response_time_ms: None,
                last_polled: None,
                duration: Some("29m 0s".to_string()),
                group_ids: vec!["grp_db_cache".to_string()],
                group_names: vec!["Databases & Cache".to_string()],
                outage_reason: None,
                target: None,
            },
        ]
    }

    #[test]
    fn column_projection_resolves_aliases_and_rejects_unknown_columns() {
        let req = vec!["name".into(), "status".into(), "rt".into()];
        let resolved = resolve_columns::<MonitorRecord>(Some(&req)).expect("resolve aliases");
        assert_eq!(resolved, vec!["name", "status", "response_time_ms"]);

        let bad = vec!["name".into(), "nonexistent_col".into()];
        let err =
            resolve_columns::<MonitorRecord>(Some(&bad)).expect_err("must reject invalid col");
        assert!(matches!(err, AppError::InvalidArgument(_)));
        let msg = err.to_string();
        assert!(msg.contains("Valid columns:"));
        assert!(msg.contains("monitor_id"));
    }

    #[test]
    fn render_csv_table_and_json_formats() {
        let rows = sample_monitors();
        let cols = vec!["name".into(), "status".into(), "rt".into()];

        let csv_out =
            render_rows_string(&rows, OutputFormat::Csv, Some(&cols)).expect("render csv");
        let lines: Vec<&str> = csv_out.lines().collect();
        assert_eq!(lines[0], "name,status,response_time_ms");
        assert_eq!(lines[1], "Payments Gateway API,Down,2450.0 ms");
        assert_eq!(lines[2], "Analytics Replica DB,Maintenance,-");

        let table_out =
            render_rows_string(&rows, OutputFormat::Table, Some(&cols)).expect("render table");
        assert!(table_out.contains("NAME"));
        assert!(table_out.contains("RESPONSE TIME (MS)"));
        assert!(table_out.contains("Payments Gateway API"));

        let json_projected =
            render_rows_string(&rows, OutputFormat::Json, Some(&cols)).expect("render json proj");
        let parsed: Vec<Value> = serde_json::from_str(&json_projected).expect("valid json");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0]["name"], "Payments Gateway API");
        assert_eq!(parsed[0]["response_time_ms"], 2450.0);
        assert!(parsed[0].get("monitor_id").is_none());

        let json_full =
            render_rows_string(&rows, OutputFormat::Json, None).expect("render json full");
        let parsed_full: Vec<MonitorRecord> =
            serde_json::from_str(&json_full).expect("valid full json");
        assert_eq!(parsed_full.len(), 2);
        assert_eq!(parsed_full[0].monitor_id, "mon-103");
    }
}
