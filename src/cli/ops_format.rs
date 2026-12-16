use std::collections::{BTreeMap, BTreeSet};

use comfy_table::{ContentArrangement, Table, presets::UTF8_FULL_CONDENSED};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::api::ops_runner::CatalogRunResult;
use crate::api::query::PaginatedResult;
use crate::catalog::{CatalogOperation, catalog};
use crate::cli::args::OutputFormat;
use crate::cli::format::{
    Tabular, print_paginated, write_json_stdout, write_stdout, write_stdout_line,
};
use crate::error::AppError;

#[derive(Debug, Clone, Serialize)]
pub struct OpsDomainRow {
    pub domain: String,
    pub total_ops: usize,
    pub read_ops: usize,
    pub write_ops: usize,
    pub account_scope: String,
}

impl Tabular for OpsDomainRow {
    fn all_columns() -> &'static [&'static str] {
        &[
            "domain",
            "total_ops",
            "read_ops",
            "write_ops",
            "account_scope",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        Self::all_columns()
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "domain" => self.domain.clone(),
            "total_ops" => self.total_ops.to_string(),
            "read_ops" => self.read_ops.to_string(),
            "write_ops" => self.write_ops.to_string(),
            "account_scope" => self.account_scope.clone(),
            _ => "-".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct OpsSummaryRow {
    pub id: String,
    pub domain: String,
    pub method: String,
    pub path: String,
    pub is_write: bool,
    pub account_requirement: String,
    pub required_scopes: Vec<String>,
    pub summary: String,
}

impl From<&CatalogOperation> for OpsSummaryRow {
    fn from(op: &CatalogOperation) -> Self {
        Self {
            id: op.id.to_string(),
            domain: op.domain.to_string(),
            method: op.method.to_string(),
            path: op.path.to_string(),
            is_write: op.is_write,
            account_requirement: op.account_requirement.to_string(),
            required_scopes: op
                .required_scopes
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            summary: op.summary.to_string(),
        }
    }
}

impl Tabular for OpsSummaryRow {
    fn all_columns() -> &'static [&'static str] {
        &[
            "id",
            "domain",
            "method",
            "path",
            "is_write",
            "account_requirement",
            "required_scopes",
            "summary",
        ]
    }

    fn default_columns() -> &'static [&'static str] {
        &[
            "id",
            "domain",
            "method",
            "path",
            "account_requirement",
            "summary",
        ]
    }

    fn resolve_column_alias(col: &str) -> &str {
        match col {
            "op" | "operation_id" => "id",
            "req" | "account" => "account_requirement",
            "write" => "is_write",
            "scopes" => "required_scopes",
            other => other,
        }
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "id" => self.id.clone(),
            "domain" => self.domain.clone(),
            "method" => self.method.clone(),
            "path" => self.path.clone(),
            "is_write" => self.is_write.to_string(),
            "account_requirement" => self.account_requirement.clone(),
            "required_scopes" => {
                if self.required_scopes.is_empty() {
                    "-".to_string()
                } else {
                    self.required_scopes.join(", ")
                }
            }
            "summary" => self.summary.clone(),
            _ => "-".to_string(),
        }
    }
}

/// Zero-copy tabular view of a static `CatalogOperation` for `ops list`/`search`/`list-ops`.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct OpsSummaryRowRef {
    pub id: &'static str,
    pub domain: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub is_write: bool,
    pub account_requirement: &'static str,
    pub required_scopes: &'static [&'static str],
    pub summary: &'static str,
}

impl From<&'static CatalogOperation> for OpsSummaryRowRef {
    fn from(op: &'static CatalogOperation) -> Self {
        Self {
            id: op.id,
            domain: op.domain,
            method: op.method,
            path: op.path,
            is_write: op.is_write,
            account_requirement: op.account_requirement,
            required_scopes: op.required_scopes,
            summary: op.summary,
        }
    }
}

impl Tabular for OpsSummaryRowRef {
    fn all_columns() -> &'static [&'static str] {
        OpsSummaryRow::all_columns()
    }

    fn default_columns() -> &'static [&'static str] {
        OpsSummaryRow::default_columns()
    }

    fn resolve_column_alias(col: &str) -> &str {
        OpsSummaryRow::resolve_column_alias(col)
    }

    fn cell_value(&self, col: &str) -> String {
        match col {
            "id" => self.id.to_string(),
            "domain" => self.domain.to_string(),
            "method" => self.method.to_string(),
            "path" => self.path.to_string(),
            "is_write" => self.is_write.to_string(),
            "account_requirement" => self.account_requirement.to_string(),
            "required_scopes" => {
                if self.required_scopes.is_empty() {
                    "-".to_string()
                } else {
                    self.required_scopes.join(", ")
                }
            }
            "summary" => self.summary.to_string(),
            _ => "-".to_string(),
        }
    }
}

