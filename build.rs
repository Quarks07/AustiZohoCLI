use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::PathBuf;

use flate2::read::GzDecoder;
use serde_json::Value;

fn main() {
    println!("cargo:rerun-if-changed=assets/api_catalog.json.gz");
    println!("cargo:rerun-if-changed=build.rs");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let catalog_path = manifest_dir.join("assets").join("api_catalog.json.gz");
    let file = File::open(&catalog_path).expect("open assets/api_catalog.json.gz");
    let decoder = GzDecoder::new(BufReader::new(file));
    let root: Value = serde_json::from_reader(decoder).expect("parse api_catalog.json.gz");

    let schema_version = root
        .get("schema_version")
        .and_then(Value::as_u64)
        .expect("schema_version must be u64") as u32;
    let total_operations = root
        .get("total_operations")
        .and_then(Value::as_u64)
        .expect("total_operations must be u64") as usize;

    let domains_obj = root
        .get("domains")
        .and_then(Value::as_object)
        .expect("domains must be object");
    let mut domains = BTreeMap::new();
    for (k, v) in domains_obj {
        let count = v.as_u64().expect("domain count must be u64") as usize;
        domains.insert(k.clone(), count);
    }

    let ops_arr = root
        .get("operations")
        .and_then(Value::as_array)
        .expect("operations must be array");

    assert_eq!(
        total_operations,
        ops_arr.len(),
        "total_operations must equal operations.len()"
    );
    let domain_sum: usize = domains.values().sum();
    assert_eq!(
        domain_sum,
        ops_arr.len(),
        "sum of domain counts must equal operations.len()"
    );

    let mut seen_ids = HashSet::with_capacity(ops_arr.len());
    let mut out = String::with_capacity(256 * 1024);

    out.push_str("static CATALOG_DOMAINS: &[(&str, usize)] = &[\n");
    for (domain, count) in &domains {
        writeln!(out, "    ({domain:?}, {count}),").unwrap();
    }
    out.push_str("];\n\n");

    out.push_str("static CATALOG_OPERATIONS: &[CatalogOperation] = &[\n");
    for op in ops_arr {
        let id = req_str(op, "id");
        assert!(seen_ids.insert(id), "duplicate catalog operation id: {id}");
        let domain = req_str(op, "domain");
        let method = req_str(op, "method");
        let path = req_str(op, "path");
        assert!(path.starts_with('/'), "invalid path on {id}: {path}");
        let summary = req_str(op, "summary");
        let has_body = opt_bool(op, "has_body");
        let account_requirement = req_str(op, "account_requirement");
        let is_write = opt_bool(op, "is_write");

        out.push_str("    CatalogOperation {\n");
        writeln!(out, "        id: {id:?},").unwrap();
        writeln!(out, "        domain: {domain:?},").unwrap();
        writeln!(out, "        method: {method:?},").unwrap();
        writeln!(out, "        path: {path:?},").unwrap();
        writeln!(out, "        summary: {summary:?},").unwrap();
        write_params(&mut out, "path_params", op.get("path_params"));
        write_params(&mut out, "query_params", op.get("query_params"));
        writeln!(out, "        has_body: {has_body},").unwrap();
        write_scopes(&mut out, op.get("required_scopes"));
        writeln!(out, "        account_requirement: {account_requirement:?},").unwrap();
        writeln!(out, "        is_write: {is_write},").unwrap();
        out.push_str("    },\n");
    }
    out.push_str("];\n\n");

    writeln!(
        out,
        "static CATALOG: ApiCatalog = ApiCatalog {{\n    schema_version: {schema_version},\n    total_operations: {total_operations},\n    domains: CatalogDomains(CATALOG_DOMAINS),\n    operations: CATALOG_OPERATIONS,\n}};"
    )
    .unwrap();

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("catalog_data.rs"), out).expect("write catalog_data.rs");
}

fn req_str<'a>(obj: &'a Value, key: &str) -> &'a str {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing string field {key}"))
}

fn opt_bool(obj: &Value, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn write_params(out: &mut String, field: &str, val: Option<&Value>) {
    let Some(arr) = val.and_then(Value::as_array) else {
        writeln!(out, "        {field}: &[],").unwrap();
        return;
    };
    if arr.is_empty() {
        writeln!(out, "        {field}: &[],").unwrap();
        return;
    }
    writeln!(out, "        {field}: &[").unwrap();
    for p in arr {
        let name = req_str(p, "name");
        let required = opt_bool(p, "required");
        let param_type = p.get("type").and_then(Value::as_str).unwrap_or("string");
        writeln!(
            out,
            "            CatalogParam {{ name: {name:?}, required: {required}, param_type: {param_type:?} }},"
        )
        .unwrap();
    }
    out.push_str("        ],\n");
}

fn write_scopes(out: &mut String, val: Option<&Value>) {
    let Some(arr) = val.and_then(Value::as_array) else {
        out.push_str("        required_scopes: &[],\n");
        return;
    };
    if arr.is_empty() {
        out.push_str("        required_scopes: &[],\n");
        return;
    }
    out.push_str("        required_scopes: &[\n");
    for s in arr {
        let scope = s.as_str().expect("required_scopes entry must be string");
        writeln!(out, "            {scope:?},").unwrap();
    }
    out.push_str("        ],\n");
}
