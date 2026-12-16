#!/usr/bin/env python3
"""
Build the compressed, deduplicated 884-operation Site24x7 API catalog
(`assets/api_catalog.json.gz`) from `.tmp-specs/extracted/Site24x7/*.yaml`.

Uses macOS built-in `ruby -ryaml -rdate -rjson` for zero-dependency OpenAPI YAML
loading (with full anchor/alias support), then deterministically normalizes,
classifies, deduplicates, and gzip-compresses the catalog.
"""

import argparse
import gzip
import json
import os
import re
import subprocess
import sys
from collections import Counter
from typing import Any, Dict, List, Set, Tuple

VALID_DOMAINS = {
    "core",
    "aiops",
    "reports",
    "security",
    "org",
    "crud",
    "servers",
    "cloud",
    "network",
    "ncm",
    "netflow",
    "ipam",
    "rum",
    "apm",
    "applogs",
    "pollers",
    "tickets",
    "msp",
    "bu",
    "billing",
}

RUBY_EXTRACT_SCRIPT = r"""
require 'yaml'
require 'date'
require 'json'

dir = ARGV[0]
mcp_file = File.join(dir, 'site24x7-mcp-oas.yaml')
files = []
files << mcp_file if File.exist?(mcp_file)
Dir.glob(File.join(dir, '*.yaml')).sort.each do |f|
  next if f == mcp_file || f.include?('/__MACOSX/')
  files << f
end

methods_set = %w[get post put patch delete]
ops = {}

files.each do |file|
  bname = File.basename(file)
  is_mcp = (bname == 'site24x7-mcp-oas.yaml')
  begin
    doc = YAML.safe_load(File.read(file), permitted_classes: [Time, Date], aliases: true)
  rescue => e
    warn "SKIP #{bname}: #{e.message}"
    next
  end
  next unless doc.is_a?(Hash) && doc['paths'].is_a?(Hash)

  doc['paths'].each do |raw_path, path_item|
    next unless path_item.is_a?(Hash)
    norm_path = raw_path.to_s.sub(%r{\A/api(?=/|\z)}, '')
    norm_path = '/' + norm_path unless norm_path.start_with?('/')

    path_item.each do |m, op|
      m_str = m.to_s.downcase
      next unless methods_set.include?(m_str) && op.is_a?(Hash)
      key = "#{m_str.upcase} #{norm_path}"
      entry = ops[key] ||= {
        'method' => m_str.upcase,
        'path' => norm_path,
        'in_mcp_oas' => false,
        'summary' => '',
        'operation_id' => '',
        'path_params' => {},
        'query_params' => {},
        'has_body' => false,
        'scopes' => [],
        'files' => []
      }
      entry['in_mcp_oas'] ||= is_mcp
      if entry['summary'].empty?
        raw_sum = (op['summary'] || op['description'] || '').to_s.gsub(/\s+/, ' ').strip
        entry['summary'] = raw_sum[0, 140] unless raw_sum.empty?
      end
      if entry['operation_id'].empty? && op['operationId']
        entry['operation_id'] = op['operationId'].to_s.strip
      end
      entry['has_body'] ||= !op['requestBody'].nil?

      (Array(path_item['parameters']) + Array(op['parameters'])).each do |p|
        next unless p.is_a?(Hash) && p['name']
        pname = p['name'].to_s.strip
        next if pname.empty?
        pin = p['in'].to_s.downcase
        ptype = p.dig('schema', 'type').to_s
        ptype = 'string' if ptype.empty?
        preq = !!p['required']
        target = pin == 'path' ? entry['path_params'] : (pin == 'query' ? entry['query_params'] : nil)
        next unless target
        existing = target[pname]
        if existing.nil?
          target[pname] = { 'name' => pname, 'required' => (pin == 'path' ? true : preq), 'type' => ptype }
        else
          existing['required'] ||= preq
        end
      end

      Array(op['security']).each do |sec|
        next unless sec.is_a?(Hash)
        sec.each_value do |vals|
          Array(vals).each do |sc|
            s = sc.to_s.strip
            entry['scopes'] << s unless s.empty? || entry['scopes'].include?(s)
          end
        end
      end

      entry['files'] << bname unless entry['files'].include?(bname)
    end
  end
end

puts JSON.generate(ops.values.sort_by { |e| [e['path'], e['method']] })
"""