/// Computes per-domain operation counts and account scopes in a single pass over the catalog.
pub fn build_ops_domain_rows() -> Vec<OpsDomainRow> {
    let cat = catalog();
    let mut stats: BTreeMap<&'static str, (usize, usize, BTreeSet<&'static str>)> = BTreeMap::new();
    for op in cat.operations {
        let entry = stats
            .entry(op.domain)
            .or_insert_with(|| (0, 0, BTreeSet::new()));
        if op.is_write {
            entry.1 += 1;
        } else {
            entry.0 += 1;
        }
        entry.2.insert(op.account_requirement);
    }

    let mut rows = Vec::with_capacity(cat.domains.len());
    for (domain, total) in &cat.domains {
        let (read_ops, write_ops, account_scope) = match stats.get(domain) {
            Some((r, w, scopes)) => {
                let mut joined = String::new();
                for (idx, scope) in scopes.iter().enumerate() {
                    if idx > 0 {
                        joined.push_str(", ");
                    }
                    joined.push_str(scope);
                }
                (*r, *w, joined)
            }
            None => (0, 0, String::new()),
        };
        rows.push(OpsDomainRow {
            domain: domain.to_string(),
            total_ops: *total,
            read_ops,
            write_ops,
            account_scope,
        });
    }
    rows
}

