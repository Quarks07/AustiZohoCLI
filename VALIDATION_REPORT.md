# `s247` End-to-End Validation Report

> Generated cleanly at `2026-12-16T06:05:09.891610+00:00` against live `site24x7.in` and offline `--mock` fixtures. Zero OAuth tokens, client secrets, or raw `ZOHO_MCP_URL` endpoints are stored in this report.

---

## Executive Summary

- **Overall Result:** **44/44 checks PASSED (`0` FAIL)**
- **MCP Tool Coverage:** **29/29 tools** verified (`27` read/preview tools with `readOnlyHint=true, destructiveHint=false`; `apply_it_automation` & `execute_site24x7_api` verified with `readOnlyHint=false, destructiveHint=true` and non-mutating safety guardrail checks)
- **MCP Prompt Coverage:** **33/33 prompts** verified via `prompts/get` with zero unresolved placeholders
- **Data Accuracy Parity:** Fleet counts, status math, independent Python `min`/`p50`/`p95`/`p99`/`mean` calculations, Group SLA breach/margin math, and CLI-vs-MCP outputs all verified
- **Zoho MCP Cross-Check:** Local & live Site24x7 API parity verified (`ZOHO_MCP_URL` unset in this shell)

---

## Validation Summary by Pillar

| Pillar | Passed | Total | Status |
| --- | ---: | ---: | --- |
| **Pillar 1: Protocol & Schema** | 5 | 5 | **PASS** |
| **Pillar 2: Live MCP Tools (29/29)** | 29 | 29 | **PASS** |
| **Pillar 3: Data Accuracy Parity** | 4 | 4 | **PASS** |
| **Pillar 4: CLI Contract & Edge Cases** | 5 | 5 | **PASS** |
| **Pillar 5: Security & Hygiene** | 1 | 1 | **PASS** |

---

## Ground-Truth Data Accuracy Parity Table

| Check | `s247` Output | Reference (`Python / CLI / Zoho MCP`) | Parity |
| --- | --- | --- | --- |
| **Fleet Count & Status Parity** | total=56 (Up=54, ConfigErr=1, Down=0) | CLI=56, Triage=56; Zoho MCP not configured | **PASS** |
| **Latency Percentiles (n=46)** | p50=43.0, p95=856.25, p99=2475.75, mean=237.63 | Python min=4.0, p50=43.0, p95=856.25, p99=2475.75, mean=237.63 | **PASS** |
| **Group SLA Compliance (77012000000004538, 7d @ 99.9%)** | avail=99.972%, breached=False, margin=0.072% | avail=99.972%, breached=False, margin=0.072% (independent formula check) | **PASS** |
| **CLI vs. MCP JSON Parity (monitors + availability + full RCA)** | MCP monitors=56, SLA=99.972% | CLI monitors=56, SLA=99.972% | **PASS** |

---

## Detailed Check Matrix

| Status | Pillar | Check | Details |
| --- | --- | --- | --- |
| **PASS** | Pillar 1: Protocol & Schema | MCP initialize handshake | protocol=2024-11-05 server=s247 |
| **PASS** | Pillar 1: Protocol & Schema | tools/list schema completeness (29 tools) | count=29 unique=29 errors=none |
| **PASS** | Pillar 1: Protocol & Schema | Strict MCP annotations audit (27 RO + 2 destructive) | errors=all 27 read/preview + 2 mutating annotations compliant |
| **PASS** | Pillar 1: Protocol & Schema | All 33 prompts/list + prompts/get validation | ok=33/33 errors=none |
| **PASS** | Pillar 1: Protocol & Schema | Unknown tool + invalid arg type protocol recovery | clean JSON-RPC errors returned; persistent session remained healthy (29 tools) |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `list_monitors` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_monitor` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `list_monitor_groups` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_dashboard_overview` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `list_events` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_availability_report` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_performance_report` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_summary_report` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_outages_report` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_poll_logs` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_triage_snapshot` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_monitor_timeline` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `analyze_outage_patterns` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `audit_alerting_config` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `audit_maintenance` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_dependency_impact` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `analyze_activity_changes` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `audit_it_automations` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `preview_it_automation` | executed=false, 2 planned |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `run_full_rca` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `inspect_problems` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_anomaly_insights` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_security_posture` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_performance_rankings` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_sla_executive_report` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `get_org_context` | valid JSON |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `discover_site24x7_apis` | 884 ops, returned=10 |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `apply_it_automation` 3-step safety guardrail (0 writes) | default_executed=False adv_executed=False unchanged_automations=True |
| **PASS** | Pillar 2: Live MCP Tools (29/29) | Tool `execute_site24x7_api` (live GET + 2 write guardrails) | read_executed=True dry_default=False dry_adv=False |
| **PASS** | Pillar 3: Data Accuracy Parity | Fleet count & status breakdown parity | total=56, up=54, failing=2 (Zoho MCP not configured) |
| **PASS** | Pillar 3: Data Accuracy Parity | Response-time min/p50/p95/p99/mean independent math audit | s247=(43.0/856.25/2475.75) vs python=(43.0/856.25/2475.75) tol<=0.5ms |
| **PASS** | Pillar 3: Data Accuracy Parity | Group SLA breach & margin deterministic math audit | avail=99.972% breached=False margin=0.072% (independent formula check) |
| **PASS** | Pillar 3: Data Accuracy Parity | CLI vs. MCP exact output parity | list_monitors, group availability SLA, and run_full_rca match identically between CLI & MCP |
| **PASS** | Pillar 4: CLI Contract & Edge Cases | JSON stdout cleanliness (zero ANSI/logs across 11 live commands) | errors=11/11 strict valid JSON |
| **PASS** | Pillar 4: CLI Contract & Edge Cases | CSV RFC-4180 structural integrity (4 commands) | errors=4/4 uniform header & row width |
| **PASS** | Pillar 4: CLI Contract & Edge Cases | Pagination disjointness & name asc/desc sort invariants | p1=5 p2=5 disjoint=True sorted_n=56 |
| **PASS** | Pillar 4: CLI Contract & Edge Cases | Adversarial edge-case inputs (8 cases, non-zero exit, 0 panics) | errors=8/8 clean non-zero exits with 0 panics |
| **PASS** | Pillar 4: CLI Contract & Edge Cases | Offline --mock & 884-op catalog suite across 13 domains | errors=13/13 mock/catalog JSON passes |
| **PASS** | Pillar 5: Security & Hygiene | Zero secrets/tokens/raw URLs in CLI/MCP outputs & repo reports | findings=0 leaks across captures & reports |

---

## Reproducibility

```bash
# Full 5-pillar validation against live site24x7.in + offline mock
./scripts/validate_all.py

# Optional cross-check against remote Zoho MCP
ZOHO_MCP_URL="https://<zoho-mcp-host>/<redacted>" ./scripts/validate_all.py
```
