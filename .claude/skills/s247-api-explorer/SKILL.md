---
name: s247-api-explorer
description: Discover and safely execute any of the 884 Site24x7 OpenAPI operations across 20 domains (Servers, Cloud, Network, NCM, NetFlow, IPAM, RUM, APM, AppLogs, Pollers, Tickets, MSP, BU, Core, Reports).
---

This skill is already active—do not invoke the `Skill` tool; call the specified `s247` MCP tool directly.

1. Parse optional arguments `$ARGUMENTS` (domain name such as `network`, `cloud`, `msp`, `servers`, `bu`, or a keyword like `suspend`, `azure`, `poller`).
2. Call `discover_site24x7_apis` directly using matching `domain` / `query` arguments to locate the exact operation ID(s).
3. To inspect required `path_params`, `query_params`, `body`, `required_scopes`, and `account_requirement`, call `discover_site24x7_apis(operation_id="<id>")`.
4. For read-only `GET` operations, call `execute_site24x7_api(operation_id="<id>", ...)`. If an Account Compatibility Alert is returned (`alert: true`), present the `alert_code`, `required_scope`, `required_account_type`, and `remediation` clearly.
5. For any mutating `POST` / `PUT` / `DELETE` operation, ALWAYS invoke `execute_site24x7_api` with `dry_run=true` first to preview the request and require explicit user confirmation before setting `dry_run=false, confirm=true`.