pub fn print_ops_domains(
    rows: &PaginatedResult<OpsDomainRow>,
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<(), AppError> {
    print_paginated(rows, format, columns)
}

pub fn print_ops_list(
    rows: &PaginatedResult<OpsSummaryRow>,
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<(), AppError> {
    print_paginated(rows, format, columns)
}

/// Paginates static catalog references first and renders only the requested slice with zero string clones.
pub fn print_ops_list_from_catalog(
    ops: Vec<&'static CatalogOperation>,
    page: usize,
    limit: usize,
    format: OutputFormat,
    columns: Option<&[String]>,
) -> Result<(), AppError> {
    let page = page.max(1);
    let limit = limit.max(1);
    let total_items = ops.len();
    let total_pages = if total_items == 0 {
        0
    } else {
        total_items.div_ceil(limit)
    };
    let start = (page - 1).saturating_mul(limit);
    let items: Vec<OpsSummaryRowRef> = ops
        .into_iter()
        .skip(start)
        .take(limit)
        .map(OpsSummaryRowRef::from)
        .collect();
    let paged = PaginatedResult {
        items,
        page,
        limit,
        total_items,
        total_pages,
        cache_hit: None,
        fetched_at: None,
    };
    print_paginated(&paged, format, columns)
}

pub fn print_ops_describe(op: &CatalogOperation, format: OutputFormat) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(op),
        OutputFormat::Csv => {
            let mut wtr = csv::Writer::from_writer(Vec::new());
            wtr.write_record([
                "id",
                "domain",
                "method",
                "path",
                "is_write",
                "has_body",
                "account_requirement",
                "required_scopes",
                "path_params",
                "query_params",
                "summary",
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let mut path_params = String::new();
            for (idx, p) in op.path_params.iter().enumerate() {
                if idx > 0 {
                    path_params.push(';');
                }
                path_params.push_str(p.name);
            }
            let mut query_params = String::new();
            for (idx, p) in op.query_params.iter().enumerate() {
                if idx > 0 {
                    query_params.push(';');
                }
                query_params.push_str(p.name);
            }
            wtr.write_record([
                op.id,
                op.domain,
                op.method,
                op.path,
                &op.is_write.to_string(),
                &op.has_body.to_string(),
                op.account_requirement,
                &op.required_scopes.join(";"),
                &path_params,
                &query_params,
                op.summary,
            ])
            .map_err(|e| AppError::Other(e.into()))?;
            let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
            write_stdout(&String::from_utf8_lossy(&bytes))
        }
        OutputFormat::Table => {
            let mut t = Table::new();
            t.load_style(UTF8_FULL_CONDENSED)
                .set_content_arrangement(ContentArrangement::Dynamic)
                .set_header(vec!["FIELD", "VALUE"]);
            t.add_row(vec!["Operation ID", op.id]);
            t.add_row(vec!["Domain", op.domain]);
            t.add_row(vec!["HTTP Method", op.method]);
            t.add_row(vec!["Path Template", op.path]);
            t.add_row(vec!["Mutating (Write)", &op.is_write.to_string()]);
            t.add_row(vec!["Has JSON Body", &op.has_body.to_string()]);
            t.add_row(vec!["Account Requirement", op.account_requirement]);
            t.add_row(vec![
                "Required Scopes",
                &if op.required_scopes.is_empty() {
                    "standard / inferred from portal".to_string()
                } else {
                    op.required_scopes.join(", ")
                },
            ]);
            t.add_row(vec!["Summary", op.summary]);
            let path_params_str = if op.path_params.is_empty() {
                "-".to_string()
            } else {
                op.path_params
                    .iter()
                    .map(|p| {
                        format!(
                            "{} ({}{})",
                            p.name,
                            p.param_type,
                            if p.required { ", required" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let query_params_str = if op.query_params.is_empty() {
                "-".to_string()
            } else {
                op.query_params
                    .iter()
                    .map(|p| {
                        format!(
                            "{} ({}{})",
                            p.name,
                            p.param_type,
                            if p.required { ", required" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            t.add_row(vec!["Path Params (--path k=v)", &path_params_str]);
            t.add_row(vec!["Query Params (--query k=v)", &query_params_str]);
            write_stdout_line(&format!("{t}"))?;
            if op.is_write {
                write_stdout_line(
                    "Safety: mutating operation — `s247 ops run` performs a dry-run preview unless `--confirm` is passed.",
                )?;
            }
            Ok(())
        }
    }
}

pub fn print_catalog_run_result(
    res: &CatalogRunResult,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(res),
        OutputFormat::Csv => render_catalog_run_csv(res),
        OutputFormat::Table => render_catalog_run_table(res),
    }
}

fn render_catalog_run_table(res: &CatalogRunResult) -> Result<(), AppError> {
    if let Some(ref alert) = res.alert {
        write_stdout_line(&alert.render_terminal_panel())?;
        return Ok(());
    }

    if res.dry_run || !res.executed {
        let mut t = Table::new();
        t.load_style(UTF8_FULL_CONDENSED)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["DRY-RUN FIELD", "VALUE"]);
        t.add_row(vec!["Operation ID", &res.operation_id]);
        t.add_row(vec!["Domain", &res.domain]);
        t.add_row(vec!["Method", &res.method]);
        t.add_row(vec!["Resolved Path", &res.path]);
        t.add_row(vec!["Executed", "false (dry-run preview)"]);
        if let Some(ref plan) = res.planned_request {
            if let Some(ref zaaid) = plan.zaaid {
                t.add_row(vec!["zaaid Header", zaaid]);
            }
            if let Some(ref body) = plan.body {
                t.add_row(vec![
                    "Planned JSON Body",
                    &serde_json::to_string_pretty(body).unwrap_or_else(|_| body.to_string()),
                ]);
            }
        }
        if let Some(ref summary) = res.summary {
            t.add_row(vec!["Guardrail Note", summary]);
        }
        write_stdout_line(&format!("{t}"))?;
        return Ok(());
    }

    let status_lbl = res
        .http_status
        .map(|s| format!("HTTP {s}"))
        .unwrap_or_else(|| "MOCK".to_string());
    write_stdout_line(&format!(
        "Operation: {} [{} {} | {}]",
        res.operation_id, res.method, res.path, status_lbl
    ))?;
    if let Some(ref summary) = res.summary {
        write_stdout_line(summary)?;
    }

    let Some(ref data) = res.data else {
        write_stdout_line("No response payload returned.")?;
        return Ok(());
    };

    match data {
        Value::Array(items) => render_json_array_table(items),
        Value::Object(map) => {
            if let Some(arr) = find_primary_array(map) {
                render_json_array_table(arr)
            } else {
                render_json_object_table(map)
            }
        }
        other => write_stdout_line(&other.to_string()),
    }
}

fn find_primary_array(map: &Map<String, Value>) -> Option<&Vec<Value>> {
    for val in map.values() {
        if let Value::Array(arr) = val
            && !arr.is_empty()
            && arr.iter().all(|item| item.is_object())
        {
            return Some(arr);
        }
    }
    None
}

fn render_json_array_table(items: &[Value]) -> Result<(), AppError> {
    if items.is_empty() {
        write_stdout_line("No records returned (0 items).")?;
        return Ok(());
    }

    let mut keys: BTreeSet<&str> = BTreeSet::new();
    for item in items.iter().take(25) {
        if let Some(obj) = item.as_object() {
            for k in obj.keys() {
                keys.insert(k.as_str());
            }
        }
    }

    if keys.is_empty() {
        let mut t = Table::new();
        t.load_style(UTF8_FULL_CONDENSED)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_header(vec!["VALUE"]);
        for item in items {
            t.add_row(vec![compact_json_cell(item)]);
        }
        return write_stdout(&format!("{t}\n"));
    }

    let prioritized = [
        "monitor_id",
        "resource_id",
        "device_id",
        "customer_id",
        "zuid",
        "zaaid",
        "id",
        "display_name",
        "name",
        "host_name",
        "type",
        "monitor_type",
        "status",
        "state",
        "ipaddress",
        "ip_address",
        "created_time",
    ];
    let mut cols: Vec<&str> = Vec::new();
    for cand in prioritized {
        if keys.contains(cand) && cols.len() < 7 {
            cols.push(cand);
        }
    }
    for &k in &keys {
        if !cols.contains(&k) && cols.len() < 7 {
            cols.push(k);
        }
    }

    let mut t = Table::new();
    t.load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(
            cols.iter()
                .map(|c| c.replace('_', " ").to_ascii_uppercase())
                .collect::<Vec<_>>(),
        );

    for item in items {
        let row = cols
            .iter()
            .map(|&c| {
                item.as_object()
                    .and_then(|m| m.get(c))
                    .map(compact_json_cell)
                    .unwrap_or_else(|| "-".to_string())
            })
            .collect::<Vec<_>>();
        t.add_row(row);
    }

    write_stdout(&format!("{t}\nTotal rows returned: {}\n", items.len()))
}

fn render_json_object_table(map: &Map<String, Value>) -> Result<(), AppError> {
    if map.is_empty() {
        write_stdout_line("Empty object {} returned.")?;
        return Ok(());
    }
    let mut t = Table::new();
    t.load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["KEY", "VALUE"]);
    for (k, v) in map {
        t.add_row(vec![k.clone(), compact_json_cell(v)]);
    }
    write_stdout(&format!("{t}\n"))
}

fn compact_json_cell(val: &Value) -> String {
    match val {
        Value::Null => "-".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if s.len() > 72 {
                format!("{}...", &s[..69])
            } else {
                s.clone()
            }
        }
        Value::Array(arr) => format!("[{} items]", arr.len()),
        Value::Object(obj) => {
            let s = serde_json::to_string(obj).unwrap_or_else(|_| "{...}".to_string());
            if s.len() > 72 {
                format!("{}...", &s[..69])
            } else {
                s
            }
        }
    }
}

fn render_catalog_run_csv(res: &CatalogRunResult) -> Result<(), AppError> {
    let mut wtr = csv::Writer::from_writer(Vec::new());
    if let Some(ref alert) = res.alert {
        wtr.write_record([
            "operation_id",
            "domain",
            "method",
            "path",
            "executed",
            "alert_code",
            "http_status",
            "error_code",
            "required_scope",
            "required_account_type",
            "message",
            "remediation",
        ])
        .map_err(|e| AppError::Other(e.into()))?;
        wtr.write_record([
            res.operation_id.as_str(),
            res.domain.as_str(),
            res.method.as_str(),
            res.path.as_str(),
            &res.executed.to_string(),
            alert.alert_code.as_str(),
            &alert.http_status.map(|s| s.to_string()).unwrap_or_default(),
            &alert.error_code.map(|c| c.to_string()).unwrap_or_default(),
            alert.required_scope.as_deref().unwrap_or(""),
            alert.required_account_type.as_deref().unwrap_or(""),
            alert.message.as_str(),
            alert.remediation.as_str(),
        ])
        .map_err(|e| AppError::Other(e.into()))?;
        let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
        return write_stdout(&String::from_utf8_lossy(&bytes));
    }

    wtr.write_record([
        "operation_id",
        "domain",
        "method",
        "path",
        "executed",
        "dry_run",
        "http_status",
        "data",
    ])
    .map_err(|e| AppError::Other(e.into()))?;
    let data_str = res
        .data
        .as_ref()
        .map(|d| serde_json::to_string(d).unwrap_or_default())
        .unwrap_or_default();
    wtr.write_record([
        res.operation_id.as_str(),
        res.domain.as_str(),
        res.method.as_str(),
        res.path.as_str(),
        &res.executed.to_string(),
        &res.dry_run.to_string(),
        &res.http_status.map(|s| s.to_string()).unwrap_or_default(),
        &data_str,
    ])
    .map_err(|e| AppError::Other(e.into()))?;
    let bytes = wtr.into_inner().map_err(|e| AppError::Other(e.into()))?;
    write_stdout(&String::from_utf8_lossy(&bytes))
}