def classify_domain(path: str, method: str) -> str:
    p = path.lower()
    if p.startswith("/msp") or p.startswith("/short/msp"):
        return "msp"
    if p.startswith("/bu") or p.startswith("/short/bu"):
        return "bu"
    if any(
        k in p
        for k in (
            "/subscriptions",
            "/plan_details",
            "/recommend_plans",
            "/offers",
            "/calculateaddons",
            "/tfa_enabled",
            "/unauthenticated_sessions",
            "/landing_page",
            "/user_domain",
            "/user_roles",
            "/user_startstop_setting",
            "/jwt",
            "/cliq_chatlet",
            "/zcliq",
            "/zchatlet",
            "/msteams",
            "/zanalytics",
            "/workflow",
            "/acs/",
            "/milestone",
            "/credential_profile",
            "/email_templates",
            "/oauth2_providers",
            "/iam-oauth2",
            "/global_parameters",
            "/global_configurations",
            "/sample_global_variables",
            "/timezone",
            "/preferences",
            "/account_settings",
            "/confirmation_status",
            "/web_resource_status",
            "/file_list",
            "/filters",
            "/customize_report",
            "/send_scheduled_reports",
            "/device_key",
            "/bot",
            "/internal",
            "/deploy_action",
            "/suggested_packs",
            "/ciscoaci",
            "/mobile",
            "/mob_template",
            "/short/oauth2",
            "/short/country_codes",
            "/short/custom_roles",
            "/short/global_parameters",
            "/short/email_templates",
            "/short/business_hours",
        )
    ):
        return "billing"
    if p.startswith(("/server", "/top_process", "/upgradable_server", "/server_agent", "/server_monitors", "/server_templates", "/short/server")):
        return "servers"
    if p.startswith(("/azure", "/gcp", "/kubernetes", "/cloud/", "/dynamic_monitors", "/short/azure")):
        return "cloud"
    if p.startswith(("/ncm", "/short/ncm")):
        return "ncm"
    if p.startswith(("/netflow", "/short/netflow")):
        return "netflow"
    if p.startswith("/ipam"):
        return "ipam"
    if p.startswith(("/network", "/meraki", "/short/network", "/short/voip", "/device", "/short/device")):
        return "network"
    if p.startswith(("/rum", "/getrbm", "/web-transactions", "/waterfall", "/wt-")):
        return "rum"
    if p.startswith("/apminsight"):
        return "apm"
    if p.startswith(("/applog", "/short/applog")):
        return "applogs"
    if "poller" in p or p.startswith("/discovered_"):
        return "pollers"
    if p.startswith("/integration"):
        return "tickets"
    if any(
        p.startswith(px)
        for px in (
            "/problems",
            "/anomaly",
            "/reports/anomaly",
            "/monitors/rca",
            "/it_automation",
            "/short/it_automation",
            "/dependency",
            "/recommendations",
            "/audit_logs",
            "/alert_logs",
            "/maintenance",
            "/start_maintenance",
            "/end_maintenance",
            "/current_maintenance_list",
            "/short/maintenance",
            "/short/infrastructure_maps",
            "/deep_discovery",
        )
    ):
        return "aiops"
    if any(
        p.startswith(px)
        for px in (
            "/reports/ssl_cert",
            "/reports/fqdn",
            "/reports/website_defacement",
            "/reports/rbl",
            "/reports/brand_reputation",
            "/blacklisted_certificates",
            "/dkim_record_status",
        )
    ):
        return "security"
    if p.startswith(("/reports", "/availability", "/sla_settings", "/checks/metrics", "/metrics", "/outages", "/report", "/cdn_topn_reports", "/short/reports")):
        return "reports"
    if any(
        p.startswith(px)
        for px in (
            "/tags",
            "/associated_tags",
            "/rules",
            "/users",
            "/user",
            "/user_groups",
            "/short/users",
            "/short/user_tags",
            "/short/tags",
            "/status_dashboards",
            "/dashboard_views",
            "/dashboards",
            "/short/dashboards",
            "/announcement",
            "/business_hours",
            "/location_profiles",
            "/location_template",
            "/notification_profiles",
            "/short/notification",
            "/threshold_profiles",
            "/short/threshold",
            "/third_party_services",
            "/short/third_party",
            "/on_call_schedules",
            "/short/on_call_schedules",
            "/scheduled_reports",
            "/resource_profile",
            "/attribute_groups",
            "/attribute_details",
            "/short/attribute",
            "/quota",
            "/license_usage",
            "/usage_summary",
            "/short/metric_profiles",
            "/short/compliance_policies",
            "/short/credential_list",
            "/short/asm_credential_list",
            "/short/location",
        )
    ):
        return "org"
    if method != "GET" and p.startswith(("/monitors", "/monitor_groups", "/subgroups", "/mute_alerts", "/actions", "/plugin")):
        return "crud"
    return "core"


def classify_account_requirement(domain: str, path: str, scopes: List[str]) -> str:
    if domain == "msp" or any(".Msp." in s for s in scopes):
        return "msp"
    if domain == "bu" or any(".Bu." in s for s in scopes):
        return "bu"
    if "Site24x7.Internal.All" in scopes:
        return "internal"
    if domain in ("servers", "cloud", "network", "ncm", "netflow", "ipam", "rum", "apm", "applogs", "tickets"):
        return f"addon:{domain}"
    return "standard"


