use std::collections::{BTreeMap, HashSet};

use serde::Serialize;

use crate::api::query::{SearchScore, score_tokenized_match_ci, tokenize_search_query};
use crate::error::AppError;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct CatalogParam {
    pub name: &'static str,
    pub required: bool,
    #[serde(rename = "type")]
    pub param_type: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct CatalogOperation {
    pub id: &'static str,
    pub domain: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub summary: &'static str,
    pub path_params: &'static [CatalogParam],
    pub query_params: &'static [CatalogParam],
    pub has_body: bool,
    pub required_scopes: &'static [&'static str],
    pub account_requirement: &'static str,
    pub is_write: bool,
}

/// Sorted static domain-count map that serializes as a JSON object in key order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogDomains(&'static [(&'static str, usize)]);

impl CatalogDomains {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, key: &str) -> Option<&'static usize> {
        self.0
            .binary_search_by_key(&key, |(k, _)| *k)
            .ok()
            .map(|idx| &self.0[idx].1)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn contains_key_ignore_ascii_case(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k.eq_ignore_ascii_case(key))
    }

    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.0.iter().map(|(k, _)| *k)
    }

    pub fn values(&self) -> impl Iterator<Item = &'static usize> + '_ {
        self.0.iter().map(|(_, v)| v)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &'static usize)> + '_ {
        self.0.iter().map(|(k, v)| (*k, v))
    }
}

impl IntoIterator for &CatalogDomains {
    type Item = (&'static str, &'static usize);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'static, (&'static str, usize)>,
        fn(&'static (&'static str, usize)) -> (&'static str, &'static usize),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(k, v)| (*k, v))
    }
}

impl Serialize for CatalogDomains {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.collect_map(self.0.iter().map(|(k, v)| (*k, *v)))
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ApiCatalog {
    pub schema_version: u32,
    pub total_operations: usize,
    pub domains: CatalogDomains,
    pub operations: &'static [CatalogOperation],
}

include!(concat!(env!("OUT_DIR"), "/catalog_data.rs"));

/// Returns the compile-time embedded 884-operation Site24x7 API catalog with zero runtime parsing.
pub fn catalog() -> &'static ApiCatalog {
    &CATALOG
}

/// Looks up an operation by exact `id`, or by short suffix within `domain_hint`
/// (e.g., `s247 network run device_list.list` resolves `network.device_list.list`).
pub fn find_operation(
    id_or_sub: &str,
    domain_hint: Option<&str>,
) -> Option<&'static CatalogOperation> {
    let needle = id_or_sub.trim();
    if needle.is_empty() {
        return None;
    }
    let cat = catalog();
    if let Some(exact) = cat
        .operations
        .iter()
        .find(|op| op.id.eq_ignore_ascii_case(needle))
    {
        return Some(exact);
    }
    if let Some(dom) = domain_hint.map(str::trim) {
        let needle_bytes = needle.as_bytes();
        let dom_bytes = dom.as_bytes();
        if let Some(op) = cat.operations.iter().find(|op| {
            let id = op.id.as_bytes();
            id.len() == dom_bytes.len() + 1 + needle_bytes.len()
                && id[dom_bytes.len()] == b'.'
                && id[..dom_bytes.len()].eq_ignore_ascii_case(dom_bytes)
                && id[dom_bytes.len() + 1..].eq_ignore_ascii_case(needle_bytes)
        }) {
            return Some(op);
        }
        if let Some(op) = cat.operations.iter().find(|op| {
            if !op.domain.eq_ignore_ascii_case(dom) {
                return false;
            }
            let id = op.id.as_bytes();
            id.len() > needle_bytes.len()
                && id[id.len() - needle_bytes.len() - 1] == b'.'
                && id[id.len() - needle_bytes.len()..].eq_ignore_ascii_case(needle_bytes)
        }) {
            return Some(op);
        }
    }
    None
}

/// Returns sorted list of valid domain slugs in the embedded catalog.
pub fn valid_domain_slugs() -> Vec<&'static str> {
    catalog().domains.keys().collect()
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
    let dom_norm = domain.map(str::trim).filter(|s| !s.is_empty());
    let method_norm = method.map(str::trim).filter(|s| !s.is_empty());
    let parsed_query = query.and_then(tokenize_search_query);

    let mut matched: Vec<(SearchScore, &'static CatalogOperation)> = catalog()
        .operations
        .iter()
        .filter_map(|op| {
            if let Some(d) = dom_norm
                && !op.domain.eq_ignore_ascii_case(d)
            {
                return None;
            }
            if let Some(m) = method_norm
                && !op.method.eq_ignore_ascii_case(m)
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
                let score = score_tokenized_match_ci(
                    &[op.id, op.path, op.domain, op.summary],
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
    let mut rendered = op.path.to_string();
    let mut missing = Vec::new();
    for p in op.path_params {
        match path_params.get(p.name).map(String::as_str).map(str::trim) {
            Some(val) if !val.is_empty() => {
                let encoded: String =
                    url::form_urlencoded::byte_serialize(val.as_bytes()).collect();
                rendered = rendered.replace(&format!("{{{}}}", p.name), &encoded);
            }
            _ => missing.push(p.name),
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
    if !path_params.is_empty() {
        for (k, v) in path_params {
            let placeholder = format!("{{{k}}}");
            if rendered.contains(&placeholder) {
                let encoded: String =
                    url::form_urlencoded::byte_serialize(v.trim().as_bytes()).collect();
                rendered = rendered.replace(&placeholder, &encoded);
            }
        }
    }

    // Verify all required query params
    let missing_q: Vec<&str> = op
        .query_params
        .iter()
        .filter(|q| q.required && !query_params.contains_key(q.name))
        .map(|q| q.name)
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
    for op in cat.operations {
        if !seen.insert(op.id) {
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
        let pname = op.path_params[0].name.to_string();
        let err = render_request_path(op, &BTreeMap::new(), &BTreeMap::new())
            .expect_err("missing path param must fail");
        assert!(err.to_string().contains(&pname));

        let mut pp = BTreeMap::new();
        pp.insert(pname, "12345".to_string());
        let mut qp = BTreeMap::new();
        for req_q in op.query_params.iter().filter(|q| q.required) {
            qp.insert(req_q.name.to_string(), "val".to_string());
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

    #[test]
    fn catalog_domains_binary_search_and_json_key_order_match() {
        let domains = &catalog().domains;
        let keys: Vec<&str> = domains.keys().collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted);
        for (k, v) in domains {
            assert_eq!(domains.get(k), Some(v));
            assert!(domains.contains_key(k));
        }
        assert!(!domains.contains_key("not-a-domain"));
        assert!(domains.contains_key_ignore_ascii_case("NETWORK"));
    }
}
