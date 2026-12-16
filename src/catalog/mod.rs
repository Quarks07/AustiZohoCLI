use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};

use crate::api::query::{SearchScore, score_tokenized_match, tokenize_search_query};
use crate::error::AppError;

static COMPRESSED_CATALOG: &[u8] = include_bytes!("../../assets/api_catalog.json.gz");
static CATALOG_CACHE: OnceLock<ApiCatalog> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogParam {
    pub name: String,
    #[serde(default)]
    pub required: bool,
    #[serde(rename = "type", default = "default_param_type")]
    pub param_type: String,
}

fn default_param_type() -> String {
    "string".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogOperation {
    pub id: String,
    pub domain: String,
    pub method: String,
    pub path: String,
    pub summary: String,
    #[serde(default)]
    pub path_params: Vec<CatalogParam>,
    #[serde(default)]
    pub query_params: Vec<CatalogParam>,
    #[serde(default)]
    pub has_body: bool,
    #[serde(default)]
    pub required_scopes: Vec<String>,
    pub account_requirement: String,
    #[serde(default)]
    pub is_write: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCatalog {
    pub schema_version: u32,
    pub total_operations: usize,
    pub domains: BTreeMap<String, usize>,
    pub operations: Vec<CatalogOperation>,
}

/// Lazily decompresses and caches the embedded 884-operation Site24x7 API catalog.
///
/// Never runs during CLI startup (`--help` or standard commands), keeping cold latency minimal.
pub fn catalog() -> &'static ApiCatalog {
    CATALOG_CACHE.get_or_init(|| {
        let mut decoder = GzDecoder::new(COMPRESSED_CATALOG);
        let mut raw = String::new();
        decoder
            .read_to_string(&mut raw)
            .expect("embedded api_catalog.json.gz must decompress cleanly");
        serde_json::from_str(&raw).expect("embedded api_catalog JSON must deserialize cleanly")
    })
}

/// Looks up an operation by exact `id`, or by short suffix within `domain_hint`
/// (e.g., `s247 network run device_list.list` resolves `network.device_list.list`).
pub fn find_operation(
    id_or_sub: &str,
    domain_hint: Option<&str>,
) -> Option<&'static CatalogOperation> {
    let needle = id_or_sub.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let cat = catalog();
    if let Some(exact) = cat
        .operations
        .iter()
        .find(|op| op.id.eq_ignore_ascii_case(&needle))
    {
        return Some(exact);
    }
    if let Some(dom) = domain_hint.map(|d| d.trim().to_ascii_lowercase()) {
        let prefixed = format!("{dom}.{needle}");
        if let Some(op) = cat
            .operations
            .iter()
            .find(|op| op.id.eq_ignore_ascii_case(&prefixed))
        {
            return Some(op);
        }
        let suffix = format!(".{needle}");
        if let Some(op) = cat
            .operations
            .iter()
            .find(|op| op.domain.eq_ignore_ascii_case(&dom) && op.id.ends_with(&suffix))
        {
            return Some(op);
        }
    }
    None
}

/// Returns sorted list of valid domain slugs in the embedded catalog.
pub fn valid_domain_slugs() -> Vec<&'static str> {
    catalog().domains.keys().map(String::as_str).collect()
}