def make_slug(domain: str, method: str, path: str, used: Set[str]) -> str:
    # Build crisp deterministic slug: `<domain>.<segments...>.<action>`
    raw_segs = [s for s in path.strip("/").split("/") if s]
    # Drop redundant leading segment if identical to domain
    if raw_segs and raw_segs[0].lower().replace("_", "") in (
        domain,
        domain.rstrip("s"),
        "apminsight" if domain == "apm" else "",
        "applog" if domain == "applogs" else "",
        "integration" if domain == "tickets" else "",
    ):
        raw_segs = raw_segs[1:]

    clean_segs: List[str] = []
    has_trailing_id = False
    for idx, seg in enumerate(raw_segs):
        if seg.startswith("{") and seg.endswith("}"):
            if idx == len(raw_segs) - 1:
                has_trailing_id = True
            else:
                inner = re.sub(r"[^a-zA-Z0-9]+", "_", seg[1:-1]).strip("_").lower()
                if inner:
                    clean_segs.append(f"by_{inner}")
        else:
            cleaned = re.sub(r"[^a-zA-Z0-9]+", "_", seg).strip("_").lower()
            if cleaned:
                clean_segs.append(cleaned)

    action_map = {
        ("GET", True): "get",
        ("GET", False): "list",
        ("POST", True): "create",
        ("POST", False): "create",
        ("PUT", True): "update",
        ("PUT", False): "update",
        ("PATCH", True): "patch",
        ("PATCH", False): "patch",
        ("DELETE", True): "delete",
        ("DELETE", False): "delete",
    }
    action = action_map.get((method, has_trailing_id), method.lower())
    parts = [domain] + clean_segs
    if not parts or parts[-1] != action:
        parts.append(action)
    base = ".".join(parts)
    candidate = base
    n = 2
    while candidate in used:
        candidate = f"{base}_{n}"
        n += 1
    used.add(candidate)
    return candidate


def build_catalog(specs_dir: str, out_path: str) -> Dict[str, Any]:
    proc = subprocess.run(
        ["ruby", "-e", RUBY_EXTRACT_SCRIPT, specs_dir],
        capture_output=True,
        text=True,
        check=True,
    )
    raw_ops = json.loads(proc.stdout)
    used_ids: Set[str] = set()
    catalog_ops: List[Dict[str, Any]] = []
    domain_counts: Counter = Counter()

    for op in raw_ops:
        method = op["method"]
        path = op["path"]
        scopes = op["scopes"]
        domain = classify_domain(path, method)
        assert domain in VALID_DOMAINS, f"unexpected domain {domain}"
        op_id = make_slug(domain, method, path, used_ids)
        acct_req = classify_account_requirement(domain, path, scopes)

        # Ensure any {param} in path appears in path_params even if spec omitted parameter metadata
        path_params_map = dict(op["path_params"])
        for m in re.finditer(r"\{([^}]+)\}", path):
            pname = m.group(1)
            if pname not in path_params_map:
                path_params_map[pname] = {"name": pname, "required": True, "type": "string"}

        path_params = sorted(path_params_map.values(), key=lambda x: x["name"])
        query_params = sorted(op["query_params"].values(), key=lambda x: (not x["required"], x["name"]))
        summary = op["summary"] or f"{method} {path}"
        is_write = method != "GET"
        has_body = bool(op["has_body"] or method in ("POST", "PUT", "PATCH"))

        catalog_ops.append(
            {
                "id": op_id,
                "domain": domain,
                "method": method,
                "path": path,
                "summary": summary,
                "path_params": path_params,
                "query_params": query_params,
                "has_body": has_body,
                "required_scopes": scopes,
                "account_requirement": acct_req,
                "is_write": is_write,
            }
        )
        domain_counts[domain] += 1

    payload = {
        "schema_version": 1,
        "total_operations": len(catalog_ops),
        "domains": dict(sorted(domain_counts.items())),
        "operations": catalog_ops,
    }
    raw_json = json.dumps(payload, separators=(",", ":"), ensure_ascii=False).encode("utf-8")

    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(out_path, "wb") as f:
        with gzip.GzipFile(fileobj=f, mode="wb", mtime=0, compresslevel=9) as gz:
            gz.write(raw_json)

    gz_size = os.path.getsize(out_path)
    return {
        "total_operations": len(catalog_ops),
        "raw_bytes": len(raw_json),
        "gzip_bytes": gz_size,
        "domains": dict(sorted(domain_counts.items())),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Build compressed Site24x7 API catalog.")
    parser.add_argument(
        "--specs-dir",
        default="/Users/austincelestia/Desktop/site24X7CLI/.tmp-specs/extracted/Site24x7",
    )
    parser.add_argument(
        "--out",
        default="/Users/austincelestia/Desktop/site24X7CLI/assets/api_catalog.json.gz",
    )
    args = parser.parse_args()
    stats = build_catalog(args.specs_dir, args.out)
    print(json.dumps(stats, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