/// Filters catalog operations by domain, HTTP method, read/write mode, and tokenized search query.
///
/// When `query` is provided, results are ranked with exact-phrase matches first followed by
/// descending matched-token counts.
pub fn filter_operations(
    domain: Option<&str>,
    method: Option<&str>,
    writes_only: bool,
    reads_only: bool,
    query: Option<&str>,
) -> Vec<&'static CatalogOperation> {
    let dom_norm = domain
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let method_norm = method
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase);
    let parsed_query = query.and_then(tokenize_search_query);

    let mut matched: Vec<(SearchScore, &'static CatalogOperation)> = catalog()
        .operations
        .iter()
        .filter_map(|op| {
            if let Some(ref d) = dom_norm
                && op.domain.to_ascii_lowercase() != *d
            {
                return None;
            }
            if let Some(ref m) = method_norm
                && op.method.to_ascii_uppercase() != *m
            {
                return None;
            }
            if writes_only && !op.is_write {
                return None;
            }
            if reads_only && op.is_write {
                return None;
            }
            let score = if let Some((ref raw_q, ref tokens)) = parsed_query {
                let id_lc = op.id.to_ascii_lowercase();
                let path_lc = op.path.to_ascii_lowercase();
                let summary_lc = op.summary.to_ascii_lowercase();
                let domain_lc = op.domain.to_ascii_lowercase();
                let score = score_tokenized_match(
                    &[&id_lc, &path_lc, &domain_lc, &summary_lc],
                    3,
                    raw_q,
                    tokens,
                );
                if !score.0 && score.3 == 0 {
                    return None;
                }
                score
            } else {
                (false, 0, 0, 0)
            };
            Some((score, op))
        })
        .collect();

    if parsed_query.is_some() {
        matched.sort_by_key(|a| std::cmp::Reverse(a.0));
    }
    matched.into_iter().map(|(_, op)| op).collect()
}

/// Returns the primary read-only `GET` list operation for shortcut domain commands.
pub fn default_list_operation(domain: &str) -> Option<&'static CatalogOperation> {
    let preferred_id = match domain.trim().to_ascii_lowercase().as_str() {
        "servers" => "servers.inventory.list",
        "cloud" => "cloud.azure.all_resources.list",
        "network" => "network.device_list.list",
        "ncm" => "ncm.active.devices.list",
        "netflow" => "netflow.discovered_devices.list",
        "ipam" => "ipam.discovered_subnets.list",
        "rum" => "rum.web.view.short.list",
        "apm" => "apm.ins.agent_info.list",
        "applogs" => "applogs.log_profiles.list",
        "pollers" => "pollers.onpremise_pollers.list",
        "tickets" => "tickets.configured_thirdparty_services.list",
        "msp" => "msp.customers.list",
        "bu" => "bu.business_units.list",
        _ => return None,
    };
    find_operation(preferred_id, Some(domain)).or_else(|| {
        catalog().operations.iter().find(|op| {
            op.domain.eq_ignore_ascii_case(domain)
                && op.method == "GET"
                && op.path_params.is_empty()
        })
    })
}

/// Renders an API path with substituted path parameters and URL-encoded query parameters.
pub fn render_request_path(
    op: &CatalogOperation,
    path_params: &BTreeMap<String, String>,
    query_params: &BTreeMap<String, String>,
) -> Result<String, AppError> {
    let mut rendered = op.path.clone();
    let mut missing = Vec::new();
    for p in &op.path_params {
        match path_params.get(&p.name).map(String::as_str).map(str::trim) {
            Some(val) if !val.is_empty() => {
                let encoded: String =
                    url::form_urlencoded::byte_serialize(val.as_bytes()).collect();
                rendered = rendered.replace(&format!("{{{}}}", p.name), &encoded);
            }
            _ => missing.push(p.name.as_str()),
        }
    }
    if !missing.is_empty() {
        return Err(AppError::InvalidArgument(format!(
            "Operation '{}' requires path parameter(s): {}. Pass them via --path key=value (or path_params).",
            op.id,
            missing.join(", ")
        )));
    }

    // Substitute any leftover placeholders provided even if not in path_params
    for (k, v) in path_params {
        let placeholder = format!("{{{k}}}");
        if rendered.contains(&placeholder) {
            let encoded: String =
                url::form_urlencoded::byte_serialize(v.trim().as_bytes()).collect();
            rendered = rendered.replace(&placeholder, &encoded);
        }
    }

    // Verify all required query params (excluding optional overrides) if none missing check?
    // Keep lenient unless explicitly missing? Actually let's warn/check required query_params cleanly:
    let missing_q: Vec<&str> = op
        .query_params
        .iter()
        .filter(|q| q.required && !query_params.contains_key(&q.name))
        .map(|q| q.name.as_str())
        .collect();
    if !missing_q.is_empty() {
        return Err(AppError::InvalidArgument(format!(
            "Operation '{}' requires query parameter(s): {}. Pass them via --query key=value (or query_params).",
            op.id,
            missing_q.join(", ")
        )));
    }

    if !query_params.is_empty() {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in query_params {
            ser.append_pair(k, v);
        }
        let qs = ser.finish();
        if !qs.is_empty() {
            rendered.push(if rendered.contains('?') { '&' } else { '?' });
            rendered.push_str(&qs);
        }
    }

    Ok(rendered)
}

/// Validates that all operations in the catalog have unique IDs and valid methods/paths.
pub fn validate_catalog_integrity() -> Result<usize, AppError> {
    let cat = catalog();
    let mut seen = HashSet::new();
    for op in &cat.operations {
        if !seen.insert(op.id.as_str()) {
            return Err(AppError::Config(format!(
                "Duplicate catalog operation id: {}",
                op.id
            )));
        }
        if !op.path.starts_with('/') {
            return Err(AppError::Config(format!(
                "Invalid path on {}: {}",
                op.id, op.path
            )));
        }
    }
    Ok(cat.operations.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_all_884_operations_and_sums_match() {
        let count = validate_catalog_integrity().expect("catalog integrity");
        assert_eq!(count, 884);
        let cat = catalog();
        assert_eq!(cat.total_operations, 884);
        let sum: usize = cat.domains.values().sum();
        assert_eq!(sum, 884);
        assert_eq!(cat.domains.len(), 20);
    }

    #[test]
    fn domain_shortcuts_resolve_primary_list_operations() {
        for domain in [
            "servers", "cloud", "network", "ncm", "netflow", "ipam", "rum", "apm", "applogs",
            "pollers", "tickets", "msp", "bu",
        ] {
            let op = default_list_operation(domain)
                .unwrap_or_else(|| panic!("missing default list operation for {domain}"));
            assert_eq!(op.method, "GET");
            assert_eq!(op.domain, domain);
        }
    }

    #[test]
    fn render_request_path_substitutes_and_validates_params() {
        let op = find_operation("network.interfaces.get", Some("network"))
            .or_else(|| {
                catalog()
                    .operations
                    .iter()
                    .find(|o| o.path_params.len() == 1)
            })
            .expect("path param op");
        let pname = op.path_params[0].name.clone();
        let err = render_request_path(op, &BTreeMap::new(), &BTreeMap::new())
            .expect_err("missing path param must fail");
        assert!(err.to_string().contains(&pname));

        let mut pp = BTreeMap::new();
        pp.insert(pname, "12345".to_string());
        let mut qp = BTreeMap::new();
        for req_q in op.query_params.iter().filter(|q| q.required) {
            qp.insert(req_q.name.clone(), "val".to_string());
        }
        let rendered = render_request_path(op, &pp, &qp).expect("render with params");
        assert!(rendered.contains("12345"));
    }

    #[test]
    fn tokenized_catalog_search_handles_multiword_and_boolean_queries() {
        let m1 = filter_operations(
            None,
            None,
            false,
            false,
            Some("maintenance windows on-call schedules"),
        );
        assert!(
            m1.iter().any(|op| op.id == "org.on_call_schedules.list"),
            "expected org.on_call_schedules.list in top matches"
        );
        assert!(
            m1.iter().any(|op| op.id == "aiops.maintenance.list"),
            "expected aiops.maintenance.list in matches"
        );

        let m2 = filter_operations(None, None, false, false, Some("maintenance or on-call"));
        assert!(m2.iter().any(|op| op.id == "aiops.maintenance.list"));
        assert!(m2.iter().any(|op| op.id == "org.on_call_schedules.list"));

        assert_eq!(valid_domain_slugs().len(), 20);
    }
}
